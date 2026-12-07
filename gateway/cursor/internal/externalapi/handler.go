package externalapi

import (
	"bytes"
	"context"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/model"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/modelchannel"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
	"io"
	"net/http"
	"strings"
	"time"
)

const (
	requestBodyLimit  int64 = 8 << 20
	responseBodyLimit int64 = 64 << 20
	publicRoutePrefix       = "/v1"
)

type protocol string

const (
	protocolChat      protocol = "chat"
	protocolResponses protocol = "responses"
	protocolMessages  protocol = "messages"
)

type Handler struct {
	snapshot func() config.Snapshot
	observe  func(Observation)
	router   model.Router
	client   *http.Client
}

func NewHandler(snapshot func() config.Snapshot, observe func(Observation)) *Handler {
	return &Handler{snapshot: snapshot, observe: observe, client: &http.Client{Timeout: 30 * time.Minute, CheckRedirect: func(_ *http.Request, _ []*http.Request) error { return http.ErrUseLastResponse }}}
}
func (h *Handler) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if h == nil || h.snapshot == nil {
		writeError(w, 503, "gateway configuration unavailable")
		return
	}
	switch {
	case r.Method == "GET" && r.URL.Path == "/v1/models":
		h.listModels(w)
	case r.Method == "POST" && r.URL.Path == "/v1/chat/completions":
		h.forward(w, r, protocolChat)
	case r.Method == "POST" && r.URL.Path == "/v1/messages":
		h.forward(w, r, protocolMessages)
	case r.Method == "POST" && r.URL.Path == "/v1/responses":
		h.forward(w, r, protocolResponses)
	default:
		writeError(w, 404, "path not found")
	}
}
func (h *Handler) listModels(w http.ResponseWriter) {
	seen := map[string]bool{}
	data := []map[string]any{}
	for _, r := range h.snapshot().Routes {
		if !r.Enabled || r.Provider() == "" || seen[r.Model] || len(r.Slots) == 0 {
			continue
		}
		seen[r.Model] = true
		data = append(data, map[string]any{"id": r.Model, "object": "model", "created": 0, "owned_by": r.ID})
	}
	writeJSON(w, 200, map[string]any{"object": "list", "data": data})
}
func (h *Handler) Preview(req routing.PreviewRequest) (routing.DecisionPreview, error) {
	if h.snapshot == nil {
		return routing.DecisionPreview{}, errors.New("gateway configuration unavailable")
	}
	p := h.router.Plan(h.snapshot(), routing.Request{ModelID: req.ModelID, RequestHash: "preview", SessionHash: req.SessionHash, Requirements: req.Requirements, EstimatedContextTokens: req.EstimatedContextTokens}, "chat", true)
	if len(p.Decision.Candidates) == 0 {
		return routing.DecisionPreview{}, errors.New("model not found")
	}
	return routing.DecisionPreview{DecisionID: p.Decision.DecisionID, Strategy: p.Policy.Strategy, Candidates: p.Decision.Candidates}, nil
}
func sessionHash(key []byte, proto protocol, body map[string]json.RawMessage) string {
	if len(key) == 0 || proto != protocolResponses {
		return ""
	}
	id := rawString(body["conversation"])
	if id == "" {
		id = rawString(rawObject(body["conversation"])["id"])
	}
	if !strings.HasPrefix(id, "conv_") || len(id) > 256 {
		return ""
	}
	mac := hmac.New(sha256.New, key)
	mac.Write([]byte("crs-cursor:responses-conversation\x00" + rawString(body["model"]) + "\x00" + id))
	return hex.EncodeToString(mac.Sum(nil))
}
func (h *Handler) forward(w http.ResponseWriter, r *http.Request, proto protocol) {
	started := time.Now()
	var random [16]byte
	rand.Read(random[:])
	id := hex.EncodeToString(random[:])
	w.Header().Set("X-Request-ID", id)
	record := Observation{RequestID: id, TimestampUnixMS: started.UnixMilli(), Attempts: []Attempt{}, Result: "failed"}
	var plan model.Plan
	defer func() {
		record.DurationMS = time.Since(started).Milliseconds()
		record.Decision.DecisionID = plan.Decision.DecisionID
		record.Decision.ModelID = record.ModelID
		record.Decision.Strategy = plan.Policy.Strategy
		record.Decision.TimestampUnixMS = record.TimestampUnixMS
		record.Decision.Candidates = plan.Decision.Candidates
		record.Decision.AttemptCount = len(record.Attempts)
		record.Decision.DurationMS = record.DurationMS
		record.Decision.Result = record.Result
		if record.Usage.InputTokens != nil {
			record.Decision.InputTokens = *record.Usage.InputTokens
		}
		if record.Usage.OutputTokens != nil {
			record.Decision.OutputTokens = *record.Usage.OutputTokens
		}
		if h.observe != nil {
			h.observe(record)
		}
	}()
	body, err := readJSONBody(r)
	if err != nil {
		record.ErrorCode = "invalid_request"
		writeError(w, 400, err.Error())
		return
	}
	requested, stream, err := requestMeta(proto, body)
	if err != nil {
		record.ErrorCode = "invalid_request"
		writeError(w, 400, err.Error())
		return
	}
	snapshot := h.snapshot()
	found, compatible := false, false
	for _, route := range snapshot.Routes {
		if route.Enabled && route.Model == requested && route.Provider() != "" {
			found = true
			compatible = compatible || route.Accepts(string(proto))
		}
	}
	if !found {
		record.ErrorCode = "model_not_found"
		writeError(w, 404, "model not found")
		return
	}
	record.ModelID = requested
	requestedSession := sessionHash(snapshot.SessionHashKey, proto, body)
	if !compatible {
		record.ErrorCode = "protocol_mismatch"
		writeError(w, 400, "configured model does not support this protocol")
		return
	}
	plan = h.router.Plan(snapshot, routing.Request{ModelID: requested, RequestHash: id, SessionHash: requestedSession, Requirements: requestRequirements(body)}, string(proto), false)
	last := callResult{status: 503, code: "no_eligible_slot"}
	err = h.router.Run(r.Context(), plan, model.ReplaySafe(string(proto), body), func(c config.Candidate) model.Outcome {
		begin := time.Now()
		last = h.attempt(w, r, proto, stream, body, c, snapshot.StreamIdleTimeout, begin)
		result := "failed"
		switch {
		case r.Context().Err() != nil:
			result = "canceled"
			last.code = "canceled"
		case last.code == "":
			result = "succeeded"
		case last.outcome.Committed:
			result = "interrupted"
		}
		record.Result = result
		record.ErrorCode = last.code
		record.Usage = last.usage.accounting(c.Route.Group())
		if !last.outcome.Attempted {
			return last.outcome
		}
		record.Decision.SelectedChannelID = c.ID()
		if last.outcome.Status >= 200 && last.outcome.Status < 300 {
			record.SessionHash = requestedSession
		}
		cost, currency := estimateCost(c.Route, record.Usage)
		record.Attempts = append(record.Attempts, Attempt{EstimatedCost: cost, Currency: currency, ProviderID: c.Route.ID, SlotID: c.Slot.ID, Status: last.outcome.Status, Result: result, ErrorCode: last.code, DurationMS: time.Since(begin).Milliseconds(), TTFTMS: last.outcome.TTFTMS, Usage: record.Usage})
		last.outcome.Success = result == "succeeded"
		return last.outcome
	})
	if err != nil || r.Context().Err() != nil {
		record.ErrorCode = "canceled"
		record.Result = "canceled"
		return
	}
	if last.outcome.Committed {
		return
	}
	record.ErrorCode = last.code
	if last.body != nil {
		copyResponseHeaders(w.Header(), last.headers)
		w.WriteHeader(last.status)
		_, _ = w.Write(last.body)
		return
	}
	if last.message == "" {
		last.message = strings.ReplaceAll(last.code, "_", " ")
	}
	writeError(w, last.status, last.message)
}

type callResult struct {
	outcome       model.Outcome
	code, message string
	status        int
	headers       http.Header
	body          []byte
	usage         Usage
}

func (h *Handler) attempt(w http.ResponseWriter, r *http.Request, proto protocol, stream bool, body map[string]json.RawMessage, c config.Candidate, idle time.Duration, begin time.Time) callResult {
	result := callResult{status: 502, code: "upstream_unavailable"}
	group := c.Route.Group()
	native := group == expectedGroup(proto) || (proto == protocolChat && group == modelchannel.ProtocolGroupChatCompletionsCompat)
	identity := chatIdentity{id: "chatcmpl-" + w.Header().Get("X-Request-ID"), model: c.Route.Model, created: begin.Unix()}

	plan, err := modelchannel.ResolveTransportPlan(modelchannel.TransportPlanInput{Provider: c.Route.Provider(), BaseURL: c.Route.BaseURL, ModelID: c.Route.UpstreamModel, ProtocolMode: "fixed", ProtocolGroup: group, Stream: stream})
	if err != nil {
		result.code = "invalid_upstream"
		return result
	}
	var encoded []byte
	if native {
		encoded, err = rewriteBody(body, c.Route.UpstreamModel)
	} else {
		encoded, err = model.EncodeChat(group, c.Route.UpstreamModel, c.Route.BaseURL, body)
	}
	if err != nil {
		result.code = "invalid_request"
		result.message = err.Error()
		result.status = 400
		return result
	}
	req, err := newRequest(r, plan.RequestURL, encoded, c)
	if err != nil {
		result.code = "invalid_upstream"
		return result
	}
	var headerTimer *time.Timer
	if stream {
		ctx, cancel := context.WithCancel(req.Context())
		defer cancel()
		req = req.WithContext(ctx)
		if idle <= 0 {
			idle = 90 * time.Second
		}
		headerTimer = time.AfterFunc(idle, cancel)
	}
	result.outcome.Attempted = true
	resp, err := h.client.Do(req)
	if headerTimer != nil && !headerTimer.Stop() {
		if resp != nil {
			resp.Body.Close()
		}
		result.code = "upstream_timeout"
		result.outcome.TransportFailure = true
		return result
	}
	if err != nil {
		result.outcome.TransportFailure = true
		return result
	}
	defer resp.Body.Close()
	result.outcome.Status = resp.StatusCode
	result.outcome.Headers = resp.Header
	if stream && resp.StatusCode >= 200 && resp.StatusCode < 300 {
		if native {
			return nativeStream(w, resp, group, idle, begin, result, c.Route.Slots)
		}
		return convertedStream(w, resp, group, c.Route.BaseURL, idle, begin, identity, includeChatUsage(body), result)
	}
	payload, err := io.ReadAll(io.LimitReader(resp.Body, responseBodyLimit+1))
	if err != nil || int64(len(payload)) > responseBodyLimit {
		result.code = "invalid_upstream_response"
		result.outcome.TransportFailure = err != nil
		return result
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		result.status = resp.StatusCode
		result.headers = resp.Header
		result.body = redactCredentials(payload, c.Route.Slots)
		result.code = statusCode(resp.StatusCode)
		return result
	}
	obj := rawObject(payload)
	result.usage.observe(group, obj)
	if status, failed := providerEnvelopeFailure(obj, ""); failed {
		result.failEnvelope(status)
		if native {
			result.status = resp.StatusCode
			result.headers = resp.Header
			result.body = redactCredentials(payload, c.Route.Slots)
		}
		return result
	}
	if native {
		copyResponseHeaders(w.Header(), resp.Header)
	} else {
		message, finish, err := chatMessageFromJSON(group, obj, identity.id)
		if err != nil {
			result.code = "invalid_upstream_response"
			return result
		}
		converted := identity.envelope("chat.completion", []map[string]any{{"index": 0, "message": message, "finish_reason": finish}})
		converted.Usage = result.usage.chat(group)
		payload, err = json.Marshal(converted)
		if err != nil {
			result.code = "invalid_upstream_response"
			return result
		}
		w.Header().Set("Content-Type", "application/json")
	}
	w.WriteHeader(resp.StatusCode)
	result.outcome.Committed = true
	if _, err := w.Write(payload); err != nil {
		result.code = "client_write_failed"
		return result
	}
	result.code = ""
	return result
}
func statusCode(status int) string {
	switch status {
	case 401, 403:
		return "upstream_auth"
	case 402:
		return "upstream_quota"
	case 429:
		return "upstream_rate_limit"
	default:
		if status >= 500 {
			return "upstream_unavailable"
		}
		return "upstream_rejected"
	}
}
func rewriteBody(body map[string]json.RawMessage, modelID string) ([]byte, error) {
	copied := make(map[string]json.RawMessage, len(body))
	for k, v := range body {
		copied[k] = v
	}
	copied["model"], _ = json.Marshal(strings.TrimSpace(modelID))
	return json.Marshal(copied)
}
func newRequest(incoming *http.Request, target string, body []byte, c config.Candidate) (*http.Request, error) {
	request, err := http.NewRequestWithContext(incoming.Context(), http.MethodPost, target, bytes.NewReader(body))
	if err != nil {
		return nil, err
	}
	for _, name := range []string{"Accept", "Anthropic-Version", "Anthropic-Beta", "OpenAI-Beta"} {
		for _, v := range incoming.Header.Values(name) {
			request.Header.Add(name, v)
		}
	}
	request.Header.Set("Content-Type", "application/json")
	switch c.Route.Provider() {
	case "anthropic":
		mode := c.Route.AnthropicAuthMode
		if mode == "" {
			mode = modelchannel.AnthropicAuthModeAPIKey
		}
		for k, values := range modelchannel.AnthropicGeneratedAuthHeaders(target, mode, c.Slot.Key) {
			request.Header[k] = values
		}
		if request.Header.Get("anthropic-version") == "" {
			request.Header.Set("anthropic-version", "2023-06-01")
		}
	case "gemini":
		request.Header.Set("x-goog-api-key", c.Slot.Key)
	default:
		request.Header.Set("Authorization", "Bearer "+modelchannel.AnthropicAuthToken(c.Slot.Key))
	}
	return request, nil
}
func readJSONBody(r *http.Request) (map[string]json.RawMessage, error) {
	if r.Body == nil {
		return nil, errors.New("request body is required")
	}
	raw, err := io.ReadAll(io.LimitReader(r.Body, requestBodyLimit+1))
	if err != nil || int64(len(raw)) > requestBodyLimit {
		return nil, errors.New("request body exceeds size limit")
	}
	var body map[string]json.RawMessage
	if err := json.Unmarshal(raw, &body); err != nil || body == nil {
		return nil, errors.New("request body must be a JSON object")
	}
	return body, nil
}
func requestMeta(proto protocol, body map[string]json.RawMessage) (string, bool, error) {
	var modelID string
	if raw, ok := body["model"]; ok && json.Unmarshal(raw, &modelID) == nil {
		modelID = strings.TrimSpace(modelID)
	}
	if modelID == "" {
		return "", false, errors.New("model is required")
	}
	stream := false
	if raw, ok := body["stream"]; ok {
		if err := json.Unmarshal(raw, &stream); err != nil {
			return "", false, errors.New("stream must be a boolean")
		}
	}
	switch proto {
	case protocolChat:
		if !jsonArray(body["messages"]) {
			return "", false, errors.New("messages must be an array")
		}
	case protocolResponses:
		if raw, ok := body["input"]; !ok || (len(bytes.TrimSpace(raw)) == 0 || (bytes.TrimSpace(raw)[0] != '"' && bytes.TrimSpace(raw)[0] != '[')) {
			return "", false, errors.New("input must be a string or an array")
		}
	case protocolMessages:
		if !jsonArray(body["messages"]) {
			return "", false, errors.New("messages must be an array")
		}
	default:
		return "", false, errors.New("unsupported protocol")
	}
	return modelID, stream, nil
}

func jsonArray(raw json.RawMessage) bool {
	return len(raw) > 0 && raw[0] == '['
}

func expectedGroup(proto protocol) string {
	switch proto {
	case protocolChat:
		return modelchannel.ProtocolGroupChatCompletions
	case protocolResponses:
		return modelchannel.ProtocolGroupResponses
	case protocolMessages:
		return modelchannel.ProtocolGroupAnthropicMessages
	default:
		return ""
	}
}

func redactCredentials(body []byte, slots []config.Slot) []byte {
	for _, slot := range slots {
		key := strings.TrimSpace(slot.Key)
		if key == "" {
			continue
		}
		body = bytes.ReplaceAll(body, []byte(key), []byte("[redacted]"))
		escaped, _ := json.Marshal(key)
		body = bytes.ReplaceAll(body, escaped[1:len(escaped)-1], []byte("[redacted]"))
	}
	return body
}
func copyResponseHeaders(dst, src http.Header) {
	for _, name := range []string{"Content-Type", "Cache-Control", "Retry-After", "Retry-After-Ms", "OpenAI-Processing-Ms"} {
		for _, v := range src.Values(name) {
			dst.Add(name, v)
		}
	}
}

func writeError(w http.ResponseWriter, status int, message string) {
	writeJSON(w, status, map[string]any{"error": map[string]string{
		"message": message,
		"type":    map[bool]string{true: "invalid_request_error", false: "server_error"}[status >= 400 && status < 500],
	}})
}

func writeJSON(w http.ResponseWriter, status int, value any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(value)
}
