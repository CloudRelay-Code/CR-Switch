// Package agent implements the process-scoped desktop bridge. No routes in this
// package are registered with the public gateway.
package agent

import (
	"slices"
	"strings"
)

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

// The 3.35.4 editor also declares dedicated regional Agent endpoints.
// Never issue a wildcard leaf or relay an unknown Agent origin to a provider.
var desktopHosts = []string{
	"api2.cursor.sh", "api2direct.cursor.sh",
	"agent.api5.cursor.sh", "agentn.api5.cursor.sh", "agent-gcpp-uswest.api5.cursor.sh",
	"agentn-gcpp-uswest.api5.cursor.sh", "agentn-gcpp-eucentral.api5.cursor.sh", "agentn-gcpp-apsoutheast.api5.cursor.sh",
}

func apiHost(host string) bool { return slices.Contains(desktopHosts, host) }
func dedicated(host string) bool {
	return host == "api5.cursor.sh" || strings.HasSuffix(host, ".api5.cursor.sh")
}

// Only known non-inference services on a shared API origin can go upstream.
// An unrecognized model RPC must never consume the user's official quota.
func classify(host, method, path string) action {
	if !apiHost(host) {
		if dedicated(host) {
			return reject
		}
		return tunnel
	}
	a := route(method, path)
	if a == official && dedicated(host) {
		return reject
	}
	return a
}

func route(method, path string) action {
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
