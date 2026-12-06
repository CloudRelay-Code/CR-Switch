package model

import (
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"strings"
)

func geminiRequestBody(req ChatRequest) (map[string]any, error) {
	systemParts := make([]map[string]any, 0, 1)
	contents := make([]map[string]any, 0, len(req.Messages))
	providerCallIDs := make(map[string]string)
	for _, message := range req.Messages {
		for _, call := range message.ToolCalls {
			if internalID := strings.TrimSpace(call.ID); internalID != "" {
				if providerID := strings.TrimSpace(call.OpenAIResponsesCallID); providerID != "" {
					providerCallIDs[internalID] = providerID
				}
			}
		}
	}
	for _, message := range req.Messages {
		role := strings.TrimSpace(message.Role)
		if role == "system" || role == "developer" {
			if text := strings.TrimSpace(protocolMessageText(message)); text != "" {
				systemParts = append(systemParts, map[string]any{"text": text})
			}
			continue
		}
		parts, err := geminiMessagePartsWithProviderCallIDs(message, providerCallIDs)
		if err != nil {
			return nil, err
		}
		if len(parts) == 0 {
			continue
		}
		contents = append(contents, map[string]any{"role": geminiRole(role), "parts": parts})
	}
	body := map[string]any{"contents": contents}
	if len(systemParts) > 0 {
		body["systemInstruction"] = map[string]any{"parts": systemParts}
	}
	generationConfig := map[string]any{}
	if req.MaxTokens > 0 {
		generationConfig["maxOutputTokens"] = req.MaxTokens
	}
	if effort := strings.TrimSpace(req.ReasoningEffort); effort != "" {
		budget := geminiThinkingBudget(effort)
		thinkingConfig := map[string]any{"thinkingBudget": budget}
		if budget > 0 {
			thinkingConfig["includeThoughts"] = true
		}
		generationConfig["thinkingConfig"] = thinkingConfig
	}
	if len(generationConfig) > 0 {
		body["generationConfig"] = generationConfig
	}
	if len(req.Tools) > 0 {
		declarations, err := geminiFunctionDeclarations(req.Tools)
		if err != nil {
			return nil, err
		}
		if len(declarations) > 0 {
			body["tools"] = []any{map[string]any{"functionDeclarations": declarations}}
		}
	}
	return body, nil
}

func geminiRole(role string) string {
	switch strings.TrimSpace(role) {
	case "assistant":
		return "model"
	default:
		return "user"
	}
}

func geminiMessagePartsWithProviderCallIDs(message Message, providerCallIDs map[string]string) ([]map[string]any, error) {
	role := strings.TrimSpace(message.Role)
	parts := make([]map[string]any, 0, len(message.ContentParts)+len(message.ToolCalls)+1)
	if role == "tool" {
		name := strings.TrimSpace(message.Name)
		if name == "" {
			return nil, fmt.Errorf("messages.name or a matching preceding tool call is required for Gemini tool results")
		}
		functionResponse := map[string]any{"name": name, "response": map[string]any{"content": protocolMessageText(message)}}
		providerID := strings.TrimSpace(providerCallIDs[strings.TrimSpace(message.ToolCallID)])
		if providerID == "" && !strings.HasPrefix(message.ToolCallID, "gemini_synth_") {
			providerID = message.ToolCallID
		}
		if providerID != "" {
			functionResponse["id"] = providerID
		}
		parts = append(parts, map[string]any{"functionResponse": functionResponse})
		return parts, nil
	}
	if len(message.ContentParts) == 0 && strings.TrimSpace(message.Content) != "" {
		parts = append(parts, map[string]any{"text": message.Content})
	}
	for _, part := range message.ContentParts {
		switch normalizeContentPartType(part.Type) {
		case contentPartTypeText:
			if part.Text != "" {
				parts = append(parts, map[string]any{"text": part.Text})
			}
		case contentPartTypeImage:
			payload, mediaType, err := resolveImageContent(part.Image)
			if err != nil {
				return nil, err
			}
			parts = append(parts, map[string]any{"inlineData": map[string]any{"mimeType": mediaType, "data": base64.StdEncoding.EncodeToString(payload)}})
		default:
			return nil, fmt.Errorf("unsupported gemini content part type: %s", strings.TrimSpace(part.Type))
		}
	}
	for _, call := range message.ToolCalls {
		args := map[string]any{}
		if strings.TrimSpace(call.Function.Arguments) != "" {
			if err := json.Unmarshal([]byte(call.Function.Arguments), &args); err != nil {
				return nil, fmt.Errorf("decode gemini tool call arguments for %q: %w", strings.TrimSpace(call.Function.Name), err)
			}
		}
		functionCall := map[string]any{"name": strings.TrimSpace(call.Function.Name), "args": args}
		if providerID := strings.TrimSpace(call.OpenAIResponsesCallID); providerID != "" {
			functionCall["id"] = providerID
		}
		part := map[string]any{"functionCall": functionCall}
		if call.ThoughtSignature != "" {
			part["thoughtSignature"] = call.ThoughtSignature
		}
		parts = append(parts, part)
	}
	return parts, nil
}

func geminiFunctionDeclarations(items []json.RawMessage) ([]map[string]any, error) {
	declarations := make([]map[string]any, 0, len(items))
	seen := map[string]struct{}{}
	for _, raw := range items {
		var tool map[string]any
		if err := json.Unmarshal(raw, &tool); err != nil {
			return nil, fmt.Errorf("decode gemini tool: %w", err)
		}
		if !normalizeOpenAIToolDescriptor(tool) {
			continue
		}
		var source map[string]any
		if fn, ok := tool["function"].(map[string]any); ok {
			source = fn
		} else {
			source = tool
		}
		name := strings.TrimSpace(asStringMapValue(source, "name"))
		if name == "" {
			continue
		}
		if _, ok := seen[name]; ok {
			continue
		}
		seen[name] = struct{}{}
		declaration := map[string]any{"name": name}
		if description := strings.TrimSpace(asStringMapValue(source, "description")); description != "" {
			declaration["description"] = description
		}
		if parameters, ok := source["parameters"]; ok {
			declaration["parametersJsonSchema"] = parameters
		}
		declarations = append(declarations, declaration)
	}
	return declarations, nil
}

func geminiThinkingBudget(effort string) int {
	switch strings.ToLower(strings.TrimSpace(effort)) {
	case "disabled", "disable", "off", "none", "false", "0":
		return 0
	case "low":
		return 2048
	case "medium":
		return 8192
	case "high":
		return 16384
	case "xhigh", "max":
		return 24576
	default:
		return 8192
	}
}

func GeminiChatFinishReason(reason string) string {
	switch strings.ToUpper(strings.TrimSpace(reason)) {
	case "MAX_TOKENS":
		return "max_tokens"
	case "SAFETY", "RECITATION", "BLOCKLIST", "PROHIBITED_CONTENT", "SPII", "MALFORMED_FUNCTION_CALL":
		return "refusal"
	case "STOP", "":
		return "stop"
	default:
		return strings.ToLower(strings.TrimSpace(reason))
	}
}
func protocolMessageText(message Message) string {
	if message.Content != "" {
		return message.Content
	}
	return collapseTextContentParts(message.ContentParts)
}

func GeminiToolID(requestID string, name string, args string, ordinal int) string {
	base := strings.TrimSpace(requestID) + ":" + ":" + fmt.Sprintf("%d", ordinal) + ":" + strings.TrimSpace(name) + ":" + strings.TrimSpace(args)

	sum := sha256.Sum256([]byte(base))
	return "gemini_synth_" + hex.EncodeToString(sum[:])[:16]
}
