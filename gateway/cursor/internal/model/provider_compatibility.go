package model

import (
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/modelchannel"
	"strings"
)

// Native OpenAI Responses supplies a response.completed/incomplete envelope.
func AllowResponsesDone(baseURL string) bool {
	return modelchannel.URLHostForProtocol(baseURL) != "api.openai.com"
}

func schemaCompatibilityKind(baseURL, modelID string) string {
	base := strings.ToLower(strings.TrimSpace(baseURL))
	model := strings.ToLower(strings.TrimSpace(modelID))
	signal := base + " " + model
	switch {
	case !AllowResponsesDone(baseURL):
		return ""
	case strings.Contains(signal, "githubcopilot") || strings.Contains(signal, "copilot"):
		return "copilot"
	case strings.Contains(signal, "deepseek"):
		return "deepseek"
	case strings.Contains(signal, "api.x.ai") || strings.Contains(model, "grok"):
		return "xai"
	case strings.Contains(signal, "kimi") || strings.Contains(signal, "moonshot"):
		return "kimi"
	case strings.Contains(signal, "openrouter"):
		return "openrouter"
	case strings.Contains(signal, "siliconflow"):
		return "siliconflow"
	case strings.Contains(signal, "bigmodel") || strings.Contains(signal, "z.ai") || strings.Contains(signal, "zhipu") || (strings.Contains(model, "glm") && isZhipuOfficialBaseURL(base)):
		return "zhipu"
	case strings.Contains(signal, "dashscope") || strings.Contains(signal, "qwen") || strings.Contains(signal, "aliyun") || strings.Contains(signal, "bailian"):
		return "qwen"
	case strings.Contains(signal, "xiaomimimo") || strings.Contains(signal, "mimo"):
		return "mimo"
	case strings.Contains(signal, "minimax"):
		return "minimax"
	case strings.Contains(signal, "stepfun") || strings.Contains(signal, "step-"):
		return "stepfun"
	}
	return ""
}

func isZhipuOfficialBaseURL(base string) bool {
	switch {
	case strings.Contains(base, "bigmodel.cn"),
		strings.Contains(base, "bigmodel.com"),
		strings.Contains(base, "z.ai"),
		strings.Contains(base, "zhipuai.ai"),
		strings.Contains(base, "open.bigmodel"),
		strings.Contains(base, "api.z.ai"):
		return true
	}
	return false
}
