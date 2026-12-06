package catalog

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/externalapi"
	modeladapter "github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/model"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/modelchannel"
)

const (
	modelAdapterProbePrompt    = "hi"
	modelAdapterProbeMaxTokens = 64
	modelAdapterProbeTimeout   = 20 * time.Second
)

var modelAdapterProbeStatusPattern = regexp.MustCompile(`status=(\d{3})`)

type Connection struct {
	BaseURL  string `json:"baseUrl,omitempty"`
	APIKey   string `json:"apiKey,omitempty"`
	Protocol string `json:"protocol,omitempty"`
}

func (c Connection) Provider() string {
	switch c.Protocol {
	case "chat_completions", "responses":
		return "openai"
	case "messages":
		return "anthropic"
	case "gemini_native":
		return "gemini"
	default:
		return ""
	}
}

type ProbeResult struct {
	ID              string        `json:"id"`
	OK              bool          `json:"ok"`
	Status          int           `json:"status"`
	Code            string        `json:"code,omitempty"`
	TestedAt        string        `json:"testedAt"`
	TotalDurationMS int64         `json:"totalDurationMS"`
	FirstResponseMS *int64        `json:"firstResponseMS,omitempty"`
	Metrics         *ProbeMetrics `json:"metrics,omitempty"`
}

func (s *Client) Probe(ctx context.Context, conn Connection, id string) ProbeResult {
	started := time.Now().UTC()
	ctx, cancel := context.WithTimeout(ctx, modelAdapterProbeTimeout)
	defer cancel()
	metrics := &modelAdapterTestMetrics{}
	sawContent, status, err := s.runModelAdapterProbeStream(ctx, conn, id, metrics)
	result := ProbeResult{ID: id, Status: status, TestedAt: started.Format(time.RFC3339Nano), TotalDurationMS: time.Since(started).Milliseconds()}
	if !metrics.firstResponseAt.IsZero() {
		ms := metrics.firstResponseAt.Sub(started).Milliseconds()
		result.FirstResponseMS = &ms
	}
	if err != nil {
		if result.Status == 0 {
			result.Status = parseModelAdapterProbeStatus(err)
		}
		switch {
		case errors.Is(ctx.Err(), context.DeadlineExceeded):
			result.Code = "timeout"
		case errors.Is(ctx.Err(), context.Canceled):
			result.Code = "canceled"
		case result.Status == 401 || result.Status == 403:
			result.Code = "access_denied"
		case result.Status == 404:
			result.Code = "model_missing"
		case result.Status == 429:
			result.Code = "rate_limited"
		case result.Status >= 400:
			result.Code = "provider_rejected"
		default:
			result.Code = "stream_failed"
		}
		return result
	}
	if !sawContent {
		result.Code = "empty_stream"
		return result
	}
	result.OK = true
	if values, ok := buildProbeMetrics(started, metrics); ok {
		result.Metrics = &values
	}
	return result
}

func (s *Client) runModelAdapterProbeStream(ctx context.Context, conn Connection, id string, metrics *modelAdapterTestMetrics) (bool, int, error) {
	input := modelchannel.TransportPlanInput{Provider: conn.Provider(), BaseURL: conn.BaseURL, ModelID: id, ProtocolMode: "fixed", ProtocolGroup: conn.Protocol, Stream: true}
	plan, err := modelchannel.ResolveTransportPlan(input)
	if err != nil {
		return false, 0, err
	}
	messages, _ := json.Marshal([]map[string]string{{"role": "user", "content": modelAdapterProbePrompt}})
	modelID, _ := json.Marshal(id)
	body := map[string]json.RawMessage{"model": modelID, "messages": messages, "max_tokens": json.RawMessage(strconv.Itoa(modelAdapterProbeMaxTokens)), "stream": json.RawMessage("true")}
	var encoded []byte
	if conn.Protocol == "chat_completions" {
		body["stream_options"] = json.RawMessage(`{"include_usage":true}`)
		encoded, err = json.Marshal(body)
	} else {
		if conn.Protocol == "gemini_native" && geminiProbeThinkingEffort(id) != "" {
			body["reasoning_effort"] = json.RawMessage(`"disabled"`)
		}
		encoded, err = modeladapter.EncodeChat(conn.Protocol, id, conn.BaseURL, body)
	}
	if err != nil {
		return false, 0, err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, plan.RequestURL, bytes.NewReader(encoded))
	if err != nil {
		return false, 0, err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Accept", "text/event-stream")
	switch conn.Protocol {
	case "messages":
		req.Header.Set("anthropic-version", "2023-06-01")
		for k, vs := range modelchannel.AnthropicGeneratedAuthHeaders(conn.BaseURL, modelchannel.AnthropicAuthModeAuto, conn.APIKey) {
			req.Header[k] = vs
		}
	case "gemini_native":
		req.Header.Set("x-goog-api-key", conn.APIKey)
	default:
		req.Header.Set("Authorization", "Bearer "+conn.APIKey)
	}
	client := s.publicClient
	if client == nil {
		client = http.DefaultClient
	}
	// The selected model is tested at this endpoint only.
	fixed := *client
	fixed.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	resp, err := fixed.Do(req)
	if err != nil {
		return false, 0, err
	}
	defer resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return false, resp.StatusCode, &modeladapter.HTTPStatusError{StatusCode: resp.StatusCode}
	}
	// Bound aggregate data (the shared parser separately bounds each SSE event).
	resp.Body = http.MaxBytesReader(nil, resp.Body, 4<<20)
	sawContent := false
	usage, err := externalapi.ReadProbeStream(resp, conn.Protocol, conn.BaseURL, modelAdapterProbeTimeout, func(text string) {
		sawContent = true
		now := time.Now().UTC()
		if metrics.firstResponseAt.IsZero() {
			metrics.firstResponseAt = now
		}
		if strings.TrimSpace(text) != "" && metrics.firstTextTokenAt.IsZero() {
			metrics.firstTextTokenAt = now
		}
		metrics.text.WriteString(text)
	})
	metrics.finishedAt = time.Now().UTC()
	if usage.OutputTokens != nil {
		metrics.outputProvided = true
		metrics.outputTokens = *usage.OutputTokens
	}
	if usage.ReasoningTokens != nil {
		metrics.reasoningTokens = *usage.ReasoningTokens
	}
	sawContent = sawContent || usage.InputTokens != nil || usage.OutputTokens != nil || usage.ReasoningTokens != nil
	return sawContent, resp.StatusCode, err
}

func geminiProbeThinkingEffort(modelID string) string {
	model := strings.ToLower(strings.TrimSpace(modelID))
	if strings.Contains(model, "gemini-2.5-flash") {
		return "disabled"
	}
	return ""
}

// parseModelAdapterProbeStatus 解析上游 HTTP 状态码。
// 优先通过 errors.As 读取适配器返回的结构化 HTTPStatusError，
// 仅在无结构化状态时回退到从错误文本中提取 status=xxx。
func parseModelAdapterProbeStatus(err error) int {
	if err == nil {
		return 0
	}
	var statusErr *modeladapter.HTTPStatusError
	if errors.As(err, &statusErr) && statusErr != nil && statusErr.StatusCode > 0 {
		return statusErr.StatusCode
	}
	matches := modelAdapterProbeStatusPattern.FindStringSubmatch(err.Error())
	if len(matches) < 2 {
		return 0
	}
	status, convErr := strconv.Atoi(matches[1])
	if convErr != nil {
		return 0
	}
	return status
}
