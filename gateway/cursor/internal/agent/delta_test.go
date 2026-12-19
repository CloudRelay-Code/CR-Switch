package agent

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/model"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/structpb"
)

func TestToolFragments(t *testing.T) {
	d := new(delta)
	for _, s := range []string{
		`{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"ReadFile","arguments":"{\"pa"}}]}}]}`,
		`{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"th\":\"demo.txt\"}"}}]}}]}`,
	} {
		if err := d.push([]byte(s)); err != nil {
			t.Fatal(err)
		}
	}
	calls, err := d.finish()
	if err != nil || len(calls) != 1 || calls[0].GetToolCallId() != "call_1" || calls[0].Args.Fields["path"].GetStringValue() != "demo.txt" {
		t.Fatal("lost tool")
	}
	if _, err := d.finish(); err == nil {
		t.Fatal("second tool dispatch")
	}
}

func TestToolRejectsInvalidAndUndeclaredCalls(t *testing.T) {
	for _, calls := range []string{
		`[{"id":"x","function":{"name":"Shell","arguments":"{}"}}]`,
		`[{"id":"x","function":{"name":"Read","arguments":"[]"}}]`,
		`[{"id":"x","function":{"name":"Read","arguments":"null"}}]`,
		`[{"id":"x","function":{"name":"Read","arguments":"{"}}]`,
		`[{"id":"x","function":{"name":"Read"}},{"index":1,"id":"x","function":{"name":"Read"}}]`,
		`[{"id":"x","function":{"name":"Read"}},{"index":0,"id":"y","function":{}}]`,
		`[{"index":128,"id":"x","function":{"name":"Read"}}]`,
	} {
		d := delta{allowed: map[string]bool{"Read": true}}
		err := d.push([]byte(`{"choices":[{"delta":{"tool_calls":` + calls + `}}]}`))
		if err == nil {
			_, err = d.finish()
		}
		if err == nil {
			t.Fatal("unsafe tool was accepted")
		}
	}
}

func TestDeltaOnlyEmitsReasoningToThinking(t *testing.T) {
	var shown, thinking strings.Builder
	d := delta{emit: func(s string) error { shown.WriteString(s); return nil }, think: func(s string) error { thinking.WriteString(s); return nil }}
	for _, s := range []string{
		`{"choices":[{"delta":{"reasoning_content":"reason"}}]}`,
		`{"choices":[{"delta":{"content":"text"}}]}`,
		`{"choices":[{"delta":{"refusal":"refusal"}}]}`,
	} {
		if err := d.push([]byte(s)); err != nil {
			t.Fatal(err)
		}
	}
	if shown.String() != "textrefusal" || d.text.String() != shown.String() || thinking.String() != "reason" {
		t.Fatal("mixed reasoning with visible reply")
	}
}

func toolResult(id, name, output string) *ai.InferenceCoreMessage {
	return &ai.InferenceCoreMessage{Role: ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_TOOL,
		Content: &ai.InferenceCoreMessage_ToolContent{ToolContent: &ai.InferenceToolResultContent{
			Parts: []*ai.InferenceToolResultPart{{ToolCallId: id, ToolName: name, Result: structpb.NewStringValue(output)}},
		}}}
}

func TestToolResult(t *testing.T) {
	rows, err := inferenceMessages(toolResult("call_1", "ReadFile", "sentinel"), "openai")
	if err != nil || len(rows) != 1 || rows[0].ToolCallID != "call_1" || rows[0].Content != "sentinel" {
		t.Fatal("tool result lost")
	}
}

func TestChatBodyAllowsOnlyBusinessFields(t *testing.T) {
	req := &ai.InferenceStreamRequest{
		Messages: []*ai.InferenceCoreMessage{{
			Role: ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_USER, CursorRequestId: proto.String("SYNTHETIC-PRIVATE"),
			Content: &ai.InferenceCoreMessage_Parts{Parts: &ai.InferenceContentParts{Parts: []*ai.InferenceContentPart{
				{Part: &ai.InferenceContentPart_File{File: &ai.InferenceFilePart{MediaType: "text/plain", Data: "aGVsbG8="}}},
				{Part: &ai.InferenceContentPart_Image{Image: &ai.InferenceImagePart{MimeType: proto.String("image/png"), Data: "aW1hZ2U="}}},
			}}},
		}},
		ModelId:     proto.String("SYNTHETIC-PRIVATE"),
		ModelConfig: &ai.InferenceModelConfig{MaxTokens: proto.Int32(543), Temperature: proto.Float32(1.1)},
		Tools:       []*ai.InferenceAgentTool{{Name: "Read"}},
	}
	body, err := chatBody(req, "openai")
	if err != nil {
		t.Fatal(err)
	}
	data, _ := json.Marshal(body)
	if strings.Contains(string(data), "SYNTHETIC-PRIVATE") || !strings.Contains(string(data), "hello") || !strings.Contains(string(data), "data:image/png;base64,aW1hZ2U=") || string(body["max_tokens"]) != "543" || string(body["temperature"]) != "1.1" {
		t.Fatal("unexpected body projection")
	}
	for _, group := range []string{"messages", "responses", "gemini_native"} {
		if _, err := model.EncodeChat(group, "model", "", body); err != nil {
			t.Fatalf("%s: %v", group, err)
		}
	}
	req.Messages[0].GetParts().Parts[1].GetImage().Data = "https://private.test/file"
	if _, err := chatBody(req, "openai"); err == nil {
		t.Fatal("remote image accepted")
	}
}

func TestChatBodyDoesNotForwardUnprovenSignatures(t *testing.T) {
	msg := &ai.InferenceCoreMessage{Role: ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_ASSISTANT,
		Content:        &ai.InferenceCoreMessage_Text{Text: "ok"},
		ReasoningParts: []*ai.InferenceReasoningPart{{Text: "internal", Signature: proto.String("SYNTHETIC-PRIVATE")}},
	}
	if _, err := chatBody(&ai.InferenceStreamRequest{Messages: []*ai.InferenceCoreMessage{msg}}, ""); err == nil {
		t.Fatal("unscoped signature accepted")
	}
}
