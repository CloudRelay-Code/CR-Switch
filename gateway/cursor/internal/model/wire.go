package model

import (
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"strings"
)

const (
	ReasoningSignatureSourceAnthropic       = "anthropic"
	ReasoningSignatureSourceOpenAIResponses = "openai_responses"
)

type Message struct {
	// Role 表示消息角色。
	Role string `json:"role"`
	// Content 表示消息文本内容。
	Content string `json:"content"`
	// ContentParts 表示消息中的结构化内容块，例如文本或图片。
	ContentParts []ContentPart `json:"content_parts,omitempty"`
	// ReasoningContent 表示推理内容（用于支持 reasoning 的模型）。
	ReasoningContent string `json:"reasoning_content,omitempty"`
	// ReasoningSignature 表示 provider 对推理内容签发的签名（如 Anthropic thinking signature）。
	ReasoningSignature string `json:"reasoning_signature,omitempty"`
	// ReasoningSignatureSource 表示 reasoning signature 的 provider 语义来源。
	ReasoningSignatureSource string `json:"reasoning_signature_source,omitempty"`
	// OpenAIResponsesReasoningID 保存 Responses reasoning output item 的原始 id。
	OpenAIResponsesReasoningID string `json:"openai_responses_reasoning_id,omitempty"`
	// OpenAIResponsesReasoningStatus 保存 Responses reasoning output item 的原始 status。
	OpenAIResponsesReasoningStatus string `json:"openai_responses_reasoning_status,omitempty"`
	// OpenAIResponsesReasoningSummary 保存 Responses reasoning output item 的原始 summary。
	OpenAIResponsesReasoningSummary json.RawMessage `json:"openai_responses_reasoning_summary,omitempty"`
	// ToolCalls 表示 assistant 发起的函数调用。
	ToolCalls []ToolCallDescriptor `json:"tool_calls,omitempty"`
	// ToolCallID 表示 tool role 关联的调用 id。
	ToolCallID string `json:"tool_call_id,omitempty"`
	// Name 表示 tool role 的工具名。
	Name string `json:"name,omitempty"`
}

type ToolCallDescriptor struct {
	ID                    string                `json:"id"`
	Index                 int                   `json:"index,omitempty"`
	Type                  string                `json:"type"`
	Function              ToolCallFunctionShape `json:"function"`
	OpenAIResponsesID     string                `json:"openai_responses_id,omitempty"`
	OpenAIResponsesCallID string                `json:"openai_responses_call_id,omitempty"`
	ThoughtSignature      string                `json:"thought_signature,omitempty"`
	ExtraContent          struct {
		Google struct {
			ThoughtSignature string `json:"thought_signature"`
		} `json:"google"`
	} `json:"extra_content,omitempty"`
	OpenAIResponsesStatus string `json:"openai_responses_status,omitempty"`
}

type ToolCallFunctionShape struct {
	Name      string `json:"name"`
	Arguments string `json:"arguments"`
}

type ChatRequest struct {
	Messages        []Message
	Tools           []json.RawMessage
	Stream          bool
	MaxTokens       int
	ReasoningEffort string
}

func decodeChat(body map[string]json.RawMessage) (ChatRequest, error) {
	var req ChatRequest
	var rawMessages []map[string]json.RawMessage
	if json.Unmarshal(body["messages"], &rawMessages) != nil {
		return req, errors.New("messages must be an array")
	}
	toolNames := make(map[string]string)
	for _, item := range rawMessages {
		var m Message
		for key, value := range item {
			if string(value) == "null" {
				continue
			}
			switch key {
			case "role", "content", "tool_calls", "tool_call_id", "name", "reasoning_content", "reasoning_signature", "reasoning_signature_source", "openai_responses_reasoning_id", "openai_responses_reasoning_status", "openai_responses_reasoning_summary":
			default:
				return req, fmt.Errorf("messages.%s is unsupported", key)
			}
		}
		raw := item["content"]
		delete(item, "content")
		encoded, _ := json.Marshal(item)
		if json.Unmarshal(encoded, &m) != nil {
			return req, errors.New("messages contains an invalid field")
		}
		switch m.Role {
		case "system", "developer", "assistant", "user", "tool":
		default:
			return req, errors.New("messages.role is unsupported")
		}
		if len(raw) > 0 && string(raw) != "null" && json.Unmarshal(raw, &m.Content) != nil {
			var parts []struct {
				Type     string
				Text     string
				ImageURL struct {
					URL    string
					Detail string
				} `json:"image_url"`
			}
			if json.Unmarshal(raw, &parts) != nil {
				return req, errors.New("messages.content must be text or an array")
			}
			for _, part := range parts {
				switch part.Type {
				case "text":
					m.ContentParts = append(m.ContentParts, ContentPart{Type: "text", Text: part.Text})
				case "image_url":
					if m.Role != "user" {
						return req, errors.New("image_url is only supported in user messages")
					}
					img, err := parseImage(part.ImageURL.URL, part.ImageURL.Detail)
					if err != nil {
						return req, err
					}
					m.ContentParts = append(m.ContentParts, ContentPart{Type: "image", Image: img})
				default:
					return req, errors.New("messages.content contains an unsupported part type")
				}
			}
		}
		if m.Name != "" && m.Role != "tool" {
			return req, errors.New("messages.name is unsupported for this role")
		}
		if len(m.ToolCalls) > 0 && m.Role != "assistant" {
			return req, errors.New("messages.tool_calls requires an assistant role")
		}
		for i := range m.ToolCalls {
			c := &m.ToolCalls[i]
			if c.Type != "function" || c.ID == "" || c.Function.Name == "" {
				return req, errors.New("messages.tool_calls requires function, id and name")
			}
			toolNames[c.ID] = c.Function.Name
			if !strings.HasPrefix(c.ID, "gemini_synth_") {
				c.OpenAIResponsesCallID = c.ID
			}
			if c.ThoughtSignature == "" {
				c.ThoughtSignature = c.ExtraContent.Google.ThoughtSignature
			}
		}
		if m.Role == "tool" {
			if m.ToolCallID == "" {
				return req, errors.New("messages.tool_call_id is required")
			}
			if m.Name == "" {
				m.Name = toolNames[m.ToolCallID]
			}
		}
		req.Messages = append(req.Messages, m)
	}
	for _, k := range []string{"max_tokens", "max_completion_tokens"} {
		if v, ok := body[k]; ok && (json.Unmarshal(v, &req.MaxTokens) != nil || req.MaxTokens <= 0) {
			return req, fmt.Errorf("%s must be a positive integer", k)
		}
	}
	if value, ok := body["reasoning_effort"]; ok && json.Unmarshal(value, &req.ReasoningEffort) != nil {
		return req, errors.New("reasoning_effort must be a string")
	}
	if value, ok := body["stream"]; ok && json.Unmarshal(value, &req.Stream) != nil {
		return req, errors.New("stream must be a boolean")
	}
	if value, ok := body["tools"]; ok {
		if json.Unmarshal(value, &req.Tools) != nil {
			return req, errors.New("tools must be an array")
		}
		for _, raw := range req.Tools {
			var tool struct {
				Type     string
				Function struct {
					Name       string
					Parameters json.RawMessage
				}
			}
			if json.Unmarshal(raw, &tool) != nil || tool.Type != "function" || tool.Function.Name == "" || sanitizeOpenAIResponsesToolName(tool.Function.Name) != tool.Function.Name {
				return req, errors.New("tools requires named function definitions")
			}
			if p := tool.Function.Parameters; len(p) > 0 && p[0] != '{' {
				return req, errors.New("tools.function.parameters must be an object")
			}
		}
	}
	return req, nil
}

// EncodeChat projects explicitly supported Chat options into a public provider request.
func EncodeChat(group, modelID, baseURL string, body map[string]json.RawMessage) ([]byte, error) {
	req, err := decodeChat(body)
	if err != nil {
		return nil, err
	}
	var target, options map[string]any
	fields := map[string]string{"temperature": "temperature", "top_p": "top_p"}
	switch group {
	case "responses":
		target, err = buildOpenAIResponsesBodyMap(req, modelID)
		for _, k := range []string{"metadata", "store", "user", "service_tier", "safety_identifier", "prompt_cache_key", "parallel_tool_calls"} {
			fields[k] = k
		}
		options = target
	case "messages":
		target, err = anthropicRequestBody(req, modelID)
		fields["stop"] = "stop_sequences"
		options = target
	case "gemini_native":
		target, err = geminiRequestBody(req)
		options, _ = target["generationConfig"].(map[string]any)
		if options == nil {
			options = map[string]any{}
		}
		fields = map[string]string{"temperature": "temperature", "top_p": "topP", "stop": "stopSequences", "seed": "seed", "presence_penalty": "presencePenalty", "frequency_penalty": "frequencyPenalty"}
	default:
		return nil, errors.New("unsupported provider protocol")
	}
	if err != nil {
		return nil, err
	}
	normalizeProviderToolSchemas(group, baseURL, modelID, target)
	keys := make([]string, 0, len(body))
	for k := range body {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		value := body[k]
		if string(value) == "null" {
			continue
		}
		if dest, ok := fields[k]; ok {
			if k == "stop" {
				var one string
				if json.Unmarshal(value, &one) == nil {
					options[dest] = []string{one}
				} else {
					var many []string
					if json.Unmarshal(value, &many) != nil {
						return nil, errors.New("stop must be a string or array")
					}
					options[dest] = many
				}
			} else {
				options[dest] = value
			}
			continue
		}
		switch k {
		case "model", "messages", "tools", "stream", "max_tokens", "max_completion_tokens", "reasoning_effort":
		case "stream_options":
			var opts map[string]json.RawMessage
			if json.Unmarshal(value, &opts) != nil || len(opts) > 1 || (len(opts) > 0 && string(opts["include_usage"]) != "true" && string(opts["include_usage"]) != "false") {
				return nil, errors.New("stream_options supports include_usage")
			}
		case "tool_choice":
			if err := applyToolChoice(group, target, value, req.Tools); err != nil {
				return nil, err
			}
		case "parallel_tool_calls":
			if group != "messages" {
				return nil, unsupportedOption(k, group)
			}
			var parallel bool
			if json.Unmarshal(value, &parallel) != nil {
				return nil, errors.New("parallel_tool_calls must be boolean")
			}
		case "n":
			if string(value) != "1" {
				return nil, unsupportedOption(k, group)
			}
		case "response_format":
			if err := applyResponseFormat(group, target, options, value); err != nil {
				return nil, err
			}
		default:
			return nil, unsupportedOption(k, group)
		}
	}
	if group == "messages" && len(req.Tools) > 0 && string(body["parallel_tool_calls"]) == "false" {
		choice, _ := target["tool_choice"].(map[string]any)
		if choice == nil {
			choice = map[string]any{"type": "auto"}
			target["tool_choice"] = choice
		}
		if choice["type"] != "none" {
			choice["disable_parallel_tool_use"] = true
		}
	}
	if group == "gemini_native" && len(options) > 0 {
		target["generationConfig"] = options
	}
	return json.Marshal(target)
}

func unsupportedOption(key, group string) error {
	return fmt.Errorf("parameter %s is unsupported for %s", key, group)
}

func applyToolChoice(group string, target map[string]any, raw json.RawMessage, tools []json.RawMessage) error {
	var mode, name string
	if json.Unmarshal(raw, &mode) != nil {
		var choice struct {
			Type     string
			Function struct{ Name string }
		}
		if json.Unmarshal(raw, &choice) != nil || choice.Type != "function" || choice.Function.Name == "" {
			return errors.New("tool_choice is invalid")
		}
		mode = "function"
		name = choice.Function.Name
		var found bool
		for _, item := range tools {
			var t struct{ Function struct{ Name string } }
			_ = json.Unmarshal(item, &t)
			found = found || t.Function.Name == name
		}
		if !found {
			return errors.New("tool_choice must name a declared function")
		}
	}
	switch mode {
	case "auto", "required", "none", "function":
	default:
		return errors.New("tool_choice is invalid")
	}
	switch group {
	case "responses":
		if mode == "function" {
			target["tool_choice"] = map[string]any{"type": "function", "name": name}
		} else {
			target["tool_choice"] = mode
		}
	case "messages":
		if mode == "function" {
			target["tool_choice"] = map[string]any{"type": "tool", "name": name}
		} else {
			if mode == "required" {
				mode = "any"
			}
			target["tool_choice"] = map[string]any{"type": mode}
		}
	case "gemini_native":
		cfg := map[string]any{"mode": strings.ToUpper(mode)}
		if mode == "required" || mode == "function" {
			cfg["mode"] = "ANY"
		}
		if name != "" {
			cfg["allowedFunctionNames"] = []string{name}
		}
		target["toolConfig"] = map[string]any{"functionCallingConfig": cfg}
	}
	return nil
}

func applyResponseFormat(group string, target, options map[string]any, value json.RawMessage) error {
	var format struct {
		Type   string
		Schema map[string]any `json:"json_schema"`
	}
	if json.Unmarshal(value, &format) != nil {
		return errors.New("response_format is invalid")
	}
	if format.Type == "text" {
		return nil
	}
	if format.Type != "json_object" && format.Type != "json_schema" {
		return unsupportedOption("response_format", group)
	}
	if format.Type == "json_schema" && format.Schema["schema"] == nil {
		return errors.New("response_format.json_schema requires a schema")
	}
	switch group {
	case "responses":
		f := format.Schema
		if f == nil {
			f = map[string]any{}
		}
		f["type"] = format.Type
		target["text"] = map[string]any{"format": f}
	case "messages":
		schema := format.Schema["schema"]
		if schema == nil {
			return unsupportedOption("response_format.json_object", group)
		}
		cfg, _ := target["output_config"].(map[string]any)
		if cfg == nil {
			cfg = map[string]any{}
		}
		cfg["format"] = map[string]any{"type": "json_schema", "schema": schema}
		target["output_config"] = cfg
	case "gemini_native":
		options["responseMimeType"] = "application/json"
		if schema := format.Schema["schema"]; schema != nil {
			options["responseJsonSchema"] = schema
		}
	}
	return nil
}
