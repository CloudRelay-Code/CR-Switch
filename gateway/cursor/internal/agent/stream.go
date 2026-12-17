package agent

import (
	"context"
	"maps"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/google/uuid"
)

type streamKey struct {
	conversation, id string
	unit             bool
}

// Stream uses independent requests for each tool continuation. Track only the
// pending batch and routing scope. No messages or credential snapshot survive.
type streamState struct {
	conversation, unit string
	active             bool
	timer              *time.Timer
}

func (s *Service) stream(parent context.Context, req *ai.InferenceStreamRequest, send inferenceSender) error {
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
	if s.ctx.Err() != nil {
		return nil, context.Canceled
	}
	conversation, unit := req.GetConversationId(), req.GetTurnUnitId()
	invocation := req.GetInvocationId()
	if len(conversation) > 512 || len(unit) > 512 || len(invocation) > 512 || len(s.seenStreams) >= 65536 {
		return nil, errHistory
	}
	if s.seenStreams == nil {
		s.seenStreams = map[streamKey]bool{}
	}
	callKey := streamKey{conversation, invocation, false}
	turnKey := streamKey{conversation, unit, true}
	if invocation != "" && s.seenStreams[callKey] || newGrant != nil && unit != "" && s.seenStreams[turnKey] {
		return nil, errHistory
	}
	var match *grant
	for g, state := range s.streams {
		if conversation != state.conversation {
			continue
		}
		same := unit != "" && unit == state.unit
		if same && (newGrant != nil || state.active) {
			return nil, errHistory
		}
		if newGrant != nil || state.active || unit != "" && state.unit != "" && !same {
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
	if newGrant != nil {
		if len(s.streams) >= 128 {
			return nil, errHistory
		}
		if invocation != "" {
			s.seenStreams[callKey] = true
		}
		if unit != "" {
			s.seenStreams[turnKey] = true
		}
		s.streams[newGrant] = &streamState{conversation: conversation, unit: unit, active: true}
		return newGrant, nil
	}
	if match == nil {
		return nil, errHistory
	}
	state := s.streams[match]
	if unit != "" && state.unit == "" {
		if s.seenStreams[turnKey] {
			return nil, errHistory
		}
		state.unit = unit
		s.seenStreams[turnKey] = true
	}
	if invocation != "" {
		s.seenStreams[callKey] = true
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
