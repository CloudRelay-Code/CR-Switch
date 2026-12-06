package model

import (
	"encoding/json"
	"strings"
)

// ReplaySafe limits cross-slot retries to requests without provider-side state or tools.
func ReplaySafe(group string, body map[string]json.RawMessage) bool {
	for _, key := range []string{"previous_response_id", "conversation", "background", "store", "container"} {
		if value, ok := body[key]; ok && string(value) != "null" && string(value) != "false" {
			return false
		}
	}
	// Responses stores output by default. Only an explicitly stateless request can be replayed.
	if group == "responses" && string(body["store"]) != "false" {
		return false
	}
	var tools []json.RawMessage
	if raw := body["tools"]; len(raw) > 0 && json.Unmarshal(raw, &tools) != nil {
		return false
	}
	for _, tool := range tools {
		var d struct {
			Type string `json:"type"`
			Name string `json:"name"`
		}
		if json.Unmarshal(tool, &d) != nil || (d.Type != "" && d.Type != "function" && d.Type != "custom") {
			return false
		}
	}
	return hostedProviderToolName(tools) == ""
}
func hostedProviderToolName(tools []json.RawMessage) string {
	for _, raw := range tools {
		if name := hostedProviderToolNameFromRaw(raw); name != "" {
			return name
		}
	}
	return ""
}

func hostedProviderToolNameFromRaw(raw json.RawMessage) string {
	var descriptor struct {
		Type     string `json:"type"`
		Function struct {
			Name string `json:"name"`
		} `json:"function"`
	}
	if err := json.Unmarshal(raw, &descriptor); err != nil {
		return ""
	}
	name := strings.ToLower(strings.TrimSpace(descriptor.Function.Name))
	if name == "" {
		name = strings.ToLower(strings.TrimSpace(descriptor.Type))
	}
	switch name {
	case "web_search", "web_search_preview", "web_search_2024_06_17", "web_search_2025_03_11",
		"hosted_web_search", "image_generation", "image", "image_gen", "gpt_image",
		"computer", "computer_use", "computer_use_preview", "computer_2024_09_13", "computer_2025_01_14", "computer_2025_03_11",
		"code_interpreter", "container", "hosted", "browser":
		return name
	}
	return ""
}
