package agent

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"testing"
	"time"

	"connectrpc.com/connect"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/av"
	"google.golang.org/protobuf/proto"
)

func TestClassicTool(t *testing.T) {
	call := &ai.InferenceToolCall{ToolName: "Write", ToolCallId: "w1",
		RawToolCallArgs: proto.String(`{"path":"answer.txt","contents":"written"}`)}
	x, err := openTool(7, call)
	if err != nil || x.Id != 7 || x.ExecId == "" || x.WriteArgs.GetToolCallId() != "w1" || !x.WriteArgs.ConfineToWorkspace {
		t.Fatal("bad write contract")
	}
	for _, args := range []string{`{"path":"answer.txt"}`, `{"path":"/outside","contents":"x"}`, `{"path":"../outside","contents":"x"}`, `{"path":"C:\\outside","contents":"x"}`, `{"path":"..\\outside","contents":"x"}`} {
		call.RawToolCallArgs = proto.String(args)
		if _, err := openTool(8, call); err == nil {
			t.Fatal("unsafe write accepted")
		}
	}
	call.ToolName = "Shell"
	call.RawToolCallArgs = proto.String(`{"path":"answer.txt"}`)
	if _, err := openTool(8, call); err == nil {
		t.Fatal("unexpected local tool")
	}
}

func classicRun(id string) *av.Client {
	return &av.Client{RunRequest: &av.Run{RunId: id, ConversationId: "session", RequestedModel: &av.Pick{ModelId: "A"},
		Action: &av.Action{UserMessageAction: &av.UserAction{UserMessage: &av.User{Text: "local question", Mode: av.AgentMode_AGENT_MODE_AGENT}}}}}
}

func TestClassicLimitsFileToolsToTheCurrentMode(t *testing.T) {
	// Wire numbers come from agent.v1.UserMessage.mode (4) and
	// ConversationStateStructure.mode (10) on the desktop.
	for _, tc := range []struct {
		name        string
		user, state byte
		write       bool
	}{
		{"agent", 1, 0, true},
		{"agent from state", 0, 1, true},
		{"ask overrides agent", 2, 1, false},
		{"plan", 3, 0, false},
		{"ask from state", 0, 2, false},
		{"unspecified", 0, 0, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s, f := testService(t, func(_ int, w http.ResponseWriter, r *http.Request) {
				body, _ := io.ReadAll(r.Body)
				if !bytes.Contains(body, []byte(`"name":"Read"`)) || bytes.Contains(body, []byte(`"name":"Write"`)) != tc.write {
					t.Error("wrong file tool list for mode")
				}
				nativeResponse(w)
			})
			req := classicRun("mode")
			run := req.RunRequest
			run.ConversationState = &av.State{}
			merge := proto.UnmarshalOptions{Merge: true}
			if merge.Unmarshal([]byte{0x20, tc.user}, run.Action.UserMessageAction.UserMessage) != nil ||
				merge.Unmarshal([]byte{0x50, tc.state}, run.ConversationState) != nil {
				t.Fatal("invalid mode fixture")
			}
			in := make(chan *av.Client, 1)
			in <- req
			close(in)
			if err := s.serveClassic(t.Context(), in, func(*av.Server) error { return nil }); err != nil || f.count.Load() != 1 {
				t.Fatalf("lost text call: %v", err)
			}
		})
	}
}

func TestClassicHonorsConcreteSelectionAcrossBothFields(t *testing.T) {
	for _, tc := range []struct{ pick, detail, want string }{
		{"auto", "B", "B"}, {"", "A", "A"}, {"A", "auto", "A"}, {"A:high", "A", "A"},
		{"auto", "removed", ""}, {"B", "removed", ""}, {"A", "B", ""}, {"A:high", "A:low", ""},
	} {
		t.Run(tc.pick+"-"+tc.detail, func(t *testing.T) {
			s, f := testService(t, nil)
			req := classicRun("choice")
			req.RunRequest.RequestedModel.ModelId = tc.pick
			req.RunRequest.ModelDetails = &av.Model{ModelId: tc.detail}
			in := make(chan *av.Client, 1)
			in <- req
			close(in)
			err := s.serveClassic(t.Context(), in, func(*av.Server) error { return nil })
			if tc.want == "" {
				if err == nil || f.count.Load() != 0 || len(f.grants) != 0 {
					t.Fatal("conflicting or stale selection authorized")
				}
			} else if err != nil || f.count.Load() != 1 || len(f.grants) != 1 || f.grants[0]["selection"] != tc.want {
				t.Fatalf("lost concrete model selection: %v", err)
			}
		})
	}
}

func TestClassicRejectsDelegatedTasksBeforeAuthorization(t *testing.T) {
	for _, delegated := range []bool{true, false} {
		s, f := testService(t, nil)
		req := classicRun("delegated")
		// AgentRunRequest.subagent_type_name (#11) or UserMessage.mode=MULTITASK.
		msg, data := proto.Message(req.RunRequest), []byte{0x5a, 3, 'a', 'u', 'x'}
		if !delegated {
			msg, data = req.RunRequest.Action.UserMessageAction.UserMessage, []byte{0x20, 7}
		}
		if err := (proto.UnmarshalOptions{Merge: true}).Unmarshal(data, msg); err != nil {
			t.Fatal(err)
		}
		in := make(chan *av.Client, 1)
		in <- req
		close(in)
		if err := s.serveClassic(t.Context(), in, func(*av.Server) error { return nil }); err == nil || len(f.grants) != 0 || f.count.Load() != 0 {
			t.Errorf("authorized delegated task (subagent=%t)", delegated)
		}
	}
}

func TestClassicReconnectRejectsReusedRunOrUserMessage(t *testing.T) {
	for _, tc := range []struct{ name, conversation, run, nextRun, message string }{
		{"absent conversation", "", "same", "same", ""},
		{"absent run", "chat", "", "", "msg"},
		{"new run ID", "chat", "one", "two", "msg"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s, f := testService(t, nil)
			call := func(id string) error {
				req := classicRun(id)
				req.RunRequest.ConversationId = tc.conversation
				if tc.message != "" {
					data := append([]byte{0x12, byte(len(tc.message))}, tc.message...) // UserMessage.message_id
					if err := (proto.UnmarshalOptions{Merge: true}).Unmarshal(data, req.RunRequest.Action.UserMessageAction.UserMessage); err != nil {
						t.Fatal(err)
					}
				}
				in := make(chan *av.Client, 1)
				in <- req
				close(in)
				return s.serveClassic(t.Context(), in, func(*av.Server) error { return nil })
			}
			if err := call(tc.run); err != nil {
				t.Fatal(err)
			}
			if call(tc.nextRun) == nil || f.count.Load() != 1 || len(f.grants) != 1 {
				t.Fatal("replayed legacy user action")
			}
		})
	}
}

func readResult(x *av.Exec) *av.Client {
	return &av.Client{ExecClientMessage: &av.ExecResult{Id: x.Id, ExecId: x.ExecId, ReadResult: &av.ReadResult{Success: &av.ReadOK{Path: "file.txt", Content: "SYNTHETIC-PRIVATE"}}}}
}
func TestClassicClientFileRoundTripAndHistory(t *testing.T) {
	s, f := testService(t, func(n int, w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		if !bytes.Contains(body, []byte(`"name":"Write"`)) || !bytes.Contains(body, []byte(`"name":"Read"`)) {
			t.Error("missing approved schemas")
		}
		if n <= 3 && r.Header.Get("Authorization") != "Bearer synthetic-key-A" {
			t.Error("different winner")
		}
		switch n {
		case 1:
			toolResponse(w, "Read")
		case 2:
			if !bytes.Contains(body, []byte("SYNTHETIC-PRIVATE")) {
				t.Error("read result missing")
			}
			fmt.Fprint(w, `data: {"choices":[{"delta":{"tool_calls":[{"id":"w1","function":{"name":"Write","arguments":"{\"path\":\"answer.txt\",\"contents\":\"written\"}"}}]},"finish_reason":"tool_calls"}]}

data: [DONE]

`)
		case 3:
			if !bytes.Contains(body, []byte(`"tool_call_id":"w1"`)) {
				t.Error("write result missing")
			}
			nativeResponse(w)
		case 4:
			if !bytes.Contains(body, []byte("one two")) || r.Header.Get("Authorization") != "Bearer synthetic-key-B" {
				t.Error("history or new turn model missing")
			}
			nativeResponse(w)
		default:
			t.Error("unexpected provider call")
		}
	})
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	in := make(chan *av.Client, 8)
	in <- &av.Client{PrewarmRequest: &av.Empty{}}
	in <- classicRun("first")
	var events []string
	send := func(msg *av.Server) error {
		u := msg.GetInteractionUpdate()
		switch {
		case u.GetHeartbeat() != nil:
			if f.count.Load() != 0 {
				t.Error("prewarm called provider")
			}
		case u.GetToolCallStarted() != nil:
			c := u.ToolCallStarted
			tool := new(av.Tool)
			if proto.Unmarshal(c.ToolCall, tool) != nil || c.CallId != tool.GetToolCallId() || c.ModelCallId == "" {
				t.Error("invalid tool card")
			}
			events = append(events, "start:"+c.CallId)
		case msg.GetExecServerMessage() != nil:
			x := msg.ExecServerMessage
			if x.ExecId == "" {
				t.Error("missing exec ID")
			}
			if x.ReadArgs != nil {
				events = append(events, "read")
				in <- readResult(x)
			} else {
				if !x.GetWriteArgs().GetConfineToWorkspace() || x.GetWriteArgs().GetFileText() != "written" {
					t.Error("unsafe write")
				}
				events = append(events, "write")
				in <- &av.Client{ExecClientMessage: &av.ExecResult{Id: x.Id, ExecId: x.ExecId, WriteResult: &av.WriteResult{Success: &av.Empty{}}}}
			}
		case u.GetToolCallCompleted() != nil:
			events = append(events, "done:"+u.ToolCallCompleted.CallId)
		case u.GetTurnEnded() != nil:
			events = append(events, "end")
		case u.GetTextDelta() != nil:
			events = append(events, "text")
		}
		return nil
	}
	if err := s.serveClassic(ctx, in, send); err != nil {
		t.Fatal(err)
	}
	if fmt.Sprint(events) != "[start:call_file read done:call_file start:w1 write done:w1 text text end]" {
		t.Fatal("tool event order", events)
	}
	next := classicRun("next")
	next.RunRequest.RequestedModel.ModelId = "B"
	in <- next
	if err := s.serveClassic(ctx, in, send); err != nil {
		t.Fatal(err)
	}
	if f.count.Load() != 4 || len(f.ended) != 2 || f.ended[0] == f.ended[1] {
		t.Fatal("turn boundaries")
	}
	for _, g := range f.grants {
		if g["protocol"] != "classic" {
			t.Fatal("classic call was authorized as another protocol")
		}
	}
	in <- next
	if err := s.serveClassic(ctx, in, send); err == nil || f.count.Load() != 4 {
		t.Fatal("replayed completed run")
	}
}

func TestClassicRejectsMismatchedOrDeniedResults(t *testing.T) {
	for _, mode := range []string{"wrong-id", "wrong-exec", "wrong-tool", "redacted", "empty", "denied", "cancel", "restart"} {
		t.Run(mode, func(t *testing.T) {
			s, f := testService(t, func(n int, w http.ResponseWriter, r *http.Request) {
				if n != 1 {
					t.Error("unauthorized continuation")
					return
				}
				toolResponse(w, "Read")
			})
			in := make(chan *av.Client, 3)
			req := classicRun("test")
			if mode == "restart" {
				req.RunRequest.ConversationState = &av.State{Turns: [][]byte{{1}}}
			}
			in <- req
			ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
			defer cancel()
			err := s.serveClassic(ctx, in, func(msg *av.Server) error {
				if x := msg.GetExecServerMessage(); x != nil {
					m := readResult(x)
					r := m.ExecClientMessage
					switch mode {
					case "wrong-id":
						r.Id++
					case "wrong-exec":
						r.ExecId += "stale"
					case "wrong-tool":
						r.ReadResult = nil
						r.WriteResult = &av.WriteResult{Success: &av.Empty{}}
					case "redacted":
						r.ReadResult.Success.Redacted = true
					case "empty":
						r.ReadResult.Success.Content = ""
					case "denied":
						r.ReadResult = &av.ReadResult{PermissionDenied: &av.Empty{}}
					case "cancel":
						m = &av.Client{ConversationAction: &av.Action{CancelAction: &av.Empty{}}}
					}
					in <- m
				}
				return nil
			})
			if err == nil || ctx.Err() != nil || f.count.Load() > 1 || mode == "restart" && f.count.Load() != 0 {
				t.Fatal("invalid client result was not refused")
			}
		})
	}
}

func TestTransportClassicBidi(t *testing.T) {
	s, f := testService(t, nil)
	ctx, server := localRPC(t, s, true)
	stream := connect.NewClient[av.Client, av.Server](server.Client(), server.URL+"/agent.v1.AgentService/Run").CallBidiStream(ctx)
	defer stream.CloseResponse()
	if err := stream.Send(classicRun("h2")); err != nil {
		t.Fatal(err)
	}
	if err := stream.CloseRequest(); err != nil {
		t.Fatal(err)
	}
	var ends int
	for {
		msg, err := stream.Receive()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			t.Fatal(err)
		}
		if msg.GetInteractionUpdate().GetTurnEnded() != nil {
			ends++
		}
	}
	if ends != 1 || f.count.Load() != 1 {
		t.Fatal("classic terminal count")
	}
}

func TestClassicNoFollowupAfterCompletionWriteFails(t *testing.T) {
	next := make(chan struct{}, 1)
	s, f := testService(t, func(n int, w http.ResponseWriter, r *http.Request) {
		if n == 1 {
			toolResponse(w, "Read")
			return
		}
		next <- struct{}{}
		nativeResponse(w)
	})
	in := make(chan *av.Client, 4)
	in <- classicRun("completion-fails")
	ctx, cancel := context.WithTimeout(t.Context(), 2*time.Second)
	defer cancel()
	err := s.serveClassic(ctx, in, func(msg *av.Server) error {
		if x := msg.GetExecServerMessage(); x != nil {
			in <- readResult(x)
		}
		if msg.GetInteractionUpdate().GetToolCallCompleted() != nil {
			select {
			case <-next:
				t.Error("tool follow-up raced ahead of delivery")
			case <-time.After(50 * time.Millisecond):
			}
			return io.ErrUnexpectedEOF
		}
		return nil
	})
	if err == nil || f.count.Load() != 1 {
		t.Fatal("request continued after client write failure")
	}
}
