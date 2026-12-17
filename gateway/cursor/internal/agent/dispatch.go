// Package agent implements the process-scoped desktop bridge. No routes in this
// package are registered with the public gateway.
package agent

import "strings"

type action uint8

const (
	tunnel action = iota
	official
	catalog
	inference
	classic
	appendRPC
	reject
)

func apiHost(host string) bool { return host == "api2.cursor.sh" || host == "api2direct.cursor.sh" }

// Only known non-inference services on a shared API origin can go upstream.
// An unrecognized model RPC must never consume the user's official quota.
func classify(host, method, path string) action {
	if !apiHost(host) {
		return tunnel
	}
	if method == "GET" {
		switch path {
		case "/auth/use-mc-auth-sot", "/auth/poll", "/auth/full_stripe_profile", "/auth/stripe_profile", "/auth/has_valid_payment_method":
			return official
		}
	}
	if method != "POST" {
		return reject
	}
	svc, name, ok := strings.Cut(strings.TrimPrefix(path, "/"), "/")
	if !ok || name == "" || strings.Contains(name, "/") {
		return reject
	}
	switch svc {
	case "aiserver.v1.AiService":
		switch name {
		case "AvailableModels", "GetUsableModels", "GetDefaultModel":
			return catalog
		case "GetServerConfig", "ServerTime", "HealthCheck", "PrivacyCheck", "GetUserInfo",
			"CheckFeatureStatus", "CheckFeaturesStatus", "CheckFeatureStatusUnauthenticated",
			"CheckNumberConfig", "CheckNumberConfigUnauthenticated", "CheckNumberConfigs", "GetUserInstructions",
			"CppConfig", "StreamCpp", "CppEditHistoryStatus", "CppAppend", "CppEditHistoryAppend",
			"StreamNextCursorPrediction", "GetCppEditClassification", "RefreshTabContext":
			return official
		}
	case "aiserver.v1.InferenceService":
		switch name {
		case "RunInference", "RunInferenceSSE", "RunInferencePoll", "Stream":
			return inference
		}
	case "agent.v1.AgentService":
		switch name {
		case "Run", "RunSSE", "RunPoll":
			return classic
		}
	case "aiserver.v1.BidiService":
		if name == "BidiAppend" {
			return appendRPC
		}
	case "aiserver.v1.AuthService", "aiserver.v1.DashboardService", "aiserver.v1.ServerConfigService", "aiserver.v1.HealthService":
		return official
	case "aiserver.v1.AnalyticsService":
		if name == "GetFirstWindowStatsigDecision" {
			return official
		}
	}
	return reject
}
