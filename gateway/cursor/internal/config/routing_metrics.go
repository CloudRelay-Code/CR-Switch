package config

import (
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/modelcontext"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
	"math"
	"time"
)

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
	if !metrics.PricingKnown {
		if rate := modelcontext.BuiltinPricingForAdapter(c.Route.UpstreamModel, "", c.Route.Provider(), c.Route.BaseURL); rate != nil && rate.Currency == "USD" && rate.Input != nil {
			metrics.PricingKnown = true
			metrics.EstimatedCostMicrosUSD = int64(*rate.Input * 1_000_000)
		}
	}
	if b := c.Slot.Balance; b != nil && time.Now().Before(b.Until) {
		if b.Remaining != nil && b.Currency == "USD" {
			metrics.BalanceKnown = true
			metrics.BalanceMicrosUSD = int64(math.Round(*b.Remaining * 1_000_000))
		}
		if b.Remaining != nil && *b.Remaining <= 0 {
			metrics.Available = false
		}
		if b.WindowRemaining != nil {
			metrics.UsageRemainingBasisPoints = int(math.Round(*b.WindowRemaining * 10000))
			if *b.WindowRemaining <= 0 {
				metrics.Available = false
			}
		}
	}
	metrics.ChannelID = c.ID()
	return metrics
}
