package agent

import (
	"strings"
	"testing"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"
)

func TestMenuIsPerChannel(t *testing.T) {
	m := Menu{Control: "native", Rows: []Item{{ID: "A", Label: "North / m", Auto: true}, {ID: "B", Label: "South / m", Auto: true}, {ID: "C", Label: "Manual"}}}
	got := m.models().GetModels()
	if len(got) != 3 || got[0].GetServerModelName() != "A" || got[1].GetName() != "B" || got[1].GetClientDisplayName() != "South / m" {
		t.Fatal("merged channels")
	}
	for _, c := range []struct{ control, in, selection, want string }{
		{"native", "A", "A", "A"}, {"native", "auto", "auto", "A,B"}, {"native", "removed", "", ""}, {"native", "", "", ""}, {"native", "default", "", ""},
		{"auto", "C", "C", "C"}, {"auto", "", "auto", "A,B"}, {"auto", "removed", "", ""}, {"B", "", "B", "B"}, {"B", "auto", "B", "B"}, {"B", "A", "A", "A"}, {"B", "removed", "", ""}, {"removed", "auto", "", ""},
	} {
		m.Control = c.control
		selection, ids, err := m.choose(c.in)
		if selection != c.selection || strings.Join(ids, ",") != c.want || (err != nil) != (c.want == "") {
			t.Fatalf("wrong scope %+v", c)
		}
	}
	if _, _, err := (Menu{Control: "auto", Rows: m.Rows[2:]}).choose("auto"); err == nil {
		t.Fatal("empty Auto selected manual channel")
	}
}

func TestMenuAdvertisesOnlyKnownVariants(t *testing.T) {
	m := Menu{Control: "native", Rows: []Item{{ID: "a", Label: "North", Model: "claude-opus-5.5"}, {ID: "b", Model: "unknown-synthetic"}}}
	known, unknown := m.models().Models[0], m.models().Models[1]
	if known.GetContextTokenLimit() != 1000000 || !known.GetSupportsThinking() || len(known.ParameterDefinitions) == 0 {
		t.Fatal("missing known capabilities")
	}
	if unknown.ContextTokenLimit != nil || unknown.SupportsThinking != nil || len(unknown.Variants) != 0 {
		t.Fatal("fabricated unknown capabilities")
	}
	advertised := false
	for _, v := range known.Variants {
		if v.GetVariantStringRepresentation() == "a:high" {
			advertised = true
		}
	}
	if !advertised {
		t.Fatal("missing native effort variant")
	}
	if id, ids, err := m.choose("a:high"); id != "a" || strings.Join(ids, ",") != "a" || err != nil {
		t.Fatal("published variant rejected")
	}
	for _, invalid := range []string{"a:infinite", "a:high:extra", "b:high"} {
		if _, _, err := m.choose(invalid); err == nil {
			t.Fatal("accepted unadvertised variant")
		}
	}
}

func TestMenuNativeThinkingParameter(t *testing.T) {
	m := Menu{Revision: 1, Control: "native", Rows: []Item{{ID: "known", Label: "North", Model: "claude-opus-5.5"}, {ID: "unknown"}}}
	p := []*ai.InferenceModelParameterValue{{Id: "thinking_effort", Value: "high"}}
	if effort, err := m.effort("known", p); err != nil || effort != "high" {
		t.Fatal("native effort parameter rejected")
	}
	if _, err := m.effort("unknown", p); err == nil {
		t.Fatal("unknown effort accepted")
	}
	if _, err := m.effort("known:low", p); err == nil {
		t.Fatal("conflicting effort accepted")
	}
}
