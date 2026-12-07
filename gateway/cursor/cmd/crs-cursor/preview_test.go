package main

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync/atomic"
	"testing"
)

func TestPreviewCommandReadsOnlyStdinAndRedactsErrors(t *testing.T) {
	var out bytes.Buffer
	if err := run([]string{"preview"}, strings.NewReader(`{"schemaVersion":1,"summary":{"id":"x","name":"only routing","domains":["routing"]},"payload":{"routing":{"mode":"local"}}}`), &out); err != nil || !strings.Contains(out.String(), "only routing") {
		t.Fatalf("preview %s %v", out.String(), err)
	}
	out.Reset()
	if err := run([]string{"preview"}, strings.NewReader(`{"apiKey":"sentinel","schemaVersion":1,"summary":{"id":"x","name":"x","domains":["models"]},"payload":{}}`), &out); err == nil || !strings.Contains(out.String(), "profile_contains_credentials") || strings.Contains(out.String(), "sentinel") {
		t.Fatalf("rejected output %q error %v", out.String(), err)
	}
}

func TestInvalidPreviewStdinNeverMakesRequestsOrPrintsSource(t *testing.T) {
	base := "{\"schemaVersion\":1,\"summary\":{\"id\":\"x\",\"name\":\"x\",\"domains\":[\"models\"]},\"payload\":{\"adapters\":[]}}"
	cases := []struct{ data, code string }{
		{strings.Repeat(" ", (1<<20)+1), "profile_too_large"},
		{base[:len(base)-2] + "private-sentinel", "profile_invalid_envelope"},
		{strings.Replace(base, "\"schemaVersion\":1", "\"schemaVersion\":13", 1), "profile_unsupported_version"},
		{strings.Replace(base, "\"summary\"", "\"private-sentinel\"", 1), "profile_invalid_envelope"},
		{strings.Replace(base, "\"adapters\":[]", "\"other\":{\"To_Ken\":\"private-sentinel\"}", 1), "profile_contains_credentials"},
		{strings.Replace(base, "\"adapters\":[]", "\"adapters\":[{\"baseUrl\":\"https://user:private-sentinel@example.invalid/\"}]", 1), "profile_unsafe_endpoint"},
		{strings.Replace(base, "\"adapters\":[]", "\"adapters\":[{\"openAIEndpoint\":\"https://user:private-sentinel@example.invalid/\"}]", 1), "profile_unsafe_endpoint"},
		{strings.Replace(base, "\"adapters\":[]", "\"other\":{\"pa\\u0073sword\":\"private-sentinel\"},\"other\":{}", 1), "profile_contains_credentials"},
		{strings.Replace(base, "\"adapters\":[]", "\"adapters\":[],\"Adapters\":[]", 1), "profile_invalid_envelope"},
	}
	for _, c := range cases {
		var output bytes.Buffer
		err := run([]string{"preview"}, strings.NewReader(c.data), &output)
		if err == nil || err.Error() != c.code || strings.TrimSpace(output.String()) != "{\"errorCode\":\""+c.code+"\"}" {
			t.Errorf("unexpected error or output for %s: %v %q", c.code, err, output.String())
		}
	}
}

func TestLocalPreviewLeavesEndpointsAndWorkingDirectoryUntouched(t *testing.T) {
	var calls atomic.Int32
	endpoint := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		calls.Add(1)
		w.WriteHeader(http.StatusNoContent)
	}))
	defer endpoint.Close()
	root := t.TempDir()
	t.Chdir(root)
	body, _ := json.Marshal(map[string]any{
		"schemaVersion": 1,
		"summary":       map[string]any{"id": "offline", "name": "offline", "domains": []string{"models", "future"}},
		"payload":       map[string]any{"adapters": []any{map[string]any{"id": "a", "modelID": "m", "baseURL": endpoint.URL}}},
	})
	var output bytes.Buffer
	if err := run([]string{"preview"}, bytes.NewReader(body), &output); err != nil {
		t.Fatal(err)
	}
	var result struct {
		Models         []struct{ BindingState string }
		SkippedDomains []string
	}
	if err := json.Unmarshal(output.Bytes(), &result); err != nil || len(result.Models) != 1 || result.Models[0].BindingState != "missing" || len(result.SkippedDomains) != 1 {
		t.Fatalf("unexpected public preview: %#v (%v)", result, err)
	}
	entries, err := os.ReadDir(root)
	if err != nil || len(entries) != 0 || calls.Load() != 0 {
		t.Fatalf("preview file count %d and network count %d (%v)", len(entries), calls.Load(), err)
	}
}
