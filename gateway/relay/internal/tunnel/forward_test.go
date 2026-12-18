package tunnel

import (
	"crypto/tls"
	"encoding/binary"
	"encoding/json"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

// tunnelHarness is a live relay with one verified desktop tunnel attached. The
// desktop side is driven frame by frame so a test can assert exactly what the
// relay forwarded and answer with a scripted response.
type tunnelHarness struct {
	handler *Server
	server  *httptest.Server
	desktop *websocket.Conn
	host    string
}

func newTunnelHarness(t *testing.T) *tunnelHarness {
	t.Helper()
	handler := newTestServer(&fakeVerifier{accounts: map[string]string{"good": "42"}})
	server := httptest.NewServer(handler)
	t.Cleanup(server.Close)
	url := "ws" + strings.TrimPrefix(server.URL, "http") + "/tunnel"
	header := http.Header{}
	header.Set("X-CRS-Relay-Protocol", ProtocolVersion)
	header.Set("Authorization", "Bearer good")
	desktop, _, err := websocket.DefaultDialer.Dial(url, header)
	if err != nil {
		t.Fatalf("dial the tunnel: %v", err)
	}
	t.Cleanup(func() { desktop.Close() })
	hello := readControl(t, desktop)
	host, _ := hello["host"].(string)
	if host == "" {
		t.Fatalf("hello carried no host: %v", hello)
	}
	return &tunnelHarness{handler: handler, server: server, desktop: desktop, host: host}
}

// send starts a public request in the background, pinned to the tunnel's host,
// and returns the channel its response arrives on.
func (h *tunnelHarness) send(t *testing.T, method, path string, body io.Reader, header http.Header) <-chan *http.Response {
	t.Helper()
	result := make(chan *http.Response, 1)
	go func() {
		request, err := http.NewRequest(method, h.server.URL+path, body)
		if err != nil {
			result <- nil
			return
		}
		request.Host = h.host
		for name, values := range header {
			request.Header[name] = values
		}
		response, err := http.DefaultClient.Do(request)
		if err != nil {
			result <- nil
			return
		}
		result <- response
	}()
	return result
}

// expect starts a request and fails if the relay did not answer with want.
func (h *tunnelHarness) expect(t *testing.T, response <-chan *http.Response, want int) *http.Response {
	t.Helper()
	select {
	case result := <-response:
		if result == nil {
			t.Fatal("the public request failed before a response")
		}
		defer result.Body.Close()
		payload, _ := io.ReadAll(result.Body)
		if result.StatusCode != want {
			t.Fatalf("status = %d, want %d (%s)", result.StatusCode, want, payload)
		}
		result.Body = io.NopCloser(strings.NewReader(string(payload)))
		return result
	case <-time.After(10 * time.Second):
		t.Fatal("the public request never answered")
		return nil
	}
}

// readRequest reads one req frame plus every body frame up to end.
func readRequest(t *testing.T, desktop *websocket.Conn) (map[string]any, []byte) {
	t.Helper()
	desktop.SetReadDeadline(time.Now().Add(5 * time.Second))
	kind, payload, err := desktop.ReadMessage()
	if err != nil {
		t.Fatalf("read the request frame: %v", err)
	}
	if kind != websocket.TextMessage {
		t.Fatalf("expected a control frame, got kind %d", kind)
	}
	var frame map[string]any
	if err := json.Unmarshal(payload, &frame); err != nil {
		t.Fatalf("decode %s: %v", payload, err)
	}
	if frame["type"] != "req" {
		t.Fatalf("frame type = %v, want req (%s)", frame["type"], payload)
	}
	id := uint32(frame["connId"].(float64))
	var body []byte
	for {
		desktop.SetReadDeadline(time.Now().Add(5 * time.Second))
		kind, payload, err = desktop.ReadMessage()
		if err != nil {
			t.Fatalf("read the request body: %v", err)
		}
		if kind == websocket.TextMessage {
			var end map[string]any
			_ = json.Unmarshal(payload, &end)
			if end["type"] != "end" {
				t.Fatalf("unexpected control frame %s", payload)
			}
			if uint32(end["connId"].(float64)) != id {
				t.Fatalf("end carried connId %v, want %d", end["connId"], id)
			}
			return frame, body
		}
		if len(payload) < 4 || binary.BigEndian.Uint32(payload[:4]) != id {
			t.Fatalf("body frame does not carry connId %d", id)
		}
		body = append(body, payload[4:]...)
	}
}

// requestHeaders returns the headers the relay forwarded, or an empty map.
func requestHeaders(frame map[string]any) map[string]any {
	headers, _ := frame["headers"].(map[string]any)
	if headers == nil {
		return map[string]any{}
	}
	return headers
}

func answerHead(t *testing.T, desktop *websocket.Conn, id uint32, status int, header [][2]string) {
	t.Helper()
	frame, _ := json.Marshal(map[string]any{"type": "res", "connId": id, "status": status, "headers": header})
	desktop.SetWriteDeadline(time.Now().Add(5 * time.Second))
	if err := desktop.WriteMessage(websocket.TextMessage, frame); err != nil {
		t.Fatalf("send res: %v", err)
	}
}

func answerBody(t *testing.T, desktop *websocket.Conn, id uint32, payload []byte) {
	t.Helper()
	frame := make([]byte, 4+len(payload))
	binary.BigEndian.PutUint32(frame, id)
	copy(frame[4:], payload)
	desktop.SetWriteDeadline(time.Now().Add(5 * time.Second))
	if err := desktop.WriteMessage(websocket.BinaryMessage, frame); err != nil {
		t.Fatalf("send a body chunk: %v", err)
	}
}

func answerDone(t *testing.T, desktop *websocket.Conn, id uint32) {
	t.Helper()
	frame, _ := json.Marshal(map[string]any{"type": "done", "connId": id})
	desktop.SetWriteDeadline(time.Now().Add(5 * time.Second))
	if err := desktop.WriteMessage(websocket.TextMessage, frame); err != nil {
		t.Fatalf("send done: %v", err)
	}
}

func TestPublicRequestReachesTheDesktopAndComesBack(t *testing.T) {
	harness := newTunnelHarness(t)
	response := harness.send(t, http.MethodGet, "/api/threads?x=1", nil, nil)
	request, body := readRequest(t, harness.desktop)
	if request["method"] != "GET" || request["target"] != "/api/threads?x=1" {
		t.Fatalf("request line = %v %v", request["method"], request["target"])
	}
	if len(body) != 0 {
		t.Fatalf("body = %q", body)
	}
	id := uint32(request["connId"].(float64))

	answerHead(t, harness.desktop, id, http.StatusOK, [][2]string{
		{"Content-Type", "application/json"},
		{"Content-Length", "11"},
	})
	answerBody(t, harness.desktop, id, []byte(`{"ok":true}`))
	answerDone(t, harness.desktop, id)

	result := harness.expect(t, response, http.StatusOK)
	if result.Header.Get("Content-Type") != "application/json" {
		t.Fatalf("Content-Type = %q", result.Header.Get("Content-Type"))
	}
	if result.ContentLength != 11 {
		t.Fatalf("Content-Length = %d, want 11", result.ContentLength)
	}
	payload, _ := io.ReadAll(result.Body)
	if string(payload) != `{"ok":true}` {
		t.Fatalf("body = %q", payload)
	}
	// done must be answered with close so the desktop frees its slot.
	if answer := readControl(t, harness.desktop); answer["type"] != "close" {
		t.Fatalf("after done the relay sent %v, want close", answer["type"])
	}
}

func TestPublicRequestBodyIsChunkedToTheDesktop(t *testing.T) {
	harness := newTunnelHarness(t)
	large := strings.Repeat("x", chunkSize+17)
	response := harness.send(t, http.MethodPost, "/api/send", strings.NewReader(large), http.Header{
		"Content-Type": {"application/json"},
	})
	request, body := readRequest(t, harness.desktop)
	if request["method"] != "POST" || request["target"] != "/api/send" {
		t.Fatalf("request line = %v %v", request["method"], request["target"])
	}
	if string(body) != large {
		t.Fatalf("body length = %d, want %d", len(body), len(large))
	}
	if requestHeaders(request)["Content-Type"] != "application/json" {
		t.Fatalf("Content-Type = %v", requestHeaders(request)["Content-Type"])
	}
	id := uint32(request["connId"].(float64))
	answerHead(t, harness.desktop, id, http.StatusNoContent, nil)
	answerDone(t, harness.desktop, id)
	harness.expect(t, response, http.StatusNoContent)
}

func TestForwardedHeadersCarryTheRealPeerAndScheme(t *testing.T) {
	harness := newTunnelHarness(t)
	response := harness.send(t, http.MethodGet, "/", nil, http.Header{
		// A client-supplied value must not survive: Caddy appends the peer it saw,
		// and the relay keeps only that last hop.
		"X-Forwarded-For":   {"1.2.3.4, 127.0.0.1"},
		"X-Forwarded-Proto": {"https"},
	})
	request, _ := readRequest(t, harness.desktop)
	headers := requestHeaders(request)
	if headers["X-Forwarded-For"] != "127.0.0.1" {
		t.Fatalf("X-Forwarded-For = %v, want only the proxy's last hop", headers["X-Forwarded-For"])
	}
	// No TLS on the test server, but the relay trusts a loopback peer as the
	// proxy and takes the scheme it reports.
	if headers["X-Forwarded-Proto"] != "https" {
		t.Fatalf("X-Forwarded-Proto = %v, want https from the proxy", headers["X-Forwarded-Proto"])
	}
	id := uint32(request["connId"].(float64))
	answerHead(t, harness.desktop, id, http.StatusNoContent, nil)
	answerDone(t, harness.desktop, id)
	harness.expect(t, response, http.StatusNoContent)
}

func TestHopByHopHeadersAreNotForwarded(t *testing.T) {
	harness := newTunnelHarness(t)
	response := harness.send(t, http.MethodGet, "/", nil, http.Header{
		"Keep-Alive": {"timeout=5"},
		"Te":         {"trailers"},
		"Trailer":    {"X-Checksum"},
	})
	request, _ := readRequest(t, harness.desktop)
	headers := requestHeaders(request)
	for _, name := range []string{"Keep-Alive", "Te", "Trailer"} {
		if _, present := headers[name]; present {
			t.Fatalf("%s crossed the tunnel", name)
		}
	}
	id := uint32(request["connId"].(float64))
	answerHead(t, harness.desktop, id, http.StatusNoContent, nil)
	answerDone(t, harness.desktop, id)
	harness.expect(t, response, http.StatusNoContent)
}

func TestWebSocketHandshakeKeepsUpgradeHeaders(t *testing.T) {
	harness := newTunnelHarness(t)
	response := harness.send(t, http.MethodGet, "/events", nil, http.Header{
		"Connection":            {"Upgrade"},
		"Upgrade":               {"websocket"},
		"Sec-Websocket-Version": {"13"},
		"Sec-Websocket-Key":     {"dGhlIHNhbXBsZSBub25jZQ=="},
	})
	request, _ := readRequest(t, harness.desktop)
	headers := requestHeaders(request)
	// The desktop's local server decides on the upgrade from these two headers;
	// dropping them turns every public WebSocket into a plain GET.
	if upgrade, _ := headers["Upgrade"].(string); !strings.EqualFold(upgrade, "websocket") {
		t.Fatalf("Upgrade = %v", headers["Upgrade"])
	}
	if connection, _ := headers["Connection"].(string); !strings.Contains(strings.ToLower(connection), "upgrade") {
		t.Fatalf("Connection = %v", headers["Connection"])
	}
	if headers["Sec-Websocket-Key"] == nil {
		t.Fatal("the WebSocket key was dropped")
	}
	id := uint32(request["connId"].(float64))
	answerHead(t, harness.desktop, id, http.StatusNoContent, nil)
	answerDone(t, harness.desktop, id)
	harness.expect(t, response, http.StatusNoContent)
}

func TestCookiePairsAreJoinedWithSemicolons(t *testing.T) {
	harness := newTunnelHarness(t)
	response := harness.send(t, http.MethodGet, "/", nil, http.Header{
		"Cookie": {"a=1; b=2"},
	})
	request, _ := readRequest(t, harness.desktop)
	if got := requestHeaders(request)["Cookie"]; got != "a=1; b=2" {
		t.Fatalf("Cookie = %v", got)
	}
	id := uint32(request["connId"].(float64))
	answerHead(t, harness.desktop, id, http.StatusNoContent, nil)
	answerDone(t, harness.desktop, id)
	harness.expect(t, response, http.StatusNoContent)
}

func TestLowercaseMethodsReachTheDesktopUppercased(t *testing.T) {
	harness := newTunnelHarness(t)
	session := harness.handler.registry.Lookup(harness.host)
	if session == nil {
		t.Fatal("the tunnel is not registered")
	}
	request := httptest.NewRequest("get", "http://"+harness.host+"/", nil)
	record := httptest.NewRecorder()
	done := make(chan error, 1)
	go func() {
		done <- harness.handler.forward(request.Context(), record, request, session, "127.0.0.1", 1<<20)
	}()
	frame, _ := readRequest(t, harness.desktop)
	// The desktop refuses anything but upper case; a client writing "get" means
	// GET and must not fail the whole request.
	if frame["method"] != "GET" {
		t.Fatalf("method = %v, want GET", frame["method"])
	}
	id := uint32(frame["connId"].(float64))
	answerHead(t, harness.desktop, id, http.StatusNoContent, nil)
	answerDone(t, harness.desktop, id)
	if err := <-done; err != nil {
		t.Fatalf("forward: %v", err)
	}
	if record.Code != http.StatusNoContent {
		t.Fatalf("status = %d", record.Code)
	}
}

func TestHeadersTheDesktopWouldRejectAreDroppedNotFatal(t *testing.T) {
	harness := newTunnelHarness(t)
	session := harness.handler.registry.Lookup(harness.host)
	if session == nil {
		t.Fatal("the tunnel is not registered")
	}
	request := httptest.NewRequest(http.MethodGet, "http://"+harness.host+"/", nil)
	// Names and values the desktop validates away. A browser or a proxy can send
	// either, and one odd header must not fail the whole page load.
	request.Header["Bad Header"] = []string{"value"}
	request.Header["X-Control"] = []string{"a\x01b"}
	request.Header["X-Keep"] = []string{"kept"}
	record := httptest.NewRecorder()
	done := make(chan error, 1)
	go func() {
		done <- harness.handler.forward(request.Context(), record, request, session, "127.0.0.1", 1<<20)
	}()
	frame, _ := readRequest(t, harness.desktop)
	headers := requestHeaders(frame)
	if _, present := headers["Bad Header"]; present {
		t.Fatal("a header name the desktop rejects crossed the tunnel")
	}
	if _, present := headers["X-Control"]; present {
		t.Fatal("a header value the desktop rejects crossed the tunnel")
	}
	if headers["X-Keep"] != "kept" {
		t.Fatalf("X-Keep = %v", headers["X-Keep"])
	}
	id := uint32(frame["connId"].(float64))
	answerHead(t, harness.desktop, id, http.StatusNoContent, nil)
	answerDone(t, harness.desktop, id)
	if err := <-done; err != nil {
		t.Fatalf("forward: %v", err)
	}
}

func TestChunkedBodyOverTheLimitIsRefused(t *testing.T) {
	harness := newTunnelHarness(t)
	session := harness.handler.registry.Lookup(harness.host)
	if session == nil {
		t.Fatal("the tunnel is not registered")
	}
	// No Content-Length: the size is only known while streaming. httptest would
	// otherwise infer it from the reader and the pre-check would answer first.
	request := httptest.NewRequest(http.MethodPost, "http://"+harness.host+"/", strings.NewReader(strings.Repeat("x", 64)))
	request.ContentLength = -1
	record := httptest.NewRecorder()
	err := harness.handler.forward(request.Context(), record, request, session, "127.0.0.1", 16)
	if err == nil {
		t.Fatal("forward accepted a chunked body over the limit")
	}
	if record.Code != http.StatusRequestEntityTooLarge {
		t.Fatalf("status = %d, want 413", record.Code)
	}
	// The request frame went out before the body was measured; the desktop is
	// then told to drop it instead of waiting for an end that never comes.
	desktop := harness.desktop
	desktop.SetReadDeadline(time.Now().Add(5 * time.Second))
	kind, payload, readErr := desktop.ReadMessage()
	if readErr != nil || kind != websocket.TextMessage {
		t.Fatalf("expected the request frame, got kind %d: %v", kind, readErr)
	}
	var frame map[string]any
	if json.Unmarshal(payload, &frame) != nil || frame["type"] != "req" {
		t.Fatalf("expected a req frame, got %s", payload)
	}
	answer := readControl(t, desktop)
	if answer["type"] != "close" {
		t.Fatalf("after the refused body the relay sent %v, want close", answer["type"])
	}
}

func TestHeadAndDoneRacingStillReturnsTheResponse(t *testing.T) {
	harness := newTunnelHarness(t)
	session := harness.handler.registry.Lookup(harness.host)
	if session == nil {
		t.Fatal("the tunnel is not registered")
	}
	request := httptest.NewRequest(http.MethodGet, "http://"+harness.host+"/", nil)
	record := httptest.NewRecorder()
	done := make(chan error, 1)
	go func() {
		done <- harness.handler.forward(request.Context(), record, request, session, "127.0.0.1", 1<<20)
	}()
	frame, _ := readRequest(t, harness.desktop)
	id := uint32(frame["connId"].(float64))
	conn := session.lookup(id)
	if conn == nil {
		t.Fatal("the request slot is gone")
	}
	// The answer and the end become ready together, which is what a fast desktop
	// produces. Picking Done would report the finished request as a gateway error.
	conn.deliverHead(responseHead{status: http.StatusOK, header: [][2]string{{"Content-Type", "text/plain"}}})
	conn.finish(nil)
	if err := <-done; err != nil {
		t.Fatalf("forward: %v", err)
	}
	if record.Code != http.StatusOK {
		t.Fatalf("status = %d, want 200", record.Code)
	}
}

func TestUpgradedConnectionKeepsBytesSentWithTheRequest(t *testing.T) {
	harness := newTunnelHarness(t)
	conn, err := net.Dial("tcp", harness.server.Listener.Addr().String())
	if err != nil {
		t.Fatalf("dial: %v", err)
	}
	t.Cleanup(func() { conn.Close() })
	// The browser may send its first WebSocket frame in the same write as the
	// upgrade request. net/http's reader buffers those bytes, so reading the raw
	// socket instead of the hijacked buffer would drop them.
	upgrade := "GET /events HTTP/1.1\r\n" +
		"Host: " + harness.host + "\r\n" +
		"Connection: Upgrade\r\n" +
		"Upgrade: websocket\r\n" +
		"Sec-Websocket-Version: 13\r\n" +
		"Sec-Websocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n" +
		"FIRST-FRAME"
	if _, err := conn.Write([]byte(upgrade)); err != nil {
		t.Fatalf("write the upgrade: %v", err)
	}
	frame, _ := readRequest(t, harness.desktop)
	id := uint32(frame["connId"].(float64))
	answerHead(t, harness.desktop, id, http.StatusSwitchingProtocols, [][2]string{
		{"Upgrade", "websocket"},
		{"Connection", "Upgrade"},
	})
	harness.desktop.SetReadDeadline(time.Now().Add(5 * time.Second))
	kind, payload, err := harness.desktop.ReadMessage()
	if err != nil {
		t.Fatalf("read the buffered bytes: %v", err)
	}
	if kind != websocket.BinaryMessage || len(payload) < 4 {
		t.Fatalf("expected a body frame, got kind %d (%q)", kind, payload)
	}
	if binary.BigEndian.Uint32(payload[:4]) != id {
		t.Fatalf("body frame carries the wrong connection id")
	}
	if string(payload[4:]) != "FIRST-FRAME" {
		t.Fatalf("buffered bytes = %q, want FIRST-FRAME", payload[4:])
	}
	// The request slot must already be back: an upgraded socket outlives its
	// request by hours and must not hold a forwarding slot for that whole time.
	if used := len(harness.handler.public); used != 0 {
		t.Fatalf("the upgraded connection still holds %d forwarding slot(s)", used)
	}
	// Closing the public socket must end the desktop side.
	conn.Close()
	harness.desktop.SetReadDeadline(time.Now().Add(5 * time.Second))
	for {
		kind, payload, err := harness.desktop.ReadMessage()
		if err != nil {
			break
		}
		if kind != websocket.TextMessage {
			continue
		}
		var control map[string]any
		if json.Unmarshal(payload, &control) == nil && control["type"] == "close" {
			return
		}
	}
	t.Fatal("the desktop was never told the upgraded request ended")
}

func TestUpgradedSocketsAreCapped(t *testing.T) {
	harness := newTunnelHarness(t)
	session := harness.handler.registry.Lookup(harness.host)
	if session == nil {
		t.Fatal("the tunnel is not registered")
	}
	// Stand in for a process already holding the maximum number of upgraded
	// sockets; opening 2048 real ones to prove the cap is not worth the time.
	harness.handler.upgrades.Store(maxPublicUpgrades)
	request := httptest.NewRequest(http.MethodGet, "http://"+harness.host+"/", nil)
	request.Header.Set("Upgrade", "websocket")
	request.Header.Set("Connection", "Upgrade")
	record := httptest.NewRecorder()
	done := make(chan error, 1)
	go func() {
		done <- harness.handler.forward(request.Context(), record, request, session, "127.0.0.1", 1<<20)
	}()
	frame, _ := readRequest(t, harness.desktop)
	id := uint32(frame["connId"].(float64))
	answerHead(t, harness.desktop, id, http.StatusSwitchingProtocols, [][2]string{
		{"Upgrade", "websocket"},
		{"Connection", "Upgrade"},
	})
	answerDone(t, harness.desktop, id)
	if err := <-done; err == nil {
		t.Fatal("forward accepted an upgrade past the cap")
	}
	if record.Code != http.StatusServiceUnavailable {
		t.Fatalf("status = %d, want 503", record.Code)
	}
	if got := harness.handler.upgrades.Load(); got != maxPublicUpgrades {
		t.Fatalf("upgrades = %d, want the refused attempt to leave the count untouched", got)
	}
}

func TestMethodsTheDesktopWouldRefuseAreAnsweredLocally(t *testing.T) {
	harness := newTunnelHarness(t)
	session := harness.handler.registry.Lookup(harness.host)
	if session == nil {
		t.Fatal("the tunnel is not registered")
	}
	// net/http accepts these as method tokens; the desktop does not, and one
	// refused frame used to end the whole tunnel. They must stop at the relay.
	for _, method := range []string{"GET2", "M-SEARCH", "TWO-WORDS"} {
		request := httptest.NewRequest(method, "http://"+harness.host+"/", nil)
		record := httptest.NewRecorder()
		if err := harness.handler.forward(request.Context(), record, request, session, "127.0.0.1", 1<<20); err == nil {
			t.Fatalf("%s: forward accepted a method the desktop would refuse", method)
		}
		if record.Code != http.StatusBadRequest {
			t.Fatalf("%s: status = %d, want 400", method, record.Code)
		}
	}
	// The asterisk-form target is legal HTTP but not something the desktop takes.
	request := httptest.NewRequest(http.MethodGet, "http://"+harness.host+"/", nil)
	request.URL.Path = "*"
	record := httptest.NewRecorder()
	if err := harness.handler.forward(request.Context(), record, request, session, "127.0.0.1", 1<<20); err == nil {
		t.Fatal("forward accepted a target the desktop would refuse")
	}
	if record.Code != http.StatusBadRequest {
		t.Fatalf("status = %d, want 400", record.Code)
	}
	// Nothing crossed the tunnel for any of them.
	expectNoFrame(t, harness.desktop, 200*time.Millisecond)
}

func TestInFlightRequestsAreCappedPerTunnel(t *testing.T) {
	harness := newTunnelHarness(t)
	session := harness.handler.registry.Lookup(harness.host)
	if session == nil {
		t.Fatal("the tunnel is not registered")
	}
	// Stand in for a tunnel already handling its whole share; the process-wide
	// pool has plenty of room, which is exactly the case a busy tenant creates.
	session.inflight.Store(maxRequestsPerTunnel)
	request := httptest.NewRequest(http.MethodGet, "http://"+harness.host+"/", nil)
	record := httptest.NewRecorder()
	if err := harness.handler.forward(request.Context(), record, request, session, "127.0.0.1", 1<<20); err == nil {
		t.Fatal("forward accepted a request past the per-tunnel cap")
	}
	if record.Code != http.StatusServiceUnavailable {
		t.Fatalf("status = %d, want 503", record.Code)
	}
	if got := session.inflight.Load(); got != maxRequestsPerTunnel {
		t.Fatalf("inflight = %d, want the refused request to leave the count untouched", got)
	}
	// The process-wide slot it briefly took must be back too.
	if used := len(harness.handler.public); used != 0 {
		t.Fatalf("the refused request kept %d public slot(s)", used)
	}
	expectNoFrame(t, harness.desktop, 200*time.Millisecond)
}

func TestUpgradedSocketsAreCappedPerTunnel(t *testing.T) {
	harness := newTunnelHarness(t)
	session := harness.handler.registry.Lookup(harness.host)
	if session == nil {
		t.Fatal("the tunnel is not registered")
	}
	session.upgrades.Store(maxUpgradesPerTunnel)
	request := httptest.NewRequest(http.MethodGet, "http://"+harness.host+"/", nil)
	request.Header.Set("Upgrade", "websocket")
	request.Header.Set("Connection", "Upgrade")
	record := httptest.NewRecorder()
	done := make(chan error, 1)
	go func() {
		done <- harness.handler.forward(request.Context(), record, request, session, "127.0.0.1", 1<<20)
	}()
	frame, _ := readRequest(t, harness.desktop)
	id := uint32(frame["connId"].(float64))
	answerHead(t, harness.desktop, id, http.StatusSwitchingProtocols, [][2]string{
		{"Upgrade", "websocket"},
		{"Connection", "Upgrade"},
	})
	answerDone(t, harness.desktop, id)
	if err := <-done; err == nil {
		t.Fatal("forward accepted an upgrade past the per-tunnel cap")
	}
	if record.Code != http.StatusServiceUnavailable {
		t.Fatalf("status = %d, want 503", record.Code)
	}
	if got := session.upgrades.Load(); got != maxUpgradesPerTunnel {
		t.Fatalf("upgrades = %d, want the refused attempt to leave the count untouched", got)
	}
	if got := harness.handler.upgrades.Load(); got != 0 {
		t.Fatalf("process upgrades = %d, want 0 after the refusal", got)
	}
}

func TestPublicRequestBodyOverTheLimitIsRefused(t *testing.T) {
	harness := newTunnelHarness(t)
	session := harness.handler.registry.Lookup(harness.host)
	if session == nil {
		t.Fatal("the tunnel is not registered")
	}
	// Drive forward directly so the limit can be small without a 32 MiB body.
	request := httptest.NewRequest(http.MethodPost, "http://"+harness.host+"/", strings.NewReader(strings.Repeat("x", 64)))
	record := httptest.NewRecorder()
	if err := harness.handler.forward(request.Context(), record, request, session, "127.0.0.1", 16); err == nil {
		t.Fatal("forward accepted a body over the limit")
	}
	if record.Code != http.StatusRequestEntityTooLarge {
		t.Fatalf("status = %d, want 413", record.Code)
	}
	// The refused request must not leave a slot behind on the tunnel.
	expectNoFrame(t, harness.desktop, 200*time.Millisecond)
}

func TestResponseHeadersDropHopByHopPairs(t *testing.T) {
	harness := newTunnelHarness(t)
	response := harness.send(t, http.MethodGet, "/", nil, nil)
	request, _ := readRequest(t, harness.desktop)
	id := uint32(request["connId"].(float64))
	answerHead(t, harness.desktop, id, http.StatusOK, [][2]string{
		{"Connection", "keep-alive"},
		{"Transfer-Encoding", "chunked"},
		{"Content-Type", "text/plain"},
	})
	answerDone(t, harness.desktop, id)
	result := harness.expect(t, response, http.StatusOK)
	if result.Header.Get("Connection") != "" {
		t.Fatalf("Connection = %q survived", result.Header.Get("Connection"))
	}
	if result.Header.Get("Transfer-Encoding") != "" {
		t.Fatalf("Transfer-Encoding = %q survived", result.Header.Get("Transfer-Encoding"))
	}
	if result.Header.Get("Content-Type") != "text/plain" {
		t.Fatalf("Content-Type = %q", result.Header.Get("Content-Type"))
	}
}

func TestDesktopCloseFrameBecomesBadGateway(t *testing.T) {
	harness := newTunnelHarness(t)
	response := harness.send(t, http.MethodGet, "/", nil, nil)
	request, _ := readRequest(t, harness.desktop)
	id := uint32(request["connId"].(float64))
	frame, _ := json.Marshal(map[string]any{"type": "close", "connId": id, "reason": "桌面端中止了这次请求"})
	harness.desktop.SetWriteDeadline(time.Now().Add(5 * time.Second))
	if err := harness.desktop.WriteMessage(websocket.TextMessage, frame); err != nil {
		t.Fatalf("send close: %v", err)
	}
	harness.expect(t, response, http.StatusBadGateway)
}

func TestTunnelDropFailsThePendingRequest(t *testing.T) {
	harness := newTunnelHarness(t)
	response := harness.send(t, http.MethodGet, "/", nil, nil)
	readRequest(t, harness.desktop)
	harness.desktop.Close()
	harness.expect(t, response, http.StatusBadGateway)
}

func TestPublicClientGoingAwayEndsTheDesktopSide(t *testing.T) {
	harness := newTunnelHarness(t)
	session := harness.handler.registry.Lookup(harness.host)
	if session == nil {
		t.Fatal("the tunnel is not registered")
	}
	// A response writer whose writes always fail stands in for a phone that lost
	// signal mid-download.
	request := httptest.NewRequest(http.MethodGet, "http://"+harness.host+"/", nil)
	record := httptest.NewRecorder()
	failure := failingWriter{ResponseWriter: record}
	done := make(chan error, 1)
	go func() {
		done <- harness.handler.forward(request.Context(), failure, request, session, "127.0.0.1", 1<<20)
	}()
	req, _ := readRequest(t, harness.desktop)
	id := uint32(req["connId"].(float64))
	answerHead(t, harness.desktop, id, http.StatusOK, [][2]string{{"Content-Length", "1000"}})
	answerBody(t, harness.desktop, id, []byte("first"))

	if err := <-done; err == nil {
		t.Fatal("forward reported success although every write failed")
	}
	// The desktop must be told the request ended, not left streaming.
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		harness.desktop.SetReadDeadline(deadline)
		kind, payload, err := harness.desktop.ReadMessage()
		if err != nil {
			break
		}
		if kind != websocket.TextMessage {
			continue
		}
		var frame map[string]any
		if json.Unmarshal(payload, &frame) == nil && frame["type"] == "close" {
			return
		}
	}
	t.Fatal("the desktop was never told the request ended")
}

// failingWriter fails every body write, like a client that vanished.
type failingWriter struct{ http.ResponseWriter }

func (failingWriter) Write([]byte) (int, error) { return 0, io.ErrClosedPipe }

func TestWantsUpgrade(t *testing.T) {
	cases := []struct {
		name    string
		upgrade string
		connect string
		want    bool
	}{
		{"websocket", "websocket", "Upgrade", true},
		{"case insensitive", "WebSocket", "keep-alive, Upgrade", true},
		{"no connection token", "websocket", "keep-alive", false},
		{"wrong protocol", "h2c", "Upgrade", false},
		{"nothing", "", "", false},
	}
	for _, test := range cases {
		t.Run(test.name, func(t *testing.T) {
			request := httptest.NewRequest(http.MethodGet, "/", nil)
			if test.upgrade != "" {
				request.Header.Set("Upgrade", test.upgrade)
			}
			if test.connect != "" {
				request.Header.Set("Connection", test.connect)
			}
			if got := wantsUpgrade(request); got != test.want {
				t.Fatalf("wantsUpgrade = %v, want %v", got, test.want)
			}
		})
	}
}

func TestScheme(t *testing.T) {
	// httptest requests come from 192.0.2.1, which is not a trusted proxy, so
	// the header is ignored there. Scheme comes from the TLS state instead.
	request := httptest.NewRequest(http.MethodGet, "/", nil)
	if got := scheme(request); got != "http" {
		t.Fatalf("scheme = %q, want http", got)
	}
	request.Header.Set("X-Forwarded-Proto", "HTTPS")
	if got := scheme(request); got != "http" {
		t.Fatalf("scheme = %q, a stranger's header must be ignored", got)
	}
	// From the loopback proxy the header is believed.
	request.RemoteAddr = "127.0.0.1:5000"
	if got := scheme(request); got != "https" {
		t.Fatalf("scheme = %q, want https from the proxy", got)
	}
	// TLS always wins.
	request.TLS = &tls.ConnectionState{}
	request.Header.Set("X-Forwarded-Proto", "http")
	if got := scheme(request); got != "https" {
		t.Fatalf("scheme = %q, want https from TLS", got)
	}
}

func TestRequestHostStripsThePort(t *testing.T) {
	cases := map[string]string{
		"abcdef.remote.cloudrelay.cn":     "abcdef.remote.cloudrelay.cn",
		"abcdef.remote.cloudrelay.cn:443": "abcdef.remote.cloudrelay.cn",
		"ABCDEF.Remote.CloudRelay.CN":     "abcdef.remote.cloudrelay.cn",
	}
	for host, want := range cases {
		request := httptest.NewRequest(http.MethodGet, "/", nil)
		request.Host = host
		if got := requestHost(request); got != want {
			t.Fatalf("requestHost(%q) = %q, want %q", host, got, want)
		}
	}
}
