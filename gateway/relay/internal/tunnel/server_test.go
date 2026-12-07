package tunnel

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/relay/internal/cloudrelay"
)

// fakeVerifier stands in for the CloudRelay account API.
type fakeVerifier struct {
	accounts map[string]string
	err      error
	calls    int
}

func (f *fakeVerifier) Verify(_ context.Context, token string) (cloudrelay.Account, error) {
	f.calls++
	if f.err != nil {
		return cloudrelay.Account{}, f.err
	}
	id, ok := f.accounts[token]
	if !ok {
		return cloudrelay.Account{}, cloudrelay.ErrRejected
	}
	return cloudrelay.Account{ID: id}, nil
}

func newTestServer(verifier Verifier) *Server {
	return New(testSecret, "remote.cloudrelay.cn", verifier)
}

func TestHealthzAnswersPlainOK(t *testing.T) {
	record := httptest.NewRecorder()
	newTestServer(&fakeVerifier{}).ServeHTTP(record, httptest.NewRequest(http.MethodGet, "/healthz", nil))
	if record.Code != http.StatusOK || record.Body.String() != "ok\n" {
		t.Fatalf("healthz = %d %q", record.Code, record.Body.String())
	}
}

func TestTunnelRequiresGetAndProtocolHeader(t *testing.T) {
	handler := newTestServer(&fakeVerifier{})
	for _, test := range []struct {
		name   string
		method string
		header http.Header
		want   int
	}{
		{"wrong method", http.MethodPost, http.Header{"X-Crs-Relay-Protocol": {"1"}, "Authorization": {"Bearer good"}}, http.StatusMethodNotAllowed},
		{"no protocol", http.MethodGet, http.Header{"Authorization": {"Bearer good"}}, http.StatusBadRequest},
		{"wrong protocol", http.MethodGet, http.Header{"X-Crs-Relay-Protocol": {"2"}, "Authorization": {"Bearer good"}}, http.StatusBadRequest},
		{"no token", http.MethodGet, http.Header{"X-Crs-Relay-Protocol": {"1"}}, http.StatusUnauthorized},
		{"basic auth is not a bearer", http.MethodGet, http.Header{"X-Crs-Relay-Protocol": {"1"}, "Authorization": {"Basic abc"}}, http.StatusUnauthorized},
	} {
		t.Run(test.name, func(t *testing.T) {
			request := httptest.NewRequest(test.method, "/tunnel", nil)
			for name, values := range test.header {
				request.Header[name] = values
			}
			record := httptest.NewRecorder()
			handler.ServeHTTP(record, request)
			if record.Code != test.want {
				t.Fatalf("status = %d, want %d (%s)", record.Code, test.want, record.Body.String())
			}
		})
	}
}

func TestTunnelRejectsAnExpiredTokenWith401(t *testing.T) {
	handler := newTestServer(&fakeVerifier{})
	request := httptest.NewRequest(http.MethodGet, "/tunnel", nil)
	request.Header.Set("X-CRS-Relay-Protocol", "1")
	request.Header.Set("Authorization", "Bearer stale")
	record := httptest.NewRecorder()
	handler.ServeHTTP(record, request)
	if record.Code != http.StatusUnauthorized {
		t.Fatalf("status = %d, want 401", record.Code)
	}
	if !strings.Contains(record.Body.String(), "重新登录") {
		t.Fatalf("body = %q", record.Body.String())
	}
}

func TestTunnelReportsAnAccountAPIOutageAsBadGateway(t *testing.T) {
	handler := newTestServer(&fakeVerifier{err: errors.New("account API is down")})
	request := httptest.NewRequest(http.MethodGet, "/tunnel", nil)
	request.Header.Set("X-CRS-Relay-Protocol", "1")
	request.Header.Set("Authorization", "Bearer whatever")
	record := httptest.NewRecorder()
	handler.ServeHTTP(record, request)
	if record.Code != http.StatusBadGateway {
		t.Fatalf("status = %d, want 502", record.Code)
	}
	if strings.Contains(record.Body.String(), "account API") {
		t.Fatalf("the body leaked the upstream error: %q", record.Body.String())
	}
}

func TestTunnelThrottlesRepeatedAttempts(t *testing.T) {
	handler := newTestServer(&fakeVerifier{})
	for attempt := 1; attempt <= 20; attempt++ {
		request := httptest.NewRequest(http.MethodGet, "/tunnel", nil)
		request.Header.Set("X-CRS-Relay-Protocol", "1")
		request.Header.Set("Authorization", "Bearer good")
		record := httptest.NewRecorder()
		handler.ServeHTTP(record, request)
		if record.Code == http.StatusTooManyRequests {
			t.Fatalf("attempt %d was throttled inside the allowance", attempt)
		}
	}
	request := httptest.NewRequest(http.MethodGet, "/tunnel", nil)
	request.Header.Set("X-CRS-Relay-Protocol", "1")
	request.Header.Set("Authorization", "Bearer good")
	record := httptest.NewRecorder()
	handler.ServeHTTP(record, request)
	if record.Code != http.StatusTooManyRequests {
		t.Fatalf("status = %d, want 429", record.Code)
	}
}

func TestTunnelHandshakesAreCappedGlobally(t *testing.T) {
	// The per-address allowance is keyed on an address a caller can forge behind
	// a trusted proxy; the process-wide ceiling is what still bounds the rate.
	handler := newTestServer(&fakeVerifier{})
	now := time.Now()
	handler.now = func() time.Time { return now }
	for attempt := 0; attempt < maxHandshakesPerMinute; attempt++ {
		handler.handshakes.allow("global", now)
	}
	request := httptest.NewRequest(http.MethodGet, "/tunnel", nil)
	request.Header.Set("X-CRS-Relay-Protocol", "1")
	request.Header.Set("Authorization", "Bearer good")
	record := httptest.NewRecorder()
	handler.ServeHTTP(record, request)
	if record.Code != http.StatusTooManyRequests {
		t.Fatalf("status = %d, want 429", record.Code)
	}
}

func TestTunnelRefusesWhenFull(t *testing.T) {
	handler := newTestServer(&fakeVerifier{})
	// The capacity is the atomic reservation, not the registry count: a live
	// tunnel already holds its reservation, and only the reservation closes the
	// check-then-act window a simultaneous burst used to slip through.
	handler.tunnels.Store(maxTunnels)
	request := httptest.NewRequest(http.MethodGet, "/tunnel", nil)
	request.Header.Set("X-CRS-Relay-Protocol", "1")
	request.Header.Set("Authorization", "Bearer good")
	record := httptest.NewRecorder()
	handler.ServeHTTP(record, request)
	if record.Code != http.StatusServiceUnavailable {
		t.Fatalf("status = %d, want 503", record.Code)
	}
	if got := handler.tunnels.Load(); got != maxTunnels {
		t.Fatalf("reservations = %d, want %d: a refused attempt kept its reservation", got, maxTunnels)
	}
}

func TestAFailedHandshakeReturnsItsTunnelReservation(t *testing.T) {
	handler := newTestServer(&fakeVerifier{err: errors.New("account API is down")})
	request := httptest.NewRequest(http.MethodGet, "/tunnel", nil)
	request.Header.Set("X-CRS-Relay-Protocol", "1")
	request.Header.Set("Authorization", "Bearer good")
	record := httptest.NewRecorder()
	handler.ServeHTTP(record, request)
	if record.Code != http.StatusBadGateway {
		t.Fatalf("status = %d, want 502", record.Code)
	}
	// A refused handshake that kept its reservation would shrink the relay's
	// capacity by one on every outage.
	if got := handler.tunnels.Load(); got != 0 {
		t.Fatalf("reservations = %d, want 0 after the handshake failed", got)
	}
}

func TestPublicRequestsToUnknownHostsAreRefused(t *testing.T) {
	handler := newTestServer(&fakeVerifier{})
	for _, host := range []string{
		"remote.cloudrelay.cn",        // the bare domain is never an entry
		"abcdef.remote.cloudrelay.cn", // a valid label with no tunnel
		"nothex.remote.cloudrelay.cn", // not one of ours
		"abcdef.evil.example",         // a domain we did not issue
		"abcdef.remote.cloudrelay.cn.evil.example",
	} {
		request := httptest.NewRequest(http.MethodGet, "/", nil)
		request.Host = host
		record := httptest.NewRecorder()
		handler.ServeHTTP(record, request)
		if record.Code != http.StatusNotFound {
			t.Fatalf("%s: status = %d, want 404", host, record.Code)
		}
		if strings.Contains(record.Body.String(), host) {
			t.Fatalf("%s: the body echoed the host: %q", host, record.Body.String())
		}
	}
}

func TestPublicRequestsToAKnownHostWithoutATunnelAreBadGateway(t *testing.T) {
	handler := newTestServer(&fakeVerifier{})
	host := HostFor(testSecret, "42", "remote.cloudrelay.cn")
	request := httptest.NewRequest(http.MethodGet, "/", nil)
	request.Host = host
	record := httptest.NewRecorder()
	handler.ServeHTTP(record, request)
	if record.Code != http.StatusBadGateway {
		t.Fatalf("status = %d, want 502", record.Code)
	}
}

func TestResponsesAreNeverCached(t *testing.T) {
	handler := newTestServer(&fakeVerifier{})
	request := httptest.NewRequest(http.MethodGet, "/", nil)
	request.Host = "abcdef.remote.cloudrelay.cn"
	record := httptest.NewRecorder()
	handler.ServeHTTP(record, request)
	if record.Header().Get("Cache-Control") != "no-store" {
		t.Fatalf("Cache-Control = %q", record.Header().Get("Cache-Control"))
	}
}

func TestHostServable(t *testing.T) {
	server := newTestServer(&fakeVerifier{})
	cases := map[string]bool{
		"0123456789abcdef.remote.cloudrelay.cn":              true,
		"0123456789abcdef.REMOTE.cloudrelay.cn":              true,
		"0123456789abcdef.remote.cloudrelay.cn.":             false,
		"remote.cloudrelay.cn":                               false,
		"a.b.remote.cloudrelay.cn":                           false,
		"0123456789abcdef.remote.cloudrelay.cn.evil.example": false,
	}
	for host, want := range cases {
		if got := server.hostServable(host); got != want {
			t.Fatalf("hostServable(%q) = %v, want %v", host, got, want)
		}
	}
}

func TestBearerToken(t *testing.T) {
	cases := map[string]string{
		"Bearer abc":     "abc",
		"bearer abc":     "abc",
		"Bearer   abc  ": "abc",
		"Basic abc":      "",
		"Bearer":         "",
		"":               "",
	}
	for header, want := range cases {
		request := httptest.NewRequest(http.MethodGet, "/tunnel", nil)
		if header != "" {
			request.Header.Set("Authorization", header)
		}
		if got := bearerToken(request); got != want {
			t.Fatalf("bearerToken(%q) = %q, want %q", header, got, want)
		}
	}
}

func TestClientIPTakesTheLastForwardedAddress(t *testing.T) {
	// Caddy appends the peer it saw, so the last entry is the only one a client
	// cannot forge. A spoofed first entry must be ignored.
	request := httptest.NewRequest(http.MethodGet, "/tunnel", nil)
	request.RemoteAddr = "127.0.0.1:5000"
	request.Header.Set("X-Forwarded-For", "1.2.3.4, 203.0.113.7")
	if got := clientIP(request); got != "203.0.113.7" {
		t.Fatalf("clientIP = %q, want 203.0.113.7", got)
	}
}

func TestClientIPIgnoresForwardingFromAStranger(t *testing.T) {
	// A public client connecting directly must not be able to pick its own
	// address; otherwise the tunnel rate limit is trivially bypassed.
	request := httptest.NewRequest(http.MethodGet, "/tunnel", nil)
	request.RemoteAddr = "203.0.113.9:5000"
	request.Header.Set("X-Forwarded-For", "1.2.3.4")
	if got := clientIP(request); got != "203.0.113.9" {
		t.Fatalf("clientIP = %q, want the socket peer", got)
	}
}

func TestClientIPFallsBackToThePeer(t *testing.T) {
	request := httptest.NewRequest(http.MethodGet, "/tunnel", nil)
	request.RemoteAddr = "198.51.100.4:1234"
	if got := clientIP(request); got != "198.51.100.4" {
		t.Fatalf("clientIP = %q", got)
	}
	request.RemoteAddr = "not-an-address"
	if got := clientIP(request); got != "not-an-address" {
		t.Fatalf("clientIP = %q", got)
	}
}

func TestUpgradeHandshakeIsBounded(t *testing.T) {
	server := newTestServer(&fakeVerifier{})
	if server.upgrader.HandshakeTimeout != handshakeTimeout {
		t.Fatalf("handshake timeout = %v", server.upgrader.HandshakeTimeout)
	}
	if server.upgrader.HandshakeTimeout <= 0 || server.upgrader.HandshakeTimeout > 30*time.Second {
		t.Fatal("the handshake deadline is not bounded")
	}
}
