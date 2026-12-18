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
	"sync"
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

const (
	// headTimeout bounds how long the relay waits for the desktop to answer with a
	// status line before giving up on the public client.
	headTimeout = 120 * time.Second
	// bodyWait bounds one read of the public request body. A client that declares
	// a body and then goes quiet must not pin a goroutine forever.
	bodyWait = 30 * time.Second
	// maxTargetBytes matches the limit the desktop applies to the request line.
	maxTargetBytes = 4096
)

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
	if err := s.forward(r.Context(), w, r, session, clientIP(r), maxRequestBody); err != nil {
		// Once the head is written the error can only be logged; a second status
		// line would corrupt the response. The path is percent-decoded client
		// input, so it is printed quoted: a bare newline in it would otherwise
		// forge a second log line.
		log.Printf("relay: forwarding %s %q to %s failed: %q", r.Method, r.URL.Path, host, err.Error())
	}
}

// forward opens a request slot on the tunnel, streams the body in, then relays
// the response back. A 101 response switches to an opaque byte pipe. limit is
// the largest request body accepted.
//
// The public slot is acquired and released here rather than by the caller: a
// request that becomes a WebSocket lives far past its own response, and the slot
// must be handed back the moment the 101 goes out or a handful of idle sockets
// would exhaust every forwarding slot on the process.
func (s *Server) forward(ctx context.Context, w http.ResponseWriter, r *http.Request, session *Session, source string, limit int64) error {
	// A declared length over the limit is refused before the desktop wakes up for
	// it. Chunked uploads declare nothing and are measured while streaming.
	if r.ContentLength > limit {
		http.Error(w, "请求体太大", http.StatusRequestEntityTooLarge)
		return errors.New("request body too large")
	}
	target := r.URL.RequestURI()
	if len(target) > maxTargetBytes {
		http.Error(w, "请求地址太长", http.StatusRequestURITooLong)
		return errors.New("request target too long")
	}
	// The desktop validates the method and target it receives and a frame it
	// refuses used to end the whole tunnel — one anonymous `GET2 / HTTP/1.1` was
	// enough to drop every in-flight request on the entry. Anything that cannot
	// cross the tunnel is now answered here instead of being forwarded.
	method, ok := tunnelMethod(r.Method)
	if !ok {
		http.Error(w, "请求方法不受支持", http.StatusBadRequest)
		return errors.New("the request method cannot cross the tunnel")
	}
	if !strings.HasPrefix(target, "/") {
		http.Error(w, "请求地址无效", http.StatusBadRequest)
		return errors.New("the request target cannot cross the tunnel")
	}
	if !s.acquirePublic() {
		http.Error(w, "relay 太忙，请稍后再试", http.StatusServiceUnavailable)
		return errors.New("no public request slots are free")
	}
	// A tunnel gets a bounded share of that pool too. The pool is process-wide
	// and every live entry is one attacker guess away from being hammered, so
	// without this a single busy tenant answers 503 to all the others.
	if session.inflight.Add(1) > maxRequestsPerTunnel {
		session.inflight.Add(-1)
		s.releasePublic()
		http.Error(w, "这台电脑同时在处理的请求太多", http.StatusServiceUnavailable)
		return errors.New("too many in-flight requests on this tunnel")
	}
	// Two paths can release the slots — the upgraded pipe as soon as it owns the
	// connection, and this deferred end of the request otherwise. Once makes
	// whichever runs first the only release.
	var released sync.Once
	release := func() {
		released.Do(func() {
			session.inflight.Add(-1)
			s.releasePublic()
		})
	}
	defer release()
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
		value := strings.Join(values, separator)
		// The desktop validates every name and value before using the request; a
		// header it would reject fails the whole page load. One odd header from one
		// client must not do that, so it is dropped here instead.
		if !desktopHeaderName(name) || !desktopHeaderValue(value) {
			continue
		}
		headers[name] = value
	}
	// The relay is the only party that knows the real peer, so its value replaces
	// whatever the client sent instead of being appended to it.
	headers["X-Forwarded-For"] = source
	headers["X-Forwarded-Proto"] = scheme(r)
	if !session.sendJSON(map[string]any{
		"type":    "req",
		"connId":  conn.ID(),
		"method":  method,
		"target":  target,
		"headers": headers,
	}) {
		http.Error(w, "这台电脑的公网访问正在重连", http.StatusBadGateway)
		return ErrTunnelClosed
	}
	if err := streamBody(w, r.Body, session, conn.ID(), limit); err != nil {
		return err
	}
	if !session.sendJSON(map[string]any{"type": "end", "connId": conn.ID()}) {
		http.Error(w, "这台电脑的公网访问正在重连", http.StatusBadGateway)
		return ErrTunnelClosed
	}

	timer := time.NewTimer(headTimeout)
	defer timer.Stop()
	select {
	case head := <-conn.Head():
		return s.writeResponse(ctx, w, conn, head, release)
	case <-conn.Done():
		// The head and the close can become ready together: the desktop answered
		// right before finishing. The answer wins, or a finished request would be
		// reported as a gateway error.
		select {
		case head := <-conn.Head():
			return s.writeResponse(ctx, w, conn, head, release)
		default:
		}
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

// streamBody copies the public request body into the tunnel one chunk at a time.
// Nothing is buffered here, so a large upload costs the relay a single chunk,
// and the running total still enforces the limit for a chunked body that
// declares no length.
func streamBody(w http.ResponseWriter, body io.Reader, session *Session, id uint32, limit int64) error {
	// net/http has no body read timeout of its own; without this deadline a
	// client that sends half a request and stops keeps this goroutine alive.
	// The deadline is cleared on the way out so a kept-alive connection is not
	// killed while it waits for the next request.
	controller := http.NewResponseController(w)
	defer func() { _ = controller.SetReadDeadline(time.Time{}) }()
	payload := make([]byte, chunkSize)
	var total int64
	for {
		_ = controller.SetReadDeadline(time.Now().Add(bodyWait))
		read, err := body.Read(payload)
		if read > 0 {
			total += int64(read)
			if total > limit {
				// The desktop answers only after `end`, so no head can have been
				// written yet and the 413 is still safe to send.
				http.Error(w, "请求体太大", http.StatusRequestEntityTooLarge)
				return errors.New("request body too large")
			}
			if !session.sendBinary(id, payload[:read]) {
				http.Error(w, "这台电脑的公网访问正在重连", http.StatusBadGateway)
				return ErrTunnelClosed
			}
		}
		if errors.Is(err, io.EOF) {
			return nil
		}
		if err != nil {
			http.Error(w, "读取请求体失败", http.StatusBadRequest)
			return err
		}
	}
}

// tunnelMethod normalizes the request method into the form the desktop accepts,
// or reports that it cannot cross the tunnel.
//
// net/http accepts any RFC 7230 token — `GET2`, `M-SEARCH`, a 40-character
// extension method — while the desktop takes 1-16 bytes of upper-case letters
// and answers anything else by tearing the whole tunnel down. Normalizing here
// is what keeps one odd client request from ending every other request on the
// same entry, including for desktops that have not been updated yet.
func tunnelMethod(method string) (string, bool) {
	upper := strings.ToUpper(method)
	if upper == "" || len(upper) > 16 {
		return "", false
	}
	for index := 0; index < len(upper); index++ {
		if upper[index] < 'A' || upper[index] > 'Z' {
			return "", false
		}
	}
	return upper, true
}

// desktopHeaderName matches the names the desktop accepts in a `req` frame.
func desktopHeaderName(name string) bool {
	if name == "" || len(name) > 64 {
		return false
	}
	for index := 0; index < len(name); index++ {
		character := name[index]
		alnum := character >= 'a' && character <= 'z' || character >= 'A' && character <= 'Z' || character >= '0' && character <= '9'
		if !alnum && character != '-' && character != '_' {
			return false
		}
	}
	return true
}

// desktopHeaderValue matches the values the desktop accepts in a `req` frame:
// printable text plus tabs, no other control characters.
func desktopHeaderValue(value string) bool {
	for index := 0; index < len(value); index++ {
		character := value[index]
		if character < 0x20 && character != '\t' || character == 0x7f {
			return false
		}
	}
	return true
}

// writeResponse copies the desktop's response head and body to the public client.
func (s *Server) writeResponse(ctx context.Context, w http.ResponseWriter, conn *Conn, head responseHead, release func()) error {
	if head.status == http.StatusSwitchingProtocols {
		return s.pipeUpgraded(w, conn, head, release)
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
	// A public client that stops reading (a phone that lost signal mid-download)
	// would block a write forever. The deadline turns that into a write error,
	// and the caller's close then ends the desktop's side of the request.
	controller := http.NewResponseController(w)
	for {
		select {
		case chunk := <-conn.Body():
			_ = controller.SetWriteDeadline(time.Now().Add(writeWait))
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
					_ = controller.SetWriteDeadline(time.Now().Add(writeWait))
					if _, err := w.Write(chunk); err != nil {
						return err
					}
				default:
					return conn.Err()
				}
			}
		case <-ctx.Done():
			return ctx.Err()
		}
	}
}

// pipeUpgraded turns the public connection into a raw byte pipe after a 101, so
// the browser keeps the WebSocket the page opened (thread updates, 加加 chat).
func (s *Server) pipeUpgraded(w http.ResponseWriter, conn *Conn, head responseHead, release func()) error {
	// An upgraded session outlives its request slot, so it gets its own ceiling.
	// Without one a single tenant could open thousands of sockets and hold a
	// goroutine and kernel buffers for each, with nothing counting them.
	if s.upgrades.Add(1) > maxPublicUpgrades {
		s.upgrades.Add(-1)
		http.Error(w, "relay 太忙，请稍后再试", http.StatusServiceUnavailable)
		return errors.New("too many upgraded connections")
	}
	defer s.upgrades.Add(-1)
	// Same reasoning per tunnel: one tenant must not be able to hold the whole
	// process-wide allowance of hijacked sockets either.
	session := conn.session
	if session.upgrades.Add(1) > maxUpgradesPerTunnel {
		session.upgrades.Add(-1)
		http.Error(w, "这台电脑同时打开的实时连接太多", http.StatusServiceUnavailable)
		return errors.New("too many upgraded sockets on this tunnel")
	}
	defer session.upgrades.Add(-1)

	hijacker, ok := w.(http.Hijacker)
	if !ok {
		http.Error(w, "这个连接无法切换协议", http.StatusInternalServerError)
		return errors.New("the response writer cannot hijack")
	}
	client, buffer, err := hijacker.Hijack()
	if err != nil {
		return err
	}
	// From here on the connection is a WebSocket, not an HTTP request: handing
	// the forwarding slot back now is what keeps idle sockets from starving
	// every other page. The deferred release in forward sees this and does
	// nothing.
	release()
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
			// Read through the hijacked buffer, not the socket: the client may have
			// sent its first WebSocket frames behind the upgrade request, and
			// net/http's reader already swallowed them. Reading the socket directly
			// would drop those bytes and leave the desktop with a corrupt stream.
			read, err := buffer.Read(payload)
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
			// Same reasoning as writeResponse: a stalled page must not pin this
			// goroutine and the hijacked descriptor forever.
			_ = client.SetWriteDeadline(time.Now().Add(writeWait))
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
