package model

import (
	"strings"
	"testing"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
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

func TestAgentRejectsUnsupportedCapability(t *testing.T) {
	s := config.Snapshot{Revision: 1, Policy: routing.Policy{Enabled: true, Strategy: "manual"}}
	for _, name := range []string{"deepseek-v4-flash", "custom-unknown"} {
		s.Routes = append(s.Routes, config.Route{ID: name, UpstreamModel: name, Model: "agent", Enabled: true, Protocol: "chat", Slots: []config.Slot{{ID: "primary", Key: "fake"}}})
	}
	q := routing.Request{Requirements: []routing.Requirement{{Capability: "vision", Required: true}}}
	var r Router
	if got := r.AgentPlan(s, q, "auto", "").Candidates; len(got) != 1 || got[0].Route.ID != "custom-unknown" {
		t.Fatalf("wanted only unknown-compatible route, got %d", len(got))
	}
}

func TestAgentRankingPreservesSlotOrderAndCooldownIsolation(t *testing.T) {
	s := config.Snapshot{Revision: 17, Policy: routing.DefaultPolicy()}
	s.Policy.Enabled = true
	for _, id := range []string{"A", "B"} {
		s.Routes = append(s.Routes, config.Route{ID: id, Model: "agent", UpstreamModel: "same", Enabled: true,
			Protocol: "chat", Metrics: &routing.CandidateInput{Available: true, PricingKnown: true},
			Slots: []config.Slot{{ID: "primary", Key: "dummy1"}, {ID: "spare", Key: "dummy2"}}})
	}
	s.Routes[1].Protocol = "responses"
	var agent, separate Router
	assertOrder := func(r *Router, strategy, want string) {
		t.Helper()
		s.Policy.Strategy = strategy
		var ids []string
		for _, c := range r.AgentPlan(s, routing.Request{}, "auto", "").Candidates {
			ids = append(ids, c.ID())
		}
		if got := strings.Join(ids, " "); got != want {
			t.Fatalf("%s: %s expected %s", strategy, got, want)
		}
	}
	const aFirst = "A/primary A/spare B/primary B/spare"
	const bFirst = "B/primary B/spare A/primary A/spare"
	for _, strategy := range []string{"manual", "balanced", "cost", "latency", "stability"} {
		assertOrder(&agent, strategy, aFirst)
	}
	s.Routes[0].Metrics.EstimatedCostMicrosUSD = 500_000
	s.Routes[1].Metrics.EstimatedCostMicrosUSD = 100_000
	candidates := config.Candidates(s, "agent", "chat")
	agent.recordSample(candidates[0], false, 700)
	agent.recordSample(candidates[2], true, 100)
	for _, strategy := range []string{"balanced", "cost", "latency", "stability"} {
		assertOrder(&agent, strategy, bFirst)
	}
	assertOrder(&agent, "manual", aFirst)
	key := stateKey(candidates[0])
	agent.health.recordChannelFailure(key, &HTTPStatusError{StatusCode: 429})
	assertOrder(&agent, "manual", "A/spare B/primary B/spare")
	assertOrder(&separate, "manual", aFirst)
	agent.health.clearChannelFailure(key, agent.health.channelHealthVersion(key))
	assertOrder(&agent, "manual", aFirst)
}
