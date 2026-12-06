package configprofile

import (
	"encoding/json"
	"strings"
	"testing"
)

const profileExample = `{"schemaVersion":1,"summary":{"id":"10101010-1010-4010-8010-101010101010","name":"demo","domains":["models","model_groups","routing","appearance"]},"payload":{"adapters":[{"id":"a","displayName":"demo","type":"openai","groupName":"lab","baseURL":"https://api.example.invalid/v1","modelID":"demo-model","reasoningEffort":"medium","unknownPayload":"omit_this_private_string"}],"routing":{"mode":"local","policy":{"enabled":true,"strategy":"balanced","maxFailoverAttempts":1}},"homeMetrics":{"unused":"omit_this_private_string"}}}`

func TestLegacyProfileNeedsExplicitBinding(t *testing.T) {
	p, err := PreviewJSON([]byte(profileExample))
	if err != nil {
		t.Fatal(err)
	}
	if len(p.Models) != 1 || p.Models[0].AdapterID != "a" || p.Models[0].BindingState != "missing" || p.Models[0].GroupName != "lab" || p.Models[0].ModelID != "demo-model" || p.Routing.Policy.Strategy != "balanced" || len(p.SkippedDomains) != 1 {
		t.Fatalf("%+v", p)
	}
	out, _ := json.Marshal(p)
	if strings.Contains(string(out), "omit_this_private_string") {
		t.Fatal("unapproved field exposed")
	}
}
func TestProfileRejectsUnsafeInputsWithDistinctErrors(t *testing.T) {
	for _, tt := range []struct{ in, code string }{
		{strings.Repeat(" ", (1<<20)+1), "profile_too_large"}, {"SQLite format 3\x00private-sentinel", "profile_database_archive"}, {`{"providers":[],"settings":{}}`, "profile_database_archive"}, {`{"accountRecovery":{"token":"private-sentinel"}}`, "profile_account_archive"},
		{strings.Replace(profileExample, `"schemaVersion":1`, `"schemaVersion":2`, 1), "profile_unsupported_version"}, {`{"schemaVersion":1,"payload":{}}`, "profile_invalid_envelope"},
		{strings.Replace(profileExample, `"unknownPayload":"omit_this_private_string"`, `"nested":{"api\u004bey":"private-sentinel"}`, 1), "profile_contains_credentials"},
		{strings.Replace(profileExample, "https://api.example.invalid/v1", "https://user:private-sentinel@api.example.invalid/v1", 1), "profile_unsafe_endpoint"},
		{strings.Replace(profileExample, "https://api.example.invalid/v1", "https://api.example.invalid/v1?access_token=private-sentinel", 1), "profile_unsafe_endpoint"},
	} {
		_, err := PreviewJSON([]byte(tt.in))
		if err == nil || err.Error() != tt.code || strings.Contains(err.Error(), "private-sentinel") {
			t.Errorf("want %s got %v", tt.code, err)
		}
	}
}
func TestProfileRoutingOnlyAndDuplicatedID(t *testing.T) {
	p, err := PreviewJSON([]byte(`{"schemaVersion":1,"summary":{"id":"x","name":"routing","domains":["routing","future_domain"]},"payload":{"adapters":[{"id":"ignored","modelID":"other"}],"routing":{"mode":"upstream","policy":{"strategy":"cost"}}}}`))
	if err != nil || len(p.Models) != 0 || p.Routing.Policy.Strategy != "cost" || len(p.SkippedDomains) != 1 {
		t.Fatalf("%v %+v", err, p)
	}
	r, err := PreviewJSON([]byte(`{"schemaVersion":1,"summary":{"id":"../unsafe","name":"dup","domains":["models"]},"payload":{"adapters":[{"id":"a","modelID":"one"},{"id":"a","modelID":"two"}]}}`))
	if err != nil || r.Profile.ID == "../unsafe" || len(r.Models) != 2 || r.Models[0].BindingState != "ambiguous" || r.Models[1].BindingState != "ambiguous" {
		t.Fatalf("%v %+v", err, r)
	}
}

// These importer and field-diff cases follow store_test.go, import_test.go and apply_test.go.
func TestImportRegeneratesUnsafeProfileID(t *testing.T) {
	for _, id := range []string{"..\\..\\evil", "../../evil", "a/b", "a\\b", "..", "."} {
		body, err := json.Marshal(storedProfile{SchemaVersion: 1, Summary: Summary{ID: id, Name: "offline", Domains: []string{"routing"}}, Payload: json.RawMessage("{}")})
		if err != nil {
			t.Fatal(err)
		}
		preview, err := PreviewJSON(body)
		if err != nil {
			t.Fatal(err)
		}
		if preview.Profile.ID == id || !validProfileID(preview.Profile.ID) {
			t.Fatalf("unsafe regenerated id %q", preview.Profile.ID)
		}
		again, err := PreviewJSON(body)
		if err != nil || again.Profile.ID != preview.Profile.ID {
			t.Fatal("offline preview identity changed on retry")
		}
	}
}

func TestPreviewReportsFieldLevelChangesOnly(t *testing.T) {
	base := modelAdapter{ID: "adapter-1", DisplayName: "Test", Type: "openai", BaseURL: "https://example.invalid/v1",
		ModelID: "gpt-test", ReasoningEffort: "medium", OpenAIEndpoint: "/v1/responses", ContextWindowTokens: 272_000,
		MaxCompletionTokens: 65_536, OpenAIServiceTier: "priority", FastMode: true, ProtocolMode: "auto", SupplierID: "openai"}
	bytes, _ := json.Marshal(sanitizeAdapters([]modelAdapter{base})[0])
	var patch map[string]any
	if err := json.Unmarshal(bytes, &patch); err != nil {
		t.Fatal(err)
	}
	current := base
	current.DisplayName = "改名后的模型"
	current.MaxCompletionTokens = 4096
	changes := adapterPatchFieldDiffs(&current, patch)
	if len(changes) != 2 || changes[0] != "displayName" || changes[1] != "maxCompletionTokens" {
		t.Fatalf("field diffs %v", changes)
	}
}

func TestImportReturnsProfileForOfflinePreview(t *testing.T) {
	envelope := storedProfile{SchemaVersion: 1, Summary: Summary{ID: "retained", Name: "demo", Description: "desc", Domains: []string{"routing"}}, Payload: json.RawMessage("{\"routing\":{\"mode\":\"local\"}}")}
	raw, err := json.Marshal(envelope)
	if err != nil {
		t.Fatal(err)
	}
	preview, err := PreviewJSON(raw)
	if err != nil || preview.Profile.ID != envelope.Summary.ID || preview.Routing.Mode != "local" {
		t.Fatalf("preview = %#v (%v)", preview, err)
	}
}
