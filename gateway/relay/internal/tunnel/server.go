// Package tunnel accepts desktop tunnels and forwards public requests into them.
//
// Wire protocol, shared with src-tauri/crates/crs-codex-connect/src/remote_control/relay.rs:
// text frames are JSON control frames (`hello`, `req`, `end`, `pause`, `resume`,
// `close`, plus `res` / `done` from the desktop), binary frames are
// `[u32 big-endian connId][payload]`. A 101 response turns that connection into an
// opaque byte pipe so the page keeps its WebSocket.
//
// One desktop holds one tunnel and one public hostname. The relay never opens an
// inbound port on the user's machine: the desktop dials out, and this package maps
// the hostname back onto that socket.
package tunnel

import (
	"context"
	"errors"
	"log"
	"net"
	"net/http"
	"strings"
	"sync/atomic"
	"time"

	"github.com/gorilla/websocket"

	"github.com/CloudRelay-Code/CR-Switch/gateway/relay/internal/cloudrelay"
)

const (
	// maxRequestBody matches the desktop's MAX_REQUEST_BODY; anything larger is
	// refused here instead of being buffered and forwarded.
	maxRequestBody = 32 << 20
	// chunkSize is how much request body one binary frame carries. The desktop
	// reads response chunks of the same size.
	chunkSize = 64 << 10
	// maxTunnels bounds how many desktops one relay process will hold.
	maxTunnels = 4000
	// maxPublicRequests bounds how many public requests one relay process
	// forwards at once. Each one holds a goroutine and up to a chunk of memory,
	// and an unauthenticated client can open them at will, so the cap is what
	// keeps one busy page from starving every other tunnel.
	maxPublicRequests = 1024
	// handshakeTimeout bounds the WebSocket upgrade itself.
	handshakeTimeout = 15 * time.Second
	// maxPublicUpgrades bounds how many WebSocket upgrades one relay process
	// will hold at once. An upgraded request leaves the public slot pool as soon
	// as the 101 is written, so it needs its own cap — otherwise a single tenant
	// opening thousands of sockets keeps thousands of goroutines and kernels
	// buffers alive with nothing counting them.
	maxPublicUpgrades = 2048
	// maxHandshakesPerMinute is the process-wide tunnel handshake ceiling. It is
	// far above what a handful of desktops needs (one handshake per reconnect)
	// and far below what a forged-address flood would try for.
	maxHandshakesPerMinute = 120
	// maxRequestsPerTunnel bounds how much of the public request pool one tunnel
	// may hold. The pool is process-wide, and a single entry is all an attacker
	// needs to know, so without a per-tunnel share one busy page (or one hostile
	// tenant) answers 503 to every other tunnel on the relay.
	maxRequestsPerTunnel = 128
	// maxUpgradesPerTunnel is the same bound for WebSocket sessions, which hold a
	// goroutine and a hijacked socket instead of a request slot.
	maxUpgradesPerTunnel = 64
)

// Verifier answers who owns a CloudRelay access token.
type Verifier interface {
	Verify(ctx context.Context, token string) (cloudrelay.Account, error)
}

// Server is the relay's HTTP handler: it accepts tunnels on /tunnel, reports
// readiness on /healthz, and forwards every other request by Host.
type Server struct {
	secret     []byte
	publicHost string
	verifier   Verifier
	registry   *Registry
	upgrader   websocket.Upgrader
	limiter    *limiter
	public     chan struct{}
	// handshakes is a second, process-wide cap on tunnel handshakes. The
	// per-address limiter alone is not enough: the relay sits behind Caddy on
	// loopback, so any process on the same host or private network could forge
	// X-Forwarded-For and collect a fresh allowance per invented address. A
	// global ceiling makes that pointless while still leaving room for the
	// handful of desktops this relay actually serves.
	handshakes *limiter
	// tunnels is the reserved count of live tunnels. The registry count is only
	// correct after a session is added, so reserving through an atomic before
	// the account call is what closes the check-then-act window between the
	// maxTunnels test and the Add at the end of the handshake.
	tunnels atomic.Int64
	// upgrades counts the WebSocket sessions that outlived their public slot.
	upgrades atomic.Int64
	now      func() time.Time
}

// New returns a relay handler. secret derives hostnames, publicHost is the
// domain the hostnames live under (for example remote.cloudrelay.cn).
func New(secret []byte, publicHost string, verifier Verifier) *Server {
	return &Server{
		secret:     secret,
		publicHost: strings.ToLower(strings.Trim(strings.TrimSpace(publicHost), ".")),
		verifier:   verifier,
		registry:   NewRegistry(),
		upgrader: websocket.Upgrader{
			HandshakeTimeout: handshakeTimeout,
			ReadBufferSize:   4096,
			WriteBufferSize:  4096,
			// The desktop client sends no Origin. A browser always does, and a
			// browser must never be able to open a tunnel with a stolen token.
			CheckOrigin: func(request *http.Request) bool {
				return request.Header.Get("Origin") == ""
			},
		},
		limiter:    newLimiter(20, time.Minute),
		handshakes: newLimiter(maxHandshakesPerMinute, time.Minute),
		public:     make(chan struct{}, maxPublicRequests),
		now:        time.Now,
	}
}

// Registry exposes the live tunnels, for tests and for /healthz if it grows a
// tunnel count later.
func (s *Server) Registry() *Registry { return s.registry }

// ServeHTTP routes tunnels, health checks and public traffic.
func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	// The public side carries no cookies and no state, so never let a cache share
	// one user's page with another.
	w.Header().Set("Cache-Control", "no-store")
	switch r.URL.Path {
	case "/healthz":
		w.Header().Set("Content-Type", "text/plain; charset=utf-8")
		w.WriteHeader(http.StatusOK)
		_, _ = w.Write([]byte("ok\n"))
		return
	case "/tunnel":
		s.serveTunnel(w, r)
		return
	}
	s.servePublic(w, r)
}

// serveTunnel verifies the CloudRelay account, upgrades the socket and keeps the
// tunnel registered until it closes.
func (s *Server) serveTunnel(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		http.Error(w, "只接受 WebSocket 连接", http.StatusMethodNotAllowed)
		return
	}
	ip := clientIP(r)
	if !s.limiter.allow(ip, s.now()) {
		log.Printf("relay: tunnel attempts from %s are too frequent", ip)
		http.Error(w, "连接太频繁，请稍后再试", http.StatusTooManyRequests)
		return
	}
	// The per-address allowance is only as good as the address it is keyed on.
	// Caddy sits on loopback here, so anything on the host or the private network
	// can forge X-Forwarded-For and mint itself a fresh allowance per invented
	// address. This process-wide ceiling is what actually bounds how fast tunnel
	// attempts can reach the account API.
	if !s.handshakes.allow("global", s.now()) {
		log.Print("relay: the tunnel handshake allowance is exhausted")
		http.Error(w, "连接太频繁，请稍后再试", http.StatusTooManyRequests)
		return
	}
	if r.Header.Get("X-CRS-Relay-Protocol") != ProtocolVersion {
		http.Error(w, "需要 X-CRS-Relay-Protocol: 1", http.StatusBadRequest)
		return
	}
	token := bearerToken(r)
	if token == "" {
		http.Error(w, "缺少 CloudRelay 登录凭证", http.StatusUnauthorized)
		return
	}
	// Reserved before the account call so a flood cannot turn the relay into an
	// amplifier against the account API. Counting through the atomic instead of
	// reading registry.Count() closes the check-then-act gap: the registry only
	// learns about a tunnel at the end of the handshake, so concurrent requests
	// used to all see the same count and all pass the test.
	if s.tunnels.Add(1) > maxTunnels {
		s.tunnels.Add(-1)
		http.Error(w, "relay 已满，请稍后再试", http.StatusServiceUnavailable)
		return
	}
	// Released when the tunnel ends, not when this handler returns from a failure:
	// a live tunnel owns its reservation for as long as it runs.
	defer s.tunnels.Add(-1)
	ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
	account, err := s.verifier.Verify(ctx, token)
	cancel()
	if err != nil {
		if errors.Is(err, cloudrelay.ErrRejected) {
			log.Printf("relay: tunnel from %s refused: the account API rejected the token", ip)
			http.Error(w, "CloudRelay 登录已过期，请重新登录", http.StatusUnauthorized)
			return
		}
		log.Printf("relay: cannot verify a tunnel from %s: %v", ip, err)
		http.Error(w, "暂时无法验证 CloudRelay 登录，请稍后再试", http.StatusBadGateway)
		return
	}
	host := HostFor(s.secret, account.ID, s.publicHost)

	ws, err := s.upgrader.Upgrade(w, r, nil)
	if err != nil {
		// Upgrade already wrote the HTTP error.
		log.Printf("relay: tunnel upgrade for %s failed: %v", host, err)
		return
	}
	session := NewSession(ws, host, s.registry)
	// Hello is queued before the tunnel is registered: frames on one WebSocket
	// keep their order, so every request forwarded through the registry is
	// written after the hostname. Registering first leaves a window where a page
	// is forwarded to a desktop that does not know its hostname yet, and the
	// local server answers that with a 421.
	session.Hello()
	if previous := s.registry.Add(session); previous != nil {
		// The desktop reconnected before the old socket noticed. The newest
		// tunnel owns the hostname; a stale session must not keep serving pages.
		log.Printf("relay: replacing the previous tunnel for %s", host)
		previous.Close()
	}
	log.Printf("relay: tunnel for %s is up (%d live)", host, s.registry.Count())
	session.Run()
	log.Printf("relay: tunnel for %s is gone (%d live)", host, s.registry.Count())
}

// acquirePublic reserves one of the public request slots.
func (s *Server) acquirePublic() bool {
	select {
	case s.public <- struct{}{}:
		return true
	default:
		return false
	}
}

func (s *Server) releasePublic() { <-s.public }

// hostServable reports whether host is a hostname this relay issues.
func (s *Server) hostServable(host string) bool {
	label, rest, ok := strings.Cut(host, ".")
	if !ok || !validLabel(label) {
		return false
	}
	return strings.EqualFold(rest, s.publicHost)
}

// bearerToken reads an Authorization header without accepting other schemes.
func bearerToken(r *http.Request) string {
	value := r.Header.Get("Authorization")
	if len(value) < 7 || !strings.EqualFold(value[:7], "Bearer ") {
		return ""
	}
	return strings.TrimSpace(value[7:])
}

// clientIP is the address the public client connected from.
//
// Caddy terminates TLS and appends the peer it saw to X-Forwarded-For, so the
// last entry is the only one a client cannot choose. That header is only read
// when the socket peer is the proxy itself (loopback or a private network); a
// client reaching the relay directly would otherwise pick its own address and
// slip past the tunnel rate limit.
func clientIP(r *http.Request) string {
	peer := r.RemoteAddr
	if host, _, err := net.SplitHostPort(r.RemoteAddr); err == nil {
		peer = host
	}
	if !trustedProxy(peer) {
		return peer
	}
	if forwarded := r.Header.Values("X-Forwarded-For"); len(forwarded) > 0 {
		parts := strings.Split(strings.Join(forwarded, ","), ",")
		for index := len(parts) - 1; index >= 0; index-- {
			candidate := strings.TrimSpace(parts[index])
			if ip := net.ParseIP(candidate); ip != nil {
				return ip.String()
			}
		}
	}
	return peer
}

// trustedProxy reports whether an address belongs to a local proxy: the loopback
// interface or a private network. Docker and the host's own Caddy both qualify.
func trustedProxy(address string) bool {
	ip := net.ParseIP(address)
	if ip == nil {
		return false
	}
	return ip.IsLoopback() || ip.IsPrivate()
}
