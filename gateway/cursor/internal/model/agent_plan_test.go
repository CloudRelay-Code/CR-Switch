package model

import (
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
	"strings"
	"testing"
)

func TestAgentOrder(t *testing.T) {
	s := config.Snapshot{Revision: 1, Policy: routing.Policy{Enabled: true, Strategy: "manual", MaxFailoverAttempts: 5}}
	for _, id := range []string{"A", "B"} {
		s.Routes = append(s.Routes, config.Route{ID: id, Model: "agent", Enabled: true,
			Protocol: "responses", UpstreamModel: "same", Slots: []config.Slot{
				{ID: "main", Key: "fabricated-main"}, {ID: "spare", Key: "fabricated-spare"}}})
	}
	var r Router
	for _, tc := range []struct{ ch, lock, want string }{
		{"auto", "", "A/main A/spare B/main B/spare"},
		{"auto", "", "A/main A/spare B/main B/spare"},
		{"A", "", "A/main A/spare"}, {"B", "", "B/main B/spare"},
		{"removed", "", ""}, {"auto", "B/spare", "B/spare"}, {"A", "B/main", ""},
	} {
		plan := r.AgentPlan(s, routing.Request{}, tc.ch, tc.lock)
		var ids []string
		for _, c := range plan.Candidates {
			ids = append(ids, c.ID())
		}
		if strings.Join(ids, " ") != tc.want {
			t.Fatalf("%+v got %v", tc, ids)
		}
	}
}
