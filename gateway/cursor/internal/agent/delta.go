package agent

import (
	"encoding/json"
	"errors"
	"maps"
	"slices"
	"strings"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/model"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/structpb"
)

var errTool = errors.New("invalid_tool")

type partial struct {
	id, name, signature string
	args                strings.Builder
}

type delta struct {
	allowed     map[string]bool
	tools       map[int]*partial
	text        strings.Builder
	emit, think func(string) error
	closed      bool
	size        int
	replay      signatureBuffer
}

// Nothing here executes a tool. Buffer calls until the provider stream has
// terminated normally, then validate the entire batch before dispatching it.
func (d *delta) push(raw json.RawMessage) error {
	var event struct {
		Choices []struct {
			Delta struct {
				signedDelta
				Content, Refusal string
				Thinking         string                     `json:"reasoning_content"`
				Calls            []model.ToolCallDescriptor `json:"tool_calls"`
			}
		}
	}
	d.size += len(raw)
	if d.closed || d.size > 64<<20 || json.Unmarshal(raw, &event) != nil || len(event.Choices) != 1 {
		return errors.New("invalid_delta")
	}
	chunk := event.Choices[0].Delta
	if err := d.replay.add(chunk.Thinking, chunk.signedDelta); err != nil {
		return err
	}
	if chunk.Thinking != "" && d.think != nil {
		if err := d.think(chunk.Thinking); err != nil {
			return err
		}
	}
	if s := chunk.Content + chunk.Refusal; s != "" {
		d.text.WriteString(s)
		if d.emit != nil {
			if err := d.emit(s); err != nil {
				return err
			}
		}
	}
	for _, c := range chunk.Calls {
		if c.Index < 0 || c.Index >= 128 || c.Type != "" && c.Type != "function" {
			return errTool
		}
		if d.tools == nil {
			d.tools = map[int]*partial{}
		}
		if d.tools[c.Index] == nil {
			d.tools[c.Index] = new(partial)
		}
		v := d.tools[c.Index]
		if c.ID != "" {
			if len(c.ID) > 512 || v.id != "" && v.id != c.ID {
				return errTool
			}
			v.id = c.ID
		}
		if sig := c.ExtraContent.Google.ThoughtSignature; sig != "" {
			v.signature = sig
		}
		v.name += c.Function.Name
		if len(v.name) > 512 || v.args.Len()+len(c.Function.Arguments) > 1<<20 {
			return errTool
		}
		if d.allowed != nil && v.name != "" && !d.allowed[v.name] {
			// A tool name, like its arguments, may span several events.
			prefix := false
			for name := range d.allowed {
				if strings.HasPrefix(name, v.name) {
					prefix = true
					break
				}
			}
			if !prefix {
				return errTool
			}
		}
		v.args.WriteString(c.Function.Arguments)
	}
	return nil
}

func (d *delta) finish() ([]*ai.InferenceToolCall, error) {
	if d.closed {
		return nil, errors.New("already_finished")
	}
	d.closed = true
	var out []*ai.InferenceToolCall
	seen := map[string]bool{}
	for _, i := range slices.Sorted(maps.Keys(d.tools)) {
		v := d.tools[i]
		args := v.args.String()
		if args == "" {
			args = "{}"
		}
		obj := new(structpb.Struct)
		if v.id == "" || v.name == "" || seen[v.id] || d.allowed != nil && !d.allowed[v.name] || !strings.HasPrefix(strings.TrimSpace(args), "{") || obj.UnmarshalJSON([]byte(args)) != nil {
			return nil, errTool
		}
		seen[v.id] = true
		call := &ai.InferenceToolCall{ToolCallId: v.id, ToolName: v.name, Args: obj, RawToolCallArgs: proto.String(args)}
		if v.signature != "" {
			call.GeminiThoughtSignature = proto.String(v.signature)
		}
		out = append(out, call)
	}
	return out, nil
}
