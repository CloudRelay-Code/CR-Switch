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

func TestInferenceResolvesPickerVariantAndCanonicalWireID(t *testing.T) {
	for _, tc := range []struct {
		handshake, model, parameter string
		valid                       bool
	}{
		{"A:high", "A", "", true},
		{"A", "A:high", "", true},
		{"A", "A:high", "low", false},
		{"A:high", "A:low", "", false},
		{"A:high", "B", "", false},
		{"A", "A:unknown", "", false},
	} {
		t.Run(tc.handshake+"-"+tc.model+"-"+tc.parameter, func(t *testing.T) {
			s, f := testService(t, func(_ int, w http.ResponseWriter, r *http.Request) {
				body, _ := io.ReadAll(r.Body)
				if !bytes.Contains(body, []byte(`"reasoning_effort":"high"`)) || r.Header.Get("Authorization") != "Bearer synthetic-key-A" {
					t.Error("lost the advertised variant or selected channel")
				}
				nativeResponse(w)
			})
			first := nativeFirst(tc.handshake)
			if tc.parameter != "" {
				first.GetRunRequest().RequestedModel.Parameters = []*ai.InferenceModelParameterValue{{Id: "reasoning", Value: tc.parameter}}
			}
			req := nativeQuestion()
			req.ModelId = proto.String(tc.model)
			ends, err := runInferenceFrames(t, s, first, nativeInvoke("pick", req))
			if err != nil || len(ends) != 1 || (ends[0].Error == nil) != tc.valid || (f.count.Load() == 1) != tc.valid {
				t.Fatalf("wrong variant resolution: %v, %v", ends, err)
			}
		})
	}
}

func TestInferenceReconnectCannotReplayAnotherTransport(t *testing.T) {
	for _, tc := range []struct {
		name        string
		from, to    string
		interrupted bool
	}{
		{"outer ID", "bidi", "bidi", false},
		{"turn unit", "bidi", "bidi", false},
		{"incomplete turn", "bidi", "stream", true},
		{"nested invocation", "bidi", "stream", false},
		{"outer alias", "stream", "bidi", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s, f := testService(t, func(n int, w http.ResponseWriter, _ *http.Request) {
				if tc.interrupted && n == 1 {
					fmt.Fprint(w, "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n")
					return
				}
				nativeResponse(w)
			})
			call := func(transport, model, outer string) bool {
				req := nativeQuestion()
				req.ModelId = proto.String(model)
				req.ConversationId = proto.String("native-local")
				switch tc.name {
				case "turn unit", "incomplete turn":
					req.TurnUnitId = proto.String("unit")
				case "nested invocation":
					req.InvocationId = proto.String("inner")
				default:
					outer = "same"
					if transport == "stream" {
						req.InvocationId = proto.String(outer)
					}
				}
				if transport == "stream" {
					return s.stream(t.Context(), req, func(*ai.InferenceStreamResponse) error { return nil }) == nil
				}
				ends, err := runInferenceFrames(t, s, nativeFirst(model), nativeInvoke(outer, req))
				return err == nil && len(ends) == 1 && ends[0].Error == nil
			}
			if call(tc.from, "A", "first") == tc.interrupted {
				t.Fatal("first invocation did not reach its expected terminal")
			}
			if call(tc.to, "B", "retried") || f.count.Load() != 1 || len(f.grants) != 1 {
				t.Fatal("same request authorized a second time")
			}
		})
	}
}

func TestInferenceTurnReservationIsAtomicAndConversationScoped(t *testing.T) {
	started, release := make(chan struct{}), make(chan struct{})
	s, f := testService(t, func(n int, w http.ResponseWriter, _ *http.Request) {
		if n == 1 {
			close(started)
			<-release
		}
		nativeResponse(w)
	})
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	req := nativeQuestion()
	req.ConversationId = proto.String("native-local")
	req.ModelId = proto.String("A")
	req.TurnUnitId = proto.String("unit")
	done := make(chan error, 1)
	go func() { done <- s.stream(ctx, req, func(*ai.InferenceStreamResponse) error { return nil }) }()
	select {
	case <-started:
	case <-ctx.Done():
		close(release)
		t.Fatal("first call never reached upstream")
	}
	second := nativeQuestion()
	second.TurnUnitId = proto.String("unit")
	ends, err := runInferenceFrames(t, s, nativeFirst("B"), nativeInvoke("again", second))
	close(release)
	if first := <-done; first != nil || err != nil || len(ends) != 1 || ends[0].Error == nil || f.count.Load() != 1 {
		t.Fatalf("same turn ran concurrently: %v, %v", first, err)
	}
	first := nativeFirst("B")
	first.GetRunRequest().ConversationId = "other-window"
	ends, err = runInferenceFrames(t, s, first, nativeInvoke("again", second))
	if err != nil || len(ends) != 1 || ends[0].Error != nil || f.count.Load() != 2 {
		t.Fatal("independent conversation rejected")
	}
}

func TestInferenceWithoutPendingToolsCannotReopenCompletedGrant(t *testing.T) {
	s, f := testService(t, nil)
	ends, err := runInferenceFrames(t, s, nativeFirst("A"), nativeInvoke("one", nativeQuestion()), nativeInvoke("two", nativeQuestion()))
	if err != nil || len(ends) != 2 || ends[0].Error != nil || ends[1].Error == nil || f.count.Load() != 1 {
		t.Fatal("started another model call on a completed grant")
	}
}

func runInferenceFrames(t *testing.T, s *Service, frames ...*inferenceInput) ([]*ai.RunInferenceInvocationEnd, error) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	in := make(chan *inferenceInput, len(frames))
	for _, m := range frames {
		in <- m
	}
	close(in)
	var ends []*ai.RunInferenceInvocationEnd
	err := s.serveInference(ctx, in, func(m *inferenceOutput) error {
		if end := m.GetInvocationEnd(); end != nil {
			ends = append(ends, end)
		}
		return nil
	})
	return ends, err
}

func TestInferenceAuxiliaryInvocationsDoNotSpendOrPinTheTurn(t *testing.T) {
	for _, purpose := range []ai.RunInferenceInvocationPurpose{
		ai.RunInferenceInvocationPurpose_RUN_INFERENCE_INVOCATION_PURPOSE_PROMPT_CACHE_REFILL,
		ai.RunInferenceInvocationPurpose_RUN_INFERENCE_INVOCATION_PURPOSE_THINKING_NOTE,
		ai.RunInferenceInvocationPurpose_RUN_INFERENCE_INVOCATION_PURPOSE_CONTEXT_SUMMARIZATION,
	} {
		t.Run(purpose.String(), func(t *testing.T) {
			s, f := testService(t, nil)
			first := nativeFirst("auto")
			first.GetRunRequest().Prewarm = true
			other := nativeInvoke("auxiliary", nativeQuestion())
			other.GetInvokeModel().Purpose = purpose
			req := nativeQuestion()
			req.ModelId = proto.String("B")
			ends, err := runInferenceFrames(t, s, first, other, nativeInvoke("actual", req), nativeFinish())
			if err != nil || len(ends) != 2 || ends[0].Error == nil || ends[0].InvocationId != "auxiliary" || ends[1].Error != nil || ends[1].InvocationId != "actual" {
				t.Fatalf("lost invocation boundary: %v, %v", ends, err)
			}
			if f.count.Load() != 1 || len(f.grants) != 1 || f.grants[0]["selection"] != "B" {
				t.Fatal("auxiliary invocation spent credentials or changed selection")
			}
		})
	}
}

func TestInferenceUnsupportedRequestsDoNotReachProviders(t *testing.T) {
	for name, setup := range map[string]func(*ai.InferenceStreamRequest){
		"keepalive": func(r *ai.InferenceStreamRequest) {
			r.InferenceReason = ai.InferenceReason_INFERENCE_REASON_GROK_BOT_PROMPT_CACHE_KEEPALIVE.Enum()
		},
		"background": func(r *ai.InferenceStreamRequest) { r.AutomationConversationCall = proto.Bool(true) },
		"automation": func(r *ai.InferenceStreamRequest) { r.AutomationId = proto.String("job") },
		"child":      func(r *ai.InferenceStreamRequest) { r.SubagentType = proto.String("worker") },
		"delegated":  func(r *ai.InferenceStreamRequest) { r.ParentAgentToolCallId = proto.String("task") },
		"video": func(r *ai.InferenceStreamRequest) {
			r.InferenceReason = ai.InferenceReason_INFERENCE_REASON_GEMINI_VIDEO_SUBAGENT.Enum()
		},
	} {
		t.Run(name, func(t *testing.T) {
			s, f := testService(t, nil)
			req := nativeQuestion()
			req.ModelId = proto.String("A")
			setup(req)
			ends, err := runInferenceFrames(t, s, nativeFirst("A"), nativeInvoke("aux", req))
			if err != nil || len(ends) != 1 || ends[0].Error == nil {
				t.Errorf("expected a single rejected invocation: %v, %v", ends, err)
			}
			if err := s.stream(t.Context(), req, func(*ai.InferenceStreamResponse) error { return nil }); err == nil {
				t.Error("unsupported Stream invocation accepted")
			}
			if f.count.Load() != 0 || len(f.grants) != 0 {
				t.Fatal("unsupported request reached credentials")
			}
		})
	}
}

func TestInferenceSubagentHandshakeCannotAuthorize(t *testing.T) {
	for _, name := range []string{"subagent", "multitask"} {
		t.Run(name, func(t *testing.T) {
			s, f := testService(t, nil)
			first := nativeFirst("auto")
			if name == "subagent" {
				first.GetRunRequest().SubagentTypeName = proto.String("worker")
			} else {
				first.GetRunRequest().TurnAgentMode = proto.String("multitask")
			}
			if _, err := runInferenceFrames(t, s, first, nativeInvoke("other", nativeQuestion())); err == nil || f.count.Load() != 0 || len(f.grants) != 0 {
				t.Fatal("authorized a delegated task")
			}
		})
	}
}
