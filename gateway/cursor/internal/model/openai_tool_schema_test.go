package model

import (
	"encoding/json"
	"testing"
)

func TestNormalizeOpenAIResponsesToolsRequiredNull(t *testing.T) {
	raw := json.RawMessage(`{
		"type":"function",
		"function":{
			"name":"Shell",
			"parameters":{
				"type":"object",
				"required":null,
				"properties":{"command":{"type":"string"}}
			}
		}
	}`)

	tools, err := normalizeOpenAIResponsesTools([]json.RawMessage{raw})
	if err != nil {
		t.Fatalf("normalizeOpenAIResponsesTools returned error: %v", err)
	}
	parameters := tools[0]["parameters"].(map[string]any)
	if required, ok := parameters["required"].([]any); !ok || len(required) != 0 {
		t.Fatalf("expected required to be empty array, got %#v", parameters["required"])
	}
}

func TestNormalizeOpenAIToolSchemaRequiredPreservesValidArray(t *testing.T) {
	schema := map[string]any{
		"type":     "object",
		"required": []any{"command"},
	}
	normalizeOpenAIToolSchemaRequired(schema)
	if required, ok := schema["required"].([]any); !ok || len(required) != 1 || required[0] != "command" {
		t.Fatalf("expected valid required array to be preserved, got %#v", schema["required"])
	}
}
