package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func TestProbeCommandUsesSelectedProtocolAndRedactsErrors(t *testing.T) {
	const secret = "synthetic-test-credential"
	var active, maximum, total atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		n := active.Add(1)
		defer active.Add(-1)
		for v := maximum.Load(); n > v && !maximum.CompareAndSwap(v, n); v = maximum.Load() {
		}
		total.Add(1)
		time.Sleep(40 * time.Millisecond)
		if r.URL.Path != "/v1/chat/completions" || r.Header.Get("Authorization") != "Bearer "+secret {
			t.Error("wrong endpoint or authorization")
		}
		var body map[string]any
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			t.Fatal(err)
		}
		if body["model"] == "bad" {
			http.Error(w, "private error with "+secret, http.StatusForbidden)
			return
		}
		fmt.Fprint(w, "data: {\"choices\":[{\"delta\":{\"content\":\"private reply\"}}]}\n\ndata: [DONE]\n\n")
	}))
	defer server.Close()
	payload, _ := json.Marshal(map[string]any{"operation": "test", "baseUrl": server.URL, "protocol": "chat_completions", "apiKey": secret, "models": []map[string]string{{"id": "a"}, {"id": "b"}, {"id": "bad"}, {"id": "c"}, {"id": "d"}}})
	var stdout bytes.Buffer
	if err := run([]string{"probe"}, bytes.NewReader(payload), &stdout); err != nil {
		t.Fatal(err)
	}
	var reply struct {
		Results []struct {
			ID     string
			OK     bool
			Status int
		}
	}
	if err := json.Unmarshal(stdout.Bytes(), &reply); err != nil {
		t.Fatal(err)
	}
	if len(reply.Results) != 5 || !reply.Results[0].OK || reply.Results[2].OK || reply.Results[2].Status != 403 {
		t.Fatalf("wrong result %s", stdout.Bytes())
	}
	if total.Load() != 5 || maximum.Load() < 2 || maximum.Load() > 3 {
		t.Fatalf("requests %d, maximum %d", total.Load(), maximum.Load())
	}
	for _, value := range []string{secret, "private reply", "private error", "rawResponse"} {
		if strings.Contains(stdout.String(), value) {
			t.Fatalf("stdout exposed %q", value)
		}
	}
}

func TestProbeRejectsUnknownOperationsAndTrailingData(t *testing.T) {
	for _, raw := range []string{`{"operation":"anything"}`, `{"operation":"match","models":[]} {}`, strings.Repeat(" ", (1<<20)+1) + `{}`} {
		var output bytes.Buffer
		if err := run([]string{"probe"}, strings.NewReader(raw), &output); err == nil || output.Len() != 0 {
			t.Fatal("invalid probe input was processed")
		}
	}
}

func TestProbeCatalogAuthenticatesAcceptsOnlySafeMetadataAndReportsStatus(t *testing.T) {
	const key = "synthetic-catalog-key"
	var rejected atomic.Bool
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer "+key || r.URL.Path != "/v1/models" {
			t.Errorf("unexpected catalog request")
			http.NotFound(w, r)
			return
		}
		if rejected.Load() {
			http.Error(w, "private error", 403)
			return
		}
		fmt.Fprint(w, `{"data":[{"id":"catalog-model","max_input_tokens":64000,"capabilities":{"private":"private response"}},{"id":"synthetic-catalog-key"}]}`)
	}))
	defer server.Close()
	input, _ := json.Marshal(map[string]any{"operation": "catalog", "baseUrl": server.URL + "/v1", "protocol": "chat_completions", "apiKey": key, "models": []any{}})
	for _, fail := range []bool{false, true} {
		rejected.Store(fail)
		var stdout bytes.Buffer
		if err := run([]string{"probe"}, bytes.NewReader(input), &stdout); err != nil {
			t.Fatal(err)
		}
		for _, s := range []string{key, "private response", "private error"} {
			if strings.Contains(stdout.String(), s) {
				t.Fatal("catalog output contains unauthorized data")
			}
		}
		if !fail && (!strings.Contains(stdout.String(), "catalog-model") || !strings.Contains(stdout.String(), `"maxInputTokens":64000`) || strings.Contains(stdout.String(), "reportedWindow")) {
			t.Fatalf("catalog limits lost %s", stdout.Bytes())
		}
		if fail && !strings.Contains(stdout.String(), `"status":403`) {
			t.Fatalf("auth failure did not retain status %s", stdout.Bytes())
		}
	}
}

func TestProbeCommandRejectsOversizedBatchBeforeSending(t *testing.T) {
	var calls atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { calls.Add(1) }))
	defer server.Close()
	var selections []map[string]string
	for i := 0; i < 129; i++ {
		selections = append(selections, map[string]string{"id": fmt.Sprint(i)})
	}
	input, _ := json.Marshal(map[string]any{"operation": "test", "baseUrl": server.URL, "protocol": "chat_completions", "apiKey": "fixture-key", "models": selections})
	var stdout bytes.Buffer
	if err := run([]string{"probe"}, bytes.NewReader(input), &stdout); err == nil || calls.Load() != 0 || stdout.Len() != 0 {
		t.Fatal("oversized batch performed supplier work")
	}
}
