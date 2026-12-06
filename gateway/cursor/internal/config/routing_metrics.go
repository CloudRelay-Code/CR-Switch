package config

import "github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"

func (c Candidate) Metrics() routing.CandidateInput {
	metrics := routing.CandidateInput{Available: true, Capabilities: []string{c.Route.Provider()}}
	if c.Route.Metrics != nil {
		metrics = *c.Route.Metrics
	}
	if remaining := c.Route.QuotaRemainingBasisPoints; remaining != nil {
		metrics.UsageRemainingBasisPoints = *remaining
		if *remaining <= 0 {
			metrics.Available = false
		}
	}
	metrics.ChannelID = c.ID()
	return metrics
}
