package externalapi

import (
	"encoding/json"
	"strings"
)

// Structured provider errors sometimes travel in a successful HTTP exchange.
// Preserve the actual status in observations and classify only explicit error codes for replay.
func providerEnvelopeFailure(root map[string]json.RawMessage, event string) (int, bool) {
	code := root["error"]
	if nested := rawObject(root["response"]); nested != nil {
		if len(code) == 0 || string(code) == "null" {
			code = nested["error"]
		}
		if rawString(nested["status"]) == "failed" || rawString(nested["status"]) == "cancelled" {
			event = "response.failed"
		}
	}
	if event == "" {
		event = rawString(root["type"])
	}
	if (len(code) == 0 || string(code) == "null") && event != "error" && event != "response.failed" && event != "response.cancelled" && rawString(root["status"]) != "failed" && rawString(root["status"]) != "cancelled" {
		return 0, false
	}
	obj := rawObject(code)
	for _, field := range []string{"status", "status_code", "code"} {
		var status int
		if json.Unmarshal(obj[field], &status) == nil && status >= 400 && status < 600 {
			return status, true
		}
	}
	for _, field := range []string{"code", "type", "status"} {
		switch strings.ToLower(rawString(obj[field])) {
		case "rate_limit_exceeded", "rate_limit_error", "resource_exhausted":
			return 429, true
		case "server_error", "api_error", "internal_server_error", "internal":
			return 500, true
		case "overloaded_error", "service_unavailable", "unavailable":
			return 503, true
		case "invalid_api_key", "authentication_error", "unauthenticated":
			return 401, true
		case "permission_error", "permission_denied":
			return 403, true
		case "insufficient_quota", "billing_error":
			return 402, true
		case "invalid_request_error", "invalid_argument":
			return 400, true
		case "not_found", "not_found_error", "model_not_found":
			return 404, true
		}
	}
	return 0, true
}

func (r *callResult) failEnvelope(status int) {
	r.code = "upstream_error"
	if status > 0 {
		r.code = statusCode(status)
		r.status = status
	}
	r.outcome.FailureStatus = status
}
