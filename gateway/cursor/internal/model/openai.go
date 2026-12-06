package model

import "strings"

func buildOpenAIResponsesBodyMap(req ChatRequest, modelID string) (map[string]any, error) {
	instructions, input, err := normalizeOpenAIResponsesInput(req.Messages)
	if err != nil {
		return nil, err
	}
	if input == nil {
		input = []map[string]any{}
	}
	body := map[string]any{
		"model":  modelID,
		"input":  input,
		"stream": req.Stream,
		"store":  false,
	}
	if instructions != "" {
		body["instructions"] = instructions
	}
	if req.MaxTokens != 0 {
		body["max_output_tokens"] = req.MaxTokens
	}
	if len(req.Tools) > 0 {
		tools, err := normalizeOpenAIResponsesTools(req.Tools)
		if err != nil {
			return nil, err
		}
		body["tools"] = tools
	}
	if effort := strings.TrimSpace(req.ReasoningEffort); effort != "" {
		body["reasoning"] = map[string]any{"effort": effort, "summary": "detailed"}
		body["include"] = []any{"reasoning.encrypted_content"}
	}
	return body, nil
}
