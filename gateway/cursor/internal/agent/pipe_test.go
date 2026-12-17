package agent

import (
	"bytes"
	"context"
	"crypto/tls"
	"crypto/x509"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"connectrpc.com/connect"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/externalapi"
	"google.golang.org/protobuf/proto"
)

func TestStopDrainsCanceledObservation(t *testing.T) {
	started := make(chan struct{})
	s, f := testService(t, func(_ int, w http.ResponseWriter, r *http.Request) {
		io.Copy(io.Discard, r.Body)
		close(started)
		select {
		case <-r.Context().Done():
		case <-time.After(3 * time.Second):
			t.Error("leaked upstream stream")
		}
	})
	observed, release := make(chan struct{}), make(chan struct{})
	s.handler = externalapi.NewHandler(nil, func(record externalapi.Observation) {
		if record.Result != "canceled" || len(record.Attempts) != 1 {
			t.Error("missing cancellation")
		}
		close(observed)
		<-release
	})
	req := nativeQuestion()
	req.ModelId = proto.String("auto")
	finished := make(chan error, 1)
	go func() { finished <- s.stream(t.Context(), req, func(*ai.InferenceStreamResponse) error { return nil }) }()
	select {
	case <-started:
	case <-time.After(3 * time.Second):
		close(release)
		t.Fatal("request never started")
	}
	stopped := make(chan struct{})
	go func() { s.Close(); close(stopped) }()
	select {
	case <-observed:
	case <-time.After(3 * time.Second):
		close(release)
		t.Fatal("missing observation")
	}
	select {
	case <-stopped:
		t.Error("stopped before the observation was written")
	case <-time.After(20 * time.Millisecond):
	}
	close(release)
	<-stopped
	if <-finished == nil || f.count.Load() != 1 {
		t.Error("stop replayed or lost the cancellation")
	}
}

func TestStoppedIsFinalPipeEvent(t *testing.T) {
	var messages bytes.Buffer
	b := bus{out: &messages}
	if b.emit(frame{Kind: "stopped"}) != nil {
		t.Fatal("missing stopped")
	}
	if b.notify("endTurn", map[string]string{"turn": "late"}) == nil || bytes.Contains(messages.Bytes(), []byte("endTurn")) {
		t.Fatal("late frame emitted")
	}
}

func TestBusMatchesReplyIDs(t *testing.T) {
	r, w := io.Pipe()
	defer r.Close()
	defer w.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
	defer cancel()
	b := &bus{out: w, done: ctx.Done()}
	errs := make(chan error, 2)
	for _, i := range []int{1, 2} {
		go func() {
			var n int
			err := b.ask(ctx, "peer", i, &n)
			if err == nil && n != i {
				err = fmt.Errorf("reply crossed requests %d %d", n, i)
			}
			errs <- err
		}()
	}
	var first, second frame
	d := json.NewDecoder(r)
	if d.Decode(&first) != nil || d.Decode(&second) != nil || first.ID == second.ID {
		t.Fatal("lost messages")
	}
	b.deliver(frame{Kind: "reply", ID: second.ID, Data: second.Data})
	b.deliver(frame{Kind: "reply", ID: first.ID, Data: first.Data})
	for range 2 {
		if err := <-errs; err != nil {
			t.Fatal(err)
		}
	}
}

func TestCheckPipe(t *testing.T) {
	in, control := io.Pipe()
	defer control.Close()
	monitor, out := io.Pipe()
	defer monitor.Close()
	done := make(chan error, 1)
	go func() { done <- Serve(in, out); out.Close() }()
	fmt.Fprintln(control, `{"kind":"check"}`)
	decoder := json.NewDecoder(monitor)
	read := func(kind string) frame {
		t.Helper()
		var f frame
		if err := decoder.Decode(&f); err != nil || f.Kind != kind {
			t.Fatalf("expected %s, got %s %v", kind, f.Kind, err)
		}
		return f
	}
	var info struct {
		Port    int
		CertPem string
	}
	if err := json.Unmarshal(read("ready").Data, &info); err != nil {
		t.Fatal(err)
	}
	certs := x509.NewCertPool()
	if !certs.AppendCertsFromPEM([]byte(info.CertPem)) || strings.Contains(info.CertPem, "PRIVATE KEY") {
		t.Fatal("invalid leaf")
	}
	proxy, _ := url.Parse("http://127.0.0.1:" + strconv.Itoa(info.Port))
	tr := &http.Transport{Proxy: http.ProxyURL(proxy), TLSClientConfig: &tls.Config{RootCAs: certs}, ForceAttemptHTTP2: true}
	defer tr.CloseIdleConnections()
	client := http.Client{Transport: tr, Timeout: 5 * time.Second}
	result := make(chan error, 1)
	go func() {
		res, err := client.Post("https://api2.cursor.sh/aiserver.v1.InferenceService/RunInference", "application/connect+proto", strings.NewReader("sensitive"))
		if err == nil {
			res.Body.Close()
			if res.StatusCode != 503 {
				err = fmt.Errorf("check called provider: %d", res.StatusCode)
			}
		}
		result <- err
	}()
	peer := read("peer")
	fmt.Fprintf(control, "{\"kind\":\"reply\",\"id\":%d,\"data\":{\"allow\":true}}\n", peer.ID)
	observed := read("seen")
	if !bytes.Contains(observed.Data, []byte("RunInference")) || bytes.Contains(observed.Data, []byte("sensitive")) {
		t.Fatal("invalid seen")
	}
	if err := <-result; err != nil {
		t.Fatal(err)
	}
	control.Close()
	read("stopped")
	if err := <-done; err != nil {
		t.Fatal(err)
	}
	c, err := net.DialTimeout("tcp", proxy.Host, time.Second)
	if err == nil {
		c.Close()
		t.Fatal("still listening")
	}
}

// Simulate the controller at the private pipe, then drive the public-facing
// portion exactly as the editor does: CONNECT, TLS, catalog, streaming RPC.
func TestSupervisedTurn(t *testing.T) {
	ctx, cancel := context.WithTimeout(t.Context(), 8*time.Second)
	defer cancel()
	var count atomic.Int32
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		count.Add(1)
		if r.Header.Get("Authorization") != "Bearer SYNTHETIC-PRIVATE" || r.Header.Get("Cookie") != "" {
			t.Error("wrong provider headers")
		}
		nativeResponse(w)
	}))
	defer upstream.Close()
	parent, send := io.Pipe()
	recv, child := io.Pipe()
	defer send.Close()
	defer recv.Close()
	done := make(chan error, 1)
	go func() { done <- Serve(parent, child); child.Close() }()
	fmt.Fprintln(send, `{"kind":"start"}`)
	dec := json.NewDecoder(recv)
	var event frame
	var ready struct {
		Port    int
		CertPem string
	}
	if dec.Decode(&event) != nil || event.Kind != "ready" || json.Unmarshal(event.Data, &ready) != nil {
		t.Fatal("not ready")
	}
	certs := x509.NewCertPool()
	if !certs.AppendCertsFromPEM([]byte(ready.CertPem)) {
		t.Fatal("bad certificate")
	}
	proxy, _ := url.Parse("http://127.0.0.1:" + strconv.Itoa(ready.Port))
	tr := &http.Transport{Proxy: http.ProxyURL(proxy), TLSClientConfig: &tls.Config{RootCAs: certs}, ForceAttemptHTTP2: true}
	defer tr.CloseIdleConnections()
	client := &http.Client{Transport: tr}
	observed := make(chan string, 1)
	stopped := make(chan struct{})
	go func() {
		defer close(stopped)
		enc := json.NewEncoder(send)
		var turn string
		for dec.Decode(&event) == nil {
			if bytes.Contains(event.Data, []byte("SYNTHETIC-PRIVATE")) {
				t.Error("sensitive data leaked into pipe metadata")
			}
			var reply any
			switch event.Kind {
			case "peer":
				reply = map[string]bool{"allow": true}
			case "seen":
				continue
			case "catalog":
				reply = Menu{Revision: 9, Control: "native", Rows: []Item{{ID: "alpha", Label: "First", Auto: true}}}
			case "authorize":
				var g struct {
					Turn, Selection, Locked, Protocol string
					ChannelIDs                        []string
					Revision                          int
				}
				if json.Unmarshal(event.Data, &g) != nil || g.Protocol != "inference" || g.Turn == "" || g.Selection != "alpha" || g.Locked != "" || strings.Join(g.ChannelIDs, ",") != "alpha" || g.Revision != 9 {
					t.Error("incorrect approval")
				}
				turn = g.Turn
				reply = map[string]any{"revision": 9, "policy": map[string]any{"enabled": true, "strategy": "manual"},
					"routes": []any{map[string]any{"id": "alpha", "model": "agent", "enabled": true, "baseUrl": upstream.URL, "protocol": "chat", "upstreamModel": "mock", "slots": []any{map[string]string{"id": "primary", "key": "SYNTHETIC-PRIVATE"}}}}}
			case "confirm":
				var slot struct{ Turn, Candidate string }
				if json.Unmarshal(event.Data, &slot) != nil || slot.Turn != turn || slot.Candidate != "alpha/primary" {
					t.Error("incorrect slot check")
				}
				reply = true
			case "observation":
				var o struct {
					Turn, Result string
					Attempts     []struct {
						ChannelID, SlotID string
						InputTokens       int
					}
				}
				if json.Unmarshal(event.Data, &o) != nil || o.Turn != turn || o.Result != "succeeded" || len(o.Attempts) != 1 || o.Attempts[0].ChannelID != "alpha" || o.Attempts[0].SlotID != "primary" || o.Attempts[0].InputTokens != 91 {
					t.Error("incorrect observation")
				}
				observed <- o.Turn
				continue
			case "endTurn":
				continue
			case "stopped":
				return
			default:
				t.Error("unexpected event")
				return
			}
			_ = enc.Encode(map[string]any{"kind": "reply", "id": event.ID, "data": reply})
		}
	}()
	const origin = "https://api2.cursor.sh"
	menu, err := connect.NewClient[ai.AvailableModelsRequest, ai.AvailableModelsResponse](client, origin+aiRPC+"AvailableModels").CallUnary(ctx, connect.NewRequest(&ai.AvailableModelsRequest{}))
	if err != nil || len(menu.Msg.Models) != 1 || menu.Msg.Models[0].GetName() != "alpha" || count.Load() != 0 {
		t.Fatal("catalog", err)
	}
	req := nativeQuestion()
	req.ModelId = proto.String("alpha")
	rpc := connect.NewClient[ai.InferenceStreamRequest, ai.InferenceStreamResponse](client, origin+inferenceRPC+"Stream")
	stream, err := rpc.CallServerStream(ctx, connect.NewRequest(req))
	if err != nil {
		t.Fatal(err)
	}
	var text strings.Builder
	for stream.Receive() {
		text.WriteString(stream.Msg().GetTextPart().GetText())
	}
	if stream.Err() != nil || text.String() != "one two" || count.Load() != 1 {
		t.Fatal(stream.Err(), text.String(), count.Load())
	}
	select {
	case id := <-observed:
		if id == "" {
			t.Fatal("no turn")
		}
	case <-ctx.Done():
		t.Fatal(ctx.Err())
	}
	send.Close()
	if err := <-done; err != nil {
		t.Fatal(err)
	}
	<-stopped
}
