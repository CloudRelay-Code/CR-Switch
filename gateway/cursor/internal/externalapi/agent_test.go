package externalapi

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
)

func testInvocation(send func(json.RawMessage) error) Invocation {
	return Invocation{Confirm: func(string, string) bool { return true }, Send: send, Finish: func() error { return nil }}
}

func TestAgentFailover(t *testing.T) {
	for _, tc := range []struct {
		ch, first string
		count     int
		ok        bool
	}{
		{"A", "", 2, false}, {"auto", "", 3, true},
		{"auto", ": keep-alive\n\n", 3, true},
		{"auto", "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n", 3, true},
		{"auto", "data: {\"error\":{\"code\":\"rate_limit_exceeded\"}}\n\n", 3, true},
		{"auto", "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"x\"}}]}\n\n", 1, false},
		{"auto", "data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n", 1, false},
		{"auto", "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0}]}}]}\n\n", 1, false},
	} {
		var n atomic.Int32
		u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			i := n.Add(1)
			if i == 1 && tc.first != "" {
				w.Header().Set("Content-Type", "text/event-stream")
				io.WriteString(w, tc.first)
				return
			}
			if i < 3 {
				http.Error(w, "private-detail", 503)
				return
			}
			w.Header().Set("Content-Type", "text/event-stream")
			io.WriteString(w, "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n")
		}))
		s := config.Snapshot{Revision: 1, Policy: routing.Policy{Enabled: true, Strategy: "manual", MaxFailoverAttempts: 5}}
		for _, id := range []string{"A", "B"} {
			s.Routes = append(s.Routes, config.Route{ID: id, Enabled: true, BaseURL: u.URL + "/v1",
				Model: "agent", UpstreamModel: "m", Protocol: "chat_completions",
				Slots: []config.Slot{{ID: "main", Key: "dummy-one"}, {ID: "spare", Key: "dummy-two"}}})
		}
		turn := NewTurn(NewHandler(func() config.Snapshot { return s }, nil), tc.ch)
		err := turn.Invoke(t.Context(), s, map[string]json.RawMessage{
			"messages": json.RawMessage(`[{"role":"user","content":"synthetic"}]`),
		}, testInvocation(func(json.RawMessage) error { return nil }))
		u.Close()
		if (err == nil) != tc.ok || int(n.Load()) != tc.count {
			t.Fatalf("%+v calls=%d err=%v", tc, n.Load(), err)
		}
	}
}

func TestAgentAutoLocksWinningSlotAcrossCalls(t *testing.T) {
	var mu sync.Mutex
	var calls []string
	var obs []Observation
	upstream := func(card string) *httptest.Server {
		return httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			mu.Lock()
			defer mu.Unlock()
			calls = append(calls, card+"/"+strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer "))
			if card == "a" || len(calls) > 3 {
				http.Error(w, "private", 503)
				return
			}
			fmt.Fprint(w, "data: "+protocolFixtures[0].frames[0]+"\n\ndata: [DONE]\n\n")
		}))
	}
	a, b := upstream("a"), upstream("b")
	defer a.Close()
	defer b.Close()
	s := poolSnapshot(a.URL)
	s.Policy.Strategy = "manual"
	s.Policy.MaxFailoverAttempts = 5
	first := s.Routes[0]
	first.ID = "a"
	first.Model = "agent"
	second := first
	second.ID = "b"
	second.BaseURL = b.URL
	s.Routes = []config.Route{first, second}
	turn := NewTurn(NewHandler(nil, func(o Observation) { obs = append(obs, o) }), "auto")
	body := rawObject([]byte(matrixRequest))
	send := func(json.RawMessage) error { return nil }
	if err := turn.Invoke(t.Context(), s, body, testInvocation(send)); err != nil {
		t.Fatal(err)
	}
	id, locked := turn.Scope()
	if id == "" || locked != "b/A" {
		t.Fatal(id, locked)
	}
	if err := turn.Invoke(t.Context(), s, body, testInvocation(send)); err == nil || strings.Contains(err.Error(), "private") {
		t.Fatal("tool continuation must fail closed")
	}
	mu.Lock()
	defer mu.Unlock()
	if got := strings.Join(calls, ","); got != "a/secret-a,a/secret-b,b/secret-a,b/secret-a" {
		t.Fatal(got)
	}
	if len(obs) != 2 || len(obs[0].Attempts) != 3 || obs[0].SessionHash != id || obs[1].SessionHash != id || obs[0].RequestID == obs[1].RequestID || len(obs[1].Attempts) != 1 {
		t.Fatal(obs)
	}
}
func TestAgentProtocols(t *testing.T) {
	for _, p := range protocolFixtures {
		t.Run(p.group, func(t *testing.T) {
			var n atomic.Int32
			u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				n.Add(1)
				if r.Header.Get("Cookie") != "" || !strings.HasSuffix(r.Header.Get(p.auth), "secret-a") {
					t.Error("wrong credentials")
				}
				for _, f := range p.frames {
					fmt.Fprintf(w, "data: %s\n\n", f)
				}
			}))
			defer u.Close()
			s := matrixSnap(u.URL, p)
			s.Routes[0].Model = "agent"
			turn := NewTurn(NewHandler(nil, nil), "provider")
			var raw strings.Builder
			err := turn.Invoke(t.Context(), s, rawObject([]byte(matrixRequest)), testInvocation(func(d json.RawMessage) error { raw.Write(d); return nil }))
			usage := turn.Usage()
			if err != nil || n.Load() != 1 || !strings.Contains(raw.String(), "lookup") || usage.InputTokens == nil || usage.OutputTokens == nil {
				t.Fatalf("got %v, %s, %+v", err, raw.String(), usage)
			}
		})
	}
}
func TestAgentDoesNotReplayBufferedTools(t *testing.T) {
	for _, i := range []int{1, 2, 3, 4} {
		p := protocolFixtures[min(i, 3)]
		if i == 4 {
			p = protocolFixtures[1]
		}
		t.Run(p.group, func(t *testing.T) {
			var calls atomic.Int32
			u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				calls.Add(1)
				frame := p.frames[1]
				if i == 2 {
					frame = p.frames[2]
				}
				if i == 4 {
					frame = `{"type":"response.output_item.added","item":{"type":"function_call"}}`
				}
				fmt.Fprintf(w, "data: %s\n\n", frame)
			}))
			defer u.Close()
			s := matrixSnap(u.URL, p)
			s.Routes[0].Model = "agent"
			turn := NewTurn(NewHandler(nil, nil), "auto")
			_ = turn.Invoke(t.Context(), s, rawObject([]byte(matrixRequest)), testInvocation(func(json.RawMessage) error { return nil }))
			if _, lock := turn.Scope(); calls.Load() != 1 || lock == "" {
				t.Errorf("%d calls lock=%s", calls.Load(), lock)
			}
		})
	}
}
func TestAgentCancelAndRetryBound(t *testing.T) {
	for _, tc := range []struct {
		cancel, unsafe bool
		want           int32
	}{{true, false, 0}, {false, true, 1}, {false, false, 6}} {
		var calls atomic.Int32
		u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { calls.Add(1); http.Error(w, "failed", 503) }))
		s := poolSnapshot(u.URL)
		s.Routes[0].Model = "agent"
		s.Policy.MaxFailoverAttempts = 5
		for i := range 10 {
			s.Routes[0].Slots = append(s.Routes[0].Slots, config.Slot{ID: fmt.Sprint(i), Key: fmt.Sprint(i)})
		}
		turn := NewTurn(NewHandler(nil, nil), "auto")
		ctx, cancel := context.WithCancel(t.Context())
		if tc.cancel {
			cancel()
		}
		body := rawObject([]byte(matrixRequest))
		if tc.unsafe {
			body["store"] = json.RawMessage("true")
		}
		err := turn.Invoke(ctx, s, body, testInvocation(func(json.RawMessage) error { return nil }))
		cancel()
		u.Close()
		if err == nil || calls.Load() != tc.want {
			t.Fatalf("%v calls=%d err=%v", tc, calls.Load(), err)
		}
	}
}

func TestAgentStandaloneSignatureIsPinned(t *testing.T) {
	var n atomic.Int32
	u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		n.Add(1)
		fmt.Fprint(w, `data: {"choices":[{"delta":{"reasoning_signature":"sig-example","reasoning_signature_source":"anthropic"}}]}

`)
	}))
	defer u.Close()
	s := poolSnapshot(u.URL)
	s.Routes[0].Model = "agent"
	turn := NewTurn(NewHandler(nil, nil), "auto")
	var delivered bool
	err := turn.Invoke(t.Context(), s, rawObject([]byte(matrixRequest)), testInvocation(func(frame json.RawMessage) error {
		delivered = strings.Contains(string(frame), "sig-example")
		return nil
	}))
	if _, locked := turn.Scope(); err == nil || !delivered || n.Load() != 1 || locked != "provider/A" {
		t.Fatalf("got %d calls with lock=%s delivered=%v err=%v", n.Load(), locked, delivered, err)
	}
}
