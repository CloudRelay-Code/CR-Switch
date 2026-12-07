package cloudrelay

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"testing"
)

func newAccountSite(t *testing.T, status int, body string) *httptest.Server {
	t.Helper()
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/api/v1/auth/me" {
			http.NotFound(w, r)
			return
		}
		if r.Header.Get("Authorization") != "Bearer good" {
			http.Error(w, "unauthorized", http.StatusUnauthorized)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(status)
		_, _ = w.Write([]byte(body))
	}))
	t.Cleanup(server.Close)
	return server
}

func TestVerifyAcceptsANumericID(t *testing.T) {
	site := newAccountSite(t, http.StatusOK, `{"id":42,"email":"a@example.com"}`)
	account, err := NewVerifier(site.URL).Verify(context.Background(), "good")
	if err != nil {
		t.Fatalf("Verify: %v", err)
	}
	if account.ID != "42" {
		t.Fatalf("ID = %q, want 42", account.ID)
	}
}

func TestVerifyAcceptsAStringID(t *testing.T) {
	site := newAccountSite(t, http.StatusOK, `{"id":"007"}`)
	account, err := NewVerifier(site.URL).Verify(context.Background(), "good")
	if err != nil {
		t.Fatalf("Verify: %v", err)
	}
	if account.ID != "7" {
		t.Fatalf("ID = %q, want the leading zeros dropped", account.ID)
	}
}

func TestVerifyRejectsAStaleToken(t *testing.T) {
	site := newAccountSite(t, http.StatusOK, `{"id":42}`)
	_, err := NewVerifier(site.URL).Verify(context.Background(), "stale")
	if !errors.Is(err, ErrRejected) {
		t.Fatalf("err = %v, want ErrRejected", err)
	}
}

func TestVerifyReportsABrokenProfile(t *testing.T) {
	for _, body := range []string{
		`{"id":null}`,
		`{"id":""}`,
		`{"id":-1}`,
		`{"id":1.5}`,
		`{"id":true}`,
		`{}`,
		`not json`,
	} {
		site := newAccountSite(t, http.StatusOK, body)
		if _, err := NewVerifier(site.URL).Verify(context.Background(), "good"); err == nil {
			t.Fatalf("Verify accepted %s", body)
		}
	}
}

func TestVerifyReportsAServerError(t *testing.T) {
	site := newAccountSite(t, http.StatusInternalServerError, `{"error":"boom"}`)
	_, err := NewVerifier(site.URL).Verify(context.Background(), "good")
	if err == nil || errors.Is(err, ErrRejected) {
		t.Fatalf("err = %v, want a transport-level failure", err)
	}
}

func TestVerifyRejectsAnEmptyTokenWithoutACall(t *testing.T) {
	// An empty token is refused before any network round trip.
	verifier := NewVerifier("http://127.0.0.1:1")
	if _, err := verifier.Verify(context.Background(), ""); !errors.Is(err, ErrRejected) {
		t.Fatalf("err = %v, want ErrRejected", err)
	}
}

func TestNewVerifierDefaultsTheSite(t *testing.T) {
	if got := NewVerifier("").site; got != DefaultSite {
		t.Fatalf("site = %q, want %q", got, DefaultSite)
	}
	if got := NewVerifier("https://example.com/").site; got != "https://example.com" {
		t.Fatalf("site = %q, want the trailing slash trimmed", got)
	}
}
