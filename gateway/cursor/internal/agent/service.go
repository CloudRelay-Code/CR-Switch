package agent

import (
	"context"
	"encoding/json"
	"errors"
	"slices"
	"sync"

	"connectrpc.com/connect"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/externalapi"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/modelcontext"
)

// Service is owned by one launch. It never uses the published gateway's
// credentials, health state, session affinity, or observation store.
type Service struct {
	ask           Ask
	emit          func(string, any) error
	handler       *externalapi.Handler
	ctx           context.Context
	cancel        context.CancelFunc
	mu            sync.Mutex
	inflight      sync.WaitGroup
	streams       map[*grant]*streamState
	seenRequests  map[requestKey]bool
	conversations map[string]*conversation
	uploads       map[string]*upload
	finished      map[string]bool
	bufferedBytes int
	historyBytes  int
}

func newService(ask Ask, emit func(string, any) error) *Service {
	ctx, cancel := context.WithCancel(context.Background())
	s := &Service{ask: ask, emit: emit, ctx: ctx, cancel: cancel, streams: map[*grant]*streamState{}}
	s.handler = externalapi.NewHandler(nil, s.observe)
	return s
}

func (s *Service) Close() {
	s.cancel()
	s.mu.Lock()
	clear(s.conversations)
	s.historyBytes = 0
	clear(s.seenRequests)
	for id, u := range s.uploads {
		s.dropUpload(id, u)
	}
	clear(s.finished)
	for g, state := range s.streams {
		if state.timer != nil {
			state.timer.Stop()
		}
		delete(s.streams, g)
	}
	s.mu.Unlock()
	// The supervisor drains observations up to the stopped frame. A canceled
	// provider call can still be serializing its final usage at this point.
	s.inflight.Wait()
}

func (s *Service) linked(parent context.Context) (context.Context, context.CancelFunc) {
	ctx, cancel := context.WithCancel(parent)
	stop := context.AfterFunc(s.ctx, cancel)
	return ctx, func() { stop(); cancel() }
}

func codeOrNil(code string) any {
	switch code {
	case "":
		return nil
	case "upstream_auth", "upstream_quota", "upstream_rate_limit", "upstream_unavailable", "upstream_rejected",
		"invalid_stream", "no_eligible_slot", "stream_interrupted", "canceled", "upstream_timeout",
		"invalid_upstream", "invalid_request", "invalid_upstream_response", "client_write_failed", "grant_denied":
		return code
	default:
		return "unknown"
	}
}

func (s *Service) observe(record externalapi.Observation) {
	attempts := make([]map[string]any, 0, len(record.Attempts))
	for _, a := range record.Attempts {
		attempts = append(attempts, map[string]any{
			"channelId": a.ProviderID, "slotId": a.SlotID, "result": a.Result, "durationMs": a.DurationMS,
			"errorCode": codeOrNil(a.ErrorCode), "inputTokens": a.Usage.InputTokens, "outputTokens": a.Usage.OutputTokens,
		})
	}
	if s.emit("observation", map[string]any{
		"turn": record.SessionHash, "requestId": record.RequestID, "atMs": record.TimestampUnixMS,
		"result": record.Result, "errorCode": codeOrNil(record.ErrorCode), "attempts": attempts,
	}) != nil {
		// Without a reliable binding in the parent a follow-up cannot proceed.
		s.cancel()
	}
}

func (s *Service) menu(ctx context.Context) (Menu, error) {
	var m Menu
	if s.ctx.Err() != nil || s.ask(ctx, "catalog", struct{}{}, &m) != nil || m.Revision <= 0 || len(m.Rows) == 0 {
		return Menu{}, errSelection
	}
	seen := map[string]bool{"": true, "auto": true, "native": true}
	for _, r := range m.Rows {
		if seen[r.ID] {
			return Menu{}, errSelection
		}
		seen[r.ID] = true
	}
	return m, nil
}

var errDenied = errors.New("grant_denied")

type grant struct {
	turn        *externalapi.Turn
	protocol    string
	revision    int64
	selection   string
	ids         []string
	effort      string
	pending     map[string]string
	used        map[string]bool
	signed      map[string]signedPart
	signedBytes int
}

func (s *Service) newGrant(m Menu, requested string) (*grant, error) {
	selection, ids, err := m.choose(requested)
	if err != nil || m.Revision <= 0 {
		return nil, errSelection
	}
	return &grant{turn: externalapi.NewTurn(s.handler, selection), revision: m.Revision, selection: selection, ids: ids, used: map[string]bool{}, signed: map[string]signedPart{}}, nil
}

func (s *Service) begin(ctx context.Context, requested *ai.InferenceRequestedModel) (*grant, error) {
	m, err := s.menu(ctx)
	if err != nil {
		return nil, err
	}
	effort, err := m.effort(requested.GetModelId(), requested.GetParameters())
	if err != nil {
		return nil, err
	}
	g, err := s.newGrant(m, requested.GetModelId())
	if err != nil {
		return nil, err
	}
	g.effort = effort
	g.protocol = "inference"
	return g, nil
}

func (s *Service) end(g *grant) {
	turn, _ := g.turn.Scope()
	if s.emit("endTurn", map[string]string{"turn": turn}) != nil {
		s.cancel()
	}
}

// A fresh snapshot is scoped to exactly one Invoke. Once the first output
// binds a slot, the parent sends back only that slot, even after a menu edit.
func (g *grant) snapshot(ctx context.Context, ask Ask) (config.Snapshot, error) {
	turn, locked := g.turn.Scope()
	request := map[string]any{"turn": turn, "protocol": g.protocol, "revision": g.revision, "selection": g.selection, "channelIds": g.ids, "locked": locked}
	var snap config.Snapshot
	if ctx.Err() != nil || ask(ctx, "authorize", request, &snap) != nil || snap.Revision != g.revision || len(snap.Routes) == 0 {
		return config.Snapshot{}, errDenied
	}
	if locked != "" {
		candidates := config.Candidates(snap, "agent", "chat")
		if len(candidates) != 1 || candidates[0].ID() != locked || !slices.Contains(g.ids, candidates[0].Route.ID) {
			return config.Snapshot{}, errDenied
		}
	} else {
		if len(snap.Routes) != len(g.ids) {
			return config.Snapshot{}, errDenied
		}
		for i, r := range snap.Routes {
			if !r.Enabled || r.ID != g.ids[i] || r.Model != "agent" || len(r.Slots) == 0 {
				return config.Snapshot{}, errDenied
			}
		}
	}
	return snap, nil
}

func (s *Service) invoke(ctx context.Context, g *grant, req *ai.InferenceStreamRequest, d *delta) ([]*ai.InferenceToolCall, error) {
	s.mu.Lock()
	if s.ctx.Err() != nil {
		s.mu.Unlock()
		return nil, context.Canceled
	}
	s.inflight.Add(1)
	s.mu.Unlock()
	defer s.inflight.Done()
	snap, err := g.snapshot(ctx, s.ask)
	if err != nil {
		return nil, err
	}
	provider := ""
	if _, locked := g.turn.Scope(); locked != "" {
		provider = snap.Routes[0].Group()
	}
	body, err := buildChatBody(req, provider, g.signed)
	if err != nil {
		return nil, err
	}
	if g.effort != "" {
		body["reasoning_effort"], _ = json.Marshal(g.effort)
	}
	// The body is shared by all eligible candidates, so choose the smallest
	// known output ceiling. Never expand an explicit smaller client request.
	if limit := req.GetModelConfig().GetMaxTokens(); limit > 0 {
		for _, r := range snap.Routes {
			if maxOut := modelcontext.MaxOutputTokens(r.UpstreamModel); maxOut > 0 {
				limit = min(limit, int32(maxOut))
			}
		}
		body["max_tokens"], _ = json.Marshal(limit)
	}
	d.allowed = make(map[string]bool, len(req.Tools))
	for _, tool := range req.Tools {
		d.allowed[tool.Name] = true
	}
	var calls []*ai.InferenceToolCall
	denied := false
	stream := externalapi.Invocation{
		Send: d.push,
		Confirm: func(turn, candidate string) bool {
			var ok bool
			request := map[string]string{"turn": turn, "candidate": candidate}
			denied = s.ctx.Err() != nil || s.ask(ctx, "confirm", request, &ok) != nil || !ok
			return !denied
		},
		Finish: func() error {
			var err error
			calls, err = g.finish(d)
			return err
		},
	}
	if err := g.turn.Invoke(ctx, snap, body, stream); err != nil {
		if denied && ctx.Err() == nil {
			return nil, errDenied
		}
		return nil, err
	}
	if ctx.Err() != nil || s.ctx.Err() != nil {
		return nil, context.Canceled
	}
	return calls, nil
}

func (g *grant) finish(d *delta) ([]*ai.InferenceToolCall, error) {
	calls, err := d.finish()
	if err != nil {
		return nil, err
	}
	if d.text.Len() == 0 && len(calls) == 0 {
		return nil, errors.New("empty_response")
	}
	for _, call := range calls {
		if g.used[call.ToolCallId] || len(g.used) >= 4096 {
			return nil, errTool
		}
		g.used[call.ToolCallId] = true
	}
	if err := g.rememberSigned(calls, &d.replay); err != nil {
		return nil, err
	}
	return calls, nil
}

// An editor can retain a model from an earlier catalog or a conversation
// from another launch. Neither rejection produces a provider observation.
// Report only the category, never a client model ID or request content.
func (s *Service) reportRejection(err error) {
	var reason string
	switch {
	case errors.Is(err, errSelection):
		reason = "selection"
	case errors.Is(err, errHistory):
		reason = "history"
	default:
		return
	}
	if s.emit != nil {
		_ = s.emit("rejected", map[string]string{"reason": reason})
	}
}

// Never pass provider payloads, validation details, or transport errors to the
// client. All messages returned here are fixed local identifiers.
func rpcError(err error) error {
	if err == nil {
		return nil
	}
	code, reason := connect.CodeUnavailable, errors.New("provider_error")
	switch {
	case errors.Is(err, context.Canceled):
		code, reason = connect.CodeCanceled, errors.New("canceled")
	case errors.Is(err, context.DeadlineExceeded):
		code, reason = connect.CodeDeadlineExceeded, errors.New("timeout")
	case errors.Is(err, errDenied):
		code, reason = connect.CodePermissionDenied, errDenied
	case errors.Is(err, errHistory):
		code, reason = connect.CodeFailedPrecondition, errHistory
	case errors.Is(err, errTool):
		code, reason = connect.CodeInvalidArgument, errTool
	case errors.Is(err, errSelection):
		code, reason = connect.CodeFailedPrecondition, errSelection
	}
	return connect.NewError(code, reason)
}
