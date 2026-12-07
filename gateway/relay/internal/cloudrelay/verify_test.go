package cloudrelay

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"testing"
)

// newAccountSite stands in for the account API. Only the desktop key export
// authenticates a desktop token, so the fake refuses every other path the way
// the real service refuses /api/v1/auth/me for these credentials.
func newAccountSite(t *testing.T, status int, body string) *httptest.Server {
	t.Helper()
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != DesktopKeysPath {
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(http.StatusUnauthorized)
			_, _ = w.Write([]byte(`{"code":"INVALID_TOKEN","message":"Invalid token"}`))
			return
		}
		if r.Header.Get("Authorization") != "Bearer good" {
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(http.StatusUnauthorized)
			_, _ = w.Write([]byte(`{"code":"INVALID_DESKTOP_TOKEN","message":"Desktop access token is invalid or expired"}`))
			return
		}
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(status)
		_, _ = w.Write([]byte(body))
	}))
	t.Cleanup(server.Close)
	return server
}

func TestVerifyReadsTheAccountFromTheKeyExport(t *testing.T) {
	site := newAccountSite(t, http.StatusOK, `{"code":0,"message":"success","data":{"account":{"id":42,"email":"a@example.com"},"items":[],"total":0,"page":1,"page_size":1}}`)
	account, err := NewVerifier(site.URL).Verify(context.Background(), "good")
	if err != nil {
		t.Fatalf("Verify: %v", err)
	}
	if account.ID != "42" {
		t.Fatalf("ID = %q, want 42", account.ID)
	}
}

func TestVerifyAsksForOneKeyOnly(t *testing.T) {
	var gotQuery string
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotQuery = r.URL.RawQuery
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"code":0,"message":"success","data":{"account":{"id":7}}}`))
	}))
	t.Cleanup(site.Close)
	if _, err := NewVerifier(site.URL).Verify(context.Background(), "good"); err != nil {
		t.Fatalf("Verify: %v", err)
	}
	if gotQuery != "page=1&page_size=1" {
		t.Fatalf("query = %q, want page=1&page_size=1", gotQuery)
	}
}

func TestVerifyCallsTheDesktopKeyExport(t *testing.T) {
	var gotPath string
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotPath = r.URL.Path
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"code":0,"message":"success","data":{"account":{"id":1}}}`))
	}))
	t.Cleanup(site.Close)
	if _, err := NewVerifier(site.URL).Verify(context.Background(), "good"); err != nil {
		t.Fatalf("Verify: %v", err)
	}
	if gotPath != DesktopKeysPath {
		t.Fatalf("path = %q, want %q", gotPath, DesktopKeysPath)
	}
}

func TestVerifyAcceptsAStringID(t *testing.T) {
	site := newAccountSite(t, http.StatusOK, `{"code":0,"message":"success","data":{"account":{"id":"007"}}}`)
	account, err := NewVerifier(site.URL).Verify(context.Background(), "good")
	if err != nil {
		t.Fatalf("Verify: %v", err)
	}
	if account.ID != "7" {
		t.Fatalf("ID = %q, want the leading zeros dropped", account.ID)
	}
}

func TestVerifyRejectsAStaleToken(t *testing.T) {
	site := newAccountSite(t, http.StatusOK, `{"code":0,"message":"success","data":{"account":{"id":42}}}`)
	_, err := NewVerifier(site.URL).Verify(context.Background(), "stale")
	if !errors.Is(err, ErrRejected) {
		t.Fatalf("err = %v, want ErrRejected", err)
	}
}

func TestVerifyRejectsAForbiddenToken(t *testing.T) {
	site := newAccountSite(t, http.StatusForbidden, `{"code":"FORBIDDEN"}`)
	_, err := NewVerifier(site.URL).Verify(context.Background(), "good")
	if !errors.Is(err, ErrRejected) {
		t.Fatalf("err = %v, want ErrRejected", err)
	}
}

func TestVerifyReportsABrokenProfile(t *testing.T) {
	for _, body := range []string{
		`{"code":0,"data":{"account":{"id":null}}}`,
		`{"code":0,"data":{"account":{"id":""}}}`,
		`{"code":0,"data":{"account":{"id":-1}}}`,
		`{"code":0,"data":{"account":{"id":1.5}}}`,
		`{"code":0,"data":{"account":{"id":true}}}`,
		`{"code":0,"data":{"account":{}}}`,
		`{"code":0,"data":{}}`,
		`{}`,
		`not json`,
		`{"code":1,"data":{"account":{"id":9}}}`,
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
