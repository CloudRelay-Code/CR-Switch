package externalapi

import (
	"encoding/json"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
)

// A nil counter means that the provider did not report that counter.
type Usage struct {
	toolPromptTokens, reportedTotal *int64
	InputTokens                     *int64 `json:"inputTokens,omitempty"`
	OutputTokens                    *int64 `json:"outputTokens,omitempty"`
	CacheReadTokens                 *int64 `json:"cacheReadTokens,omitempty"`
	CacheWriteTokens                *int64 `json:"cacheWriteTokens,omitempty"`
	ReasoningTokens                 *int64 `json:"reasoningTokens,omitempty"`
}
type Attempt struct {
	EstimatedCost *float64 `json:"estimatedCost,omitempty"`
	Currency      string   `json:"currency,omitempty"`
	ProviderID    string   `json:"providerId"`
	SlotID        string   `json:"slotId"`
	Result        string   `json:"result"`
	ErrorCode     string   `json:"errorCode,omitempty"`
	Status        int      `json:"status"`
	DurationMS    int64    `json:"durationMs"`
	TTFTMS        int64    `json:"ttftMs,omitempty"`
	Usage         Usage    `json:"usage"`
}
type Observation struct {
	RequestID       string                 `json:"requestId"`
	ModelID         string                 `json:"modelId"`
	SessionHash     string                 `json:"sessionHash,omitempty"`
	Result          string                 `json:"result"`
	ErrorCode       string                 `json:"errorCode,omitempty"`
	TimestampUnixMS int64                  `json:"timestampUnixMs"`
	DurationMS      int64                  `json:"durationMs"`
	Attempts        []Attempt              `json:"attempts"`
	Decision        routing.DecisionRecord `json:"decision"`
	Usage           Usage                  `json:"usage"`
}

func rawObject(raw json.RawMessage) map[string]json.RawMessage {
	var obj map[string]json.RawMessage
	_ = json.Unmarshal(raw, &obj)
	return obj
}
func rawString(raw json.RawMessage) string {
	var s string
	_ = json.Unmarshal(raw, &s)
	return s
}
func counter(raw json.RawMessage, fields ...string) *int64 {
	for _, key := range fields {
		nested := rawObject(raw)
		raw = nested[key]
	}
	var n *int64
	if json.Unmarshal(raw, &n) != nil || n == nil || *n < 0 {
		return nil
	}
	return n
}
func (u *Usage) observe(group string, root map[string]json.RawMessage) {
	payload := root["usage"]
	switch group {
	case "responses":
		if response := rawObject(root["response"]); response != nil {
			payload = response["usage"]
		}
	case "messages":
		if message := rawObject(root["message"]); message != nil {
			payload = message["usage"]
		}
	case "gemini_native":
		payload = root["usageMetadata"]
	}
	if len(payload) == 0 {
		return
	}
	assign := func(dst **int64, fields ...string) {
		if value := counter(payload, fields...); value != nil {
			*dst = value
		}
	}
	switch group {
	case "responses":
		assign(&u.InputTokens, "input_tokens")
		assign(&u.OutputTokens, "output_tokens")
		assign(&u.CacheReadTokens, "input_tokens_details", "cached_tokens")
		assign(&u.ReasoningTokens, "output_tokens_details", "reasoning_tokens")
	case "messages":
		assign(&u.InputTokens, "input_tokens")
		assign(&u.OutputTokens, "output_tokens")
		assign(&u.CacheReadTokens, "cache_read_input_tokens")
		assign(&u.CacheWriteTokens, "cache_creation_input_tokens")
	case "gemini_native":
		assign(&u.InputTokens, "promptTokenCount")
		assign(&u.OutputTokens, "candidatesTokenCount")
		assign(&u.CacheReadTokens, "cachedContentTokenCount")
		assign(&u.ReasoningTokens, "thoughtsTokenCount")
		assign(&u.toolPromptTokens, "toolUsePromptTokenCount")
		assign(&u.reportedTotal, "totalTokenCount")
	default:
		assign(&u.InputTokens, "prompt_tokens")
		assign(&u.OutputTokens, "completion_tokens")
		assign(&u.CacheReadTokens, "prompt_tokens_details", "cached_tokens")
		assign(&u.CacheWriteTokens, "prompt_tokens_details", "cache_creation_tokens")
		assign(&u.ReasoningTokens, "completion_tokens_details", "reasoning_tokens")
	}
}

// accounting converts inclusive provider counters to the disjoint categories
// used by the gateway's cost and cache-rate summaries. Unknowns remain nil.
func (u Usage) accounting(group string) Usage {
	switch group {
	case "messages":
		// Messages reports uncached input separately from cache reads and writes.
	case "gemini_native":
		prompt, completion := u.geminiTotals()
		u.InputTokens = uncachedInput(prompt, u.CacheReadTokens)
		u.OutputTokens = completion
	default:
		u.InputTokens = uncachedInput(u.InputTokens, u.CacheReadTokens, u.CacheWriteTokens)
	}
	u.toolPromptTokens = nil
	u.reportedTotal = nil
	return u
}
func uncachedInput(input *int64, cache ...*int64) *int64 {
	if input == nil {
		return nil
	}
	n := *input
	for _, item := range cache {
		if item != nil {
			n = max(0, n-*item)
		}
	}
	return &n
}
func (u Usage) geminiTotals() (*int64, *int64) {
	prompt := addCounters(u.InputTokens, u.toolPromptTokens)
	completion := addCounters(u.OutputTokens, u.ReasoningTokens)
	if prompt != nil && u.reportedTotal != nil {
		fromTotal := max(0, *u.reportedTotal-*prompt)
		if completion == nil || *completion < fromTotal {
			completion = &fromTotal
		}
	}
	return prompt, completion
}
