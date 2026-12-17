package agent

type requestKind uint8

const (
	inferenceCall requestKind = iota
	inferenceUnit
	classicRunID
	classicMessageID
)

type requestKey struct {
	conversation, id string
	kind             requestKind
}

// Reserve all supplied IDs atomically before asking for credentials. An
// interrupted turn must stay reserved across reconnections, including a
// change between Stream and RunInference. The caller holds Service.mu.
func (s *Service) reserveLocked(keys ...requestKey) error {
	if err := s.ctx.Err(); err != nil {
		return err
	}
	if s.seenRequests == nil {
		s.seenRequests = make(map[requestKey]bool)
	}
	for _, k := range keys {
		if len(k.conversation) > 512 || len(k.id) > 512 || s.seenRequests[k] {
			return errHistory
		}
	}
	if len(s.seenRequests)+len(keys) > 65536 {
		return errHistory
	}
	for _, k := range keys {
		if k.id != "" {
			s.seenRequests[k] = true
		}
	}
	return nil
}
