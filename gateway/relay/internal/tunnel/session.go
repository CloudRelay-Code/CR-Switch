package tunnel

import (
	"encoding/binary"
	"encoding/json"
	"errors"
	"log"
	"sync"
	"sync/atomic"
	"time"

	"github.com/gorilla/websocket"
)

const (
	// ProtocolVersion is the value the desktop sends in X-CRS-Relay-Protocol.
	ProtocolVersion = "1"

	// pingEvery must stay well under the desktop's 75s idle timeout; that client
	// drops a tunnel which has been silent for IDLE_TIMEOUT.
	pingEvery = 25 * time.Second
	// readWait is how long a tunnel may go silent before this side gives up.
	readWait = 75 * time.Second
	// writeWait bounds a single frame write to the tunnel socket.
	writeWait = 30 * time.Second

	// writeQueue is how many outbound WebSocket messages may wait for the writer.
	writeQueue = 256

	// Response backlog for one request, in bytes. Past pauseAfter the desktop is
	// told to stop reading its local socket; under resumeBelow it starts again.
	// maxPending is where the public client is simply too slow and the request
	// is cut instead of letting one slow phone stall the whole tunnel.
	pauseAfter  = 4 << 20
	resumeBelow = 1 << 20
	maxPending  = 16 << 20

	// maxConnQueue caps how many response chunks one request may hold.
	maxConnQueue = 512
)

// ErrTunnelClosed means the desktop went away while the request was running.
var ErrTunnelClosed = errors.New("the tunnel closed")

// Registry maps public hostnames to live tunnels.
type Registry struct {
	mu      sync.Mutex
	tunnels map[string]*Session
}

// NewRegistry returns an empty registry.
func NewRegistry() *Registry {
	return &Registry{tunnels: map[string]*Session{}}
}

// Add registers a tunnel for its hostname and returns the tunnel it replaced.
//
// A desktop that reconnects after a network change usually arrives while the old
// socket still looks open, so the new tunnel always wins and the stale one is
// handed back for the caller to close. Without this a user would be locked out
// for up to a minute every time their phone changes network.
func (r *Registry) Add(session *Session) *Session {
	r.mu.Lock()
	previous := r.tunnels[session.host]
	r.tunnels[session.host] = session
	r.mu.Unlock()
	if previous == session {
		return nil
	}
	return previous
}

// Remove unregisters a tunnel. It only removes the current owner so a stale
// session cannot drop its replacement.
func (r *Registry) Remove(session *Session) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.tunnels[session.host] == session {
		delete(r.tunnels, session.host)
	}
}

// Lookup returns the tunnel serving a hostname, or nil.
func (r *Registry) Lookup(host string) *Session {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.tunnels[host]
}

// Count reports how many tunnels are live.
func (r *Registry) Count() int {
	r.mu.Lock()
	defer r.mu.Unlock()
	return len(r.tunnels)
}

type outbound struct {
	kind int
	data []byte
}

// Session is one desktop tunnel. Every WebSocket write goes through a single
// goroutine because gorilla permits only one concurrent writer.
type Session struct {
	host     string
	ws       *websocket.Conn
	registry *Registry
	out      chan outbound
	done     chan struct{}
	once     sync.Once

	mu     sync.Mutex
	conns  map[uint32]*Conn
	nextID uint32
	closed bool

	// inflight counts the public requests this tunnel is handling right now and
	// upgrades the WebSocket sessions that outlived them. The relay's public
	// pools are process-wide, so a bound per tunnel is what keeps one busy or
	// hostile entry from draining the shared allowance for everybody else.
	inflight atomic.Int64
	upgrades atomic.Int64
}

// NewSession wraps an upgraded tunnel connection.
func NewSession(ws *websocket.Conn, host string, registry *Registry) *Session {
	session := &Session{
		host:     host,
		ws:       ws,
		registry: registry,
		out:      make(chan outbound, writeQueue),
		done:     make(chan struct{}),
		conns:    map[uint32]*Conn{},
	}
	// A response chunk is 64 KiB; 1 MiB leaves room for a burst without letting
	// one tunnel consume the relay's memory.
	ws.SetReadLimit(1 << 20)
	ws.SetReadDeadline(time.Now().Add(readWait))
	// The desktop sends no data frames while idle, so the only proof the tunnel
	// is alive is the pong to our ping. ReadMessage does not return on pongs, so
	// extend the deadline from the handler itself.
	ws.SetPongHandler(func(string) error {
		return ws.SetReadDeadline(time.Now().Add(readWait))
	})
	return session
}

// Host is the public hostname this tunnel serves.
func (s *Session) Host() string { return s.host }

// Run forwards frames until the tunnel closes, then tears everything down.
func (s *Session) Run() {
	defer s.Close()
	go s.writeLoop()
	go s.pingLoop()
	for {
		kind, data, err := s.ws.ReadMessage()
		if err != nil {
			return
		}
		s.ws.SetReadDeadline(time.Now().Add(readWait))
		switch kind {
		case websocket.TextMessage:
			s.handleControl(data)
		case websocket.BinaryMessage:
			s.handleData(data)
		}
	}
}

// Close tears the tunnel down and fails every request still in flight.
func (s *Session) Close() {
	s.once.Do(func() {
		close(s.done)
		if s.ws != nil {
			s.ws.Close()
		}
		s.registry.Remove(s)
		s.mu.Lock()
		conns := s.conns
		s.conns = map[uint32]*Conn{}
		s.closed = true
		s.mu.Unlock()
		for _, conn := range conns {
			conn.finish(ErrTunnelClosed)
		}
	})
}

func (s *Session) writeLoop() {
	for {
		// Prefer the closed check over a queued frame: once the tunnel is gone no
		// frame should be written to it, even if the queue still holds some.
		select {
		case <-s.done:
			return
		default:
		}
		select {
		case <-s.done:
			return
		case frame := <-s.out:
			s.ws.SetWriteDeadline(time.Now().Add(writeWait))
			if err := s.ws.WriteMessage(frame.kind, frame.data); err != nil {
				s.Close()
				return
			}
		}
	}
}

func (s *Session) pingLoop() {
	ticker := time.NewTicker(pingEvery)
	defer ticker.Stop()
	for {
		select {
		case <-s.done:
			return
		case <-ticker.C:
			// WriteControl is the one write gorilla allows alongside the writer.
			if err := s.ws.WriteControl(websocket.PingMessage, nil, time.Now().Add(writeWait)); err != nil {
				s.Close()
				return
			}
		}
	}
}

// send queues a frame, waiting for room. It reports false once the tunnel is gone.
func (s *Session) send(frame outbound) bool {
	// Check the closed state first: select would otherwise pick the send case at
	// random whenever the queue has room, leaving frames that no one will read.
	select {
	case <-s.done:
		return false
	default:
	}
	select {
	case s.out <- frame:
		return true
	case <-s.done:
		return false
	}
}

func (s *Session) sendJSON(value map[string]any) bool {
	data, err := json.Marshal(value)
	if err != nil {
		log.Printf("relay: cannot encode a %v control frame: %v", value["type"], err)
		return false
	}
	return s.send(outbound{kind: websocket.TextMessage, data: data})
}

// sendBinary ships a payload for one request prefixed with its connection id.
func (s *Session) sendBinary(id uint32, payload []byte) bool {
	frame := make([]byte, 4+len(payload))
	binary.BigEndian.PutUint32(frame, id)
	copy(frame[4:], payload)
	return s.send(outbound{kind: websocket.BinaryMessage, data: frame})
}

// Hello tells the desktop which hostname it now serves. Until this arrives the
// desktop reports the tunnel as connecting.
func (s *Session) Hello() bool {
	return s.sendJSON(map[string]any{"type": "hello", "host": s.host, "protocol": ProtocolVersion})
}

// open allocates a request slot and returns it, or false when the tunnel is
// closing. Ids start at 1 because the desktop rejects 0.
func (s *Session) open() (*Conn, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.closed {
		return nil, false
	}
	for {
		s.nextID++
		if s.nextID == 0 {
			continue
		}
		if _, taken := s.conns[s.nextID]; !taken {
			break
		}
	}
	conn := newConn(s.nextID, s)
	s.conns[conn.id] = conn
	return conn, true
}

func (s *Session) lookup(id uint32) *Conn {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.conns[id]
}

func (s *Session) handleControl(data []byte) {
	var frame struct {
		Type    string      `json:"type"`
		ConnID  uint32      `json:"connId"`
		Status  int         `json:"status"`
		Headers [][2]string `json:"headers"`
		Reason  string      `json:"reason"`
	}
	if err := json.Unmarshal(data, &frame); err != nil {
		log.Printf("relay: ignoring a control frame that is not JSON: %v", err)
		return
	}
	if frame.ConnID == 0 {
		// hello is the only frame allowed to omit a connection id.
		if frame.Type != "hello" {
			log.Printf("relay: ignoring %q without a connection id", frame.Type)
		}
		return
	}
	conn := s.lookup(frame.ConnID)
	if conn == nil {
		// The request was cancelled from the public side; the desktop is already
		// winding it down after our close frame.
		return
	}
	switch frame.Type {
	case "res":
		if frame.Status < 100 || frame.Status > 599 {
			s.closeConn(conn, errors.New("the desktop sent an invalid status"))
			return
		}
		conn.deliverHead(responseHead{status: frame.Status, header: frame.Headers})
	case "done":
		// The response is complete. Answer with close so the desktop drops its
		// own bookkeeping for this request; it only frees a slot on close.
		s.closeConn(conn, nil)
	case "close":
		reason := frame.Reason
		if reason == "" {
			reason = "桌面端中止了这次请求"
		}
		s.closeConn(conn, errors.New(reason))
	default:
		log.Printf("relay: ignoring unknown control frame %q", frame.Type)
	}
}

func (s *Session) handleData(data []byte) {
	if len(data) < 4 {
		return
	}
	id := binary.BigEndian.Uint32(data[:4])
	conn := s.lookup(id)
	if conn == nil {
		return
	}
	if !conn.deliver(data[4:]) {
		// One client that cannot keep up must not stall every other request, and
		// silently dropping body bytes would corrupt the response, so this
		// request ends instead.
		s.closeConn(conn, errors.New("the public client reads too slowly"))
	}
}

// closeConn finishes a request and tells the desktop to stop working on it. It
// is safe to call more than once and after the request already finished.
func (s *Session) closeConn(conn *Conn, reason error) {
	conn.finish(reason)
	s.mu.Lock()
	_, live := s.conns[conn.id]
	if live {
		delete(s.conns, conn.id)
	}
	closed := s.closed
	s.mu.Unlock()
	if live && !closed {
		s.sendJSON(map[string]any{"type": "close", "connId": conn.id})
	}
}

// responseHead is the status line and headers the desktop's local server sent.
type responseHead struct {
	status int
	header [][2]string
}

// Conn is one in-flight request on a tunnel.
type Conn struct {
	id      uint32
	session *Session
	head    chan responseHead
	body    chan []byte
	done    chan struct{}

	mu      sync.Mutex
	closed  bool
	err     error
	pending int64
	paused  bool
}

func newConn(id uint32, session *Session) *Conn {
	return &Conn{
		id:      id,
		session: session,
		head:    make(chan responseHead, 1),
		body:    make(chan []byte, maxConnQueue),
		done:    make(chan struct{}),
	}
}

// ID is the connection id shared with the desktop.
func (c *Conn) ID() uint32 { return c.id }

// Head carries the response status and headers; it receives at most one value.
func (c *Conn) Head() <-chan responseHead { return c.head }

// Body yields response payload chunks until Done is closed. It is never closed
// itself, so a reader must select on Done to learn that the response ended.
func (c *Conn) Body() <-chan []byte { return c.body }

// Done is closed when the response ended, cleanly or not.
func (c *Conn) Done() <-chan struct{} { return c.done }

// Err reports why the response ended; nil means the desktop sent done.
func (c *Conn) Err() error {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.err
}

func (c *Conn) deliverHead(head responseHead) {
	select {
	case c.head <- head:
	default:
		// A second head would be a protocol error on the desktop side; the first
		// one already went out.
	}
}

// deliver hands one response chunk to the public side. It reports false when the
// chunk cannot be accepted, which ends the request.
func (c *Conn) deliver(payload []byte) bool {
	c.mu.Lock()
	if c.closed {
		c.mu.Unlock()
		return false
	}
	if c.pending+int64(len(payload)) > maxPending {
		c.mu.Unlock()
		return false
	}
	c.pending += int64(len(payload))
	pause := !c.paused && c.pending >= pauseAfter
	if pause {
		c.paused = true
	}
	c.mu.Unlock()

	select {
	case c.body <- payload:
	default:
		c.mu.Lock()
		c.pending -= int64(len(payload))
		c.mu.Unlock()
		return false
	}
	if pause {
		c.session.sendJSON(map[string]any{"type": "pause", "connId": c.id})
	}
	return true
}

// consume accounts for a chunk the caller has written to the public client and
// tells the desktop to resume once the backlog has drained.
func (c *Conn) consume(payload []byte) {
	c.mu.Lock()
	c.pending -= int64(len(payload))
	resume := c.paused && !c.closed && c.pending <= resumeBelow
	if resume {
		c.paused = false
	}
	c.mu.Unlock()
	if resume {
		c.session.sendJSON(map[string]any{"type": "resume", "connId": c.id})
	}
}

func (c *Conn) finish(err error) {
	c.mu.Lock()
	if c.closed {
		c.mu.Unlock()
		return
	}
	c.closed = true
	c.err = err
	c.mu.Unlock()
	close(c.done)
}
