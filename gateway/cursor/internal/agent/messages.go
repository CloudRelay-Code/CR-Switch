package agent

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"net/http"
	"strings"
	"unicode/utf8"

	ai "github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	modeladapter "github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/model"
)

func inferenceMessages(msg *ai.InferenceCoreMessage, provider string) ([]modeladapter.Message, error) {
	var out modeladapter.Message
	switch msg.GetRole() {
	case ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_SYSTEM:
		out.Role = "system"
	case ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_USER:
		out.Role = "user"
	case ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_ASSISTANT:
		out.Role = "assistant"
	case ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_TOOL:
		return inferenceToolResults(msg.GetToolContent())
	default:
		return nil, errors.New("不支持的消息角色")
	}
	out.Content = msg.GetText()
	if content := msg.GetParts(); content != nil {
		parts, err := inferenceParts(content.Parts)
		if err != nil {
			return nil, err
		}
		out.ContentParts = parts
		out.Content = modeladapter.CollapseTextContentParts(parts)
	}
	if out.Role != "assistant" {
		return []modeladapter.Message{out}, nil
	}
	if out.Content == "" {
		out.Content = strings.Join(msg.AssistantTextParts, "")
	}
	for _, part := range msg.GetReasoningParts() {
		if part.GetIsRedacted() {
			continue
		}
		if provider != "" {
			out.ReasoningContent += part.GetText()
		}
		if part.GetSignature() != "" {
			out.ReasoningSignature = part.GetSignature()
			switch provider {
			case "messages", "anthropic":
				out.ReasoningSignatureSource = modeladapter.ReasoningSignatureSourceAnthropic
			case "responses", "openai-responses", "openai_responses":
				out.ReasoningSignatureSource = modeladapter.ReasoningSignatureSourceOpenAIResponses
			default:
				return nil, errHistory
			}
		}
	}
	for idx, call := range msg.GetToolCalls() {
		if call.GetToolName() == "" || call.GetToolCallId() == "" {
			return nil, errors.New("历史工具调用缺少名称或标识")
		}
		args := call.GetRawToolCallArgs()
		if args == "" {
			b, err := json.Marshal(call.GetArgs().AsMap())
			if err != nil {
				return nil, errors.New("历史工具参数无法解析")
			}
			args = string(b)
		}
		if !json.Valid([]byte(args)) || !strings.HasPrefix(strings.TrimSpace(args), "{") {
			return nil, errHistory
		}
		if call.GetGeminiThoughtSignature() != "" && provider != "gemini_native" {
			return nil, errHistory
		}
		out.ToolCalls = append(out.ToolCalls, modeladapter.ToolCallDescriptor{ID: call.ToolCallId, Index: idx, Type: "function", ThoughtSignature: call.GetGeminiThoughtSignature(), Function: modeladapter.ToolCallFunctionShape{Name: call.ToolName, Arguments: args}})
	}
	return []modeladapter.Message{out}, nil
}

func inferenceToolResults(content *ai.InferenceToolResultContent) ([]modeladapter.Message, error) {
	if len(content.GetParts()) == 0 {
		return nil, errors.New("工具消息没有结果")
	}
	var results []modeladapter.Message
	var images []modeladapter.ContentPart
	for _, part := range content.GetParts() {
		if part.GetToolCallId() == "" {
			return nil, errors.New("工具结果缺少调用标识")
		}
		result := modeladapter.Message{Role: "tool", Name: part.GetToolName(), ToolCallID: part.GetToolCallId()}
		if val := part.GetResult(); val != nil {
			value := val.AsInterface()
			if str, ok := value.(string); ok {
				result.Content = str
			} else {
				data, err := json.Marshal(value)
				if err != nil {
					return nil, errors.New("工具结果无法解析")
				}
				result.Content = string(data)
			}
		}
		parts, err := inferenceParts(part.GetExperimentalContent())
		if err != nil {
			return nil, err
		}
		if result.Content == "" {
			result.Content = modeladapter.CollapseTextContentParts(parts)
		}
		if part.GetIsError() || part.GetCursorToolCallIsError() {
			result.Content = "工具执行失败\n" + result.Content
		}
		results = append(results, result)
		for _, p := range parts {
			if p.Image != nil {
				images = append(images, p)
			}
		}
	}
	// 要先回答同一批次的全部工具调用。部分兼容接口只接受 user 角色携带图片。
	if len(images) > 0 {
		results = append(results, modeladapter.Message{Role: "user", ContentParts: images})
	}
	return results, nil
}

func inferenceParts(parts []*ai.InferenceContentPart) ([]modeladapter.ContentPart, error) {
	var result []modeladapter.ContentPart
	for _, p := range parts {
		if t := p.GetText(); t != nil {
			result = append(result, modeladapter.ContentPart{Type: "text", Text: t.Text})
			continue
		}
		var raw, mime string
		if img := p.GetImage(); img != nil {
			raw, mime = img.Data, img.GetMimeType()
		} else if file := p.GetFile(); file != nil {
			raw, mime = file.Data, file.MediaType
		} else {
			return nil, errors.New("不支持的附件格式")
		}
		// 附件只接受客户端随请求提交的数据，绝不将模型消息中的路径或地址作为读取指令。
		if strings.HasPrefix(raw, "data:") {
			header, payload, ok := strings.Cut(raw, ",")
			if !ok || !strings.HasSuffix(header, ";base64") {
				return nil, errors.New("附件数据格式错误")
			}
			mime, raw = strings.TrimSuffix(header[5:], ";base64"), payload
		}
		data, err := base64.StdEncoding.DecodeString(raw)
		if err != nil {
			data, err = base64.RawStdEncoding.DecodeString(raw)
		}
		if err != nil || len(data) == 0 {
			return nil, errors.New("附件需要内嵌的 Base64 数据")
		}
		if mime == "" {
			mime = http.DetectContentType(data)
		}
		if strings.HasPrefix(mime, "image/") {
			result = append(result, modeladapter.ContentPart{Type: "image", Image: &modeladapter.ImageContent{Data: data, MIMEType: mime}})
		} else if p.GetFile() != nil && utf8.Valid(data) && (strings.HasPrefix(mime, "text/") || mime == "application/json" || mime == "application/xml") {
			result = append(result, modeladapter.ContentPart{Type: "text", Text: string(data)})
		} else {
			return nil, errors.New("当前模型接口只接受图片或文本附件，请先将文件内容提取为文本")
		}
	}
	return result, nil
}

var errHistory = errors.New("history_unavailable")

// Project only business fields. In particular the upstream never receives
// provider-native blobs, lineage, client identifiers, or custom templates.
func chatBody(req *ai.InferenceStreamRequest, provider string) (map[string]json.RawMessage, error) {
	return buildChatBody(req, provider, nil)
}

func buildChatBody(req *ai.InferenceStreamRequest, provider string, signed map[string]signedPart) (map[string]json.RawMessage, error) {
	var rows []map[string]any
	for _, msg := range req.GetMessages() {
		parts, err := inferenceMessages(msg, provider)
		if err != nil {
			return nil, err
		}
		for _, m := range parts {
			row := map[string]any{"role": m.Role, "content": m.Content}
			if m.Name != "" {
				row["name"] = m.Name
			}
			if m.ToolCallID != "" {
				row["tool_call_id"] = m.ToolCallID
			}
			if len(m.ToolCalls) > 0 {
				calls := make([]map[string]any, 0, len(m.ToolCalls))
				for _, c := range m.ToolCalls {
					call := map[string]any{"type": "function", "id": c.ID, "function": c.Function}
					if err := signed[c.ID].restore(provider, row, call); err != nil {
						return nil, err
					}
					if c.ThoughtSignature != "" {
						if signed != nil {
							return nil, errHistory
						}
						call["thought_signature"] = c.ThoughtSignature
					}
					calls = append(calls, call)
				}
				row["tool_calls"] = calls
			}
			if m.ReasoningSignature != "" {
				if signed != nil {
					return nil, errHistory
				}
				row["reasoning_content"] = m.ReasoningContent
				row["reasoning_signature"] = m.ReasoningSignature
				row["reasoning_signature_source"] = m.ReasoningSignatureSource
			}
			if len(m.ContentParts) > 0 {
				var items []any
				for _, p := range m.ContentParts {
					if p.Image == nil {
						items = append(items, map[string]any{"type": "text", "text": p.Text})
						continue
					}
					uri := "data:" + p.Image.MIMEType + ";base64," + base64.StdEncoding.EncodeToString(p.Image.Data)
					items = append(items, map[string]any{"type": "image_url", "image_url": map[string]string{"url": uri}})
				}
				row["content"] = items
			}
			rows = append(rows, row)
		}
	}
	if len(rows) == 0 {
		return nil, errors.New("empty_messages")
	}
	messages, err := json.Marshal(rows)
	if err != nil {
		return nil, err
	}
	body := map[string]json.RawMessage{"messages": messages}
	var tools []any
	seen := map[string]bool{}
	for _, x := range req.GetTools() {
		name := x.GetName()
		if name == "" || strings.TrimSpace(name) != name || seen[name] {
			return nil, errors.New("invalid_tool")
		}
		seen[name] = true
		p := x.GetParameters().AsMap()
		if len(p) == 0 {
			p = map[string]any{"type": "object", "properties": map[string]any{}}
		}
		tools = append(tools, map[string]any{"type": "function", "function": map[string]any{
			"name": name, "description": x.Description, "parameters": p}})
	}
	if len(tools) > 0 {
		body["tools"], err = json.Marshal(tools)
		if err != nil {
			return nil, err
		}
	}
	cfg := req.GetModelConfig()
	if n := cfg.GetMaxTokens(); n > 0 {
		body["max_tokens"], _ = json.Marshal(n)
	}
	if cfg != nil && cfg.Temperature != nil && *cfg.Temperature >= 0 && *cfg.Temperature <= 2 {
		body["temperature"], _ = json.Marshal(*cfg.Temperature)
	}
	if p := cfg.GetTopP(); p > 0 && p <= 1 {
		body["top_p"], _ = json.Marshal(p)
	}
	if stop := cfg.GetStopSequences(); len(stop) > 0 {
		body["stop"], _ = json.Marshal(stop)
	}
	return body, nil
}
