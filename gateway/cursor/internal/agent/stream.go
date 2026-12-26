package agent

import (
	"context"
	"maps"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/google/uuid"
)

// Stream uses independent requests for each tool continuation. Track only the
// pending batch and routing scope. No messages or credential snapshot survive.
type streamState struct {
	conversation, unit string
	active             bool
	timer              *time.Timer
}

func (s *Service) stream(parent context.Context, req *ai.InferenceStreamRequest, send inferenceSender) (result error) {
	defer func() { s.reportRejection(result) }()
	if !localInference(req) {
		return rpcError(errDenied)
	}
	ctx, cancel := s.linked(parent)
	defer cancel()
	batch, err := results(req)
	if err != nil || len(req.GetMessages()) == 0 {
		return rpcError(errHistory)
	}
	var g *grant
	if len(batch) == 0 {
		requested, err := requestedModel(nil, req)
		if err != nil {
			return rpcError(err)
		}
		g, err = s.begin(ctx, requested)
		if err != nil {
			return rpcError(err)
		}
	}
	g, err = s.claim(req, g, batch)
	if err != nil {
		return rpcError(err)
	}
	id := req.GetInvocationId()
	if id == "" {
		id = uuid.NewString()
	}
	err = s.invokeInference(ctx, g, id, req, send)
	s.release(g, err == nil && len(g.pending) > 0 && ctx.Err() == nil)
	return rpcError(err)
}

func (s *Service) claim(req *ai.InferenceStreamRequest, newGrant *grant, batch map[string]string) (*grant, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	conversation, unit := req.GetConversationId(), req.GetTurnUnitId()
	callKey := requestKey{conversation, req.GetInvocationId(), inferenceCall}
	turnKey := requestKey{conversation, unit, inferenceUnit}
	if newGrant != nil {
		if len(s.streams) >= 128 {
			return nil, errHistory
		}
		if err := s.reserveLocked(callKey, turnKey); err != nil {
			return nil, err
		}
		s.streams[newGrant] = &streamState{conversation: conversation, unit: unit, active: true}
		return newGrant, nil
	}
	var match *grant
	for g, state := range s.streams {
		if conversation != state.conversation {
			continue
		}
		same := unit != "" && unit == state.unit
		if same && state.active {
			return nil, errHistory
		}
		if state.active || unit != "" && state.unit != "" && !same {
			continue
		}
		if !maps.Equal(g.pending, batch) {
			continue
		}
		if match != nil {
			return nil, errHistory
		}
		match = g
	}
	if match == nil {
		return nil, errHistory
	}
	state := s.streams[match]
	if state.unit != "" {
		turnKey.id = "" // already reserved by this turn
	}
	if err := s.reserveLocked(callKey, turnKey); err != nil {
		return nil, err
	}
	if state.unit == "" {
		state.unit = unit
	}
	state.active = true
	state.timer.Stop()
	state.timer = nil
	return match, nil
}

func (s *Service) release(g *grant, keep bool) {
	s.mu.Lock()
	state := s.streams[g]
	if state != nil && keep && s.ctx.Err() == nil {
		state.active = false
		var timer *time.Timer
		timer = time.AfterFunc(time.Minute, func() {
			s.mu.Lock()
			expired := s.streams[g] == state && state.timer == timer
			if expired {
				delete(s.streams, g)
			}
			s.mu.Unlock()
			if expired {
				s.end(g)
			}
		})
		state.timer = timer
		s.mu.Unlock()
		return
	}
	delete(s.streams, g)
	s.mu.Unlock()
	s.end(g)
}
