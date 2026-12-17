package externalapi

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/model"
)

type chatTool struct {
	ID       string                      `json:"id"`
	Type     string                      `json:"type"`
	Function model.ToolCallFunctionShape `json:"function"`
	Extra    map[string]any              `json:"extra_content,omitempty"`
}
type chatMessage struct {
	SignatureSource  string          `json:"reasoning_signature_source,omitempty"`
	ReasoningID      string          `json:"openai_responses_reasoning_id,omitempty"`
	ReasoningStatus  string          `json:"openai_responses_reasoning_status,omitempty"`
	ReasoningSummary json.RawMessage `json:"openai_responses_reasoning_summary,omitempty"`
	Role             string          `json:"role"`
	Content          *string         `json:"content"`
	Reasoning        string          `json:"reasoning_content,omitempty"`
	Signature        string          `json:"reasoning_signature,omitempty"`
	Refusal          string          `json:"refusal,omitempty"`
	Tools            []chatTool      `json:"tool_calls,omitempty"`
}
type chatEnvelope struct {
	ID      string           `json:"id"`
	Object  string           `json:"object"`
	Created int64            `json:"created"`
	Model   string           `json:"model"`
	Choices []map[string]any `json:"choices"`
	Usage   map[string]any   `json:"usage,omitempty"`
}
type chatIdentity struct {
	id, model string
	created   int64
}

func (i chatIdentity) envelope(object string, choices []map[string]any) chatEnvelope {
	return chatEnvelope{ID: i.id, Object: object, Created: i.created, Model: i.model, Choices: choices}
}
func addCounters(first *int64, additional ...*int64) *int64 {
	if first == nil {
		return nil
	}
	sum := *first
	for _, item := range additional {
		if item != nil {
			sum += *item
		}
	}
	return &sum
}
func (u Usage) chat(group string) map[string]any {
	input, output := u.InputTokens, u.OutputTokens
	switch group {
	case "messages":
		input = addCounters(input, u.CacheReadTokens, u.CacheWriteTokens)
	case "gemini_native":
		input, output = u.geminiTotals()
	}
	fields := map[string]any{}
	if input != nil {
		fields["prompt_tokens"] = *input
	}
	if output != nil {
		fields["completion_tokens"] = *output
	}
	if input != nil && output != nil {
		fields["total_tokens"] = *input + *output
	}
	if u.CacheReadTokens != nil || u.CacheWriteTokens != nil {
		details := map[string]any{}
		if u.CacheReadTokens != nil {
			details["cached_tokens"] = *u.CacheReadTokens
		}
		if u.CacheWriteTokens != nil {
			details["cache_creation_tokens"] = *u.CacheWriteTokens
		}
		fields["prompt_tokens_details"] = details
	}
	if u.ReasoningTokens != nil {
		fields["completion_tokens_details"] = map[string]any{"reasoning_tokens": *u.ReasoningTokens}
	}
	return fields
}
func rawArray(r json.RawMessage) []map[string]json.RawMessage {
	var v []map[string]json.RawMessage
	_ = json.Unmarshal(r, &v)
	return v
}

func appendText(m *chatMessage, value string) {
	if value == "" {
		return
	}
	if m.Content == nil {
		m.Content = new(string)
	}
	*m.Content += value
}
func chatFinish(reason string, tools int) (string, error) {
	switch reason {
	case "stop", "stop_sequence", "end_turn", "pause_turn", "completed", "tool_use", "tool_calls":
		if tools > 0 {
			return "tool_calls", nil
		}
		return "stop", nil
	case "length", "max_tokens", "max_output_tokens", "model_context_window_exceeded":
		return "length", nil
	case "refusal", "content_filter", "safety":
		return "content_filter", nil
	default:
		return "", errors.New("missing or unrecognized provider terminal state")
	}
}

func chatMessageFromJSON(group string, obj map[string]json.RawMessage, requestID string) (chatMessage, string, error) {
	m := chatMessage{Role: "assistant"}
	var reason string
	switch group {
	case "responses":
		reason = rawString(obj["status"])
		if reason == "incomplete" {
			reason = rawString(rawObject(obj["incomplete_details"])["reason"])
		}
		for _, item := range rawArray(obj["output"]) {
			switch rawString(item["type"]) {
			case "message":
				for _, part := range rawArray(item["content"]) {
					switch rawString(part["type"]) {
					case "output_text":
						appendText(&m, rawString(part["text"]))
					case "refusal":
						m.Refusal += rawString(part["refusal"])
					}
				}
			case "reasoning":
				summary := strings.Join(extractOpenAIResponsesReasoningSummaryEntries(item["summary"]), "\n")
				if summary != "" {
					if m.Reasoning != "" {
						m.Reasoning += "\n"
					}
					m.Reasoning += summary
				}
				m.Signature = rawString(item["encrypted_content"])
				if m.Signature != "" {
					m.SignatureSource = model.ReasoningSignatureSourceOpenAIResponses
					m.ReasoningID = rawString(item["id"])
					m.ReasoningStatus = rawString(item["status"])
					m.ReasoningSummary = item["summary"]
				}
			case "function_call":
				status := rawString(item["status"])
				if status == "in_progress" || status == "incomplete" || (rawString(obj["status"]) == "incomplete" && status != "completed") {
					continue
				}
				m.Tools = append(m.Tools, newChatTool(rawString(item["call_id"]), rawString(item["name"]), rawString(item["arguments"]), ""))
			}
		}
		if m.Content == nil {
			appendText(&m, rawString(obj["output_text"]))
		}
		if m.Refusal != "" {
			reason = "refusal"
		}
	case "messages":
		reason = rawString(obj["stop_reason"])
		for _, part := range rawArray(obj["content"]) {
			switch rawString(part["type"]) {
			case "text":
				appendText(&m, rawString(part["text"]))
			case "thinking":
				m.Reasoning += rawString(part["thinking"])
				m.Signature = rawString(part["signature"])
				if m.Signature != "" {
					m.SignatureSource = model.ReasoningSignatureSourceAnthropic
				}
			case "tool_use":
				if reason == "tool_use" {
					m.Tools = append(m.Tools, newChatTool(rawString(part["id"]), rawString(part["name"]), jsonArguments(part["input"]), ""))
				}
			}
		}
	case "gemini_native":
		candidates := rawArray(obj["candidates"])
		if len(candidates) == 0 {
			if blocked := rawString(rawObject(obj["promptFeedback"])["blockReason"]); blocked != "" {
				reason = "refusal"
			} else {
				return m, "", errors.New("missing candidate")
			}
			break
		}
		rawFinish := rawString(candidates[0]["finishReason"])
		if rawFinish != "" {
			reason = model.GeminiChatFinishReason(rawFinish)
		}
		for index, part := range rawArray(rawObject(candidates[0]["content"])["parts"]) {
			if string(part["thought"]) == "true" {
				m.Reasoning += rawString(part["text"])
			} else {
				appendText(&m, rawString(part["text"]))
			}
			if call := rawObject(part["functionCall"]); call != nil && reason == "stop" {
				m.Tools = append(m.Tools, geminiTool(call, requestID, index, rawString(part["thoughtSignature"])))
			}
		}
	}
	if m.Refusal != "" || reason == "refusal" || reason == "content_filter" {
		m.Tools = nil
	}
	for _, tool := range m.Tools {
		if tool.ID == "" || tool.Function.Name == "" || !json.Valid([]byte(tool.Function.Arguments)) {
			return m, "", errors.New("invalid provider tool call")
		}
	}
	finish, err := chatFinish(reason, len(m.Tools))
	return m, finish, err
}
func jsonArguments(raw json.RawMessage) string {
	if len(raw) == 0 || string(raw) == "null" {
		return "{}"
	}
	var buf bytes.Buffer
	if json.Compact(&buf, raw) != nil {
		return ""
	}
	return buf.String()
}
func newChatTool(id, name, args, signature string) chatTool {
	t := chatTool{ID: id, Type: "function", Function: model.ToolCallFunctionShape{Name: name, Arguments: args}}
	if signature != "" {
		t.Extra = map[string]any{"google": map[string]any{"thought_signature": signature}}
	}
	return t
}
func geminiTool(call map[string]json.RawMessage, requestID string, ordinal int, signature string) chatTool {
	id := rawString(call["id"])
	args := jsonArguments(call["args"])
	name := rawString(call["name"])
	if id == "" {
		id = model.GeminiToolID(requestID, name, args, ordinal)
	}
	return newChatTool(id, name, args, signature)
}
func includeChatUsage(body map[string]json.RawMessage) bool {
	return string(rawObject(body["stream_options"])["include_usage"]) == "true"
}

// Each provider event is projected once. An emitted HTTP header or chunk closes the retry window.
type projection struct {
	allowResponsesDone                      bool
	emittedSignature                        string
	summaries                               map[string]string
	summariesStarted                        bool
	messageBoundary                         anthropicBoundary
	markToken                               func()
	group                                   string
	identity                                chatIdentity
	usage                                   Usage
	includeUsage                            bool
	began, terminal, requiresTerminal       bool
	finish                                  string
	textBytes, reasoningBytes, refusalBytes int
	tools                                   map[string]*streamTool
	indices                                 map[int]string
	toolOrder                               []*streamTool
	emit                                    func(any) error
}
type streamTool struct {
	index               int
	id, name, signature string
	args                strings.Builder
	fragments           []string
	emitted, confirmed  bool
}

func (p *projection) delta(fields map[string]any) error {
	if !p.began {
		p.began = true
		fields["role"] = "assistant"
	}
	choices := []map[string]any{{"index": 0, "delta": fields, "finish_reason": nil}}
	return p.emit(p.identity.envelope("chat.completion.chunk", choices))
}
func (p *projection) text(key, value string) error {
	if value == "" {
		return nil
	}
	p.markToken()
	switch key {
	case "content":
		p.textBytes += len(value)
	case "reasoning_content":
		p.reasoningBytes += len(value)
	case "refusal":
		p.refusalBytes += len(value)
	}
	return p.delta(map[string]any{key: value})
}
func (p *projection) tool(key string) *streamTool {
	if t := p.tools[key]; t != nil {
		return t
	}
	t := &streamTool{index: len(p.toolOrder)}
	p.tools[key] = t
	p.toolOrder = append(p.toolOrder, t)
	return t
}
func (p *projection) writeTool(t *streamTool, fragment string) error {
	fn := map[string]any{"arguments": fragment}
	call := map[string]any{"index": t.index, "function": fn}
	if !t.emitted {
		call["id"] = t.id
		call["type"] = "function"
		fn["name"] = t.name
		t.emitted = true
		if t.signature != "" {
			call["extra_content"] = map[string]any{"google": map[string]any{"thought_signature": t.signature}}
		}
	}
	return p.delta(map[string]any{"tool_calls": []any{call}})
}
func (p *projection) toolFragment(t *streamTool, fragment string, queue bool) error {
	if t.id != "" || fragment != "" {
		p.markToken()
	}
	if t.args.Len()+len(fragment) > maxSSEEventSize {
		return errors.New("provider tool arguments exceed size limit")
	}
	t.args.WriteString(fragment)
	if queue || t.id == "" || t.name == "" {
		t.fragments = append(t.fragments, fragment)
		// Anthropic can revoke tool blocks at its message terminal. Commit the
		// assistant role now, then release valid call fragments at that terminal.
		if !p.began {
			return p.delta(map[string]any{})
		}
		return nil
	}
	for _, prior := range t.fragments {
		if err := p.writeTool(t, prior); err != nil {
			return err
		}
	}
	t.fragments = nil
	return p.writeTool(t, fragment)
}
func (p *projection) finalize(reason string) error {
	var complete int
	for _, t := range p.toolOrder {
		if reason == "refusal" || reason == "content_filter" {
			break
		}
		if reason != "completed" && reason != "stop" && reason != "tool_use" && !t.confirmed {
			continue
		}
		if t.id == "" || t.name == "" {
			return errors.New("incomplete provider tool identity")
		}
		if t.args.Len() == 0 {
			t.args.WriteString("{}")
			t.fragments = append(t.fragments, "{}")
		}
		if !json.Valid([]byte(t.args.String())) {
			return errors.New("incomplete provider tool arguments")
		}
		for _, fragment := range t.fragments {
			if err := p.writeTool(t, fragment); err != nil {
				return err
			}
		}
		if !t.emitted {
			if err := p.writeTool(t, t.args.String()); err != nil {
				return err
			}
		}
		complete++
	}
	finish, err := chatFinish(reason, complete)
	if err != nil {
		return err
	}
	if !p.began {
		if err := p.delta(map[string]any{}); err != nil {
			return err
		}
	}
	if err := p.emit(p.identity.envelope("chat.completion.chunk", []map[string]any{{"index": 0, "delta": map[string]any{}, "finish_reason": finish}})); err != nil {
		return err
	}
	if p.includeUsage && len(p.usage.chat(p.group)) > 0 {
		last := p.identity.envelope("chat.completion.chunk", []map[string]any{})
		last.Usage = p.usage.chat(p.group)
		if err := p.emit(last); err != nil {
			return err
		}
	}
	return p.emit("[DONE]")
}
func (p *projection) consume(e sseEvent) error {
	if len(e.data) == 0 {
		return nil
	}
	if string(bytes.TrimSpace(e.data)) == "[DONE]" {
		// Some Responses-compatible services use the Chat sentinel for a complete text-only reply.
		if p.group == "responses" && p.allowResponsesDone && p.began && !p.requiresTerminal && len(p.toolOrder) == 0 {
			p.terminal = true
			p.finish = "stop"
			return nil
		}
		if !p.terminal {
			return io.ErrUnexpectedEOF
		}
		return nil
	}
	obj := rawObject(e.data)
	if obj == nil {
		return errors.New("invalid provider SSE JSON")
	}
	if errorObject := obj["error"]; len(errorObject) != 0 && string(errorObject) != "null" {
		return errors.New("provider stream error")
	}
	p.usage.observe(p.group, obj)
	kind := rawString(obj["type"])
	if kind == "" {
		kind = e.name
	}
	switch p.group {
	case "responses":
		return p.responsesEvent(kind, obj)
	case "messages":
		return p.anthropicEvent(kind, obj)
	case "gemini_native":
		return p.geminiEvent(obj)
	}
	return errors.New("unknown provider group")
}
func convertedStream(w http.ResponseWriter, resp *http.Response, group, baseURL string, idle time.Duration, begin time.Time, id chatIdentity, includeUsage bool, result callResult) callResult {
	if idle <= 0 {
		idle = 90 * time.Second
	}
	reader := bufio.NewReader(idleReader{body: resp.Body, timeout: idle})
	markToken := func() {
		if result.outcome.TTFTMS == 0 {
			result.outcome.TTFTMS = max(1, time.Since(begin).Milliseconds())
		}
	}
	emit := func(chunk any) error {
		var data []byte
		if chunk == "[DONE]" {
			data = []byte("[DONE]")
		} else {
			var err error
			data, err = json.Marshal(chunk)
			if err != nil {
				return err
			}
		}
		if !result.outcome.Committed {
			w.Header().Set("Content-Type", "text/event-stream")
			w.Header().Set("Cache-Control", "no-cache")
			w.WriteHeader(200)
			result.outcome.Committed = true
		}
		if _, err := fmt.Fprintf(w, "data: %s\n\n", data); err != nil {
			return err
		}
		if f, ok := w.(http.Flusher); ok {
			f.Flush()
		}
		return nil
	}
	p := newProjection(group, baseURL, id, includeUsage, markToken, emit)
	for {
		ev, err := readSSE(reader)
		if agentJSON(w, ev, group, &result) {
			return result
		}
		if obj := rawObject(ev.data); obj != nil || ev.name == "error" {
			if sink, ok := w.(*agentSink); ok && group == "responses" {
				sink.observeResponse(ev.name, obj)
			}
			if status, failed := providerEnvelopeFailure(obj, ev.name); failed {
				result.failEnvelope(status)
				p.usage.observe(group, obj)
				result.usage = p.usage
				if result.outcome.Committed {
					_ = p.emit(map[string]any{"error": map[string]string{"code": result.code, "message": "Upstream stream interrupted"}})
				}
				return result
			}
		}
		if processErr := p.consume(ev); processErr != nil {
			err = processErr
		}
		// A tool may be buffered before its ID or arguments arrive. The
		// desktop bridge must not switch providers past this boundary.
		if len(p.toolOrder) != 0 {
			if sink, ok := w.(*agentSink); ok {
				sink.toolSeen = true
			}
		}
		result.usage = p.usage
		if errors.Is(err, io.EOF) && group == "messages" && p.messageBoundary.complete() {
			p.terminal = true
			if p.finish != "tool_use" {
				p.toolOrder = nil
			}
		}
		if p.terminal && (p.group != "gemini_native" || errors.Is(err, io.EOF) || string(bytes.TrimSpace(ev.data)) == "[DONE]") {
			if err == nil || errors.Is(err, io.EOF) {
				if err = p.finalize(p.finish); err == nil {
					result.code = ""
					return result
				}
			}
		}
		if err != nil {
			result.code = "stream_interrupted"
			result.outcome.TransportFailure = true
			if result.outcome.Committed {
				_ = p.emit(map[string]any{"error": map[string]string{"code": "stream_interrupted", "message": "Upstream stream interrupted"}})
			}
			return result
		}
	}
}

func newProjection(group, baseURL string, id chatIdentity, includeUsage bool, markToken func(), emit func(any) error) *projection {
	return &projection{group: group, allowResponsesDone: model.AllowResponsesDone(baseURL), identity: id, includeUsage: includeUsage, tools: map[string]*streamTool{}, indices: map[int]string{}, markToken: markToken, emit: emit}
}
