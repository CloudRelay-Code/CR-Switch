package model

import (
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/modelcontext"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
)

// AgentPlan ranks channels without rotating their keys. The caller supplies
// an already authorized snapshot, restricted to either one choice or Auto.
func (r *Router) AgentPlan(s config.Snapshot, q routing.Request, channel, locked string) Plan {
	rows := make([]config.Route, 0, len(s.Routes))
	for _, row := range s.Routes {
		if channel == "auto" || row.ID == channel {
			if row.Metrics == nil {
				row.Metrics = agentMetrics(row)
			}
			rows = append(rows, row)
		}
	}
	s.Routes = rows
	if _, err := routing.NormalizePolicy(s.Policy); err != nil || !s.Policy.Enabled {
		return Plan{}
	}
	s.Policy.SessionAffinity = false
	q.ModelID = "agent"
	p := r.Plan(s, q, "chat", true)
	eligible := make(map[string]bool, len(p.Candidates))
	grouped := make(map[string][]config.Candidate)
	var order []string
	for _, c := range p.Candidates {
		if locked != "" && c.ID() != locked {
			continue
		}
		eligible[c.ID()] = true
		if _, seen := grouped[c.Route.ID]; !seen {
			grouped[c.Route.ID] = nil
			order = append(order, c.Route.ID)
		}
	}
	for _, c := range config.Candidates(s, "agent", "chat") {
		if eligible[c.ID()] {
			grouped[c.Route.ID] = append(grouped[c.Route.ID], c)
		}
	}
	p.Candidates = nil
	for _, id := range order {
		p.Candidates = append(p.Candidates, grouped[id]...)
	}
	return p
}

func agentMetrics(r config.Route) *routing.CandidateInput {
	c := modelcontext.Capabilities(r.UpstreamModel)
	if c == nil || c.Source == "family_estimate" {
		return nil
	}
	caps := []string{r.Provider()}
	if c.SupportsTools {
		caps = append(caps, "tools")
	}
	if c.SupportsVision {
		caps = append(caps, "vision")
	}
	if c.SupportsThinking {
		caps = append(caps, "thinking")
	}
	if c.SupportsAudio {
		caps = append(caps, "audio")
	}
	return &routing.CandidateInput{Available: true, Capabilities: caps}
}
