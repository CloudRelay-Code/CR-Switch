package agent

import (
	"encoding/json"
	"strings"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/model"
)

// Provider-specific replay material is private to the winning turn. It is
// never put in ResponseInfo, a classic conversation, or an observation.
type signedPart struct {
	source, signature, text string
	itemID, status          string
	summary                 json.RawMessage
}

type signedDelta struct {
	Signature string          `json:"reasoning_signature"`
	Source    string          `json:"reasoning_signature_source"`
	ItemID    string          `json:"openai_responses_reasoning_id"`
	Status    string          `json:"openai_responses_reasoning_status"`
	Summary   json.RawMessage `json:"openai_responses_reasoning_summary"`
}

type signatureBuffer struct {
	text, signature strings.Builder
	metadata        signedDelta
}

func (b *signatureBuffer) add(text string, s signedDelta) error {
	if b.text.Len()+len(text)+b.signature.Len()+len(s.Signature) > messageLimit {
		return errHistory
	}
	b.text.WriteString(text)
	if s.Signature == "" {
		return nil
	}
	switch s.Source {
	case model.ReasoningSignatureSourceAnthropic:
		b.signature.WriteString(s.Signature)
	case model.ReasoningSignatureSourceOpenAIResponses:
		// Responses sends a complete encrypted item, not a signature fragment.
		b.signature.Reset()
		b.signature.WriteString(s.Signature)
	default:
		return errHistory
	}
	b.metadata = s
	return nil
}

func (g *grant) rememberSigned(calls []*ai.InferenceToolCall, b *signatureBuffer) error {
	if len(calls) == 0 {
		return nil
	}
	if b.signature.Len() != 0 {
		m := b.metadata
		g.signedBytes += b.signature.Len() + b.text.Len() + len(m.ItemID) + len(m.Status) + len(m.Summary)
		g.signed[calls[0].ToolCallId] = signedPart{source: m.Source, signature: b.signature.String(), text: b.text.String(), itemID: m.ItemID, status: m.Status, summary: m.Summary}
	}
	for _, c := range calls {
		if value := c.GetGeminiThoughtSignature(); value != "" {
			g.signedBytes += len(value)
			g.signed[c.ToolCallId] = signedPart{source: "gemini_native", signature: value}
			c.GeminiThoughtSignature = nil
		}
	}
	if g.signedBytes > messageLimit {
		return errHistory
	}
	return nil
}

func (p signedPart) restore(group string, row, call map[string]any) error {
	switch {
	case p.signature == "":
		return nil
	case group == "gemini_native" && p.source == "gemini_native":
		call["thought_signature"] = p.signature
		return nil
	case group == "messages" && p.source == model.ReasoningSignatureSourceAnthropic:
		row["reasoning_content"] = p.text
	case group == "responses" && p.source == model.ReasoningSignatureSourceOpenAIResponses:
		row["openai_responses_reasoning_id"] = p.itemID
		row["openai_responses_reasoning_status"] = p.status
		if len(p.summary) > 0 {
			row["openai_responses_reasoning_summary"] = p.summary
		}
	default:
		return errHistory
	}
	row["reasoning_signature"] = p.signature
	row["reasoning_signature_source"] = p.source
	return nil
}
