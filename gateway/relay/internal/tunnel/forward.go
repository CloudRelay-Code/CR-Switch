package tunnel

import (
	"context"
	"errors"
	"io"
	"log"
	"net"
	"net/http"
	"net/url"
	"strings"
	"time"
)

// hopHeaders never cross the relay in either direction; RFC 7230 section 6.1.
// Upgrade and Connection are handled separately for a 101 response, which is the
// one case where they must survive.
var hopHeaders = map[string]bool{
	"Connection":          true,
	"Keep-Alive":          true,
	"Proxy-Authenticate":  true,
	"Proxy-Authorization": true,
	"Te":                  true,
	"Trailer":             true,
	"Transfer-Encoding":   true,
	"Upgrade":             true,
}

// headTimeout bounds how long the relay waits for the desktop to answer with a
// status line before giving up on the public client.
const headTimeout = 120 * time.Second

// servePublic forwards one request to the tunnel that owns its hostname.
func (s *Server) servePublic(w http.ResponseWriter, r *http.Request) {
	host := requestHost(r)
	if !s.hostServable(host) {
		// The bare domain, an unknown label, or a Host header the relay did not
		// issue. Do not reveal which of the three it was.
		http.Error(w, "没有这个公网入口", http.StatusNotFound)
		return
	}
	session := s.registry.Lookup(host)
	if session == nil {
		http.Error(w, "这台电脑的公网访问没有打开", http.StatusBadGateway)
		return
	}
	if err := forward(r.Context(), w, r, session, clientIP(r), maxRequestBody); err != nil {
		// Once the head is written the error can only be logged; a second status
		// line would corrupt the response.
		log.Printf("relay: forwarding %s %s to %s failed: %v", r.Method, r.URL.Path, host, err)
	}
}

// forward opens a request slot on the tunnel, streams the body in, then relays
// the response back. A 101 response switches to an opaque byte pipe. limit is
// the largest request body accepted.
func forward(ctx context.Context, w http.ResponseWriter, r *http.Request, session *Session, source string, limit int64) error {
	body, err := io.ReadAll(io.LimitReader(r.Body, limit+1))
	if err != nil {
		http.Error(w, "读取请求体失败", http.StatusBadRequest)
		return err
	}
	if int64(len(body)) > limit {
		http.Error(w, "请求体太大", http.StatusRequestEntityTooLarge)
		return errors.New("request body too large")
	}
	conn, ok := session.open()
	if !ok {
		http.Error(w, "这台电脑的公网访问正在重连", http.StatusBadGateway)
		return ErrTunnelClosed
	}
	// Whatever happens next the desktop must hear about it so it can release its
	// own half of the request. The reason travels with the close: a request that
	// already ended cleanly (done -> closeConn) is settled here and ignores this
	// value, while a public client that vanished mid-response ends the desktop's
	// work instead of letting it stream into a dead tunnel.
	defer func() { session.closeConn(conn, conn.Err()) }()

	// A protocol switch needs Connection and Upgrade to survive; every other
	// hop-by-hop header still stops here.
	upgrading := wantsUpgrade(r)
	headers := map[string]string{}
	for name, values := range r.Header {
		canonical := http.CanonicalHeaderKey(name)
		if hopHeaders[canonical] && !(upgrading && (canonical == "Connection" || canonical == "Upgrade")) {
			continue
		}
		// RFC 6265 joins cookie pairs with "; ", unlike the comma used by most
		// other repeated headers; the desktop's parser expects that form.
		separator := ", "
		if canonical == "Cookie" {
			separator = "; "
		}
		headers[name] = strings.Join(values, separator)
	}
	// The relay is the only party that knows the real peer, so its value replaces
	// whatever the client sent instead of being appended to it.
	headers["X-Forwarded-For"] = source
	headers["X-Forwarded-Proto"] = scheme(r)
	if !session.sendJSON(map[string]any{
		"type":    "req",
		"connId":  conn.ID(),
		"method":  r.Method,
		"target":  r.URL.RequestURI(),
		"headers": headers,
	}) {
		http.Error(w, "这台电脑的公网访问正在重连", http.StatusBadGateway)
		return ErrTunnelClosed
	}
	for offset := 0; offset < len(body); offset += chunkSize {
		end := min(offset+chunkSize, len(body))
		if !session.sendBinary(conn.ID(), body[offset:end]) {
			http.Error(w, "这台电脑的公网访问正在重连", http.StatusBadGateway)
			return ErrTunnelClosed
		}
	}
	if !session.sendJSON(map[string]any{"type": "end", "connId": conn.ID()}) {
		http.Error(w, "这台电脑的公网访问正在重连", http.StatusBadGateway)
		return ErrTunnelClosed
	}

	timer := time.NewTimer(headTimeout)
	defer timer.Stop()
	select {
	case head := <-conn.Head():
		return writeResponse(w, conn, head)
	case <-conn.Done():
		if err := conn.Err(); err != nil {
			http.Error(w, "这台电脑没有响应", http.StatusBadGateway)
			return err
		}
		http.Error(w, "这台电脑没有响应", http.StatusBadGateway)
		return errors.New("the desktop ended the request before answering")
	case <-timer.C:
		http.Error(w, "这台电脑响应太慢", http.StatusGatewayTimeout)
		return errors.New("the desktop did not answer in time")
	case <-ctx.Done():
		return ctx.Err()
	}
}

// writeResponse copies the desktop's response head and body to the public client.
func writeResponse(w http.ResponseWriter, conn *Conn, head responseHead) error {
	if head.status == http.StatusSwitchingProtocols {
		return pipeUpgraded(w, conn, head)
	}
	target := w.Header()
	contentLength := ""
	for _, pair := range head.header {
		name := http.CanonicalHeaderKey(strings.TrimSpace(pair[0]))
		if name == "" || hopHeaders[name] {
			continue
		}
		if name == "Content-Length" {
			contentLength = pair[1]
			continue
		}
		target.Add(name, pair[1])
	}
	// The local server always finishes a response with Content-Length, so keep
	// it: the browser gets an exact size instead of chunked framing.
	if contentLength != "" {
		target.Set("Content-Length", contentLength)
	}
	w.WriteHeader(head.status)
	flusher, _ := w.(http.Flusher)
	for {
		select {
		case chunk := <-conn.Body():
			if _, err := w.Write(chunk); err != nil {
				return err
			}
			conn.consume(chunk)
			if flusher != nil {
				flusher.Flush()
			}
		case <-conn.Done():
			// Chunks and the close can race; drain what already arrived before
			// reporting the outcome.
			for {
				select {
				case chunk := <-conn.Body():
					if _, err := w.Write(chunk); err != nil {
						return err
					}
				default:
					return conn.Err()
				}
			}
		}
	}
}

// pipeUpgraded turns the public connection into a raw byte pipe after a 101, so
// the browser keeps the WebSocket the page opened (thread updates, 加加 chat).
func pipeUpgraded(w http.ResponseWriter, conn *Conn, head responseHead) error {
	hijacker, ok := w.(http.Hijacker)
	if !ok {
		http.Error(w, "这个连接无法切换协议", http.StatusInternalServerError)
		return errors.New("the response writer cannot hijack")
	}
	client, buffer, err := hijacker.Hijack()
	if err != nil {
		return err
	}
	defer client.Close()

	var reply strings.Builder
	reply.WriteString("HTTP/1.1 101 Switching Protocols\r\n")
	for _, pair := range head.header {
		name := strings.TrimSpace(pair[0])
		if name == "" || strings.EqualFold(name, "Content-Length") {
			continue
		}
		reply.WriteString(name)
		reply.WriteString(": ")
		reply.WriteString(pair[1])
		reply.WriteString("\r\n")
	}
	reply.WriteString("\r\n")
	if _, err := buffer.WriteString(reply.String()); err != nil {
		return err
	}
	if err := buffer.Flush(); err != nil {
		return err
	}

	// Public bytes go up the tunnel until the page closes its socket.
	go func() {
		defer conn.session.closeConn(conn, nil)
		payload := make([]byte, chunkSize)
		for {
			read, err := client.Read(payload)
			if read > 0 && !conn.session.sendBinary(conn.ID(), payload[:read]) {
				return
			}
			if err != nil {
				return
			}
		}
	}()
	for {
		select {
		case chunk := <-conn.Body():
			if _, err := client.Write(chunk); err != nil {
				return err
			}
			conn.consume(chunk)
		case <-conn.Done():
			return conn.Err()
		}
	}
}

// wantsUpgrade reports whether the public client asked to switch protocols.
// Only an HTTP/1.1 WebSocket handshake qualifies; the desktop's local server
// decides whether to answer 101.
func wantsUpgrade(r *http.Request) bool {
	if !strings.EqualFold(strings.TrimSpace(r.Header.Get("Upgrade")), "websocket") {
		return false
	}
	for _, value := range r.Header.Values("Connection") {
		for _, token := range strings.Split(value, ",") {
			if strings.EqualFold(strings.TrimSpace(token), "upgrade") {
				return true
			}
		}
	}
	return false
}

// scheme is what the browser used; Caddy reports it in X-Forwarded-Proto, and
// that header is only believed from a trusted proxy for the same reason
// X-Forwarded-For is (see clientIP).
func scheme(r *http.Request) string {
	if r.TLS != nil {
		return "https"
	}
	peer := r.RemoteAddr
	if host, _, err := net.SplitHostPort(r.RemoteAddr); err == nil {
		peer = host
	}
	if trustedProxy(peer) {
		if value := strings.TrimSpace(r.Header.Get("X-Forwarded-Proto")); value != "" {
			return strings.ToLower(value)
		}
	}
	return "http"
}

// requestHost is the Host header without a port and lowercased.
func requestHost(r *http.Request) string {
	host := r.Host
	if host == "" {
		host = r.Header.Get("Host")
	}
	host = strings.ToLower(strings.TrimSpace(host))
	if parsed, err := url.Parse("//" + host); err == nil && parsed.Hostname() != "" {
		return parsed.Hostname()
	}
	return host
}
