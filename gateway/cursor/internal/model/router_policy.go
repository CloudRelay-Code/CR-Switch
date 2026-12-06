package model

import (
	"slices"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
)

// Plan ranks the rotated list. Every lookup uses the slot-qualified candidate ID.
func (router *Router) Plan(snapshot config.Snapshot, req routing.Request, entry string, preview bool) Plan {
	channels := config.Candidates(snapshot, req.ModelID, entry)
	policy, err := routing.NormalizePolicy(snapshot.Policy)
	if err != nil {
		policy = routing.DefaultPolicy()
	}
	if !policy.Enabled {
		policy.Strategy = routing.StrategyManual
	}
	byID := make(map[string]config.Candidate, len(channels))
	positions := make(map[string]int, len(channels))
	req.Candidates = make([]routing.CandidateInput, 0, len(channels))
	for index, channel := range channels {
		candidate := channel.Metrics()
		// A legacy channel without declared model capabilities still accepts the
		// public request it handled before capability filtering was introduced.
		if channel.Route.Metrics == nil || len(channel.Route.Metrics.Capabilities) == 0 {
			candidate.Capabilities = slices.Clone(candidate.Capabilities)
			for _, requirement := range req.Requirements {
				switch requirement.Capability {
				case "tools", "vision", "audio", "thinking":
					candidate.Capabilities = append(candidate.Capabilities, requirement.Capability)
				}
			}
		}
		candidate.ConfigOrder = index
		candidate.Cooldown = router.health.isChannelCoolingDown(stateKey(channel))
		router.applySamples(channel, &candidate)
		req.Candidates = append(req.Candidates, candidate)
		id := channel.ID()
		byID[id] = channel
		positions[id] = index
	}
	decision := routing.Rank(policy, req)
	eligible := make(map[string]bool, len(decision.Candidates))
	for _, score := range decision.Candidates {
		eligible[score.ChannelID] = score.Eligible
	}
	ordered := router.resolver.Order(channels, eligible, preview)
	changed := false
	for index, channel := range ordered {
		pos := positions[channel.ID()]
		changed = changed || pos != index
		req.Candidates[pos].ConfigOrder = index
	}
	if changed {
		decision = routing.Rank(policy, req)
	}
	plan := Plan{Decision: decision, Policy: policy, sessionKey: sessionAffinityKey(req.SessionHash, req.ModelID)}
	for _, score := range decision.Candidates {
		if score.Eligible {
			plan.Candidates = append(plan.Candidates, byID[score.ChannelID])
		}
	}
	if policy.SessionAffinity {
		sticky := router.affinity.fingerprintOf(plan.sessionKey, time.Now())
		index := slices.IndexFunc(plan.Candidates, func(c config.Candidate) bool { return stateKey(c) == sticky })
		if index > 0 {
			c := plan.Candidates[index]
			copy(plan.Candidates[1:index+1], plan.Candidates[:index])
			plan.Candidates[0] = c
		}
	}
	return plan
}
func (router *Router) applySamples(c config.Candidate, metrics *routing.CandidateInput) {
	router.samplesMu.Lock()
	defer router.samplesMu.Unlock()
	if c.Revision != router.sampleRevision {
		return
	}
	window := router.samples[c.Route.ID+"\x00"+c.Route.Model]
	if len(window) == 0 {
		return
	}
	var successes int
	var ttftTotal, ttftCount int64
	for _, s := range window {
		if s.success {
			successes++
		}
		if s.ttft > 0 {
			ttftTotal += s.ttft
			ttftCount++
		}
	}
	metrics.RecentSuccessBasisPoints = successes * 10000 / len(window)
	if ttftCount > 0 {
		metrics.RecentTTFTMS = ttftTotal / ttftCount
	}
}
