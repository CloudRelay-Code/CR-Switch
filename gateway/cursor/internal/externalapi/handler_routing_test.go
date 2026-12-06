package externalapi

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
)

func newExternalTestHandler(t *testing.T, upstreamURL string, provider string, group string) http.Handler {
	t.Helper()
	snapshot := config.Snapshot{Routes: []config.Route{{ID: "test-provider", Model: "test-provider/provider-model", Protocol: group, BaseURL: upstreamURL, UpstreamModel: "provider-model", Enabled: true, AnthropicAuthMode: "x_api_key", Slots: []config.Slot{{ID: "main", Key: "provider-secret"}}}}}
	return NewHandler(func() config.Snapshot { return snapshot }, nil)
}

func doExternalRequest(t *testing.T, handler http.Handler, method string, path string, body string, key string) *httptest.ResponseRecorder {
	t.Helper()
	request := httptest.NewRequest(method, "http://127.0.0.1:18090"+path, strings.NewReader(body))
	request.RemoteAddr = "127.0.0.1:12345"
	if key != "" {
		request.Header.Set("Authorization", "Bearer "+key)
	}
	recorder := httptest.NewRecorder()
	handler.ServeHTTP(recorder, request)
	return recorder
}

func TestExternalAPIListsOnlyConfiguredModels(t *testing.T) {
	upstream := httptest.NewServer(http.HandlerFunc(func(_ http.ResponseWriter, _ *http.Request) {
		t.Fatal("读取模型清单不应访问上游")
	}))
	defer upstream.Close()
	handler := newExternalTestHandler(t, upstream.URL, "openai", "chat_completions")

	response := doExternalRequest(t, handler, http.MethodGet, "/v1/models", "", "local-test-key")
	if response.Code != http.StatusOK {
		t.Fatalf("模型清单状态码 = %d，响应=%s", response.Code, response.Body.String())
	}
	var payload struct {
		Data []struct {
			ID string `json:"id"`
		} `json:"data"`
	}
	if err := json.Unmarshal(response.Body.Bytes(), &payload); err != nil {
		t.Fatalf("解析模型清单失败: %v", err)
	}
	if len(payload.Data) != 1 || payload.Data[0].ID != "test-provider/provider-model" {
		t.Fatalf("模型清单 = %#v", payload.Data)
	}
}

func TestExternalAPIForwardsNativeChatBodyAndStream(t *testing.T) {
	var calls atomic.Int32
	upstream := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		calls.Add(1)
		if request.URL.Path != "/v1/chat/completions" {
			t.Errorf("上游路径 = %s", request.URL.Path)
		}
		if request.Header.Get("Authorization") != "Bearer provider-secret" {
			t.Errorf("上游认证头未按渠道注入: %q", request.Header.Get("Authorization"))
		}
		data, err := io.ReadAll(request.Body)
		if err != nil {
			t.Errorf("读取上游请求失败: %v", err)
			return
		}
		var body map[string]any
		if err := json.Unmarshal(data, &body); err != nil {
			t.Errorf("上游请求不是 JSON: %v", err)
			return
		}
		if body["model"] != "provider-model" || body["temperature"] != float64(0.2) {
			t.Errorf("模型或扩展字段丢失: %#v", body)
		}
		tools, ok := body["tools"].([]any)
		if !ok || len(tools) != 1 {
			t.Errorf("工具字段丢失: %#v", body["tools"])
		}
		writer.Header().Set("Content-Type", "text/event-stream")
		writer.WriteHeader(http.StatusOK)
		_, _ = writer.Write([]byte("data: {\"id\":\"upstream\",\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n\n"))
	}))
	defer upstream.Close()
	handler := newExternalTestHandler(t, upstream.URL, "openai", "chat_completions")
	body := `{"model":"test-provider/provider-model","stream":true,"temperature":0.2,"tools":[{"type":"function","function":{"name":"lookup","parameters":{"type":"object"}}}],"messages":[{"role":"user","content":[{"type":"text","text":"hello"},{"type":"image_url","image_url":{"url":"data:image/png;base64,AA=="}}]}]}`
	response := doExternalRequest(t, handler, http.MethodPost, "/v1/chat/completions", body, "local-test-key")
	if response.Code != http.StatusOK || !strings.Contains(response.Body.String(), "[DONE]") {
		t.Fatalf("流式响应 = %d %q", response.Code, response.Body.String())
	}
	if calls.Load() != 1 {
		t.Fatalf("上游请求次数 = %d，期望 1", calls.Load())
	}
}

func TestExternalAPIRejectsProtocolMismatchBeforeUpstream(t *testing.T) {
	var calls atomic.Int32
	upstream := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) { calls.Add(1) }))
	defer upstream.Close()
	handler := newExternalTestHandler(t, upstream.URL, "openai", "chat_completions")
	response := doExternalRequest(t, handler, http.MethodPost, "/v1/responses", `{"model":"test-provider/provider-model","input":"hello"}`, "local-test-key")
	if response.Code != http.StatusBadRequest {
		t.Fatalf("协议错配状态码 = %d，响应=%s", response.Code, response.Body.String())
	}
	if calls.Load() != 0 {
		t.Fatalf("协议错配仍访问上游，请求次数=%d", calls.Load())
	}
}

func TestExternalAPIAnthropicMessagesUsesConfiguredAuth(t *testing.T) {
	upstream := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		if request.URL.Path != "/v1/messages" {
			t.Errorf("Anthropic 上游路径 = %s", request.URL.Path)
		}
		if request.Header.Get("x-api-key") != "provider-secret" || request.Header.Get("Authorization") != "" {
			t.Errorf("Anthropic 认证头 = x-api-key:%q authorization:%q", request.Header.Get("x-api-key"), request.Header.Get("Authorization"))
		}
		writer.Header().Set("Content-Type", "application/json")
		_, _ = writer.Write([]byte(`{"id":"msg_1","type":"message","content":[]}`))
	}))
	defer upstream.Close()
	handler := newExternalTestHandler(t, upstream.URL, "anthropic", "messages")
	response := doExternalRequest(t, handler, http.MethodPost, "/v1/messages", `{"model":"test-provider/provider-model","messages":[{"role":"user","content":"hello"}],"max_tokens":32}`, "local-test-key")
	if response.Code != http.StatusOK {
		t.Fatalf("Anthropic 转发状态码 = %d，响应=%s", response.Code, response.Body.String())
	}
}

func poolSnapshot(url string) config.Snapshot {
	return config.Snapshot{Revision: 1, Policy: routing.Policy{Enabled: true, Strategy: routing.StrategyBalanced, MaxFailoverAttempts: 1}, Routes: []config.Route{
		{ID: "provider", Model: "shared", Protocol: "chat_completions", BaseURL: url, UpstreamModel: "private", Enabled: true, Slots: []config.Slot{{ID: "A", Key: "secret-a"}, {ID: "B", Key: "secret-b"}}},
	}}
}
func TestGatewayAdaptivePoolFailover(t *testing.T) {
	var attempts []string
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		key := strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer ")
		attempts = append(attempts, key)
		if key == "secret-a" {
			http.Error(w, "private upstream failure", 503)
			return
		}
		io.WriteString(w, `{"choices":[{"message":{"content":"ok"}}],"usage":{"prompt_tokens":4,"completion_tokens":2}}`)
	}))
	defer upstream.Close()
	snapshot := poolSnapshot(upstream.URL)
	var records []Observation
	h := NewHandler(func() config.Snapshot { return snapshot }, func(record Observation) { records = append(records, record) })
	resp := doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[{"role":"user","content":"private prompt"}]}`, "local-test-key")
	if !slices.Equal(attempts, []string{"secret-a", "secret-b"}) || resp.Code != 200 || strings.Count(resp.Body.String(), `"ok"`) != 1 {
		t.Fatalf("attempts %v status %d body %s", attempts, resp.Code, resp.Body.String())
	}
	if len(records) != 1 || len(records[0].Attempts) != 2 || records[0].Result != "succeeded" || *records[0].Usage.InputTokens != 4 || *records[0].Usage.OutputTokens != 2 {
		t.Fatalf("records %#v", records)
	}
	data, _ := json.Marshal(records)
	for _, s := range []string{"secret-a", "secret-b", "private prompt", "private upstream failure"} {
		if strings.Contains(string(data), s) {
			t.Errorf("observation includes %q", s)
		}
	}
	preview, err := h.Preview(routing.PreviewRequest{ModelID: "shared"})
	if err != nil || len(preview.Candidates) != 2 || !preview.Candidates[0].Eligible || preview.Candidates[1].Eligible || !slices.Contains(preview.Candidates[1].ReasonCodes, "cooldown") {
		t.Fatalf("cooldown %v %v", preview, err)
	}
}
func TestGatewayPoolRotationAndPreview(t *testing.T) {
	var attempts []string
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		attempts = append(attempts, r.Header.Get("Authorization"))
		io.WriteString(w, "{}")
	}))
	defer upstream.Close()
	snapshot := poolSnapshot(upstream.URL)
	h := NewHandler(func() config.Snapshot { return snapshot }, nil)
	for range 4 {
		first, err := h.Preview(routing.PreviewRequest{ModelID: "shared"})
		if err != nil {
			t.Fatal(err)
		}
		second, err := h.Preview(routing.PreviewRequest{ModelID: "shared"})
		if err != nil || first.Candidates[0].ChannelID != second.Candidates[0].ChannelID {
			t.Fatal("preview advanced cursor")
		}
		resp := doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[]}`, "")
		if resp.Code != 200 {
			t.Fatal(resp.Body.String())
		}
	}
	if !slices.Equal(attempts, []string{"Bearer secret-a", "Bearer secret-b", "Bearer secret-a", "Bearer secret-b"}) {
		t.Fatalf("rotation %v", attempts)
	}
}
func TestGatewayStopsAfterObservableOutput(t *testing.T) {
	for _, chunk := range []string{`{"choices":[{"delta":{"content":"partial"}}]}`, `{"choices":[{"delta":{"reasoning_content":"partial"}}]}`, `{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{"}}]}}]}`, `{"choices":[],"usage":{"prompt_tokens":0,"completion_tokens":0}}`} {
		var calls atomic.Int32
		upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			calls.Add(1)
			w.Header().Set("Content-Type", "text/event-stream")
			io.WriteString(w, "data: "+chunk+"\n\n")
			w.(http.Flusher).Flush()
		}))
		snapshot := poolSnapshot(upstream.URL)
		var record Observation
		h := NewHandler(func() config.Snapshot { return snapshot }, func(o Observation) { record = o })
		resp := doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[],"stream":true}`, "")
		if calls.Load() != 1 || !strings.Contains(resp.Body.String(), chunk) || strings.Contains(resp.Body.String(), "[DONE]") || record.Result != "interrupted" {
			t.Fatalf("attempts %d, record %+v, body %s", calls.Load(), record, resp.Body.String())
		}
		upstream.Close()
	}
}
func TestGatewayStatefulAndAttemptLimit(t *testing.T) {
	for _, tc := range []struct {
		group, path, body string
		limit             int
	}{
		{"responses", "/v1/responses", `{"model":"shared","input":"hi","previous_response_id":"resp_123"}`, 1},
		{"responses", "/v1/responses", `{"model":"shared","input":"hi","store":true}`, 1},
		{"chat_completions", "/v1/chat/completions", `{"model":"shared","messages":[]}`, 0},
	} {
		var calls atomic.Int32
		upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { calls.Add(1); http.Error(w, "busy", 503) }))
		snap := poolSnapshot(upstream.URL)
		snap.Routes[0].Protocol = tc.group
		snap.Policy.MaxFailoverAttempts = tc.limit
		h := NewHandler(func() config.Snapshot { return snap }, nil)
		r := doExternalRequest(t, h, "POST", tc.path, tc.body, "")
		if r.Code != 503 || calls.Load() != 1 {
			t.Fatalf("%s code %d calls %d", tc.body, r.Code, calls.Load())
		}
		upstream.Close()
	}
}
func TestGatewayReadsIdleAndRequestLimits(t *testing.T) {
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		w.WriteHeader(200)
		w.(http.Flusher).Flush()
		<-r.Context().Done()
	}))
	defer upstream.Close()
	snap := poolSnapshot(upstream.URL)
	snap.StreamIdleTimeout = 25 * time.Millisecond
	snap.Policy.MaxFailoverAttempts = 0
	h := NewHandler(func() config.Snapshot { return snap }, nil)
	r := doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[],"stream":true}`, "")
	if r.Code != 502 {
		t.Fatalf("silent upstream status %d", r.Code)
	}
	r = doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[]}`+strings.Repeat(" ", int(requestBodyLimit)), "")
	if r.Code != 400 && r.Code != 413 {
		t.Fatalf("overlong body status %d", r.Code)
	}
}
func TestGatewayScoreEligibilityAndManualFailover(t *testing.T) {
	var calls []string
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls = append(calls, r.Header.Get("Authorization"))
		if strings.Contains(calls[len(calls)-1], "low") {
			http.Error(w, "busy", 503)
			return
		}
		io.WriteString(w, "{}")
	}))
	defer upstream.Close()
	base := poolSnapshot(upstream.URL)
	makeRoute := func(id string, cost int64) config.Route {
		r := base.Routes[0]
		r.ID = id
		r.Slots = []config.Slot{{ID: "main", Key: id}}
		r.Metrics = &routing.CandidateInput{Available: true, PricingKnown: true, EstimatedCostMicrosUSD: cost}
		return r
	}
	base.Routes = []config.Route{makeRoute("high", 900000), makeRoute("exhausted", 0), makeRoute("low", 1000)}
	z := 0
	base.Routes[1].QuotaRemainingBasisPoints = &z
	base.Policy.Strategy = routing.StrategyCost
	h := NewHandler(func() config.Snapshot { return base }, nil)
	p, err := h.Preview(routing.PreviewRequest{ModelID: "shared"})
	if err != nil || p.Candidates[0].ChannelID != "low/main" || p.Candidates[2].Eligible {
		t.Fatalf("%+v, %v", p, err)
	}
	r := doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[]}`, "")
	if r.Code != 200 || !slices.Equal(calls, []string{"Bearer low", "Bearer high"}) {
		t.Fatalf("scored attempts %v", calls)
	}
	calls = nil
	base.Routes = []config.Route{makeRoute("low", 0), makeRoute("high", 0)}
	base.Policy.Enabled = false
	base.Revision++
	r = doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[]}`, "")
	if r.Code != 200 || !slices.Equal(calls, []string{"Bearer low", "Bearer high"}) {
		t.Fatalf("manual attempts %v", calls)
	}
}
func TestGatewayHoldsLaneWhileSSEActive(t *testing.T) {
	var calls atomic.Int32
	arrived := make(chan struct{})
	release := make(chan struct{})
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		io.WriteString(w, "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\n\n")
		w.(http.Flusher).Flush()
		close(arrived)
		<-release
		io.WriteString(w, "data: [DONE]\n\n")
	}))
	defer upstream.Close()
	snap := poolSnapshot(upstream.URL)
	snap.Routes[0].Slots = snap.Routes[0].Slots[:1]
	snap.Routes[0].Concurrency = 1
	records := make(chan Observation, 2)
	h := NewHandler(func() config.Snapshot { return snap }, func(o Observation) { records <- o })
	done := make(chan struct{})
	go func() {
		doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","stream":true,"messages":[]}`, "")
		close(done)
	}()
	<-arrived
	r := httptest.NewRequest("POST", "/v1/chat/completions", strings.NewReader(`{"model":"shared","stream":true,"messages":[]}`))
	ctx, cancel := context.WithTimeout(r.Context(), 30*time.Millisecond)
	defer cancel()
	h.ServeHTTP(httptest.NewRecorder(), r.WithContext(ctx))
	canceled := <-records
	close(release)
	<-done
	if canceled.Result != "canceled" || len(canceled.Attempts) != 0 || calls.Load() != 1 {
		t.Fatalf("queued cancel %+v calls %d", canceled, calls.Load())
	}
}
func TestGatewayProviderKeyNeverLeavesFailureResponse(t *testing.T) {
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Cookie") != "" || r.Header.Get("X-Goog-Api-Key") != "" || r.Header.Get("X-Forwarded-For") != "" {
			t.Error("unexpected inbound headers")
		}
		w.Header().Set("X-Upstream-Diagnostic", "secret-a")
		http.Error(w, "credential secret-a is invalid", 401)
	}))
	defer upstream.Close()
	snap := poolSnapshot(upstream.URL)
	snap.Policy.MaxFailoverAttempts = 0
	h := NewHandler(func() config.Snapshot { return snap }, nil)
	r := httptest.NewRequest("POST", "/v1/chat/completions", strings.NewReader(`{"model":"shared","messages":[]}`))
	r.Header.Set("Cookie", "internal-session")
	r.Header.Set("X-Goog-Api-Key", "client-secret")
	r.Header.Set("X-Forwarded-For", "router")
	out := httptest.NewRecorder()
	h.ServeHTTP(out, r)
	if out.Code != 401 || strings.Contains(out.Body.String(), "secret-a") || out.Header().Get("X-Upstream-Diagnostic") != "" {
		t.Fatalf("credential in client response %d %v %q", out.Code, out.Header(), out.Body.String())
	}
}

func TestGatewayRotatesEligibleSlotsAcrossCompatibleEntries(t *testing.T) {
	var calls []string
	u := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		key := strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer ")
		calls = append(calls, key)
		if key == "secret-a" {
			http.Error(w, "busy", 503)
			return
		}
		io.WriteString(w, `{"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"ok"}]}]}`)
	}))
	defer u.Close()
	snap := poolSnapshot(u.URL)
	snap.Routes[0].Protocol = "responses"
	snap.Routes[0].Slots = append(snap.Routes[0].Slots, config.Slot{ID: "C", Key: "secret-c"})
	h := NewHandler(func() config.Snapshot { return snap }, nil)
	doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[]}`, "")
	for i := range 6 {
		if i%2 == 0 {
			doExternalRequest(t, h, "POST", "/v1/responses", `{"model":"shared","input":"hi","store":false}`, "")
		} else {
			doExternalRequest(t, h, "POST", "/v1/chat/completions", `{"model":"shared","messages":[]}`, "")
		}
	}
	want := []string{"secret-a", "secret-b", "secret-c", "secret-b", "secret-c", "secret-b", "secret-c", "secret-b"}
	if !slices.Equal(calls, want) {
		t.Fatalf("eligible-slot rotation %v", calls)
	}
}
