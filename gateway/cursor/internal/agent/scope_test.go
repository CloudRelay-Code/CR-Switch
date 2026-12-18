package agent

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"net/http"
	"testing"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"google.golang.org/protobuf/proto"
)

func TestStreamCompletedIdentityCannotBeReplayed(t *testing.T) {
	for _, field := range []string{"turn", "invocation"} {
		t.Run(field, func(t *testing.T) {
			s, f := testService(t, nil)
			req := nativeQuestion()
			req.ModelId = proto.String("A")
			req.ConversationId = proto.String("session")
			if field == "turn" {
				req.TurnUnitId = proto.String("unit")
			} else {
				req.InvocationId = proto.String("invocation")
			}
			send := func(*ai.InferenceStreamResponse) error { return nil }
			if err := s.stream(t.Context(), req, send); err != nil {
				t.Fatal(err)
			}
			req.ModelId = proto.String("B")
			if err := s.stream(t.Context(), req, send); err == nil || f.count.Load() != 1 {
				t.Fatal("replayed completed request")
			}
		})
	}
}

func TestInferenceRejectsMismatchedContinuationScope(t *testing.T) {
	for _, kind := range []string{"conversation", "turn", "refused", "signature"} {
		t.Run(kind, func(t *testing.T) {
			s, f := testService(t, func(n int, w http.ResponseWriter, r *http.Request) {
				if n == 1 {
					toolResponse(w, "ReadFile")
				} else {
					nativeResponse(w)
				}
			})
			in := make(chan *inferenceInput, 4)
			req := nativeQuestion()
			req.TurnUnitId = proto.String("unit")
			req.ConversationId = proto.String("native-local")
			req.Tools = []*ai.InferenceAgentTool{{Name: "ReadFile"}}
			in <- nativeFirst("A")
			in <- nativeInvoke("first", req)
			var assistant *ai.InferenceResponseMessage
			var denied bool
			ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
			defer cancel()
			err := s.serveInference(ctx, in, func(m *inferenceOutput) error {
				if info := m.GetInvocationResponse().GetResponse().GetResponseInfo(); info != nil {
					assistant = info.Messages[0]
				}
				if end := m.GetInvocationEnd(); end != nil {
					if end.InvocationId == "first" {
						if assistant == nil {
							return fmt.Errorf("first call failed")
						}
						next := withResult(req, assistant)
						switch kind {
						case "conversation":
							next.ConversationId = proto.String("other")
						case "turn":
							next.TurnUnitId = proto.String("other")
						case "refused":
							next.Messages[3].GetToolContent().Parts[0].ProviderOptions = &ai.InferenceProviderOptions{Cursor: &ai.InferenceCursorOptions{ToolCallRefused: proto.Bool(true)}}
						case "signature":
							next.Messages[2].ReasoningParts = []*ai.InferenceReasoningPart{{Text: "untrusted", Signature: proto.String("foreign")}}
						}
						in <- nativeInvoke("second", next)
					} else {
						denied = end.Error != nil
						in <- nativeFinish()
					}
				}
				return nil
			})
			if err != nil || !denied || f.count.Load() != 1 {
				t.Fatalf("continuation was not rejected: %v", err)
			}
		})
	}
}

func TestInferenceSignedContinuation(t *testing.T) {
	for _, tc := range []struct {
		protocol, expected string
		first, second      []string
	}{
		{"messages", `"signature":"signed-value"`, []string{
			`{"type":"message_start","message":{"usage":{"input_tokens":5}}}`,
			`{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"internal"}}`,
			`{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"signed-"}}`,
			`{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"value"}}`,
			`{"type":"content_block_stop","index":0}`,
			`{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"call_file","name":"ReadFile","input":{"path":"file.txt"}}}`,
			`{"type":"content_block_stop","index":1}`,
			`{"type":"message_delta","delta":{"stop_reason":"tool_use"}}`, `{"type":"message_stop"}`,
		}, []string{`{"type":"message_start","message":{}}`, `{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"done"}}`, `{"type":"message_delta","delta":{"stop_reason":"end_turn"}}`, `{"type":"message_stop"}`}},
		{"responses", `"encrypted_content":"signed-value"`, []string{
			`{"type":"response.output_item.done","output_index":0,"item":{"type":"reasoning","id":"rs_1","encrypted_content":"signed-value","summary":[],"status":"completed"}}`,
			`{"type":"response.output_item.added","output_index":1,"item":{"id":"fc_1","type":"function_call","call_id":"call_file","name":"ReadFile","arguments":"{}"}}`,
			`{"type":"response.completed","response":{"status":"completed"}}`,
		}, []string{`{"type":"response.output_text.delta","delta":"done"}`, `{"type":"response.completed","response":{"status":"completed"}}`}},
		{"gemini_native", `"thoughtSignature":"signed-value"`, []string{
			`{"candidates":[{"content":{"parts":[{"functionCall":{"id":"call_file","name":"ReadFile","args":{}},"thoughtSignature":"signed-value"}]},"finishReason":"STOP"}]}`,
		}, []string{`{"candidates":[{"content":{"parts":[{"text":"done"}]},"finishReason":"STOP"}]}`}},
	} {
		t.Run(tc.protocol, func(t *testing.T) {
			s, f := testService(t, func(n int, w http.ResponseWriter, r *http.Request) {
				data, _ := io.ReadAll(r.Body)
				frames := tc.first
				if n == 2 {
					if !bytes.Contains(data, []byte(tc.expected)) {
						t.Error("missing signed provider replay")
					}
					frames = tc.second
				}
				if n == 3 {
					if bytes.Contains(data, []byte("signed-value")) {
						t.Error("copied a signature to a new turn")
					}
					frames = tc.second
				}
				for _, frame := range frames {
					fmt.Fprintf(w, "data: %s\n\n", frame)
				}
			})
			f.protocol = tc.protocol
			req := nativeQuestion()
			req.ModelId = proto.String("A:high")
			req.Tools = []*ai.InferenceAgentTool{{Name: "ReadFile"}}
			var history *ai.InferenceResponseMessage
			send := func(r *ai.InferenceStreamResponse) error {
				if info := r.GetResponseInfo(); info != nil {
					raw, _ := proto.Marshal(info)
					if bytes.Contains(raw, []byte("signed-value")) || bytes.Contains(raw, []byte("internal")) {
						t.Error("exposed provider replay state in persisted client history")
					}
					history = info.Messages[0]
				}
				return nil
			}
			if err := s.stream(t.Context(), req, send); err != nil {
				t.Fatal("initial", err)
			}
			if len(history.GetToolCalls()) != 1 {
				t.Fatal("missing signed tool")
			}
			result := withResult(req, history)
			result.ModelId = proto.String("B")
			if err := s.stream(t.Context(), result, send); err != nil {
				t.Fatal("continuation", err)
			}
			result.Messages = append(result.Messages, nativeText(ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_ASSISTANT, "done"), nativeText(ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_USER, "new turn"))
			if err := s.stream(t.Context(), result, send); err != nil {
				t.Fatal("next", err)
			}
			if f.count.Load() != 3 || f.grants[1]["locked"] != "A/primary" || f.grants[2]["selection"] != "B" {
				t.Fatal("wrong signed invocation scope")
			}
		})
	}
}
