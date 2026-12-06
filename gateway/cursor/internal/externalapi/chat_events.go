package externalapi

import (
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"strings"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/model"
)

func indexOf(raw json.RawMessage) int { var index int; _ = json.Unmarshal(raw, &index); return index }
func (p *projection) responseTool(obj, item map[string]json.RawMessage) *streamTool {
	index := indexOf(obj["output_index"])
	id := rawString(obj["item_id"])
	if id == "" {
		id = rawString(item["id"])
	}
	key := p.indices[index]
	if id != "" && p.tools[id] != nil {
		key = id
	}
	if key == "" {
		key = id
		if key == "" {
			key = "output-" + strconv.Itoa(index)
		}
	}
	t := p.tool(key)
	p.indices[index] = key
	if id != "" {
		p.tools[id] = t
	}
	if callID := rawString(item["call_id"]); callID != "" {
		t.id = callID
	}
	if name := rawString(item["name"]); name != "" {
		t.name = name
	}
	return t
}
func (p *projection) argumentsSnapshot(t *streamTool, snapshot string, queue bool) error {
	if snapshot == "" {
		return nil
	}
	sent := t.args.Len()
	if sent > len(snapshot) || !strings.HasPrefix(snapshot, t.args.String()) {
		return errors.New("provider tool argument snapshot is inconsistent")
	}
	if sent < len(snapshot) {
		return p.toolFragment(t, snapshot[sent:], queue)
	}
	return nil
}
func (p *projection) responsesEvent(kind string, obj map[string]json.RawMessage) error {
	item := rawObject(obj["item"])
	switch kind {
	case "response.output_text.delta":
		return p.text("content", rawString(obj["delta"]))
	case "response.refusal.delta":
		return p.text("refusal", rawString(obj["delta"]))
	case "response.reasoning_summary_text.delta", "response.reasoning_text.delta":
		p.requiresTerminal = true
		key := reasoningSummaryKey(rawString(obj["item_id"]), indexOf(obj["output_index"]), indexOf(obj["summary_index"]))
		return p.emitReasoningSummaryEntry(key, rawString(obj["delta"]), true)
	case "response.output_item.added", "response.output_item.done":
		switch rawString(item["type"]) {
		case "function_call":
			t := p.responseTool(obj, item)
			if kind == "response.output_item.added" && !t.emitted && t.id != "" && t.name != "" {
				if err := p.toolFragment(t, "", false); err != nil {
					return err
				}
			}
			t.confirmed = t.confirmed || (kind == "response.output_item.done" && rawString(item["status"]) == "completed")
			return p.argumentsSnapshot(t, rawString(item["arguments"]), false)
		case "reasoning":
			p.requiresTerminal = true
			if kind == "response.output_item.done" {
				if err := p.emitReasoningSummarySnapshot(rawString(item["id"]), indexOf(obj["output_index"]), item["summary"]); err != nil {
					return err
				}
				return p.responseReasoningSignature(item)
			}
		}
	case "response.function_call_arguments.delta":
		return p.toolFragment(p.responseTool(obj, nil), rawString(obj["delta"]), false)
	case "response.function_call_arguments.done":
		return p.argumentsSnapshot(p.responseTool(obj, nil), rawString(obj["arguments"]), false)
	case "response.completed", "response.incomplete":
		response := rawObject(obj["response"])
		if response == nil {
			return errors.New("missing terminal response")
		}
		if rawString(response["status"]) == "" {
			response["status"], _ = json.Marshal(strings.TrimPrefix(kind, "response."))
		}
		m, reason, err := chatMessageFromJSON("responses", response, p.identity.id)
		if err != nil {
			return err
		}
		if m.Content != nil && len(*m.Content) > p.textBytes {
			if err := p.text("content", (*m.Content)[p.textBytes:]); err != nil {
				return err
			}
		}
		if len(m.Refusal) > p.refusalBytes {
			if err := p.text("refusal", m.Refusal[p.refusalBytes:]); err != nil {
				return err
			}
		}
		for index, item := range rawArray(response["output"]) {
			if rawString(item["type"]) == "reasoning" {
				if err := p.responseReasoningSignature(item); err != nil {
					return err
				}
				if err := p.emitReasoningSummarySnapshot(rawString(item["id"]), index, item["summary"]); err != nil {
					return err
				}
			}
			if rawString(item["type"]) != "function_call" {
				continue
			}
			if kind == "response.incomplete" && rawString(item["status"]) != "completed" {
				continue
			}
			t := p.responseTool(map[string]json.RawMessage{"output_index": json.RawMessage(strconv.Itoa(index))}, item)
			t.confirmed = true
			if err := p.argumentsSnapshot(t, rawString(item["arguments"]), false); err != nil {
				return err
			}
		}
		p.terminal = true
		if kind == "response.completed" {
			p.finish = "completed"
			if p.refusalBytes > 0 {
				p.finish = "refusal"
			}
		} else {
			p.finish = reason
		}
	case "response.failed", "error":
		return errors.New("provider rejected stream")
	}
	return nil
}
func (p *projection) anthropicEvent(kind string, obj map[string]json.RawMessage) error {
	p.messageBoundary.observe(kind, obj)
	key := "block-" + strconv.Itoa(indexOf(obj["index"]))
	switch kind {
	case "content_block_start":
		block := rawObject(obj["content_block"])
		switch rawString(block["type"]) {
		case "text":
			return p.text("content", rawString(block["text"]))
		case "thinking":
			return p.text("reasoning_content", rawString(block["thinking"]))
		case "tool_use":
			t := p.tool(key)
			t.id = rawString(block["id"])
			t.name = rawString(block["name"])
			input := jsonArguments(block["input"])
			if input == "{}" {
				input = ""
			}
			return p.toolFragment(t, input, true)
		}
	case "content_block_delta":
		d := rawObject(obj["delta"])
		switch rawString(d["type"]) {
		case "text_delta":
			return p.text("content", rawString(d["text"]))
		case "thinking_delta":
			return p.text("reasoning_content", rawString(d["thinking"]))
		case "signature_delta":
			sig := rawString(d["signature"])
			if sig != "" {
				return p.delta(map[string]any{"reasoning_signature": sig, "reasoning_signature_source": model.ReasoningSignatureSourceAnthropic})
			}
		case "input_json_delta":
			return p.toolFragment(p.tool(key), rawString(d["partial_json"]), true)
		}
	case "message_delta":
		if reason := rawString(rawObject(obj["delta"])["stop_reason"]); reason != "" {
			p.finish = reason
		}
	case "message_stop":
		if p.finish == "" {
			p.finish = "stop"
		}
		p.terminal = true
		if p.finish != "tool_use" {
			p.toolOrder = nil
		}
	case "error":
		return errors.New("provider rejected stream")
	}
	return nil
}
func (p *projection) geminiEvent(obj map[string]json.RawMessage) error {
	// Gemini can emit a usage-only frame after its final candidate.
	if p.terminal {
		return nil
	}
	candidates := rawArray(obj["candidates"])
	if len(candidates) == 0 {
		if rawString(rawObject(obj["promptFeedback"])["blockReason"]) != "" {
			p.terminal = true
			p.finish = "refusal"
		}
		return nil
	}
	c := candidates[0]
	for index, part := range rawArray(rawObject(c["content"])["parts"]) {
		key := "content"
		if string(part["thought"]) == "true" {
			key = "reasoning_content"
		}
		if err := p.text(key, rawString(part["text"])); err != nil {
			return err
		}
		if call := rawObject(part["functionCall"]); call != nil {
			tool := geminiTool(call, p.identity.id, index, rawString(part["thoughtSignature"]))
			if _, exists := p.tools[tool.ID]; exists {
				continue
			}
			t := p.tool(tool.ID)
			t.id = tool.ID
			t.name = tool.Function.Name
			t.signature = rawString(part["thoughtSignature"])
			if err := p.toolFragment(t, tool.Function.Arguments, true); err != nil {
				return err
			}
		}
	}
	if reason := rawString(c["finishReason"]); reason != "" {
		p.terminal = true
		p.finish = model.GeminiChatFinishReason(reason)
		if p.finish != "stop" {
			p.toolOrder = nil
		}
	}
	return nil
}

func extractOpenAIResponsesReasoningSummaryEntries(raw json.RawMessage) []string {
	if len(raw) == 0 {
		return nil
	}
	var entries []struct {
		Text string `json:"text,omitempty"`
	}
	if err := json.Unmarshal(raw, &entries); err != nil {
		return nil
	}
	parts := make([]string, 0, len(entries))
	for _, entry := range entries {
		if text := strings.TrimSpace(entry.Text); text != "" {
			parts = append(parts, text)
		}
	}
	return parts
}

func reasoningSummaryKey(itemID string, outputIndex int, summaryIndex int) string {
	itemKey := strings.TrimSpace(itemID)
	if itemKey == "" {
		itemKey = fmt.Sprintf("output:%d", outputIndex)
	}
	return fmt.Sprintf("%s:summary:%d", itemKey, summaryIndex)
}
func (p *projection) emitReasoningSummaryEntry(key string, summary string, incremental bool) error {
	if summary == "" || strings.TrimSpace(summary) == "" {
		return nil
	}
	if p.summaries == nil {
		p.summaries = map[string]string{}
	}
	previous, exists := p.summaries[key]
	if len(previous)+len(summary) > maxSSEEventSize {
		return errors.New("provider reasoning summary exceeds size limit")
	}
	forward := summary
	if incremental {
		p.summaries[key] = previous + summary
	} else if exists {
		switch {
		case summary == previous:
			return nil
		case strings.HasPrefix(summary, previous):
			forward = summary[len(previous):]
		case strings.HasPrefix(previous, summary):
			return nil
		default:
			return nil
		}
		p.summaries[key] = summary
	} else {
		p.summaries[key] = summary
	}
	if strings.TrimSpace(forward) == "" {
		return nil
	}
	if !exists && p.summariesStarted {
		forward = "\n" + forward
	}
	if err := p.text("reasoning_content", forward); err != nil {
		return err
	}
	p.summariesStarted = true
	return nil
}
func (p *projection) emitReasoningSummarySnapshot(itemID string, outputIndex int, raw json.RawMessage) error {
	for summaryIndex, summary := range extractOpenAIResponsesReasoningSummaryEntries(raw) {
		key := reasoningSummaryKey(itemID, outputIndex, summaryIndex)
		if err := p.emitReasoningSummaryEntry(key, summary, false); err != nil {
			return err
		}
	}
	return nil
}

func (p *projection) responseReasoningSignature(item map[string]json.RawMessage) error {
	sig := rawString(item["encrypted_content"])
	if sig == "" || sig == p.emittedSignature {
		return nil
	}
	p.emittedSignature = sig
	fields := map[string]any{"reasoning_signature": sig, "reasoning_signature_source": model.ReasoningSignatureSourceOpenAIResponses}
	for from, to := range map[string]string{"id": "openai_responses_reasoning_id", "status": "openai_responses_reasoning_status", "summary": "openai_responses_reasoning_summary"} {
		if raw := item[from]; len(raw) > 0 {
			fields[to] = raw
		}
	}
	return p.delta(fields)
}
