package externalapi

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
)

func TestGatewayNativeProviderErrorObservesFailureAndControlsReplay(t *testing.T) {
	for _, c := range []struct {
		name, kind                       string
		stream, stateful, visible, retry bool
	}{
		{"malformed_input", "invalid_request_error", false, false, false, false},
		{"recoverable", "rate_limit_exceeded", false, false, false, true},
		{"stateful", "server_error", false, true, false, false},
		{"sse_before_content", "overloaded_error", true, false, false, true},
		{"sse_after_content", "server_error", true, false, true, false},
		{"sse_unknown", "unrecognized", true, false, false, false},
	} {
		t.Run(c.name, func(t *testing.T) {
			var count atomic.Int32
			var final Observation
			up := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				attempt := count.Add(1)
				if c.stream {
					w.Header().Set("Content-Type", "text/event-stream")
				}
				if attempt > 1 {
					if c.stream {
						fmt.Fprint(w, "data: {\"choices\":[{\"delta\":{\"content\":\"recovered\"}}]}\n\ndata: [DONE]\n\n")
					} else {
						fmt.Fprint(w, `{"choices":[{"message":{"role":"assistant","content":"recovered"},"finish_reason":"stop"}]}`)
					}
					return
				}
				body := fmt.Sprintf(`{"error":{"type":%q,"message":"fixture-ref-a"}}`, c.kind)
				if c.visible {
					fmt.Fprint(w, "data: {\"choices\":[{\"delta\":{\"content\":\"visible\"}}]}\n\n")
				}
				if c.stream {
					fmt.Fprintf(w, "data: %s\n\n", body)
				} else {
					fmt.Fprint(w, body)
				}
			}))
			defer up.Close()
			route := config.Route{ID: "a", Model: "alias", UpstreamModel: "up", Protocol: "chat", BaseURL: up.URL, Enabled: true, Slots: []config.Slot{{ID: "one", Key: "fixture-ref-a"}, {ID: "two", Key: "fixture-ref-b"}}}
			h := NewHandler(func() config.Snapshot { return config.Snapshot{Routes: []config.Route{route}} }, func(o Observation) { final = o })
			input := fmt.Sprintf(`{"model":"alias","stream":%t,"store":%t,"messages":[{"role":"user","content":"fixture"}]}`, c.stream, c.stateful)
			res := doExternalRequest(t, h, "POST", "/v1/chat/completions", input, "fixture")
			if res.Code != 200 {
				t.Fatalf("native status: %d", res.Code)
			}
			if strings.Contains(res.Body.String(), "fixture-ref-a") {
				t.Fatal("provider echoed credential into native error")
			}
			if len(final.Attempts) == 0 || final.Attempts[0].Result == "succeeded" || final.Attempts[0].Status != 200 {
				t.Fatalf("first attempt: %+v", final.Attempts)
			}
			if c.retry {
				if count.Load() != 2 || final.Result != "succeeded" || !strings.Contains(res.Body.String(), "recovered") || strings.Contains(res.Body.String(), c.kind) {
					t.Fatalf("retry: attempts %d, result %s, body %q", count.Load(), final.Result, res.Body)
				}
			} else {
				if count.Load() != 1 || (final.Result != "failed" && final.Result != "interrupted") || !strings.Contains(res.Body.String(), c.kind) {
					t.Fatalf("expected native isolated failure: attempts %d, result %s, body %q", count.Load(), final.Result, res.Body)
				}
			}
		})
	}
}

func TestGatewayRequirementsFollowNativeContentAndKeepUndeclaredRoutes(t *testing.T) {
	for _, c := range []struct{ group, path, body, capability string }{
		{"chat", "/v1/chat/completions", `"tools":[{"type":"function","function":{"name":"ping","parameters":{"type":"object"}}}],"tool_choice":"required","messages":[{"role":"user","content":"fixture"}]`, "tools"},
		{"messages", "/v1/messages", `"max_tokens":8,"messages":[{"role":"user","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AAAA"}}]}]`, "vision"},
		{"responses", "/v1/responses", `"input":[{"role":"user","content":[{"type":"input_audio","input_audio":{"data":"AAAA","format":"wav"}}]}]`, "audio"},
	} {
		t.Run(c.group, func(t *testing.T) {
			up := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { fmt.Fprint(w, `{"fixture":true}`) }))
			defer up.Close()
			var routes []config.Route
			for _, id := range []string{"text-only", c.capability} {
				routes = append(routes, config.Route{ID: id, Model: "alias", UpstreamModel: "up", Protocol: c.group, BaseURL: up.URL, Enabled: true, Slots: []config.Slot{{ID: "primary", Key: "fixture"}}, Metrics: &routing.CandidateInput{Available: true, Capabilities: []string{id}}})
			}
			var report Observation
			h := NewHandler(func() config.Snapshot { return config.Snapshot{Routes: routes} }, func(v Observation) { report = v })
			preview, err := h.Preview(routing.PreviewRequest{ModelID: "alias", Requirements: []routing.Requirement{{Capability: c.capability, Required: true}}})
			if err != nil {
				t.Fatal(err)
			}
			req := `{"model":"alias",` + c.body + `}`
			doExternalRequest(t, h, "POST", c.path, req, "fixture")
			if len(report.Attempts) != 1 || report.Attempts[0].ProviderID != c.capability {
				t.Fatalf("actual selected %q, preview %+v", report.Decision.SelectedChannelID, preview.Candidates)
			}
			routes = routes[:1]
			routes[0].Metrics = nil
			doExternalRequest(t, h, "POST", c.path, req, "fixture")
			if len(report.Attempts) != 1 || report.Attempts[0].ProviderID != "text-only" {
				t.Fatal("lost undeclared provider compatibility")
			}
		})
	}
}

func TestGatewayNativeTerminalWithoutSocketClose(t *testing.T) {
	for _, c := range []struct{ protocol, path, body, event string }{
		{"chat", "/v1/chat/completions", `"messages":[{"role":"user","content":"fixture"}]`, "data: [DONE]\n\n"},
		{"messages", "/v1/messages", `"max_tokens":8,"messages":[{"role":"user","content":"fixture"}]`, "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"},
		{"responses", "/v1/responses", `"input":"fixture"`, "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n"},
	} {
		t.Run(c.protocol, func(t *testing.T) {
			up := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				w.Header().Set("Content-Type", "text/event-stream")
				fmt.Fprint(w, c.event)
				w.(http.Flusher).Flush()
				<-r.Context().Done()
			}))
			defer up.Close()
			var report Observation
			h := NewHandler(func() config.Snapshot {
				return config.Snapshot{StreamIdleTimeout: 100 * time.Millisecond, Routes: []config.Route{{ID: "p", Model: "alias", UpstreamModel: "up", Protocol: c.protocol, BaseURL: up.URL, Enabled: true, Slots: []config.Slot{{ID: "primary", Key: "fixture"}}}}}
			}, func(v Observation) { report = v })
			res := doExternalRequest(t, h, "POST", c.path, `{"model":"alias","stream":true,`+c.body+`}`, "fixture")
			if report.Result != "succeeded" || res.Body.String() != c.event {
				t.Fatalf("result %s, body %q", report.Result, res.Body)
			}
		})
	}
}
