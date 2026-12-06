package externalapi

import (
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/historymetrics"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/modelcontext"
)

// An estimate needs both principal usage counters and a rate for each billed category.
func estimateCost(route config.Route, usage Usage) (*float64, string) {
	price := modelcontext.BuiltinPricingForAdapter(route.UpstreamModel, "", route.Provider(), route.BaseURL)
	if price == nil || usage.InputTokens == nil || usage.OutputTokens == nil || price.Currency == "" {
		return nil, ""
	}
	values := []*int64{usage.InputTokens, usage.OutputTokens, usage.CacheReadTokens, usage.CacheWriteTokens}
	rates := []*float64{price.Input, price.Output, price.CacheRead, price.CacheWrite}
	var tokens [4]int64
	for i, n := range values {
		if n == nil {
			continue
		}
		if *n > 0 && rates[i] == nil {
			return nil, ""
		}
		tokens[i] = *n
	}
	lookup := historymetrics.NewPriceLookup([]historymetrics.PriceRate{{
		Model: route.UpstreamModel, Provider: route.Provider(), BaseURL: route.BaseURL, Input: price.Input,
		Output: price.Output, CacheRead: price.CacheRead, CacheWrite: price.CacheWrite, Currency: price.Currency, Known: true,
	}})
	cost, _, currency, _ := lookup.Cost(route.UpstreamModel, route.Provider(), route.BaseURL, tokens[0], tokens[1], tokens[2], tokens[3])
	return cost, currency
}
