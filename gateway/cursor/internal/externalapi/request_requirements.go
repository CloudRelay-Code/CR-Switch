package externalapi

import (
	"encoding/json"
	"strings"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
)

// Inspect public protocol fields only. User text and tool arguments can contain
// arbitrary JSON and must never be interpreted as tool or modality declarations.
func requestRequirements(body map[string]json.RawMessage) []routing.Requirement {
	required := map[string]bool{}
	if len(rawArray(body["tools"])) > 0 || len(rawArray(body["functions"])) > 0 {
		required["tools"] = true
	}
	choice := rawString(body["tool_choice"])
	if choice == "required" || rawObject(body["tool_choice"]) != nil {
		required["tools"] = true
	}
	readPart := func(part map[string]json.RawMessage) {
		switch rawString(part["type"]) {
		case "image_url", "input_image", "image":
			required["vision"] = true
		case "input_audio", "audio":
			required["audio"] = true
		case "tool_use", "tool_result", "function_call", "function_call_output", "custom_tool_call", "custom_tool_call_output":
			required["tools"] = true
		}
		if rawString(part["role"]) == "tool" || rawString(part["role"]) == "function" || len(rawArray(part["tool_calls"])) > 0 {
			required["tools"] = true
		}
	}
	for _, field := range []string{"messages", "input"} {
		for _, item := range rawArray(body[field]) {
			readPart(item)
			for _, part := range rawArray(item["content"]) {
				readPart(part)
				if rawString(part["type"]) == "tool_result" {
					for _, nested := range rawArray(part["content"]) {
						readPart(nested)
					}
				}
			}
		}
	}
	var modalities []string
	if json.Unmarshal(body["modalities"], &modalities) == nil {
		for _, modality := range modalities {
			if modality == "audio" {
				required["audio"] = true
			}
		}
	}
	effort := strings.ToLower(rawString(body["reasoning_effort"]))
	if effort == "" {
		effort = strings.ToLower(rawString(rawObject(body["reasoning"])["effort"]))
	}
	thinking := rawString(rawObject(body["thinking"])["type"])
	if (effort != "" && effort != "none" && effort != "disabled" && effort != "off") || thinking == "enabled" || thinking == "adaptive" {
		required["thinking"] = true
	}
	var result []routing.Requirement
	for _, capability := range []string{"tools", "vision", "audio", "thinking"} {
		if required[capability] {
			result = append(result, routing.Requirement{Capability: capability, Required: true})
		}
	}
	return result
}
