package model

import "testing"

func TestBuildOpenAIResponsesBodyMapUsesSupportedReasoningIncludes(t *testing.T) {
	body, err := buildOpenAIResponsesBodyMap(ChatRequest{ReasoningEffort: "medium"}, "gpt-5.6-sol")
	if err != nil {
		t.Fatalf("build responses body: %v", err)
	}

	reasoning, ok := body["reasoning"].(map[string]any)
	if !ok {
		t.Fatalf("reasoning = %#v, want object", body["reasoning"])
	}
	if reasoning["effort"] != "medium" || reasoning["summary"] != "detailed" {
		t.Fatalf("reasoning = %#v, want effort=medium and summary=detailed", reasoning)
	}

	include, ok := body["include"].([]any)
	if !ok {
		t.Fatalf("include = %#v, want array", body["include"])
	}
	if len(include) != 1 || include[0] != "reasoning.encrypted_content" {
		t.Fatalf("include = %#v, want only reasoning.encrypted_content", include)
	}
}
