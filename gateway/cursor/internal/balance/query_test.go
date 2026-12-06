package balance

import (
	"context"
	"io"
	"net/http"
	"strings"
	"testing"
)

type fixtureFunc func(*http.Request) (*http.Response, error)

func (f fixtureFunc) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestQueryOnlySelectedProviderOrigin(t *testing.T) {
	calls := 0
	client := fixtureFunc(func(r *http.Request) (*http.Response, error) {
		calls++
		if r.URL.String() != "https://openrouter.ai/api/v1/credits" || r.Header.Get("Authorization") != "Bearer fixture" {
			t.Fatal("wrong origin or credential")
		}
		return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(`{"data":{"total_credits":7,"total_usage":7}}`)), Header: make(http.Header)}, nil
	})
	for _, url := range []string{"https://unknown.test/openrouter.ai", "https://openrouter.ai.example.test/v1", "http://openrouter.ai/api/v1"} {
		if got := Query(context.Background(), url, "fixture", client); got.Status != "unsupported" || calls != 0 {
			t.Fatal(got, calls)
		}
	}
	got := Query(context.Background(), "https://openrouter.ai/api/v1", "fixture", client)
	if calls != 1 || got.Status != "available" || got.Currency != "USD" || got.Remaining == nil || *got.Remaining != 0 {
		t.Fatal(got, calls)
	}
}
