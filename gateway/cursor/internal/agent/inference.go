package agent

import (
	"context"
	"errors"
	"maps"
	"math"
	"strings"
	"time"

	"connectrpc.com/connect"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/externalapi"
	"github.com/google/uuid"
	"google.golang.org/protobuf/proto"
)

type inferenceInput = ai.RunInferenceClientMessage
type inferenceOutput = ai.RunInferenceServerMessage
type inferenceSender = func(*ai.InferenceStreamResponse) error

// A prewarmed connection can carry a real user turn later. Ignore auxiliary
// model work without reserving the turn or authorizing a provider.
func localInference(req *ai.InferenceStreamRequest) bool {
	return req.GetInferenceReason() == ai.InferenceReason_INFERENCE_REASON_UNSPECIFIED &&
		req.GetAutomationId() == "" && !req.GetAutomationConversationCall() &&
		req.GetParentAgentToolCallId() == "" && req.GetSubagentType() == ""
}

func (s *Service) ready(ctx context.Context, run *ai.RunInferenceRunRequest) (*inferenceOutput, error) {
	if run.GetSubagentTypeName() != "" || strings.EqualFold(run.GetAgentMode(), "multitask") || strings.EqualFold(run.GetTurnAgentMode(), "multitask") {
		return nil, errDenied
	}
	menu, err := s.menu(ctx)
	if err != nil {
		return nil, err
	}
	requested := run.GetRequestedModel()
	id, _, err := menu.choose(requested.GetModelId())
	if err != nil {
		return nil, err
	}
	effort, err := menu.effort(requested.GetModelId(), requested.GetParameters())
	if err != nil {
		return nil, err
	}
	label := "Auto"
	r := &ai.RunInferenceRunReady{ResolvedModel: &ai.InferenceRequestedModel{ModelId: id},
		AcceptsClientHeartbeat: true, AcceptsAbortedFinish: true,
		PromptModelMetadata: &ai.RunInferencePromptModelMetadata{PromptVersion: "latest",
			FeatureFlags: map[string]*ai.RunInferenceFlagValue{
				"dynamicToolProfile": {Value: &ai.RunInferenceFlagValue_StringValue{StringValue: "all-static"}},
			}}}
	for _, row := range menu.Rows {
		if row.ID != id {
			continue
		}
		label = row.Label
		if c := row.capability(); c != nil && c.ContextWindowTokens > 0 {
			r.PromptModelMetadata.AgentTokenLimit = proto.Int32(int32(c.ContextWindowTokens))
		}
	}
	r.RoutedModelDisplayName = proto.String(label)
	if effort != "" {
		r.PromptModelMetadata.ReasoningEffort = proto.String(effort)
		r.ResolvedModel.Parameters = []*ai.InferenceModelParameterValue{{Id: "reasoning", Value: effort}}
	}
	return &inferenceOutput{Message: &ai.RunInferenceServerMessage_RunReady{RunReady: r}}, nil
}

func part(id string, msg *ai.InferenceStreamResponse) *inferenceOutput {
	return &inferenceOutput{Message: &ai.RunInferenceServerMessage_InvocationResponse{
		InvocationResponse: &ai.RunInferenceInvocationResponse{InvocationId: id, Response: msg}}}
}

func inferenceEnd(id string, err error) *inferenceOutput {
	end := &ai.RunInferenceInvocationEnd{InvocationId: id}
	if err != nil {
		public := rpcError(err).(*connect.Error)
		end.Error = &ai.RunInferenceInvocationError{Code: int32(public.Code()), Message: public.Message()}
	}
	return &inferenceOutput{Message: &ai.RunInferenceServerMessage_InvocationEnd{InvocationEnd: end}}
}

func inferenceHeartbeat(seq uint64) *inferenceOutput {
	return &inferenceOutput{Message: &ai.RunInferenceServerMessage_Heartbeat{Heartbeat: &ai.RunInferenceHeartbeat{ClientSeqAcked: seq}}}
}

// The picker can send "channel:effort" and then echo RunReady's base ID.
// Preserve the full variant for strict menu validation. A concrete ID always
// wins over an empty or Auto field, and distinct picks must never be merged.
func mergeModelID(id, next string) (string, error) {
	switch {
	case next == "" || next == id:
		return id, nil
	case id == "" || id == "auto" || strings.HasPrefix(next, id+":"):
		return next, nil
	case next == "auto" || strings.HasPrefix(id, next+":"):
		return id, nil
	default:
		return "", errSelection
	}
}

func requestedModel(run *ai.RunInferenceRunRequest, req *ai.InferenceStreamRequest) (*ai.InferenceRequestedModel, error) {
	if run.GetConversationId() != "" && req.GetConversationId() != "" && run.GetConversationId() != req.GetConversationId() {
		return nil, errHistory
	}
	chosen := new(ai.InferenceRequestedModel)
	for _, p := range []*ai.InferenceRequestedModel{run.GetRequestedModel(), req.GetRequestedModel(), {ModelId: req.GetModelId()}} {
		if p.GetModelId() == "" {
			continue
		}
		id, err := mergeModelID(chosen.ModelId, p.GetModelId())
		if err != nil {
			return nil, err
		}
		chosen.ModelId = id
		chosen.Parameters = append(chosen.Parameters, p.GetParameters()...)
	}
	return chosen, nil
}

type invocation struct {
	id  string
	req *ai.InferenceStreamRequest
	ctx context.Context
}

// One worker serializes authorizations for the turn. The calling goroutine
// remains responsive to cancellation and is the only writer to the stream.
func (s *Service) serveInference(parent context.Context, in <-chan *inferenceInput, send func(*inferenceOutput) error) (result error) {
	defer func() { s.reportRejection(result) }()
	ctx, cancel := s.linked(parent)
	defer cancel()
	handshake := time.NewTimer(30 * time.Second)
	defer handshake.Stop()
	var first *inferenceInput
	select {
	case <-ctx.Done():
		return rpcError(ctx.Err())
	case <-handshake.C:
		return rpcError(context.DeadlineExceeded)
	case first = <-in:
	}
	run := first.GetRunRequest()
	if run == nil {
		return connect.NewError(connect.CodeInvalidArgument, errors.New("missing_handshake"))
	}
	setup, err := s.ready(ctx, run)
	if err != nil {
		return rpcError(err)
	}
	if err := send(setup); err != nil {
		return rpcError(err)
	}
	ack := first.AppendSeq
	active := map[string]context.CancelFunc{}
	completed := map[string]bool{}
	heartbeat := time.NewTicker(10 * time.Second)
	defer heartbeat.Stop()
	work := make(chan invocation, 16)
	output := make(chan *inferenceOutput)
	stopped := make(chan struct{})
	go func() {
		defer close(stopped)
		s.inferenceWorker(ctx, run, work, output)
	}()
	defer func() {
		cancel()
		<-stopped
	}()
	for in != nil || len(active) != 0 {
		select {
		case <-ctx.Done():
			return rpcError(ctx.Err())
		case <-heartbeat.C:
			if err := send(inferenceHeartbeat(ack)); err != nil {
				return rpcError(err)
			}
		case m := <-output:
			if end := m.GetInvocationEnd(); end != nil {
				active[end.InvocationId]()
				delete(active, end.InvocationId)
				completed[end.InvocationId] = true
			}
			if err := send(m); err != nil {
				return rpcError(err)
			}
		case msg, ok := <-in:
			if !ok {
				in = nil
				continue
			}
			if msg == nil {
				return rpcError(errHistory)
			}
			if msg.AppendSeq > 0 && msg.AppendSeq <= ack {
				continue
			}
			ack = max(ack, msg.AppendSeq)
			switch x := msg.Message.(type) {
			case *ai.RunInferenceClientMessage_FinishRun:
				if x.FinishRun.GetAborted() {
					return nil
				}
				in = nil
			case *ai.RunInferenceClientMessage_ClientHeartbeat:
				if err := send(inferenceHeartbeat(ack)); err != nil {
					return rpcError(err)
				}
			case *ai.RunInferenceClientMessage_CancelInvocation:
				if stop := active[x.CancelInvocation.GetInvocationId()]; stop != nil {
					stop()
				}
			case *ai.RunInferenceClientMessage_InvokeModel:
				c := x.InvokeModel
				id := c.GetInvocationId()
				if id == "" || len(id) > 512 {
					return connect.NewError(connect.CodeInvalidArgument, errors.New("invalid_invocation"))
				}
				if active[id] != nil || completed[id] {
					continue
				}
				if len(active) >= 16 || len(completed)+len(active) >= 4096 {
					return connect.NewError(connect.CodeResourceExhausted, errors.New("invocation_limit"))
				}
				if c.GetPurpose() != ai.RunInferenceInvocationPurpose_RUN_INFERENCE_INVOCATION_PURPOSE_UNSPECIFIED || !localInference(c.Request) {
					completed[id] = true
					if err := send(inferenceEnd(id, errDenied)); err != nil {
						return rpcError(err)
					}
					continue
				}
				if c.DeltaBase != nil || c.CompressedRequest != nil {
					return connect.NewError(connect.CodeUnimplemented, errors.New("full_request_required"))
				}
				callCtx, stop := context.WithCancel(ctx)
				active[id] = stop
				work <- invocation{id, c.Request, callCtx}
			case *ai.RunInferenceClientMessage_RunRequest, *ai.RunInferenceClientMessage_Resume:
				return rpcError(errHistory)
			}
		}
	}
	return nil
}

func (s *Service) inferenceWorker(ctx context.Context, run *ai.RunInferenceRunRequest, work <-chan invocation, out chan<- *inferenceOutput) {
	var g *grant
	defer func() {
		if g != nil {
			s.end(g)
		}
	}()
	failed := false
	conversation, unit := run.GetConversationId(), ""
	for {
		select {
		case <-ctx.Done():
			return
		case job := <-work:
			err := job.ctx.Err()
			if err == nil && (failed || len(job.req.GetMessages()) == 0 || g != nil && len(g.pending) == 0) {
				err = errHistory
			}
			if id := job.req.GetConversationId(); id != "" {
				if conversation != "" && conversation != id {
					err = errHistory
				}
				conversation = id
			}
			id := job.req.GetTurnUnitId()
			if unit != "" && id != "" && unit != id {
				err = errHistory
			}
			if err == nil {
				turn := requestKey{conversation, "", inferenceUnit}
				if unit == "" {
					unit, turn.id = id, id
				}
				s.mu.Lock()
				err = s.reserveLocked(turn, requestKey{conversation, job.id, inferenceCall}, requestKey{conversation, job.req.GetInvocationId(), inferenceCall})
				s.mu.Unlock()
			}
			if err == nil && g == nil {
				var requested *ai.InferenceRequestedModel
				requested, err = requestedModel(run, job.req)
				if err == nil {
					g, err = s.begin(job.ctx, requested)
				}
			}
			if err == nil {
				err = s.invokeInference(job.ctx, g, job.id, job.req, func(response *ai.InferenceStreamResponse) error {
					select {
					case out <- part(job.id, response):
						return nil
					case <-job.ctx.Done():
						return job.ctx.Err()
					}
				})
			}
			if job.ctx.Err() != nil {
				err = job.ctx.Err()
			}
			if err != nil {
				failed = true
			}
			select {
			case out <- inferenceEnd(job.id, err):
			case <-ctx.Done():
				return
			}
		}
	}
}

// Only the latest unresolved batch is a continuation. Earlier, already
// answered tool calls in the history must not pin a new user turn.
func results(req *ai.InferenceStreamRequest) (map[string]string, error) {
	var pending map[string]string
	var last map[string]string
	for _, m := range req.GetMessages() {
		switch m.GetRole() {
		case ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_TOOL:
			parts := m.GetToolContent().GetParts()
			if len(parts) == 0 {
				return nil, errHistory
			}
			for _, p := range parts {
				if p.GetProviderOptions().GetCursor().GetToolCallRefused() {
					return nil, errDenied
				}
				id := p.GetToolCallId()
				name := pending[id]
				if name == "" || p.GetToolName() != "" && name != p.GetToolName() {
					return nil, errHistory
				}
				if last == nil {
					last = map[string]string{}
				}
				last[id] = name
				delete(pending, id)
			}
		case ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_SYSTEM:
			continue
		default:
			if len(pending) != 0 {
				return nil, errHistory
			}
			last = nil
			if len(m.GetToolCalls()) != 0 {
				if m.GetRole() != ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_ASSISTANT {
					return nil, errHistory
				}
				pending = map[string]string{}
				for _, c := range m.ToolCalls {
					if c.GetToolCallId() == "" || c.GetToolName() == "" || pending[c.ToolCallId] != "" {
						return nil, errHistory
					}
					pending[c.ToolCallId] = c.ToolName
				}
			}
		}
	}
	if len(pending) != 0 {
		return nil, errHistory
	}
	return last, nil
}

func (s *Service) invokeInference(ctx context.Context, g *grant, id string, req *ai.InferenceStreamRequest, send inferenceSender) error {
	batch, err := results(req)
	if err != nil || !maps.Equal(batch, g.pending) {
		return errHistory
	}
	g.pending = nil
	if err := send(&ai.InferenceStreamResponse{Response: &ai.InferenceStreamResponse_InvocationId{InvocationId: &ai.InferenceInvocationIdInfo{InvocationId: id}}}); err != nil {
		return err
	}
	emitText := func(value string, final bool) error {
		return send(&ai.InferenceStreamResponse{Response: &ai.InferenceStreamResponse_TextPart{TextPart: &ai.InferenceTextStreamPart{Text: value, IsFinal: final}}})
	}
	emitThinking := func(value string, final bool) error {
		return send(&ai.InferenceStreamResponse{Response: &ai.InferenceStreamResponse_ThinkingPart{ThinkingPart: &ai.InferenceThinkingStreamPart{Text: value, IsFinal: final}}})
	}
	thinking := false
	d := &delta{emit: func(value string) error { return emitText(value, false) },
		think: func(value string) error { thinking = true; return emitThinking(value, false) }}
	calls, err := s.invoke(ctx, g, req, d)
	if err != nil {
		return err
	}
	if thinking {
		if err := emitThinking("", true); err != nil {
			return err
		}
	}
	if len(calls) > 0 {
		g.pending = make(map[string]string, len(calls))
	}
	for i, c := range calls {
		g.pending[c.ToolCallId] = c.ToolName
		p := &ai.InferenceToolCallStreamPart{ToolCallId: c.ToolCallId, ToolName: c.ToolName, Args: c.GetRawToolCallArgs(), ToolIndex: proto.Int32(int32(i)), IsComplete: true}
		if err := send(&ai.InferenceStreamResponse{Response: &ai.InferenceStreamResponse_ToolCallPart{ToolCallPart: p}}); err != nil {
			return err
		}
	}
	if err := sendUsage(g.turn.Usage(), send); err != nil {
		return err
	}
	message := &ai.InferenceResponseMessage{Id: uuid.NewString(), Role: ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_ASSISTANT, ToolCalls: calls}
	if d.text.Len() > 0 {
		message.Content = proto.String(d.text.String())
	}
	info := &ai.InferenceResponseInfo{Id: uuid.NewString(), CreatedAt: time.Now().UnixMilli(), Model: g.selection, Messages: []*ai.InferenceResponseMessage{message}}
	if err := send(&ai.InferenceStreamResponse{Response: &ai.InferenceStreamResponse_ResponseInfo{ResponseInfo: info}}); err != nil {
		return err
	}
	return emitText("", true)
}

func sendUsage(u externalapi.Usage, send inferenceSender) error {
	if u.InputTokens == nil && u.OutputTokens == nil && u.CacheReadTokens == nil && u.CacheWriteTokens == nil && u.ReasoningTokens == nil {
		return nil
	}
	count := func(values ...*int64) int32 {
		var n int64
		for _, v := range values {
			if v != nil {
				n = min(math.MaxInt32, n+min(*v, math.MaxInt32))
			}
		}
		return int32(n)
	}
	usage := &ai.InferenceUsageInfo{PromptTokens: count(u.InputTokens, u.CacheReadTokens, u.CacheWriteTokens), CompletionTokens: count(u.OutputTokens)}
	if u.InputTokens != nil && u.OutputTokens != nil {
		usage.TotalTokens = proto.Int32(count(u.InputTokens, u.CacheReadTokens, u.CacheWriteTokens, u.OutputTokens))
	}
	if err := send(&ai.InferenceStreamResponse{Response: &ai.InferenceStreamResponse_Usage{Usage: usage}}); err != nil {
		return err
	}
	extra := &ai.InferenceExtendedUsageInfo{InputTokens: count(u.InputTokens), OutputTokens: usage.CompletionTokens, CacheReadTokens: count(u.CacheReadTokens), CacheWriteTokens: count(u.CacheWriteTokens)}
	if u.InputTokens != nil {
		extra.ContextInputTokens = &usage.PromptTokens
	}
	if u.ReasoningTokens != nil {
		extra.ReasoningTokens = proto.Int32(count(u.ReasoningTokens))
	}
	return send(&ai.InferenceStreamResponse{Response: &ai.InferenceStreamResponse_ExtendedUsage{ExtendedUsage: extra}})
}
