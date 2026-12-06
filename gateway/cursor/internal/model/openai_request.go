package model

import (
	"encoding/json"
	"fmt"
	"sort"
	"strings"
)

func normalizeOpenAIResponsesInput(messages []Message) (string, []map[string]any, error) {
	if len(messages) == 0 {
		return "", nil, nil
	}
	instructionParts := make([]string, 0, 2)
	items := make([]map[string]any, 0, len(messages))
	responsesCallIDs := make(map[string]string)
	activeAssistantReasoningKey := ""
	for _, message := range messages {
		role := strings.TrimSpace(message.Role)
		if role == "system" {
			if text := openAIResponsesMessageText(message); strings.TrimSpace(text) != "" {
				instructionParts = append(instructionParts, strings.TrimSpace(text))
			}
			activeAssistantReasoningKey = ""
			continue
		}
		if role == "tool" && strings.TrimSpace(message.ToolCallID) != "" {
			callID := openAIResponsesToolMessageCallID(message, responsesCallIDs)
			items = append(items, map[string]any{
				"type":    "function_call_output",
				"call_id": callID,
				"output":  openAIResponsesMessageText(message),
			})
			activeAssistantReasoningKey = ""
			continue
		}
		if role != "assistant" {
			activeAssistantReasoningKey = ""
		}
		if shouldIncludeOpenAIResponsesReasoningItem(message) {
			reasoningKey := openAIResponsesReasoningReplayKey(message)
			if reasoningKey != activeAssistantReasoningKey {
				items = append(items, openAIResponsesReasoningItem(message))
				activeAssistantReasoningKey = reasoningKey
			}
		}
		if strings.TrimSpace(message.Content) != "" || len(message.ContentParts) > 0 {
			content, err := openAIResponsesMessageContent(message, role == "assistant")
			if err != nil {
				return "", nil, err
			}
			if len(content) > 0 {
				items = append(items, map[string]any{
					"role":    openAIResponsesMessageRole(role),
					"content": content,
				})
			}
		}
		if role == "assistant" && len(message.ToolCalls) > 0 {
			for _, toolCall := range message.ToolCalls {
				name := strings.TrimSpace(toolCall.Function.Name)
				if name == "" {
					continue
				}
				callID := openAIResponsesToolCallCallID(toolCall)
				if strings.TrimSpace(callID) == "" {
					callID = strings.TrimSpace(name)
				}
				if internalID := strings.TrimSpace(toolCall.ID); internalID != "" && strings.TrimSpace(callID) != "" {
					responsesCallIDs[internalID] = strings.TrimSpace(callID)
				}
				toolItem := map[string]any{
					"type":      "function_call",
					"call_id":   callID,
					"name":      sanitizeOpenAIResponsesToolName(name),
					"arguments": toolCall.Function.Arguments,
				}
				if itemID := strings.TrimSpace(toolCall.OpenAIResponsesID); itemID != "" {
					toolItem["id"] = itemID
				}
				if status := strings.TrimSpace(toolCall.OpenAIResponsesStatus); status != "" {
					toolItem["status"] = status
				} else {
					toolItem["status"] = "completed"
				}
				items = append(items, toolItem)
			}
		}
	}
	return strings.Join(instructionParts, "\n\n"), items, nil
}

func openAIResponsesReasoningReplayKey(message Message) string {
	return strings.Join([]string{
		strings.TrimSpace(message.ReasoningSignature),
		strings.TrimSpace(message.OpenAIResponsesReasoningID),
		strings.TrimSpace(message.OpenAIResponsesReasoningStatus),
		string(message.OpenAIResponsesReasoningSummary),
	}, "\x00")
}

func openAIResponsesReasoningItem(message Message) map[string]any {
	reasoningItem := map[string]any{
		"type":              "reasoning",
		"encrypted_content": strings.TrimSpace(message.ReasoningSignature),
	}
	if reasoningID := strings.TrimSpace(message.OpenAIResponsesReasoningID); reasoningID != "" {
		reasoningItem["id"] = reasoningID
	}
	if reasoningStatus := strings.TrimSpace(message.OpenAIResponsesReasoningStatus); reasoningStatus != "" {
		reasoningItem["status"] = reasoningStatus
	}
	if len(message.OpenAIResponsesReasoningSummary) > 0 {
		reasoningItem["summary"] = json.RawMessage(append([]byte(nil), message.OpenAIResponsesReasoningSummary...))
	} else {
		reasoningItem["summary"] = []any{}
	}
	return reasoningItem
}

func shouldIncludeOpenAIResponsesReasoningItem(message Message) bool {
	if strings.TrimSpace(message.Role) != "assistant" || strings.TrimSpace(message.ReasoningSignature) == "" {
		return false
	}
	return strings.TrimSpace(message.ReasoningSignatureSource) == ReasoningSignatureSourceOpenAIResponses
}

func openAIResponsesToolMessageCallID(message Message, responsesCallIDs map[string]string) string {
	internalID := strings.TrimSpace(message.ToolCallID)
	if internalID == "" {
		return ""
	}
	if callID := strings.TrimSpace(responsesCallIDs[internalID]); callID != "" {
		return callID
	}
	return strings.TrimSpace(internalID)
}

func openAIResponsesToolCallCallID(toolCall ToolCallDescriptor) string {
	if callID := strings.TrimSpace(toolCall.OpenAIResponsesCallID); callID != "" {
		return callID
	}
	return strings.TrimSpace(toolCall.ID)
}

func openAIResponsesMessageRole(role string) string {
	switch strings.TrimSpace(role) {
	case "assistant", "developer":
		return strings.TrimSpace(role)
	default:
		return "user"
	}
}

func openAIResponsesMessageText(message Message) string {
	if strings.TrimSpace(message.Content) != "" {
		return message.Content
	}
	if len(message.ContentParts) > 0 {
		return collapseTextContentParts(message.ContentParts)
	}
	return ""
}

func openAIResponsesMessageContent(message Message, assistant bool) ([]map[string]any, error) {
	textType := "input_text"
	if assistant {
		textType = "output_text"
	}
	if !hasImageContentParts(message.ContentParts) {
		text := openAIResponsesMessageText(message)
		if text == "" {
			return nil, nil
		}
		return []map[string]any{{
			"type": textType,
			"text": text,
		}}, nil
	}
	parts := make([]map[string]any, 0, len(message.ContentParts)+1)
	if len(message.ContentParts) == 0 && strings.TrimSpace(message.Content) != "" {
		parts = append(parts, map[string]any{
			"type": textType,
			"text": message.Content,
		})
	}
	for _, part := range message.ContentParts {
		switch normalizeContentPartType(part.Type) {
		case contentPartTypeText:
			if part.Text == "" {
				continue
			}
			parts = append(parts, map[string]any{
				"type": textType,
				"text": part.Text,
			})
		case contentPartTypeImage:
			dataURL, err := imageContentDataURL(part.Image)
			if err != nil {
				return nil, err
			}
			item := map[string]any{"type": "input_image", "image_url": dataURL}
			if part.Image.Detail != "" {
				item["detail"] = part.Image.Detail
			}
			parts = append(parts, item)
		default:
			return nil, fmt.Errorf("unsupported openai responses content part type: %s", strings.TrimSpace(part.Type))
		}
	}
	if len(parts) == 0 {
		return nil, nil
	}
	return parts, nil
}

func normalizeOpenAIResponsesTools(items []json.RawMessage) ([]map[string]any, error) {
	if len(items) == 0 {
		return nil, nil
	}
	tools := make([]map[string]any, 0, len(items))
	for _, item := range items {
		var raw map[string]any
		if err := json.Unmarshal(item, &raw); err != nil {
			return nil, fmt.Errorf("decode openai responses tool descriptor failed: %w", err)
		}
		source := raw
		if functionShape, ok := raw["function"].(map[string]any); ok {
			source = functionShape
		}
		name := strings.TrimSpace(asStringMapValue(source, "name"))
		if name == "" {
			return nil, fmt.Errorf("openai responses tool descriptor name is required")
		}
		// OpenAI Responses API 要求工具名称只能包含 a-zA-Z0-9_-
		sanitizedName := sanitizeOpenAIResponsesToolName(name)
		tool := map[string]any{
			"type": "function",
			"name": sanitizedName,
		}
		if description := strings.TrimSpace(asStringMapValue(source, "description")); description != "" {
			tool["description"] = description
		}
		if parameters, ok := source["parameters"]; ok && parameters != nil {
			normalizeOpenAIToolParameterSchema(parameters)
			tool["parameters"] = parameters
		} else {
			tool["parameters"] = map[string]any{"type": "object", "properties": map[string]any{}}
		}

		if strict, ok := source["strict"]; ok {
			tool["strict"] = strict
		} else if strict, ok := raw["strict"]; ok {
			tool["strict"] = strict
		}
		tools = append(tools, tool)
	}
	return tools, nil
}

func normalizeOpenAIToolDescriptor(tool map[string]any) bool {
	if len(tool) == 0 {
		return false
	}
	toolType := strings.TrimSpace(fmt.Sprint(tool["type"]))
	if toolType == "" {
		tool["type"] = "function"
		toolType = "function"
	}
	if toolType != "function" {
		return false
	}
	if functionShape, ok := tool["function"].(map[string]any); ok {
		if strings.TrimSpace(asStringMapValue(functionShape, "name")) == "" {
			return false
		}
		normalizeOpenAIToolParameters(functionShape)
		return true
	}
	if strings.TrimSpace(asStringMapValue(tool, "name")) == "" {
		return false
	}
	normalizeOpenAIToolParameters(tool)
	return true
}

func sanitizeOpenAIResponsesToolName(name string) string {
	if name == "" {
		return ""
	}
	var result strings.Builder
	result.Grow(len(name))
	for _, r := range name {
		if (r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9') || r == '_' || r == '-' {
			result.WriteRune(r)
		} else if result.Len() > 0 {
			// 非法字符替换为下划线，但避免连续下划线和开头下划线
			if lastChar := result.String()[result.Len()-1]; lastChar != '_' {
				result.WriteRune('_')
			}
		}
	}
	// 删除尾部下划线
	sanitized := strings.TrimRight(result.String(), "_")
	if sanitized == "" {
		return "tool"
	}
	return sanitized
}

func normalizeOpenAIToolParameters(tool map[string]any) {
	if len(tool) == 0 {
		return
	}
	parameters, ok := tool["parameters"]
	if !ok || parameters == nil {
		tool["parameters"] = map[string]any{"type": "object", "properties": map[string]any{}}
		return
	}
	if _, ok := parameters.(map[string]any); !ok {
		tool["parameters"] = map[string]any{"type": "object", "properties": map[string]any{}}
		return
	}
	normalizeOpenAIToolParameterSchema(parameters)
}

func normalizeOpenAIToolParameterSchema(value any) {
	switch typed := value.(type) {
	case map[string]any:
		if _, ok := typed["type"]; !ok {
			typed["type"] = "object"
		}
		if _, ok := typed["properties"]; !ok {
			typed["properties"] = map[string]any{}
		}
		normalizeOpenAIToolSchemaRequired(typed)
	case []any:
		for _, child := range typed {
			normalizeOpenAIToolParameterSchema(child)
		}
	}
}

func normalizeOpenAIToolSchemaRequired(value any) {
	switch typed := value.(type) {
	case map[string]any:
		if strings.TrimSpace(fmt.Sprint(typed["format"])) == "uri" {
			delete(typed, "format")
		}
		if required, ok := typed["required"]; ok && required == nil {
			typed["required"] = []any{}
		}
		// 对 type:object 的 schema，若完全缺失 required 字段，主动补空数组。
		// 省略 required 本是合法 JSON Schema，但部分中转网关（如 daoxe）转发给
		// 上游（xAI 等）时会自动补 required:null，触发严格校验的
		// [standard_violation] /required: null is not of type "array"。
		// 主动补 [] 可堵住这一转换路径。
		if strings.TrimSpace(fmt.Sprint(typed["type"])) == "object" {
			if _, ok := typed["required"]; !ok {
				typed["required"] = []any{}
			}
		}
		// 对 required 数组排序，使序列化后的字节表示稳定。
		// required 的顺序在语义上无意义，但不同的顺序会产生不同的 JSON 字节，
		// 导致 provider 侧 prefix cache 失效（移植自 Reasonix schema_canonicalize）。
		sortOpenAISchemaRequiredArray(typed)
		for _, child := range typed {
			normalizeOpenAIToolSchemaRequired(child)
		}
	case []any:
		for _, child := range typed {
			normalizeOpenAIToolSchemaRequired(child)
		}
	}
}

func sortOpenAISchemaRequiredArray(schema map[string]any) {
	raw, ok := schema["required"]
	if !ok {
		return
	}
	arr, ok := raw.([]any)
	if !ok || len(arr) <= 1 {
		return
	}
	strs := make([]string, 0, len(arr))
	for _, item := range arr {
		strs = append(strs, fmt.Sprint(item))
	}
	sort.Strings(strs)
	sorted := make([]any, len(strs))
	for i, s := range strs {
		sorted[i] = s
	}
	schema["required"] = sorted
}

func asStringMapValue(source map[string]any, key string) string {
	if len(source) == 0 {
		return ""
	}
	switch value := source[key].(type) {
	case string:
		return value
	case fmt.Stringer:
		return value.String()
	default:
		return ""
	}
}
