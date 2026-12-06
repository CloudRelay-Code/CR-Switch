package model

import (
	"encoding/json"
	"fmt"
	"strings"
)

type anthropicMessage struct {
	Role    string           `json:"role"`
	Content []map[string]any `json:"content"`
}

func normalizeAnthropicProviderMessages(input []Message, thinkingEnabled bool) ([]string, []anthropicMessage, error) {
	systemParts := make([]string, 0, len(input))
	messages := make([]anthropicMessage, 0, len(input))
	pendingToolResults := make([]map[string]any, 0, 2)
	flushToolResults := func() {
		if len(pendingToolResults) == 0 {
			return
		}
		messages = append(messages, anthropicMessage{
			Role:    "user",
			Content: append([]map[string]any(nil), pendingToolResults...),
		})
		pendingToolResults = pendingToolResults[:0]
	}

	for _, message := range input {
		role := strings.TrimSpace(message.Role)
		switch role {
		case "system", "developer":
			if hasImageContentParts(message.ContentParts) {
				return nil, nil, fmt.Errorf("anthropic system message does not support image content")
			}
			content := message.Content
			if strings.TrimSpace(content) == "" && len(message.ContentParts) > 0 {
				content = collapseTextContentParts(message.ContentParts)
			}
			if strings.TrimSpace(content) != "" {
				systemParts = append(systemParts, content)
			}
		case "tool":
			toolUseID := strings.TrimSpace(message.ToolCallID)
			if toolUseID == "" {
				return nil, nil, fmt.Errorf("anthropic tool message requires tool_call_id")
			}
			pendingToolResults = append(pendingToolResults, map[string]any{
				"type":        "tool_result",
				"tool_use_id": toolUseID,
				"content":     protocolMessageText(message),
			})
		case "user", "assistant":
			flushToolResults()
			contentBlocks, err := anthropicProviderContentBlocks(message, thinkingEnabled)
			if err != nil {
				return nil, nil, err
			}
			blocks := make([]map[string]any, 0, len(contentBlocks)+len(message.ToolCalls))
			blocks = append(blocks, contentBlocks...)
			if role == "assistant" {
				for _, toolCall := range message.ToolCalls {
					inputJSON, err := decodeAnthropicToolInput(toolCall.Function.Arguments)
					if err != nil {
						return nil, nil, err
					}
					blocks = append(blocks, map[string]any{
						"type":  "tool_use",
						"id":    strings.TrimSpace(toolCall.ID),
						"name":  strings.TrimSpace(toolCall.Function.Name),
						"input": inputJSON,
					})
				}
			}
			if len(blocks) == 0 {
				continue
			}
			if role == "assistant" && mergeAnthropicAssistantToolUseWithPrevious(&messages, message, blocks) {
				continue
			}
			messages = append(messages, anthropicMessage{
				Role:    role,
				Content: blocks,
			})
		default:
			flushToolResults()
			if strings.TrimSpace(message.Content) == "" {
				continue
			}
			messages = append(messages, anthropicMessage{
				Role: "user",
				Content: []map[string]any{{
					"type": "text",
					"text": message.Content,
				}},
			})
		}
	}
	flushToolResults()
	return systemParts, messages, nil
}

func anthropicProviderContentBlocks(message Message, thinkingEnabled bool) ([]map[string]any, error) {
	blocks, err := anthropicContentBlocks(message)
	if err != nil {
		return nil, err
	}
	if !shouldIncludeAnthropicThinkingBlock(message, thinkingEnabled) {
		return blocks, nil
	}

	thinkingBlock := map[string]any{
		"type":     "thinking",
		"thinking": message.ReasoningContent,
	}
	if signature := anthropicThinkingSignature(message); signature != "" {
		thinkingBlock["signature"] = signature
	}
	return append([]map[string]any{thinkingBlock}, blocks...), nil
}

func mergeAnthropicAssistantToolUseWithPrevious(messages *[]anthropicMessage, message Message, blocks []map[string]any) bool {
	if messages == nil || len(*messages) == 0 {
		return false
	}
	if strings.TrimSpace(message.Role) != "assistant" || len(message.ToolCalls) == 0 {
		return false
	}
	if strings.TrimSpace(message.Content) != "" || len(message.ContentParts) > 0 {
		return false
	}
	reasoning := strings.TrimSpace(message.ReasoningContent)
	signature := anthropicThinkingSignature(message)
	if reasoning == "" {
		return false
	}
	last := &(*messages)[len(*messages)-1]
	if strings.TrimSpace(last.Role) != "assistant" || !anthropicMessageHasLeadingThinking(*last, reasoning, signature) {
		return false
	}
	toolUseBlocks := make([]map[string]any, 0, len(blocks))
	for _, block := range blocks {
		if strings.TrimSpace(anthropicStringField(block, "type")) == "thinking" {
			continue
		}
		toolUseBlocks = append(toolUseBlocks, block)
	}
	if len(toolUseBlocks) == 0 {
		return false
	}
	last.Content = append(last.Content, toolUseBlocks...)
	return true
}

func anthropicMessageHasLeadingThinking(message anthropicMessage, reasoning string, signature string) bool {
	if len(message.Content) == 0 {
		return false
	}
	first := message.Content[0]
	if strings.TrimSpace(anthropicStringField(first, "type")) != "thinking" {
		return false
	}
	return strings.TrimSpace(anthropicStringField(first, "thinking")) == reasoning && strings.TrimSpace(anthropicStringField(first, "signature")) == signature
}

func anthropicThinkingSignature(message Message) string {
	signature := strings.TrimSpace(message.ReasoningSignature)
	if signature == "" {
		return ""
	}
	source := strings.TrimSpace(message.ReasoningSignatureSource)
	if source == "" || source == ReasoningSignatureSourceAnthropic {
		return signature
	}
	return ""
}

func anthropicStringField(payload map[string]any, key string) string {
	if len(payload) == 0 || strings.TrimSpace(key) == "" {
		return ""
	}
	value, ok := payload[key]
	if !ok {
		return ""
	}
	text, ok := value.(string)
	if !ok {
		return ""
	}
	return text
}

func shouldIncludeAnthropicThinkingBlock(message Message, thinkingEnabled bool) bool {
	if !thinkingEnabled {
		return false
	}
	if strings.TrimSpace(message.Role) != "assistant" {
		return false
	}
	if strings.TrimSpace(message.ReasoningContent) == "" {
		return false
	}
	return true
}

func decodeAnthropicToolInput(arguments string) (any, error) {
	trimmed := strings.TrimSpace(arguments)
	if trimmed == "" {
		return map[string]any{}, nil
	}
	var value any
	if err := json.Unmarshal([]byte(trimmed), &value); err != nil {
		return nil, fmt.Errorf("decode anthropic tool input failed: %w", err)
	}
	return value, nil
}

func applyAnthropicMessageCacheBreakpoints(messages []anthropicMessage, stableMessageCountOverride ...int) {
	if len(stableMessageCountOverride) == 0 || len(messages) == 0 {
		return
	}
	stableMessageCount := stableMessageCountOverride[0]
	if stableMessageCount > 0 {
		applyAnthropicMessageCacheBreakpointAt(messages, stableMessageCount)
	}
	if len(messages) > stableMessageCount {
		applyAnthropicMessageCacheBreakpointAt(messages, len(messages))
	}
}

func applyAnthropicMessageCacheBreakpointAt(messages []anthropicMessage, messageCount int) {
	if len(messages) == 0 || messageCount <= 0 {
		return
	}
	if messageCount > len(messages) {
		messageCount = len(messages)
	}
	for messageIndex := messageCount - 1; messageIndex >= 0; messageIndex-- {
		message := messages[messageIndex]
		for blockIndex := len(message.Content) - 1; blockIndex >= 0; blockIndex-- {
			block := message.Content[blockIndex]
			if !isAnthropicCacheableBlock(block) {
				continue
			}
			block["cache_control"] = anthropicEphemeralCacheControl()
			return
		}
	}
}

func isAnthropicCacheableBlock(block map[string]any) bool {
	if len(block) == 0 {
		return false
	}
	switch strings.TrimSpace(anthropicStringField(block, "type")) {
	case contentPartTypeText:
		return strings.TrimSpace(anthropicStringField(block, "text")) != ""
	case "tool_result":
		return strings.TrimSpace(anthropicStringField(block, "content")) != ""
	case "tool_use":
		return strings.TrimSpace(anthropicStringField(block, "id")) != "" && strings.TrimSpace(anthropicStringField(block, "name")) != ""
	default:
		return false
	}
}

func anthropicEphemeralCacheControl() map[string]any {
	return map[string]any{"type": "ephemeral"}
}
func anthropicRequestBody(req ChatRequest, modelID string) (map[string]any, error) {
	system, messages, err := normalizeAnthropicProviderMessages(req.Messages, req.ReasoningEffort != "" && req.ReasoningEffort != "none")
	if err != nil {
		return nil, err
	}
	applyAnthropicMessageCacheBreakpoints(messages, len(messages)-1)
	outputLimit := req.MaxTokens
	if outputLimit == 0 {
		outputLimit = 4096
	}
	body := map[string]any{"model": modelID, "messages": messages, "max_tokens": outputLimit, "stream": req.Stream}
	if len(system) > 0 {
		body["system"] = []map[string]any{{"type": "text", "text": strings.Join(system, "\n\n"), "cache_control": anthropicEphemeralCacheControl()}}
	}
	if len(req.Tools) > 0 {
		normalized, err := normalizeOpenAIResponsesTools(req.Tools)
		if err != nil {
			return nil, err
		}
		tools := make([]map[string]any, 0, len(normalized))
		for _, fn := range normalized {
			tool := map[string]any{"name": fn["name"], "input_schema": fn["parameters"]}
			if value, ok := fn["description"]; ok {
				tool["description"] = value
			}
			if value, ok := fn["strict"]; ok {
				tool["strict"] = value
			}
			tools = append(tools, tool)
		}
		body["tools"] = tools
	}
	if effort := req.ReasoningEffort; effort != "" {
		if effort == "none" {
			body["thinking"] = map[string]any{"type": "disabled"}
		} else {
			body["thinking"] = map[string]any{"type": "adaptive", "display": "summarized"}
			body["output_config"] = map[string]any{"effort": effort}
		}
	}
	return body, nil
}
