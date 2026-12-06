package server

import (
	"net/http"
	"slices"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/balance"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
)

func (s *Server) balance(w http.ResponseWriter, r *http.Request) {
	var wanted struct {
		ProviderID string `json:"providerId"`
		Model      string `json:"model"`
		SlotID     string `json:"slotId"`
	}
	if !readJSON(w, r, &wanted) {
		return
	}
	snapshot := s.current.Load()
	for ri, route := range snapshot.Routes {
		if route.ID != wanted.ProviderID || route.Model != wanted.Model || !route.Enabled {
			continue
		}
		for si, slot := range route.Slots {
			if slot.ID != wanted.SlotID {
				continue
			}
			value := balance.Query(r.Context(), route.BaseURL, slot.Key, nil)
			s.writes.Lock()
			current := s.current.Load()
			if current.Revision != snapshot.Revision {
				s.writes.Unlock()
				fail(w, 409, "revision_conflict")
				return
			}
			updated := *current
			updated.Routes = slices.Clone(current.Routes)
			updated.Routes[ri].Slots = slices.Clone(current.Routes[ri].Slots)
			updated.Routes[ri].Slots[si].Balance = balanceSample(value, time.Now())
			s.current.Store(&updated)
			s.writes.Unlock()
			reply(w, 200, value)
			return
		}
	}
	fail(w, 404, "slot_not_found")
}

func balanceSample(r balance.Reading, now time.Time) *config.BalanceSample {
	if r.Status != "available" {
		return nil
	}
	sample := &config.BalanceSample{Remaining: r.Remaining, Currency: r.Currency, Until: now.Add(5 * time.Minute)}
	for _, window := range r.Windows {
		if window.RemainingFraction == nil {
			continue
		}
		if reset, err := time.Parse(time.RFC3339, window.ResetsAt); err == nil {
			if !reset.After(now) {
				continue
			}
			if reset.Before(sample.Until) {
				sample.Until = reset
			}
		}
		if sample.WindowRemaining == nil || *window.RemainingFraction < *sample.WindowRemaining {
			sample.WindowRemaining = window.RemainingFraction
		}
	}
	return sample
}
