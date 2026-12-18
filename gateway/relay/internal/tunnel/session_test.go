package tunnel

import (
	"encoding/binary"
	"encoding/json"
	"strings"
	"testing"
	"time"
)

// newTestSession builds a Session with no socket. Tests drive handleControl and
// handleData directly, which is exactly what Run does after a frame is read.
func newTestSession(registry *Registry, host string) *Session {
	return &Session{
		host:     host,
		registry: registry,
		out:      make(chan outbound, writeQueue),
		done:     make(chan struct{}),
		conns:    map[uint32]*Conn{},
	}
}

// nextFrame pulls one queued outbound frame without blocking.
func nextFrame(t *testing.T, session *Session) map[string]any {
	t.Helper()
	select {
	case frame := <-session.out:
		var decoded map[string]any
		if err := json.Unmarshal(frame.data, &decoded); err != nil {
			t.Fatalf("decode a control frame %q: %v", frame.data, err)
		}
		return decoded
	case <-time.After(time.Second):
		t.Fatal("no control frame was queued")
		return nil
	}
}

func TestRegistryReplacesAndRemovesTheOwner(t *testing.T) {
	registry := NewRegistry()
	first := &Session{host: "a.remote.cloudrelay.cn"}
	second := &Session{host: "a.remote.cloudrelay.cn"}
	if previous := registry.Add(first); previous != nil {
		t.Fatal("the first tunnel replaced something")
	}
	if previous := registry.Add(second); previous != first {
		t.Fatal("the replacement did not report the first tunnel")
	}
	if registry.Lookup("a.remote.cloudrelay.cn") != second {
		t.Fatal("the newest tunnel did not take the hostname")
	}
	// A stale session must not evict its replacement.
	registry.Remove(first)
	if registry.Lookup("a.remote.cloudrelay.cn") != second {
		t.Fatal("a stale tunnel removed the live one")
	}
	registry.Remove(second)
	if registry.Lookup("a.remote.cloudrelay.cn") != nil {
		t.Fatal("the tunnel still owns the hostname after removal")
	}
}

func TestOpenAllocatesNonZeroDistinctIds(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	first, ok := session.open()
	if !ok {
		t.Fatal("open refused on a live session")
	}
	second, ok := session.open()
	if !ok {
		t.Fatal("second open refused")
	}
	if first.ID() == 0 || second.ID() == 0 {
		t.Fatal("connection ids must not be zero; the desktop rejects them")
	}
	if first.ID() == second.ID() {
		t.Fatal("two live requests share a connection id")
	}
	session.mu.Lock()
	session.closed = true
	session.mu.Unlock()
	if _, ok := session.open(); ok {
		t.Fatal("open succeeded on a closed session")
	}
}

func TestDoneAnswersWithCloseAndFreesTheSlot(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	conn, _ := session.open()
	frame, _ := json.Marshal(map[string]any{"type": "done", "connId": conn.ID()})
	session.handleControl(frame)

	select {
	case <-conn.Done():
	case <-time.After(time.Second):
		t.Fatal("the request did not finish on done")
	}
	if conn.Err() != nil {
		t.Fatalf("done must finish the request cleanly, got %v", conn.Err())
	}
	// The desktop frees its own bookkeeping only on close, so done must be
	// answered with close or the slot leaks until the tunnel drops.
	answer := nextFrame(t, session)
	if answer["type"] != "close" {
		t.Fatalf("answer type = %v, want close", answer["type"])
	}
	if answer["connId"] != float64(conn.ID()) {
		t.Fatalf("answer connId = %v, want %d", answer["connId"], conn.ID())
	}
	session.mu.Lock()
	defer session.mu.Unlock()
	if _, live := session.conns[conn.ID()]; live {
		t.Fatal("the request stayed in the connection table")
	}
}

func TestCloseFrameFailsTheRequestWithItsReason(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	conn, _ := session.open()
	frame, _ := json.Marshal(map[string]any{"type": "close", "connId": conn.ID(), "reason": "桌面端中止了这次请求"})
	session.handleControl(frame)
	<-conn.Done()
	if err := conn.Err(); err == nil || !strings.Contains(err.Error(), "中止") {
		t.Fatalf("Err() = %v", err)
	}
}

func TestCloseFrameWithoutAReasonGetsADefault(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	conn, _ := session.open()
	frame, _ := json.Marshal(map[string]any{"type": "close", "connId": conn.ID()})
	session.handleControl(frame)
	<-conn.Done()
	if err := conn.Err(); err == nil || !strings.Contains(err.Error(), "中止") {
		t.Fatalf("Err() = %v", err)
	}
}

func TestInvalidStatusClosesTheRequest(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	conn, _ := session.open()
	frame, _ := json.Marshal(map[string]any{"type": "res", "connId": conn.ID(), "status": 7, "headers": [][2]string{}})
	session.handleControl(frame)
	<-conn.Done()
	if err := conn.Err(); err == nil || !strings.Contains(err.Error(), "invalid status") {
		t.Fatalf("Err() = %v", err)
	}
}

func TestHeadIsDeliveredOnce(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	conn, _ := session.open()
	frame, _ := json.Marshal(map[string]any{
		"type": "res", "connId": conn.ID(), "status": 200,
		"headers": [][2]string{{"Content-Type", "text/html"}},
	})
	session.handleControl(frame)
	select {
	case head := <-conn.Head():
		if head.status != 200 || len(head.header) != 1 || head.header[0][0] != "Content-Type" {
			t.Fatalf("head = %+v", head)
		}
	case <-time.After(time.Second):
		t.Fatal("the head never arrived")
	}
}

func TestBinaryFramesCarryTheConnectionID(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	conn, _ := session.open()
	frame := make([]byte, 4+5)
	binary.BigEndian.PutUint32(frame, conn.ID())
	copy(frame[4:], "hello")
	session.handleData(frame)
	select {
	case chunk := <-conn.Body():
		if string(chunk) != "hello" {
			t.Fatalf("body = %q", chunk)
		}
	case <-time.After(time.Second):
		t.Fatal("the chunk never arrived")
	}
	conn.consume([]byte("hello"))
	conn.mu.Lock()
	defer conn.mu.Unlock()
	if conn.pending != 0 {
		t.Fatalf("pending = %d after consume, want 0", conn.pending)
	}
}

func TestBinaryFramesForUnknownRequestsAreIgnored(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	// connId 9 was never opened; the relay must not panic or allocate.
	session.handleData([]byte{0, 0, 0, 9, 'x'})
	session.handleData(nil)
	session.handleData([]byte{0, 0, 0})
}

func TestControlFramesWithoutAConnectionIDAreIgnored(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	for _, frame := range []string{
		`{"type":"done"}`,
		`{"type":"res","connId":0,"status":200}`,
		`{"type":"close","connId":0}`,
		`{"type":"res","connId":9999,"status":200}`,
		`not json`,
		`{"type":"wat","connId":1}`,
	} {
		session.handleControl([]byte(frame))
	}
	session.mu.Lock()
	defer session.mu.Unlock()
	if len(session.conns) != 0 {
		t.Fatalf("stray frames created %d requests", len(session.conns))
	}
}

func TestBackpressurePausesAtTheHighWaterMark(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	conn, _ := session.open()
	chunk := make([]byte, 64<<10)
	// Push past pauseAfter without draining: the relay must tell the desktop to
	// stop reading, or a slow phone would make the buffer grow forever.
	for pushed := 0; pushed <= int(pauseAfter/len(chunk)); pushed++ {
		if !conn.deliver(chunk) {
			t.Fatalf("deliver refused after %d chunks", pushed)
		}
	}
	answer := nextFrame(t, session)
	if answer["type"] != "pause" {
		t.Fatalf("frame type = %v, want pause", answer["type"])
	}
	if answer["connId"] != float64(conn.ID()) {
		t.Fatalf("pause connId = %v, want %d", answer["connId"], conn.ID())
	}
}

func TestBackpressureResumesAfterTheBacklogDrains(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	conn, _ := session.open()
	chunk := make([]byte, 64<<10)
	for pushed := 0; pushed <= int(pauseAfter/len(chunk)); pushed++ {
		conn.deliver(chunk)
	}
	if answer := nextFrame(t, session); answer["type"] != "pause" {
		t.Fatalf("frame type = %v, want pause", answer["type"])
	}
	// Drain everything; the backlog drops under resumeBelow.
	for {
		select {
		case buffered := <-conn.Body():
			conn.consume(buffered)
			continue
		default:
		}
		break
	}
	answer := nextFrame(t, session)
	if answer["type"] != "resume" {
		t.Fatalf("frame type = %v, want resume", answer["type"])
	}
}

func TestDeliverRefusesWhenTheClientIsHopelesslySlow(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	conn, _ := session.open()
	// Drain nothing; maxPending is the hard stop that protects the relay.
	chunk := make([]byte, 64<<10)
	accepted := true
	for pushed := 0; pushed <= int(maxPending/len(chunk)); pushed++ {
		if accepted = conn.deliver(chunk); !accepted {
			break
		}
	}
	if accepted {
		t.Fatal("deliver accepted far past maxPending")
	}
}

func TestSendRefusesAfterClose(t *testing.T) {
	session := newTestSession(NewRegistry(), "a.remote.cloudrelay.cn")
	session.ws = nil
	close(session.done)
	if session.sendJSON(map[string]any{"type": "hello", "host": "x"}) {
		t.Fatal("a closed tunnel accepted a frame")
	}
	if session.sendBinary(1, []byte("x")) {
		t.Fatal("a closed tunnel accepted a binary frame")
	}
}
