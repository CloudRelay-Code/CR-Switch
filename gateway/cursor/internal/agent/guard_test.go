package agent

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"google.golang.org/protobuf/proto"
)

func TestPeerMustMatchExactControllerAddress(t *testing.T) {
	consulted := false
	s, err := start(t.Context(), func(context.Context, uint16, uint16) bool { consulted = true; return false }, http.NotFoundHandler())
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	for _, addr := range []string{"127.0.0.2:61234", "[::1]:61234", "[::ffff:127.0.0.1]:61234"} {
		req := httptest.NewRequest("CONNECT", "api2.cursor.sh:443", nil)
		req.RemoteAddr = addr
		rec := httptest.NewRecorder()
		s.outer.Handler.ServeHTTP(rec, req)
		if consulted || rec.Code != 403 {
			t.Fatalf("ambiguous peer was forwarded for validation: %s", addr)
		}
	}
}

func TestRetryRechecksRevokedSlot(t *testing.T) {
	var revoked atomic.Bool
	s, f := testService(t, func(n int, w http.ResponseWriter, r *http.Request) {
		if n == 1 {
			revoked.Store(true)
			http.Error(w, "unavailable", 503)
			return
		}
		nativeResponse(w)
	})
	ask := s.ask
	var checked []string
	s.ask = func(ctx context.Context, kind string, data, out any) error {
		if kind == "confirm" {
			checked = append(checked, data.(map[string]string)["candidate"])
			*out.(*bool) = !revoked.Load()
			return nil
		}
		return ask(ctx, kind, data, out)
	}
	req := nativeQuestion()
	req.ModelId = proto.String("auto")
	err := s.stream(t.Context(), req, func(*ai.InferenceStreamResponse) error { return nil })
	if err == nil || f.count.Load() != 1 || len(checked) != 2 || checked[0] == checked[1] || len(f.observations) != 1 || f.observations[0]["result"] != "failed" || len(f.observations[0]["attempts"].([]any)) != 1 {
		t.Fatalf("retried without authorization, err=%v checked=%v attempts=%d", err, checked, f.count.Load())
	}
}

func TestAgentJSONErrorOnStream(t *testing.T) {
	for _, group := range []string{"chat", "responses", "messages", "gemini_native"} {
		for _, tc := range []struct {
			kind string
			want int32
		}{{"invalid_request_error", 1}, {"rate_limit_error", 2}, {"unknown_error", 1}} {
			t.Run(group+"/"+tc.kind, func(t *testing.T) {
				s, f := testService(t, func(n int, w http.ResponseWriter, r *http.Request) {
					w.Header().Set("Content-Type", "application/json; charset=utf-8")
					fmt.Fprintf(w, `{"error":{"type":"%s","message":"SYNTHETIC-PRIVATE"}}`, tc.kind)
				})
				f.protocol = group
				req := nativeQuestion()
				req.ModelId = proto.String("auto")
				err := s.stream(t.Context(), req, func(*ai.InferenceStreamResponse) error { return nil })
				if err == nil || f.count.Load() != tc.want || len(f.observations) != 1 {
					t.Fatalf("wrong error handling: err=%v attempts=%d", err, f.count.Load())
				}
			})
		}
	}
}

func TestNoToolOnUnsafeTerminal(t *testing.T) {
	tool := `{"choices":[{"delta":{"tool_calls":[{"id":"call","function":{"name":"Write","arguments":"{}"}}]}}]}`
	allowed := `{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}`
	response := `{"type":"response.output_item.added","output_index":0,"item":{"id":"item","call_id":"call","type":"function_call","name":"Write","arguments":"{}"}}`
	for _, tc := range []struct {
		name, group string
		frames      []string
	}{
		{"length", "chat", []string{tool, `{"choices":[{"delta":{},"finish_reason":"length"}]}`, "[DONE]"}},
		{"filter", "chat", []string{tool, `{"choices":[{"delta":{},"finish_reason":"content_filter"}]}`, "[DONE]"}},
		{"refusal", "chat", []string{tool, `{"choices":[{"delta":{"refusal":"refused"}}]}`, allowed, "[DONE]"}},
		{"missing", "chat", []string{tool, "[DONE]"}},
		{"after_finish", "chat", []string{allowed, tool, "[DONE]"}},
		{"invalid", "chat", []string{strings.Replace(tool, "{}", "{", 1), allowed, "[DONE]"}},
		{"responses_incomplete", "responses", []string{response, `{"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}}}`}},
		{"responses_revoked_item", "responses", []string{response, `{"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","id":"item","status":"incomplete"}}`, `{"type":"response.completed","response":{"status":"completed"}}`}},
		{"responses_revoked_snapshot", "responses", []string{response, `{"type":"response.completed","response":{"status":"completed","output":[{"type":"function_call","id":"item","status":"incomplete"}]}}`}},
		{"responses_refusal", "responses", []string{response, `{"type":"response.refusal.delta","delta":"refused"}`, `{"type":"response.completed","response":{"status":"completed"}}`}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s, f := testService(t, func(_ int, w http.ResponseWriter, r *http.Request) {
				for _, frame := range tc.frames {
					fmt.Fprintf(w, "data: %s\n\n", frame)
				}
			})
			f.protocol = tc.group
			req := nativeQuestion()
			req.ModelId = proto.String("auto")
			req.Tools = []*ai.InferenceAgentTool{{Name: "Write"}}
			dispatched := false
			err := s.stream(t.Context(), req, func(m *ai.InferenceStreamResponse) error {
				dispatched = dispatched || m.GetToolCallPart() != nil
				return nil
			})
			if err == nil || dispatched || f.count.Load() != 1 || len(f.observations) != 1 || f.observations[0]["result"] != "interrupted" {
				t.Fatalf("unsafe completion, err=%v tool=%v count=%d obs=%v", err, dispatched, f.count.Load(), f.observations)
			}
		})
	}
}
