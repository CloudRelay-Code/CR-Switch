package externalapi

import (
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"math"
	"testing"
)

func TestCostRequiresObservedCountersAndRates(t *testing.T) {
	r := config.Route{Protocol: "messages", BaseURL: "https://api.anthropic.com", UpstreamModel: "claude-fable-5.1"}
	one, two, zero := int64(1), int64(2), int64(0)
	cost, unit := estimateCost(r, Usage{InputTokens: &two, OutputTokens: &one, CacheReadTokens: &two, CacheWriteTokens: &one})
	if cost == nil || unit != "USD" || math.Abs(*cost-0.000083) > 1e-12 {
		t.Fatal(cost, unit)
	}
	cost, _ = estimateCost(r, Usage{InputTokens: &zero, OutputTokens: &zero})
	if cost == nil || *cost != 0 {
		t.Fatal(cost)
	}
	cost, _ = estimateCost(r, Usage{})
	if cost != nil {
		t.Fatal(cost)
	}
	r.UpstreamModel = "fixture-unknown"
	cost, _ = estimateCost(r, Usage{InputTokens: &two, OutputTokens: &one})
	if cost != nil {
		t.Fatal(cost)
	}
}
