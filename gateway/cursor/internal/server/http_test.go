package server

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/balance"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/config"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/store"
	"time"
)

func TestPublishAndObserveThroughHTTP(t *testing.T) {
	dir := t.TempDir()
	keys, err := store.Init(dir)
	if err != nil {
		t.Fatal(err)
	}
	s, err := store.Open(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	h, err := New(s, keys)
	if err != nil {
		t.Fatal(err)
	}
	var upstreamCalls int
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		upstreamCalls++
		if r.Header.Get("Authorization") != "Bearer synthetic-upstream-key" {
			t.Error("upstream key mismatch")
		}
		w.Header().Set("Content-Type", "application/json")
		w.Write([]byte("{\"model\":\"vendor\",\"choices\":[{\"message\":{\"role\":\"assistant\",\"content\":\"SYNTHETIC_PROMPT_MARKER\"}}],\"usage\":{\"prompt_tokens\":4,\"completion_tokens\":2}}"))
	}))
	defer upstream.Close()
	call := func(method, path, key string, body any) *httptest.ResponseRecorder {
		var requestBody bytes.Buffer
		if body != nil {
			if err := json.NewEncoder(&requestBody).Encode(body); err != nil {
				t.Fatal(err)
			}
		}
		req := httptest.NewRequest(method, path, &requestBody)
		req.Header.Set("Authorization", "Bearer "+key)
		w := httptest.NewRecorder()
		h.ServeHTTP(w, req)
		return w
	}
	if got := call("GET", "/admin/v1/config", keys.Chat, nil).Code; got != 401 {
		t.Fatalf("chat admin status %d", got)
	}
	if got := call("GET", "/v1/models", keys.Admin, nil).Code; got != 401 {
		t.Fatalf("admin chat status %d", got)
	}
	route := map[string]any{"id": "card-a", "model": "public", "upstreamModel": "vendor", "protocol": "chat_completions", "baseUrl": upstream.URL, "enabled": true, "slots": []map[string]any{{"id": "primary", "key": "synthetic-upstream-key"}}}
	pub := map[string]any{"operationId": "one", "expectedRevision": 0, "routes": []any{route}}
	for range 2 {
		if w := call("PUT", "/admin/v1/config", keys.Admin, pub); w.Code != 200 {
			t.Fatalf("publish %d %s", w.Code, w.Body.String())
		}
	}
	conf := call("GET", "/admin/v1/config", keys.Admin, nil)
	if conf.Code != 200 || strings.Contains(conf.Body.String(), "synthetic-upstream-key") || !strings.Contains(conf.Body.String(), "primary") {
		t.Fatalf("bad config view")
	}
	w := call("POST", "/v1/chat/completions", keys.Chat, map[string]any{"model": "public", "messages": []map[string]string{{"role": "user", "content": "SYNTHETIC_PROMPT_MARKER"}}})
	if w.Code != 200 || upstreamCalls != 1 {
		t.Fatalf("inference %d calls %d", w.Code, upstreamCalls)
	}
	logs := call("GET", "/admin/v1/requests", keys.Admin, nil)
	if logs.Code != 200 || !strings.Contains(logs.Body.String(), "card-a") || strings.Contains(logs.Body.String(), "SYNTHETIC_PROMPT_MARKER") || strings.Contains(logs.Body.String(), "synthetic-upstream-key") {
		t.Fatal("bad observation view")
	}
	usage := call("GET", "/admin/v1/usage", keys.Admin, nil)
	if usage.Code != 200 || !strings.Contains(usage.Body.String(), "\"inputTokens\":4") {
		t.Fatalf("bad usage: %s", usage.Body.String())
	}
}

func TestPublishMultipleModelsPerCard(t *testing.T) {
	a := config.Route{ID: "card", Model: "one", UpstreamModel: "v1", Protocol: "responses", BaseURL: "https://example.test/v1", Enabled: true, Slots: []config.Slot{{ID: "primary", Key: "fixture"}}}
	b := a
	b.Model = "two"
	if !validate([]config.Route{a, b}) || validate([]config.Route{a, a}) {
		t.Fatal("route identity must include the public model")
	}
}

func TestFreshSlotBalanceControlsEligibility(t *testing.T) {
	now := time.Now()
	zero := 0.0
	remaining := 0.5
	reading := balance.Reading{Status: "available", Currency: "USD", Remaining: &remaining, Windows: []balance.Window{{RemainingFraction: &zero, ResetsAt: now.Add(time.Minute).UTC().Format(time.RFC3339)}}}
	sample := balanceSample(reading, now)
	c := config.Candidate{Route: config.Route{Protocol: "responses"}, Slot: config.Slot{ID: "one", Balance: sample}}
	m := c.Metrics()
	if !m.BalanceKnown || m.BalanceMicrosUSD != 500000 || m.Available || !sample.Until.Before(now.Add(2*time.Minute)) {
		t.Fatal(m, sample)
	}
	c.Slot.Balance.Until = now.Add(-time.Second)
	m = c.Metrics()
	if !m.Available || m.BalanceKnown {
		t.Fatal("expired readings must not reject a slot")
	}
}
