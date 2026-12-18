package tunnel

import (
	"encoding/json"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

// testSecret is long enough for the 32-byte minimum the server enforces.
var testSecret = []byte("0123456789abcdef0123456789abcdef")

// readControl reads the next text frame from a tunnel and decodes it.
func readControl(t *testing.T, conn *websocket.Conn) map[string]any {
	t.Helper()
	conn.SetReadDeadline(time.Now().Add(5 * time.Second))
	kind, payload, err := conn.ReadMessage()
	if err != nil {
		t.Fatalf("read a control frame: %v", err)
	}
	if kind != websocket.TextMessage {
		t.Fatalf("expected a text frame, got kind %d", kind)
	}
	var frame map[string]any
	if err := json.Unmarshal(payload, &frame); err != nil {
		t.Fatalf("decode %s: %v", payload, err)
	}
	return frame
}

// expectNoFrame asserts nothing arrives on a tunnel within a short window.
func expectNoFrame(t *testing.T, conn *websocket.Conn, within time.Duration) {
	t.Helper()
	conn.SetReadDeadline(time.Now().Add(within))
	kind, payload, err := conn.ReadMessage()
	if err == nil {
		t.Fatalf("unexpected frame kind=%d payload=%s", kind, payload)
	}
}
