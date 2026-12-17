package agent

import (
	"errors"
	"slices"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/modelcontext"
	"google.golang.org/protobuf/proto"
)

// The catalog contains no slots, URLs, or credentials. Its IDs are also the
// routing boundary, including when multiple cards use the same provider model.
type Menu struct {
	Revision int64  `json:"revision"`
	Control  string `json:"control"`
	Rows     []Item `json:"rows"`
}

type Item struct {
	ID    string `json:"id"`
	Label string `json:"label"`
	Auto  bool   `json:"auto"`
	Model string `json:"model,omitempty"`
}

var errSelection = errors.New("selection_unavailable")

func (r Item) capability() *modelcontext.Capability {
	cap := modelcontext.Capabilities(r.Model)
	if cap == nil || cap.Source == "family_estimate" {
		return nil
	}
	return cap
}

func (r Item) efforts() []string {
	if c := r.capability(); c != nil && c.SupportsThinking {
		return c.ReasoningEfforts
	}
	return nil
}

// Match exact IDs first, then only representations actually published by us.
// No suffix stripping or fuzzy model-name fallback.
func (m Menu) resolve(id string) (string, string, error) {
	if id != "" && id != "auto" {
		for _, r := range m.Rows {
			if r.ID == id {
				return id, "", nil
			}
		}
		for _, r := range m.Rows {
			for _, e := range r.efforts() {
				if id == r.ID+":"+e {
					return r.ID, e, nil
				}
			}
		}
		return "", "", errSelection
	}
	switch m.Control {
	case "native":
		if id == "" {
			return "", "", errSelection
		}
	case "auto":
	default:
		for _, r := range m.Rows {
			if r.ID == m.Control {
				return r.ID, "", nil
			}
		}
		return "", "", errSelection
	}
	return "auto", "", nil
}

func (m Menu) choose(id string) (string, []string, error) {
	selection, _, err := m.resolve(id)
	if err != nil {
		return "", nil, err
	}
	if selection != "auto" {
		return selection, []string{selection}, nil
	}
	var available []string
	for _, row := range m.Rows {
		if row.Auto {
			available = append(available, row.ID)
		}
	}
	if len(available) == 0 {
		return "", nil, errSelection
	}
	return "auto", available, nil
}

func (m Menu) effort(id string, params []*ai.InferenceModelParameterValue) (string, error) {
	selected, effort, err := m.resolve(id)
	if err != nil {
		return "", err
	}
	for _, p := range params {
		if (p.GetId() != "reasoning" && p.GetId() != "thinking_effort") || p.GetValue() == "" || effort != "" && effort != p.Value {
			return "", errSelection
		}
		effort = p.Value
	}
	if effort != "" {
		for _, r := range m.Rows {
			if selected == r.ID && slices.Contains(r.efforts(), effort) {
				return effort, nil
			}
		}
		return "", errSelection
	}
	return "", nil
}

func (m Menu) models() *ai.AvailableModelsResponse {
	out := new(ai.AvailableModelsResponse)
	for _, r := range m.Rows {
		row := &ai.AvailableModelsResponse_AvailableModel{
			Name: r.ID, ServerModelName: proto.String(r.ID), ClientDisplayName: proto.String(r.Label),
			InputboxShortModelName: proto.String(r.Label), DefaultOn: true, SupportsAgent: proto.Bool(true),
			SupportsNonMaxMode: proto.Bool(true), IsUserAdded: proto.Bool(true), NamedModelSectionIndex: proto.Int32(1),
		}
		if c := r.capability(); c != nil {
			if c.ContextWindowTokens > 0 {
				row.ContextTokenLimit = proto.Int32(int32(c.ContextWindowTokens))
			}
			row.SupportsThinking = proto.Bool(c.SupportsThinking)
			row.SupportsImages = proto.Bool(c.SupportsVision)
		}
		if efforts := r.efforts(); len(efforts) > 0 {
			options := new(ai.ModelParameterDefinition_Options)
			row.ParameterDefinitions = []*ai.ModelParameterDefinition{{Id: "reasoning", Name: "Effort",
				ParameterType: &ai.ModelParameterDefinition_ParameterType{EnumParameter: options}}}
			for i, e := range efforts {
				options.Values = append(options.Values, &ai.ModelParameterDefinition_Option{Value: e, DisplayName: proto.String(e)})
				name := r.Label + " · " + e
				row.Variants = append(row.Variants, &ai.AvailableModelsResponse_ModelVariantConfig{
					ParameterValues: []*ai.ModelParameterValue{{Id: "reasoning", Value: e}},
					DisplayName:     name, DisplayNameOutsidePicker: proto.String(name),
					IsDefaultNonMaxConfig: proto.Bool(i == 0), VariantStringRepresentation: proto.String(r.ID + ":" + e),
				})
			}
		}
		out.ModelNames = append(out.ModelNames, r.ID)
		out.Models = append(out.Models, row)
	}
	return out
}
