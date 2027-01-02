package agent

import (
	"context"
	"encoding/json"
	"path/filepath"
	"strings"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/av"
	"github.com/google/uuid"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/structpb"
)

// This bridge only creates Cursor execution requests. There is deliberately
// no file executor, local path resolution, or command fallback.
func openTool(id uint32, c *ai.InferenceToolCall) (*av.Exec, error) {
	var args struct {
		Path     string  `json:"path"`
		Contents *string `json:"contents"`
	}
	if c.GetToolCallId() == "" || json.Unmarshal([]byte(c.GetRawToolCallArgs()), &args) != nil {
		return nil, errTool
	}
	path := strings.ReplaceAll(args.Path, `\`, "/")
	if !filepath.IsLocal(path) || strings.ContainsAny(path, ":\x00") || strings.TrimSpace(path) == "" || path == "." {
		return nil, errTool
	}
	x := &av.Exec{Id: id, ExecId: uuid.NewString()}
	switch c.GetToolName() {
	case "Read":
		x.ReadArgs = &av.Read{Path: args.Path, ToolCallId: c.ToolCallId}
	case "Write":
		if args.Contents == nil {
			return nil, errTool
		}
		x.WriteArgs = &av.Write{Path: args.Path, FileText: *args.Contents, ToolCallId: c.ToolCallId, ConfineToWorkspace: true}
	default:
		return nil, errTool
	}
	return x, nil
}

func fileTools(write bool) []*ai.InferenceAgentTool {
	var tools []*ai.InferenceAgentTool
	for _, name := range []string{"Read", "Write"} {
		if name == "Write" && !write {
			continue
		}
		fields := map[string]any{"path": map[string]any{"type": "string", "description": "Workspace-relative path"}}
		required := []any{"path"}
		if name == "Write" {
			fields["contents"] = map[string]any{"type": "string"}
			required = append(required, "contents")
		}
		schema, _ := structpb.NewStruct(map[string]any{"type": "object", "properties": fields, "required": required, "additionalProperties": false})
		tools = append(tools, &ai.InferenceAgentTool{Name: name, Parameters: schema})
	}
	return tools
}

func classicModel(run *av.Run) (*ai.InferenceRequestedModel, error) {
	id, err := mergeModelID(run.GetRequestedModel().GetModelId(), run.GetModelDetails().GetModelId())
	if err != nil {
		return nil, err
	}
	requested := &ai.InferenceRequestedModel{ModelId: id}
	for _, p := range run.GetRequestedModel().GetParameters() {
		requested.Parameters = append(requested.Parameters, &ai.InferenceModelParameterValue{Id: p.GetId(), Value: p.GetValue()})
	}
	return requested, nil
}

type conversation struct {
	gate       chan struct{}
	messages   []*ai.InferenceCoreMessage
	runs       int
	incomplete bool
	bytes      int
}

func (s *Service) conversation(run *av.Run) (*conversation, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	id := run.GetConversationId()
	messageID := run.GetAction().GetUserMessageAction().GetUserMessage().GetMessageId()
	if s.conversations == nil {
		s.conversations = map[string]*conversation{}
	}
	c := s.conversations[id]
	if c == nil && len(s.conversations) >= 128 || c != nil && c.runs >= 4096 {
		return nil, errHistory
	}
	if err := s.reserveLocked(requestKey{id, run.GetRunId(), classicRunID}, requestKey{id, messageID, classicMessageID}); err != nil {
		return nil, err
	}
	if c == nil {
		c = &conversation{gate: make(chan struct{}, 1)}
		if id != "" {
			s.conversations[id] = c
		}
	}
	c.runs++
	return c, nil
}

type classicSend = func(*av.Server) error

func update(u *av.Update) *av.Server { return &av.Server{InteractionUpdate: u} }

func (s *Service) serveClassic(parent context.Context, in <-chan *av.Client, send classicSend) (result error) {
	defer func() { s.reportRejection(result) }()
	ctx, cancel := s.linked(parent)
	defer cancel()
	deadline := time.NewTimer(30 * time.Second)
	defer deadline.Stop()
	var run *av.Run
	for run == nil {
		select {
		case <-ctx.Done():
			return rpcError(ctx.Err())
		case <-deadline.C:
			return rpcError(context.DeadlineExceeded)
		case m, ok := <-in:
			if !ok {
				return nil
			}
			if m.GetConversationAction().GetCancelAction() != nil || m.GetRunRequest().GetAction().GetCancelAction() != nil {
				return rpcError(context.Canceled)
			}
			if m.GetPrewarmRequest() != nil || m.GetClientHeartbeat() != nil {
				if err := send(update(&av.Update{Heartbeat: new(av.Empty)})); err != nil {
					return rpcError(err)
				}
				continue
			}
			run = m.GetRunRequest()
			if run == nil || run.GetAction().GetUserMessageAction().GetUserMessage().GetText() == "" {
				return rpcError(errHistory)
			}
		}
	}

	// While a model or a workspace permission prompt is pending, keep reading
	// cancellation on the same stream. A normal request EOF may still be
	// followed by text output; it can never satisfy a pending tool request.
	frames := make(chan *av.Server)
	delivered := make(chan struct{}, 1)
	var pending *av.Exec
	results := make(chan *av.ExecResult, 4)
	done := make(chan error, 1)
	go func() {
		done <- s.classicTurn(ctx, run, results, func(m *av.Server) error {
			select {
			case frames <- m:
			case <-ctx.Done():
				return ctx.Err()
			}
			select {
			case <-delivered:
				return nil
			case <-ctx.Done():
				return ctx.Err()
			}
		})
		close(done)
	}()
	defer func() { cancel(); <-done }()
	beat := time.NewTicker(10 * time.Second)
	defer beat.Stop()
	for {
		select {
		case <-ctx.Done():
			return rpcError(ctx.Err())
		case err := <-done:
			return rpcError(err)
		case <-beat.C:
			if err := send(update(&av.Update{Heartbeat: new(av.Empty)})); err != nil {
				return rpcError(err)
			}
		case m := <-frames:
			if err := send(m); err != nil {
				return rpcError(err)
			}
			if x := m.GetExecServerMessage(); x != nil {
				pending = x
			}
			delivered <- struct{}{}
		case m, ok := <-in:
			if !ok {
				in = nil
				close(results)
				continue
			}
			switch {
			case m.GetConversationAction().GetCancelAction() != nil || m.GetRunRequest().GetAction().GetCancelAction() != nil:
				return rpcError(context.Canceled)
			case m.GetExecClientMessage() != nil:
				result := m.ExecClientMessage
				if pending == nil || result.Id != pending.Id || result.ExecId != pending.ExecId {
					return rpcError(errTool)
				}
				pending = nil
				select {
				case results <- m.ExecClientMessage:
				default:
					return rpcError(errTool)
				}
			case m.GetClientHeartbeat() != nil:
			default:
				return rpcError(errHistory)
			}
		}
	}
}

func (s *Service) classicTurn(ctx context.Context, run *av.Run, results <-chan *av.ExecResult, send classicSend) error {
	mode := run.GetAction().GetUserMessageAction().GetUserMessage().GetMode()
	if mode == av.AgentMode_AGENT_MODE_UNSPECIFIED {
		mode = run.GetConversationState().GetMode()
	}
	if run.GetSubagentTypeName() != "" || mode == av.AgentMode_AGENT_MODE_MULTITASK {
		return errDenied
	}
	requested, err := classicModel(run)
	if err != nil {
		return err
	}
	c, err := s.conversation(run)
	if err != nil {
		return err
	}
	select {
	case c.gate <- struct{}{}:
		defer func() { <-c.gate }()
	case <-ctx.Done():
		return ctx.Err()
	}
	state := run.GetConversationState()
	if c.incomplete || len(state.GetPendingToolCalls()) > 0 || len(c.messages) == 0 && len(state.GetTurns()) > 0 {
		return errHistory
	}
	g, err := s.begin(ctx, requested)
	if err != nil {
		return err
	}
	g.protocol = "classic"
	defer s.end(g)
	user := &ai.InferenceCoreMessage{Role: ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_USER, Content: &ai.InferenceCoreMessage_Text{Text: run.Action.UserMessageAction.UserMessage.Text}}
	req := &ai.InferenceStreamRequest{Messages: append(c.messages, user), Tools: fileTools(mode == av.AgentMode_AGENT_MODE_AGENT)}
	var next uint32
	for {
		if proto.Size(req) > messageLimit {
			return errHistory
		}
		d := &delta{emit: func(value string) error { return send(update(&av.Update{TextDelta: &av.Text{Text: value}})) }}
		calls, err := s.invoke(ctx, g, req, d)
		if err != nil {
			return err
		}
		assistant := &ai.InferenceCoreMessage{Role: ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_ASSISTANT,
			Content: &ai.InferenceCoreMessage_Text{Text: d.text.String()}, ToolCalls: calls}
		req.Messages = append(req.Messages, assistant)
		if len(calls) == 0 {
			size := proto.Size(req)
			s.mu.Lock()
			if s.ctx.Err() != nil || size > messageLimit || s.historyBytes+size-c.bytes > 64<<20 {
				s.mu.Unlock()
				return errHistory
			}
			s.historyBytes += size - c.bytes
			c.bytes = size
			s.mu.Unlock()
			c.messages = req.Messages
			if err := send(update(&av.Update{TurnEnded: new(av.Empty)})); err != nil {
				return err
			}
			c.incomplete = false
			return nil
		}
		// Validate the complete batch before issuing any client work. Read and
		// Write are ordered, so a later write cannot overtake an earlier read.
		execs := make([]*av.Exec, len(calls))
		for i, call := range calls {
			next++
			execs[i], err = openTool(next, call)
			if err != nil {
				return err
			}
		}
		c.incomplete = true
		modelCall := uuid.NewString()
		batch := new(ai.InferenceToolResultContent)
		for i, x := range execs {
			output, err := execute(ctx, modelCall, x, calls[i], results, send)
			if err != nil {
				return err
			}
			batch.Parts = append(batch.Parts, &ai.InferenceToolResultPart{ToolCallId: calls[i].ToolCallId, ToolName: calls[i].ToolName, Result: structpb.NewStringValue(output)})
		}
		req.Messages = append(req.Messages, &ai.InferenceCoreMessage{Role: ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_TOOL,
			Content: &ai.InferenceCoreMessage_ToolContent{ToolContent: batch}})
	}
}

// Each execution is scoped to this run's private result channel, numeric id,
// random exec_id and tool type. The tool call ID is bound before dispatch.
func execute(ctx context.Context, modelCall string, x *av.Exec, call *ai.InferenceToolCall, results <-chan *av.ExecResult, send classicSend) (string, error) {
	tool := &av.Tool{ToolCallId: proto.String(call.ToolCallId)}
	body := new(av.ToolBody)
	if x.ReadArgs != nil {
		body.Args = &av.ToolArgs{Path: x.ReadArgs.Path}
		tool.ReadToolCall = body
	} else {
		body.Args = &av.ToolArgs{Path: x.WriteArgs.Path, StreamContent: &x.WriteArgs.FileText}
		tool.EditToolCall = body
	}
	card := func() (*av.Card, error) {
		data, err := proto.Marshal(tool)
		return &av.Card{CallId: call.ToolCallId, ModelCallId: modelCall, ToolCall: data}, err
	}
	start, err := card()
	if err != nil {
		return "", err
	}
	if err := send(update(&av.Update{ToolCallStarted: start})); err != nil {
		return "", err
	}
	if err := send(&av.Server{ExecServerMessage: x}); err != nil {
		return "", err
	}
	timer := time.NewTimer(5 * time.Minute)
	defer timer.Stop()
	var result *av.ExecResult
	select {
	case <-timer.C:
		return "", context.DeadlineExceeded
	case <-ctx.Done():
		return "", ctx.Err()
	case result = <-results:
	}
	if result == nil || result.Id != x.Id || result.ExecId != x.ExecId || (x.ReadArgs != nil) != (result.ReadResult != nil) || (x.WriteArgs != nil) != (result.WriteResult != nil) {
		return "", errTool
	}
	var content string
	status := new(av.ToolResult)
	if r := result.ReadResult; r != nil {
		if ok := r.Success; ok != nil && !ok.Redacted && r.Error == nil && r.Rejected == nil && r.PermissionDenied == nil {
			content = ok.Content
		}
		if content == "" {
			status.ReadError = new(av.Empty)
		}
	} else if w := result.WriteResult; w.Success != nil && w.PermissionDenied == nil && w.Error == nil && w.Rejected == nil {
		content = "success"
	} else {
		status.EditRejected = new(av.Empty)
	}
	if content != "" {
		status.Success = new(av.Empty)
	}
	body.Result, err = proto.Marshal(status)
	if err != nil {
		return "", err
	}
	done, err := card()
	if err != nil {
		return "", err
	}
	if err := send(update(&av.Update{ToolCallCompleted: done})); err != nil {
		return "", err
	}
	if content == "" {
		return "", errDenied
	}
	return content, nil
}
