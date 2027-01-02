package agent

import (
	"bytes"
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
	"time"

	"connectrpc.com/connect"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
	"google.golang.org/protobuf/proto"
)

// A real local HTTP provider, with the Rust pipe boundary substituted.
// Only fixed, synthetic credentials are used in these fixtures.
type pipeFixture struct {
	menu         Menu
	grants       []map[string]any
	observations []map[string]any
	ended        []string
	mu           sync.Mutex
	count        atomic.Int32
	protocol     string
}

func testService(t *testing.T, serve func(int, http.ResponseWriter, *http.Request)) (*Service, *pipeFixture) {
	t.Helper()
	f := &pipeFixture{menu: Menu{Revision: 1, Control: "native", Rows: []Item{
		{ID: "A", Label: "North", Auto: true, Model: "claude-opus-5.5"}, {ID: "B", Label: "South", Auto: true, Model: "second"},
	}}, protocol: "chat"}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		n := int(f.count.Add(1))
		if serve != nil {
			serve(n, w, r)
		} else {
			nativeResponse(w)
		}
	}))
	t.Cleanup(server.Close)
	ask := func(ctx context.Context, kind string, data any, out any) error {
		f.mu.Lock()
		defer f.mu.Unlock()
		switch kind {
		case "catalog":
			*out.(*Menu) = f.menu
		case "confirm":
			*out.(*bool) = true
		case "authorize":
			g := data.(map[string]any)
			f.grants = append(f.grants, g)
			s := config.Snapshot{Revision: g["revision"].(int64), Policy: routing.DefaultPolicy()}
			s.Policy.Enabled = true
			s.Policy.MaxFailoverAttempts = 5
			for _, id := range g["channelIds"].([]string) {
				if locked := g["locked"].(string); locked != "" && locked != id+"/primary" {
					continue
				}
				s.Routes = append(s.Routes, config.Route{ID: id, Model: "agent", Protocol: f.protocol, BaseURL: server.URL + "/v1",
					UpstreamModel: "claude-opus-5.5", Enabled: true, Slots: []config.Slot{{ID: "primary", Key: "synthetic-key-" + id}},
					Metrics: &routing.CandidateInput{Available: true, Capabilities: []string{"tools", "thinking", "vision"}}})
			}
			*out.(*config.Snapshot) = s
		default:
			t.Errorf("unexpected pipe question %q", kind)
		}
		return ctx.Err()
	}
	emit := func(kind string, data any) error {
		f.mu.Lock()
		defer f.mu.Unlock()
		encoded, err := json.Marshal(data)
		if err != nil {
			return err
		}
		if bytes.Contains(encoded, []byte("synthetic-key")) || bytes.Contains(encoded, []byte("SYNTHETIC-PRIVATE")) {
			t.Error("sensitive pipe record")
		}
		var fields map[string]any
		if err := json.Unmarshal(encoded, &fields); err != nil {
			return err
		}
		switch kind {
		case "endTurn":
			f.ended = append(f.ended, fields["turn"].(string))
		case "observation":
			f.observations = append(f.observations, fields)
		case "rejected":
			if len(fields) != 1 || fields["reason"] != "selection" && fields["reason"] != "history" {
				t.Error("unexpected rejection data")
			}
		default:
			t.Errorf("unexpected event %q", kind)
		}
		return nil
	}
	s := newService(ask, emit)
	t.Cleanup(s.Close)
	return s, f
}

func TestRejectedSelectionIsReportedBeforeAnyModelCall(t *testing.T) {
	s, f := testService(t, func(int, http.ResponseWriter, *http.Request) {
		t.Error("stale model was forwarded")
	})
	var events []string
	s.emit = func(kind string, data any) error {
		b, err := json.Marshal(data)
		events = append(events, kind+" "+string(b))
		return err
	}
	in := make(chan *ai.RunInferenceClientMessage, 1)
	in <- nativeFirst("model-from-another-session")
	close(in)
	err := s.serveInference(t.Context(), in, func(*inferenceOutput) error { return nil })
	if err == nil || f.count.Load() != 0 || len(events) != 1 || events[0] != `rejected {"reason":"selection"}` {
		t.Fatalf("bad rejection: %v, %v", err, events)
	}
}

func nativeFirst(model string) *ai.RunInferenceClientMessage {
	return &ai.RunInferenceClientMessage{Message: &ai.RunInferenceClientMessage_RunRequest{RunRequest: &ai.RunInferenceRunRequest{
		ConversationId: "native-local", AgentMode: proto.String("agent"),
		RequestedModel: &ai.InferenceRequestedModel{ModelId: model},
	}}}
}
func nativeInvoke(id string, req *ai.InferenceStreamRequest) *ai.RunInferenceClientMessage {
	return &ai.RunInferenceClientMessage{Message: &ai.RunInferenceClientMessage_InvokeModel{InvokeModel: &ai.RunInferenceInvokeModel{InvocationId: id, Request: req}}}
}
func nativeFinish() *ai.RunInferenceClientMessage {
	return &ai.RunInferenceClientMessage{Message: &ai.RunInferenceClientMessage_FinishRun{FinishRun: &ai.RunInferenceFinishRun{TurnCompleted: proto.Bool(true)}}}
}
func nativeText(role ai.InferenceMessageRole, text string) *ai.InferenceCoreMessage {
	return &ai.InferenceCoreMessage{Role: role, Content: &ai.InferenceCoreMessage_Text{Text: text}}
}
func nativeQuestion() *ai.InferenceStreamRequest {
	return &ai.InferenceStreamRequest{Messages: []*ai.InferenceCoreMessage{
		nativeText(ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_SYSTEM, "local"),
		nativeText(ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_USER, "read"),
	}}
}
func nativeResponse(w http.ResponseWriter) {
	fmt.Fprint(w, `data: {"choices":[{"index":0,"delta":{"reasoning_content":"SYNTHETIC-PRIVATE"}}]}

data: {"choices":[{"index":0,"delta":{"content":"one "},"finish_reason":null}]}

data: {"choices":[{"index":0,"delta":{"content":"two"},"finish_reason":"stop"}],"usage":{"prompt_tokens":91,"completion_tokens":7,"total_tokens":98}}

data: [DONE]

`)
}
func toolResponse(w http.ResponseWriter, name string) {
	fmt.Fprintf(w, `data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_file","type":"function","function":{"name":"%s","arguments":"{\"pa"}}]}}]}

data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"th\":\"file.txt\"}"}}]},"finish_reason":"tool_calls"}]}

data: [DONE]

`, name)
}

func withResult(req *ai.InferenceStreamRequest, assistant *ai.InferenceResponseMessage) *ai.InferenceStreamRequest {
	next := proto.Clone(req).(*ai.InferenceStreamRequest)
	next.Messages = append(next.Messages, &ai.InferenceCoreMessage{Role: assistant.Role, ToolCalls: assistant.ToolCalls}, toolResult("call_file", "ReadFile", "SYNTHETIC-PRIVATE"))
	return next
}

func TestInferencePinnedToolContinuationAndObservation(t *testing.T) {
	s, f := testService(t, func(n int, w http.ResponseWriter, r *http.Request) {
		payload, _ := io.ReadAll(r.Body)
		if r.Header.Get("Authorization") != "Bearer synthetic-key-A" || !bytes.Contains(payload, []byte("ReadFile")) || !bytes.Contains(payload, []byte(`"max_tokens":128000`)) {
			t.Error("unexpected provider mapping")
		}
		if n == 1 {
			toolResponse(w, "ReadFile")
			return
		}
		if !bytes.Contains(payload, []byte("SYNTHETIC-PRIVATE")) || !bytes.Contains(payload, []byte("call_file")) {
			t.Error("lost result")
		}
		nativeResponse(w)
	})
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	in := make(chan *ai.RunInferenceClientMessage, 6)
	in <- nativeFirst("auto")
	in <- &ai.RunInferenceClientMessage{AppendSeq: 2, Message: &ai.RunInferenceClientMessage_ClientHeartbeat{ClientHeartbeat: &ai.RunInferenceClientHeartbeat{}}}
	req := nativeQuestion()
	req.Tools = []*ai.InferenceAgentTool{{Name: "ReadFile"}}
	req.ModelConfig = &ai.InferenceModelConfig{MaxTokens: proto.Int32(900000)}
	var ready, beat bool
	var history *ai.InferenceResponseMessage
	var text, think strings.Builder
	var tools, final, ends int
	var tokens int32
	err := s.serveInference(ctx, in, func(msg *ai.RunInferenceServerMessage) error {
		if r := msg.GetRunReady(); r != nil {
			ready = r.GetResolvedModel().GetModelId() == "auto" && f.count.Load() == 0
		}
		if h := msg.GetHeartbeat(); h != nil {
			beat = h.ClientSeqAcked == 2 && f.count.Load() == 0
			in <- nativeInvoke("first", req)
			in <- nativeInvoke("first", req)
		}
		p := msg.GetInvocationResponse().GetResponse()
		if tool := p.GetToolCallPart(); tool != nil {
			if !tool.GetIsComplete() || tool.GetToolCallId() != "call_file" || !json.Valid([]byte(tool.Args)) {
				t.Error("incomplete tool")
			}
			tools++
		}
		if info := p.GetResponseInfo(); info != nil && len(info.Messages) == 1 {
			history = info.Messages[0]
		}
		if x := p.GetTextPart(); x != nil {
			if x.IsFinal {
				final++
				if x.Text != "" {
					t.Error("combined final text")
				}
			}
			text.WriteString(x.Text)
		}
		if x := p.GetThinkingPart(); x != nil {
			think.WriteString(x.Text)
		}
		if x := p.GetUsage(); x != nil {
			tokens = x.GetTotalTokens()
		}
		if end := msg.GetInvocationEnd(); end != nil {
			if end.Error != nil {
				return fmt.Errorf("failed invocation %s: %v", end.InvocationId, end.Error)
			}
			ends++
			if end.InvocationId == "first" {
				if len(history.GetToolCalls()) != 1 {
					return fmt.Errorf("missing tool history")
				}
				next := withResult(req, history)
				next.ModelId = proto.String("B")
				f.mu.Lock()
				f.menu.Control = "B"
				f.menu.Revision++
				f.mu.Unlock()
				in <- nativeInvoke("second", next)
			} else {
				in <- nativeFinish()
			}
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	if !ready || !beat || tools != 1 || final != 2 || ends != 2 || text.String() != "one two" || history.GetContent() != "one two" || think.String() != "SYNTHETIC-PRIVATE" || tokens != 98 {
		t.Fatalf("incomplete stream ready=%v beat=%v tools=%d final=%d ends=%d tokens=%d", ready, beat, tools, final, ends, tokens)
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if len(f.grants) != 2 || len(f.ended) != 1 || f.count.Load() != 2 || f.grants[0]["turn"] != f.grants[1]["turn"] || f.grants[1]["locked"] != "A/primary" || f.grants[1]["revision"] != int64(1) || f.ended[0] != f.grants[0]["turn"] {
		t.Fatal("turn scope mismatch")
	}
	if len(f.observations) != 2 || f.observations[1]["turn"] != f.ended[0] || len(f.observations[1]) != 6 {
		t.Fatal("unexpected observation")
	}
	attempt := f.observations[1]["attempts"].([]any)[0].(map[string]any)
	if len(attempt) != 7 || attempt["inputTokens"] != float64(91) || attempt["outputTokens"] != float64(7) || attempt["channelId"] != "A" || attempt["errorCode"] != nil {
		t.Fatal("unexpected attempt")
	}
}

func TestInferenceCancelAndDuplicateSuppression(t *testing.T) {
	in := make(chan *ai.RunInferenceClientMessage, 8)
	stopped := make(chan struct{})
	s, f := testService(t, func(n int, w http.ResponseWriter, r *http.Request) {
		if n != 1 {
			t.Error("canceled invocation retried")
			return
		}
		io.Copy(io.Discard, r.Body)
		in <- nativeInvoke("stop", nativeQuestion())
		in <- &ai.RunInferenceClientMessage{Message: &ai.RunInferenceClientMessage_CancelInvocation{CancelInvocation: &ai.RunInferenceCancelInvocation{InvocationId: "stop"}}}
		select {
		case <-r.Context().Done():
			close(stopped)
		case <-time.After(3 * time.Second):
			t.Error("provider was not canceled")
		}
	})
	run := nativeFirst("auto")
	run.GetRunRequest().Prewarm = true
	in <- run
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	ends := 0
	err := s.serveInference(ctx, in, func(m *ai.RunInferenceServerMessage) error {
		if m.GetRunReady() != nil {
			if f.count.Load() != 0 {
				t.Error("paid warmup")
			}
			in <- nativeInvoke("stop", nativeQuestion())
		}
		if end := m.GetInvocationEnd(); end != nil {
			if end.GetError().GetCode() != int32(connect.CodeCanceled) {
				t.Error("wrong terminal status")
			}
			ends++
			in <- nativeInvoke("stop", nativeQuestion())
			in <- nativeFinish()
		}
		return nil
	})
	if err != nil || ends != 1 || f.count.Load() != 1 {
		t.Fatalf("cancellation failed: %v", err)
	}
	select {
	case <-stopped:
	case <-ctx.Done():
		t.Fatal("provider remained active")
	}
}

func TestStreamToolResultNeedsExactPendingTurn(t *testing.T) {
	for _, stable := range []bool{true, false} {
		t.Run(fmt.Sprint(stable), func(t *testing.T) {
			s, f := testService(t, func(n int, w http.ResponseWriter, r *http.Request) {
				if n == 1 {
					toolResponse(w, "ReadFile")
					return
				}
				if n == 2 && r.Header.Get("Authorization") != "Bearer synthetic-key-A" {
					t.Error("cross-card tool replay")
				}
				nativeResponse(w)
			})
			req := nativeQuestion()
			req.Tools = []*ai.InferenceAgentTool{{Name: "ReadFile"}}
			req.ModelId = proto.String("A")
			req.ConversationId = proto.String("conversation")
			if stable {
				req.TurnUnitId = proto.String("unit")
			}
			var history *ai.InferenceResponseMessage
			send := func(p *ai.InferenceStreamResponse) error {
				if info := p.GetResponseInfo(); info != nil {
					history = info.Messages[0]
				}
				return nil
			}
			if err := s.stream(t.Context(), req, send); err != nil {
				t.Fatal(err)
			}
			result := withResult(req, history)
			result.ModelId = proto.String("B")
			wrong := proto.Clone(result).(*ai.InferenceStreamRequest)
			wrong.ConversationId = proto.String("elsewhere")
			if err := s.stream(t.Context(), wrong, send); err == nil {
				t.Fatal("accepted a different conversation")
			}
			if err := s.stream(t.Context(), result, send); err != nil {
				t.Fatal(err)
			}
			if err := s.stream(t.Context(), result, send); err == nil {
				t.Fatal("replayed a tool result")
			}
			if f.count.Load() != 2 {
				t.Fatal("unexpected extra calls")
			}
			result.Messages = append(result.Messages, nativeText(ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_ASSISTANT, "answer"), nativeText(ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_USER, "new turn"))
			result.TurnUnitId = proto.String("new")
			if err := s.stream(t.Context(), result, send); err != nil {
				t.Fatal("closed history failed", err)
			}
			if f.count.Load() != 3 || f.grants[2]["selection"] != "B" {
				t.Fatal("new turn pinned to old tool")
			}
		})
	}
}
