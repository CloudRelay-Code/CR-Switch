package configprofile

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"net/url"
	"sort"
	"strings"
	"unicode/utf8"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/routing"
)

const (
	schemaVersion = 1
	MaxJSONBytes  = 1 << 20
)

type Summary struct {
	ID              string   `json:"id"`
	Name            string   `json:"name"`
	Description     string   `json:"description,omitempty"`
	Domains         []string `json:"domains"`
	CreatedAtUnixMS int64    `json:"createdAtUnixMs"`
	UpdatedAtUnixMS int64    `json:"updatedAtUnixMs"`
}
type storedProfile struct {
	SchemaVersion int             `json:"schemaVersion"`
	Summary       Summary         `json:"summary"`
	Payload       json.RawMessage `json:"payload"`
}
type ModelPricing struct {
	Input      *float64 `json:"input,omitempty"`
	Output     *float64 `json:"output,omitempty"`
	CacheRead  *float64 `json:"cacheRead,omitempty"`
	CacheWrite *float64 `json:"cacheWrite,omitempty"`
	Currency   string   `json:"currency,omitempty"`
	Known      bool     `json:"known"`
	Source     string   `json:"source,omitempty"`
}
type modelAdapter struct {
	ID                      string        `json:"id,omitempty"`
	DisplayName             string        `json:"displayName"`
	GroupName               string        `json:"groupName,omitempty"`
	Type                    string        `json:"type"`
	SupplierID              string        `json:"supplierID,omitempty"`
	ProtocolMode            string        `json:"protocolMode,omitempty"`
	BaseURL                 string        `json:"baseURL"`
	ModelID                 string        `json:"modelID"`
	ReasoningEffort         string        `json:"reasoningEffort"`
	OpenAIEndpoint          string        `json:"openAIEndpoint"`
	ContextWindowTokens     int           `json:"contextWindowTokens"`
	MaxCompletionTokens     int           `json:"maxCompletionTokens"`
	AnthropicMaxTokens      int           `json:"anthropicMaxTokens"`
	AnthropicThinkingEffort string        `json:"anthropicThinkingEffort,omitempty"`
	ThinkingBudgetTokens    int           `json:"thinkingBudgetTokens"`
	FastMode                bool          `json:"fastMode,omitempty"`
	OpenAIServiceTier       string        `json:"openAIServiceTier,omitempty"`
	CustomHeadersEnabled    bool          `json:"customHeadersEnabled"`
	Pricing                 *ModelPricing `json:"pricing,omitempty"`
}

func sanitizeAdapters(adapters []modelAdapter) []map[string]any {
	items := make([]map[string]any, 0, len(adapters))
	for _, adapter := range adapters {
		items = append(items, map[string]any{
			"id":                      adapter.ID,
			"displayName":             adapter.DisplayName,
			"groupName":               adapter.GroupName,
			"type":                    adapter.Type,
			"supplierID":              adapter.SupplierID,
			"protocolMode":            adapter.ProtocolMode,
			"baseURL":                 adapter.BaseURL,
			"modelID":                 adapter.ModelID,
			"reasoningEffort":         adapter.ReasoningEffort,
			"openAIEndpoint":          adapter.OpenAIEndpoint,
			"contextWindowTokens":     adapter.ContextWindowTokens,
			"maxCompletionTokens":     adapter.MaxCompletionTokens,
			"anthropicMaxTokens":      adapter.AnthropicMaxTokens,
			"anthropicThinkingEffort": adapter.AnthropicThinkingEffort,
			"thinkingBudgetTokens":    adapter.ThinkingBudgetTokens,
			"fastMode":                adapter.FastMode,
			"openAIServiceTier":       adapter.OpenAIServiceTier,
			"customHeadersEnabled":    adapter.CustomHeadersEnabled,
			"pricing":                 adapter.Pricing,
		})
	}
	return items
}
func adapterPatchFieldDiffs(adapter *modelAdapter, patch map[string]any) []string {
	var fields []string
	stringDiffers := func(key string, current string) bool {
		value, ok := patch[key].(string)
		return ok && value != "" && value != current
	}
	intDiffers := func(key string, current int) bool {
		value, ok := patch[key].(float64)
		return ok && int(value) != current
	}
	boolDiffers := func(key string, current bool) bool {
		value, ok := patch[key].(bool)
		return ok && value != current
	}
	if stringDiffers("displayName", adapter.DisplayName) {
		fields = append(fields, "displayName")
	}
	if value, ok := patch["groupName"].(string); ok && value != adapter.GroupName {
		fields = append(fields, "groupName")
	}
	if stringDiffers("type", adapter.Type) {
		fields = append(fields, "type")
	}
	if value, ok := patch["supplierID"].(string); ok && value != adapter.SupplierID {
		fields = append(fields, "supplierID")
	}
	if stringDiffers("protocolMode", adapter.ProtocolMode) {
		fields = append(fields, "protocolMode")
	}
	if stringDiffers("baseURL", adapter.BaseURL) {
		fields = append(fields, "baseURL")
	}
	if stringDiffers("modelID", adapter.ModelID) {
		fields = append(fields, "modelID")
	}
	if stringDiffers("reasoningEffort", adapter.ReasoningEffort) {
		fields = append(fields, "reasoningEffort")
	}
	if stringDiffers("openAIEndpoint", adapter.OpenAIEndpoint) {
		fields = append(fields, "openAIEndpoint")
	}
	if value, ok := patch["openAIServiceTier"].(string); ok && value != adapter.OpenAIServiceTier {
		fields = append(fields, "openAIServiceTier")
	}
	if stringDiffers("anthropicThinkingEffort", adapter.AnthropicThinkingEffort) {
		fields = append(fields, "anthropicThinkingEffort")
	}
	if intDiffers("contextWindowTokens", adapter.ContextWindowTokens) {
		fields = append(fields, "contextWindowTokens")
	}
	if intDiffers("maxCompletionTokens", adapter.MaxCompletionTokens) {
		fields = append(fields, "maxCompletionTokens")
	}
	if intDiffers("anthropicMaxTokens", adapter.AnthropicMaxTokens) {
		fields = append(fields, "anthropicMaxTokens")
	}
	if intDiffers("thinkingBudgetTokens", adapter.ThinkingBudgetTokens) {
		fields = append(fields, "thinkingBudgetTokens")
	}
	if boolDiffers("fastMode", adapter.FastMode) {
		fields = append(fields, "fastMode")
	}
	if boolDiffers("customHeadersEnabled", adapter.CustomHeadersEnabled) {
		fields = append(fields, "customHeadersEnabled")
	}
	if value, ok := patch["pricing"]; ok {
		incoming, incomingErr := json.Marshal(value)
		current, currentErr := json.Marshal(adapter.Pricing)
		if (incomingErr == nil && currentErr == nil && string(incoming) != string(current)) || (adapter.Pricing == nil) != (value == nil) {
			fields = append(fields, "pricing")
		}
	}
	return fields
}
func validProfileID(id string) bool {
	id = strings.TrimSpace(id)
	if id == "" || len(id) > 128 || strings.Contains(id, "..") || strings.ContainsAny(id, `/\`) {
		return false
	}
	for _, r := range id {
		switch {
		case r >= 'A' && r <= 'Z', r >= 'a' && r <= 'z', r >= '0' && r <= '9', r == '.', r == '_', r == '-':
		default:
			return false
		}
	}
	return true
}
func containsSecret(raw []byte) bool {
	lower := strings.ToLower(string(raw))
	for _, banned := range []string{"apikey", "access_token", "refresh_token", "cookie", "authorization", "balanceaccesstoken"} {
		if strings.Contains(strings.ReplaceAll(lower, "\"", ""), banned) && strings.Contains(lower, `"`+banned) {
			return true
		}
	}
	return strings.Contains(lower, `"apiKey"`) || strings.Contains(lower, `"api_key"`) || strings.Contains(lower, `"balanceAccessToken"`)
}

type ModelPreview struct {
	AdapterID    string         `json:"adapterId"`
	ModelID      string         `json:"modelId"`
	GroupName    string         `json:"groupName,omitempty"`
	DisplayName  string         `json:"displayName,omitempty"`
	BindingState string         `json:"bindingState"`
	Fields       map[string]any `json:"fields"`
	Changes      []string       `json:"changes"`
}
type ProfileRouting struct {
	Mode   string          `json:"mode,omitempty"`
	Policy *routing.Policy `json:"policy,omitempty"`
}
type Preview struct {
	Profile        Summary         `json:"profile"`
	Models         []ModelPreview  `json:"models"`
	Routing        *ProfileRouting `json:"routing,omitempty"`
	SkippedDomains []string        `json:"skippedDomains"`
}

var keySeparators = strings.NewReplacer("_", "", "-", "", " ", "")

func normalizedKey(s string) string {
	return strings.ToLower(keySeparators.Replace(s))
}
func credentialField(key string) bool {
	switch normalizedKey(key) {
	case "key", "apikey", "apikeys", "secret", "secrets", "credential", "credentials", "credentialref",
		"accesskey", "accesskeyid", "accesssecret", "secretaccesskey", "authtoken", "accesstoken",
		"refreshtoken", "balancetoken", "balanceaccesstoken", "token", "idtoken", "cookie", "cookies",
		"auth", "authorization", "password", "privatekey", "clientsecret", "headers", "customheadersjson",
		"xapikey", "xgoogapikey", "bearer":
		return true
	}
	return false
}
func looksLikeCredential(value string) bool {
	s := strings.ToLower(strings.TrimSpace(value))
	for _, prefix := range []string{"sk-", "aiza", "ghp_", "gho_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "bearer ", "-----begin private key"} {
		if strings.HasPrefix(s, prefix) {
			return true
		}
	}
	return strings.HasPrefix(s, "eyj") && strings.Count(s, ".") == 2
}

func safeEndpoint(raw string) bool {
	if raw == "" {
		return true
	}
	u, err := url.Parse(raw)
	if err != nil || u.User != nil || u.Hostname() == "" || u.Fragment != "" || (u.Scheme != "https" && u.Scheme != "http") {
		return false
	}
	params, err := url.ParseQuery(u.RawQuery)
	if err != nil {
		return false
	}
	for k, values := range params {
		key := normalizedKey(k)
		if credentialField(k) || key == "sig" || strings.Contains(key, "signature") || strings.Contains(key, "credential") || strings.HasSuffix(key, "token") || strings.HasSuffix(key, "key") || strings.HasSuffix(key, "secret") {
			return false
		}
		for _, value := range values {
			if looksLikeCredential(value) {
				return false
			}
		}
	}
	return true
}

// Inspect every member before decoding an object into a map. Repeated or differently cased
// fields must not hide earlier credentials or endpoints from the preview checks.
func validateMembers(decoder *json.Decoder) error {
	token, err := decoder.Token()
	if err != nil {
		return errors.New("profile_invalid_envelope")
	}
	switch token {
	case json.Delim('{'):
		keys := map[string]bool{}
		for decoder.More() {
			keyToken, err := decoder.Token()
			key, ok := keyToken.(string)
			if err != nil || !ok {
				return errors.New("profile_invalid_envelope")
			}
			canonical := strings.ToLower(key)
			if credentialField(key) {
				return errors.New("profile_contains_credentials")
			}
			if keys[canonical] {
				return errors.New("profile_invalid_envelope")
			}
			keys[canonical] = true
			if strings.EqualFold(key, "baseURL") || strings.EqualFold(key, "openAIEndpoint") {
				value, err := decoder.Token()
				raw, ok := value.(string)
				if err != nil || !ok {
					return errors.New("profile_unsafe_endpoint")
				}
				if strings.EqualFold(key, "baseURL") && !safeEndpoint(raw) {
					return errors.New("profile_unsafe_endpoint")
				}
				if strings.EqualFold(key, "openAIEndpoint") && raw != "" && raw != "/v1/responses" && raw != "/v1/chat/completions" && !safeEndpoint(raw) {
					return errors.New("profile_unsafe_endpoint")
				}
				continue
			}
			if err := validateMembers(decoder); err != nil {
				return err
			}
		}
		_, err = decoder.Token()
	case json.Delim('['):
		for decoder.More() {
			if err := validateMembers(decoder); err != nil {
				return err
			}
		}
		_, err = decoder.Token()
	default:
		if value, ok := token.(string); ok && looksLikeCredential(value) {
			return errors.New("profile_contains_credentials")
		}
	}
	if err != nil {
		return errors.New("profile_invalid_envelope")
	}
	return nil
}

func shortLabel(s string, limit int) bool {
	return utf8.ValidString(s) && utf8.RuneCountInString(s) <= limit && !strings.ContainsAny(s, "\x00\r\n")
}

func PreviewJSON(data []byte) (Preview, error) {
	var p Preview
	if len(data) > MaxJSONBytes {
		return p, errors.New("profile_too_large")
	}
	if bytes.HasPrefix(data, []byte("SQLite format 3")) {
		return p, errors.New("profile_database_archive")
	}
	var root map[string]any
	if json.Unmarshal(data, &root) != nil || root == nil {
		return p, errors.New("profile_invalid_envelope")
	}
	for k := range root {
		switch normalizedKey(k) {
		case "database", "tables", "providers", "settings", "sqlite", "databasedump":
			return p, errors.New("profile_database_archive")
		case "accountrecovery", "accountbackup", "accounttokens", "accounts", "sessions", "auth", "credentials", "vault":
			return p, errors.New("profile_account_archive")
		}
	}
	var profile storedProfile
	if json.Unmarshal(data, &profile) != nil {
		return p, errors.New("profile_invalid_envelope")
	}
	if _, ok := root["schemaVersion"]; !ok {
		return p, errors.New("profile_invalid_envelope")
	}
	if profile.SchemaVersion != schemaVersion {
		return p, errors.New("profile_unsupported_version")
	}
	var payload struct {
		Adapters []map[string]any `json:"adapters"`
		Routing  json.RawMessage  `json:"routing"`
	}
	if obj, ok := root["payload"].(map[string]any); !ok || obj == nil || json.Unmarshal(profile.Payload, &payload) != nil {
		return p, errors.New("profile_invalid_envelope")
	}
	profile.Summary.Name = strings.TrimSpace(profile.Summary.Name)
	if profile.Summary.Name == "" || !shortLabel(profile.Summary.Name, 80) || !shortLabel(profile.Summary.Description, 500) || len(profile.Summary.Domains) == 0 {
		return p, errors.New("profile_invalid_envelope")
	}
	for _, item := range payload.Adapters {
		if endpoint, ok := item["baseURL"].(string); ok && !safeEndpoint(endpoint) {
			return p, errors.New("profile_unsafe_endpoint")
		}
		if source, ok := item["source"].(string); ok && source != "" && source != "third_party" {
			return p, errors.New("profile_account_archive")
		}
	}
	if err := validateMembers(json.NewDecoder(bytes.NewReader(data))); err != nil {
		return p, err
	}
	if containsSecret(data) {
		return p, errors.New("profile_contains_credentials")
	}
	// Only effective domains affect draft identity. Retain presentation order for adapters.
	p.Profile = profile.Summary
	p.Profile.Domains = []string{}
	p.Models = []ModelPreview{}
	p.SkippedDomains = []string{}
	seen := map[string]bool{}
	for _, raw := range profile.Summary.Domains {
		domain := strings.TrimSpace(raw)
		if seen[domain] {
			continue
		}
		seen[domain] = true
		switch domain {
		case "models", "model_groups", "routing":
			p.Profile.Domains = append(p.Profile.Domains, domain)
		default:
			if !validProfileID(domain) || len(domain) > 50 {
				domain = "other"
			}
			p.SkippedDomains = append(p.SkippedDomains, domain)
		}
	}
	sort.Strings(p.Profile.Domains)
	sort.Strings(p.SkippedDomains)
	if seen["models"] || seen["model_groups"] {
		counts := map[string]int{}
		for _, row := range payload.Adapters {
			if id, ok := row["id"].(string); ok {
				counts[strings.TrimSpace(id)]++
			}
		}
		for _, row := range payload.Adapters {
			raw, _ := json.Marshal(row)
			var adapter modelAdapter
			if json.Unmarshal(raw, &adapter) != nil || !shortLabel(adapter.ID, 256) || !shortLabel(adapter.DisplayName, 256) || !shortLabel(adapter.ModelID, 512) || !shortLabel(adapter.GroupName, 256) {
				return Preview{}, errors.New("profile_invalid_envelope")
			}
			fields := sanitizeAdapters([]modelAdapter{adapter})[0]
			for k := range fields {
				if _, ok := row[k]; !ok {
					delete(fields, k)
				}
			}
			id := strings.TrimSpace(adapter.ID)
			modelID := strings.TrimSpace(adapter.ModelID)
			for k, normalized := range map[string]string{"id": id, "modelID": modelID, "groupName": strings.TrimSpace(adapter.GroupName)} {
				if _, exists := fields[k]; exists {
					fields[k] = normalized
				}
			}
			state := "missing"
			if id == "" || modelID == "" {
				state = "invalid"
			} else if counts[id] > 1 {
				state = "ambiguous"
			}
			p.Models = append(p.Models, ModelPreview{AdapterID: id, ModelID: modelID, GroupName: strings.TrimSpace(adapter.GroupName), DisplayName: adapter.DisplayName, Fields: fields, BindingState: state, Changes: adapterPatchFieldDiffs(&modelAdapter{}, row)})
		}
	}
	if seen["routing"] && len(payload.Routing) > 0 && string(payload.Routing) != "null" {
		var local ProfileRouting
		if json.Unmarshal(payload.Routing, &local) != nil {
			return Preview{}, errors.New("profile_invalid_policy")
		}
		local.Mode = strings.ToLower(strings.TrimSpace(local.Mode))
		if local.Mode != "" && local.Mode != "local" && local.Mode != "upstream" {
			return Preview{}, errors.New("profile_invalid_policy")
		}
		if local.Policy != nil {
			policy, err := routing.NormalizePolicy(*local.Policy)
			if err != nil {
				return Preview{}, errors.New("profile_invalid_policy")
			}
			local.Policy = &policy
		}
		if local.Mode != "" || local.Policy != nil {
			p.Routing = &local
		}
	}
	if !validProfileID(p.Profile.ID) || p.Profile.ID == "." {
		p.Profile.ID = ""
		safe, _ := json.Marshal(struct {
			Name    string
			Models  []ModelPreview
			Routing *ProfileRouting
		}{p.Profile.Name, p.Models, p.Routing})
		digest := sha256.Sum256(safe)
		p.Profile.ID = "profile-" + hex.EncodeToString(digest[:12])
	}
	return p, nil
}
