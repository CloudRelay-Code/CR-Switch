// Package cloudrelay verifies the CloudRelay account behind a tunnel request.
//
// The desktop already holds an access token for https://vpsairobot.com. The relay
// does not trust the token's shape: it asks the account API who it belongs to and
// only then derives the public hostname. A token that the account API rejects never
// reaches the tunnel table.
package cloudrelay

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"
)

// DefaultSite is the CloudRelay account site.
const DefaultSite = "https://vpsairobot.com"

// maxProfileBytes caps the account response. The profile is a small JSON object.
const maxProfileBytes = 64 << 10

// Account is what the relay needs from a verified token.
type Account struct {
	// ID is the account identifier used to derive the public hostname.
	ID string
}

// Verifier asks the account API about a bearer token.
type Verifier struct {
	site   string
	client *http.Client
}

// NewVerifier returns a verifier for the account site. An empty site uses DefaultSite.
func NewVerifier(site string) *Verifier {
	if strings.TrimSpace(site) == "" {
		site = DefaultSite
	}
	return &Verifier{
		site:   strings.TrimRight(site, "/"),
		client: &http.Client{Timeout: 10 * time.Second},
	}
}

// ErrRejected means the account API refused the token.
var ErrRejected = errors.New("the account API refused the token")

// Verify returns the account owning the token. An expired or unknown token is
// reported as ErrRejected so the caller can answer 401 without leaking which
// check failed.
func (v *Verifier) Verify(ctx context.Context, token string) (Account, error) {
	if token == "" {
		return Account{}, ErrRejected
	}
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, v.site+"/api/v1/auth/me", nil)
	if err != nil {
		return Account{}, fmt.Errorf("build profile request: %w", err)
	}
	request.Header.Set("Authorization", "Bearer "+token)
	request.Header.Set("Accept", "application/json")
	response, err := v.client.Do(request)
	if err != nil {
		return Account{}, fmt.Errorf("reach the account API: %w", err)
	}
	defer response.Body.Close()
	switch {
	case response.StatusCode == http.StatusUnauthorized, response.StatusCode == http.StatusForbidden:
		return Account{}, ErrRejected
	case response.StatusCode != http.StatusOK:
		return Account{}, fmt.Errorf("account API answered %d", response.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(response.Body, maxProfileBytes))
	if err != nil {
		return Account{}, fmt.Errorf("read the account profile: %w", err)
	}
	var profile struct {
		ID json.RawMessage `json:"id"`
	}
	if err := json.Unmarshal(body, &profile); err != nil {
		return Account{}, fmt.Errorf("decode the account profile: %w", err)
	}
	id, err := accountID(profile.ID)
	if err != nil {
		return Account{}, err
	}
	return Account{ID: id}, nil
}

// accountID normalizes the profile identifier. The account API has used both a
// JSON number and a JSON string here, so accept either and reject anything that
// is not a positive integer.
func accountID(raw json.RawMessage) (string, error) {
	text := strings.TrimSpace(string(raw))
	if text == "" || text == "null" {
		return "", errors.New("the account profile has no id")
	}
	if strings.HasPrefix(text, `"`) {
		var value string
		if err := json.Unmarshal(raw, &value); err != nil {
			return "", fmt.Errorf("decode the account id: %w", err)
		}
		text = value
	}
	digits := strings.TrimLeft(text, "0")
	if digits == "" || strings.ContainsFunc(digits, func(r rune) bool { return r < '0' || r > '9' }) {
		return "", errors.New("the account id is not a positive integer")
	}
	return digits, nil
}
