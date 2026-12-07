package catalog

import (
	"strings"
	"time"
	"unicode/utf8"
)

type ProbeMetrics struct {
	TokensPerSecond        float64 `json:"tokensPerSecond"`
	VisibleTokensPerSecond float64 `json:"visibleTokensPerSecond"`
	FirstResponseMS        int64   `json:"firstResponseMS"`
	FirstTextTokenMS       int64   `json:"firstTextTokenMS"`
	TotalDurationMS        int64   `json:"totalDurationMS"`
	OutputTokens           int64   `json:"outputTokens"`
	VisibleOutputTokens    int64   `json:"visibleOutputTokens"`
	ReasoningTokens        int64   `json:"reasoningTokens"`
	TokensEstimated        bool    `json:"tokensEstimated"`
}
type modelAdapterTestMetrics struct {
	firstResponseAt  time.Time
	firstTextTokenAt time.Time
	finishedAt       time.Time
	outputTokens     int64
	reasoningTokens  int64
	outputProvided   bool
	text             strings.Builder
}

func estimateBenchmarkTextTokens(text string) int64 {
	trimmed := strings.TrimSpace(text)
	if trimmed == "" {
		return 0
	}
	runeCount := utf8.RuneCountInString(trimmed)
	if runeCount <= 0 {
		return 0
	}
	estimated := int64((runeCount + 3) / 4)
	estimated += int64(strings.Count(trimmed, "\n"))
	if estimated < 1 {
		return 1
	}
	return estimated
}

func buildProbeMetrics(startedAt time.Time, metrics *modelAdapterTestMetrics) (ProbeMetrics, bool) {
	if metrics == nil {
		return ProbeMetrics{}, false
	}
	if metrics.finishedAt.IsZero() {
		metrics.finishedAt = time.Now().UTC()
	}
	if metrics.firstTextTokenAt.IsZero() {
		return ProbeMetrics{}, false
	}
	if metrics.firstResponseAt.IsZero() {
		metrics.firstResponseAt = metrics.firstTextTokenAt
	}
	outputTokens := metrics.outputTokens
	tokensEstimated := false
	if !metrics.outputProvided || outputTokens <= 0 {
		outputTokens = estimateBenchmarkTextTokens(metrics.text.String())
		tokensEstimated = true
	}
	firstTextTokenMS := metrics.firstTextTokenAt.Sub(startedAt).Milliseconds()
	if firstTextTokenMS < 0 {
		firstTextTokenMS = 0
	}
	firstResponseMS := metrics.firstResponseAt.Sub(startedAt).Milliseconds()
	if firstResponseMS < 0 {
		firstResponseMS = 0
	}
	totalDurationMS := metrics.finishedAt.Sub(startedAt).Milliseconds()
	if totalDurationMS < 0 {
		totalDurationMS = 0
	}
	tokensPerSecond := calculateGenerationTokensPerSecond(
		outputTokens,
		metrics.firstResponseAt,
		metrics.finishedAt,
	)
	visibleOutputTokens := estimateBenchmarkTextTokens(metrics.text.String())
	visibleTokensPerSecond := calculateVisibleTokensPerSecond(
		visibleOutputTokens,
		metrics.firstTextTokenAt,
		metrics.finishedAt,
	)
	result := ProbeMetrics{
		TokensPerSecond:        tokensPerSecond,
		VisibleTokensPerSecond: visibleTokensPerSecond,
		FirstResponseMS:        firstResponseMS,
		FirstTextTokenMS:       firstTextTokenMS,
		TotalDurationMS:        totalDurationMS,
		OutputTokens:           outputTokens,
		VisibleOutputTokens:    visibleOutputTokens,
		ReasoningTokens:        metrics.reasoningTokens,
		TokensEstimated:        tokensEstimated,
	}
	return result, true
}

func calculateGenerationTokensPerSecond(
	outputTokens int64,
	firstResponseAt time.Time,
	finishedAt time.Time,
) float64 {
	if outputTokens <= 0 || firstResponseAt.IsZero() || finishedAt.IsZero() {
		return 0
	}

	generationDuration := finishedAt.Sub(firstResponseAt)
	if generationDuration <= 0 {
		return 0
	}
	return float64(outputTokens) / generationDuration.Seconds()
}

func calculateVisibleTokensPerSecond(visibleOutputTokens int64, firstTextTokenAt time.Time, finishedAt time.Time) float64 {
	if visibleOutputTokens <= 0 || firstTextTokenAt.IsZero() || finishedAt.IsZero() {
		return 0
	}
	visibleDuration := finishedAt.Sub(firstTextTokenAt)
	if visibleDuration <= 0 {
		return 0
	}
	return float64(visibleOutputTokens) / visibleDuration.Seconds()
}
