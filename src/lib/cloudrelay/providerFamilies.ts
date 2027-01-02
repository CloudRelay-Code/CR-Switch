import { parse as parseToml } from "smol-toml";
import type { AppId } from "@/lib/api/types";
import { normalizeModelsDevModelId } from "@/lib/modelsDev";
import { isPlainObject } from "@/lib/requestOverrides";
import type { Provider } from "@/types";
import { extractCodexModelName } from "@/utils/codexConfigUtils";

export type ProviderFamily =
  | "Claude"
  | "GPT"
  | "Gemini"
  | "Grok"
  | "Kimi"
  | "DeepSeek"
  | "Hermes"
  | "MiniMax"
  | "GLM";

// 客户端偏好与 CloudRelay 的单系列平台。Hermes 必须有模型 ID 才能确认。
const families: [AppId, ProviderFamily, string?][] = [
  ["claude", "Claude", "anthropic"],
  ["claude-desktop", "Claude", "anthropic"],
  ["codex", "GPT", "openai"],
  ["gemini", "Gemini", "gemini"],
  ["grokbuild", "Grok", "grok"],
  ["kimi", "Kimi", "kimi"],
  ["dsh", "DeepSeek", "deepseek"],
  ["hermes", "Hermes"],
  ["mcode", "MiniMax", "minimax"],
  ["zcode", "GLM", "zhipu"],
];

export function preferredFamily(appId: AppId): ProviderFamily | undefined {
  return families.find(([app]) => app === appId)?.[1];
}

export function platformFamily(
  platform?: string | null,
): ProviderFamily | undefined {
  if (!platform) return undefined;
  return families.find(([, , key]) => key === platform)?.[1];
}

// Nous 也托管其他系列。只接受具体的 Hermes 型号，不按客户端名或平台归组。
const hermesModels = new Set([
  "hermes-4.3-36b",
  "hermes-4-405b",
  "hermes-4-70b",
  "hermes-4-14b",
  "hermes-4-70b-fp8",
  "hermes-4-14b-gguf",
  "hermes-3-llama-3.1-405b",
  "hermes-3-llama-3.1-70b",
  "hermes-3-llama-3.1-8b",
  "hermes-3-llama-3.2-3b",
  "hermes-2-pro-llama-3-8b",
  "hermes-2-pro-mistral-7b",
  "nous-hermes-2-yi-34b",
  "nous-hermes-2-mixtral-8x7b-dpo",
  "nous-hermes-2-mixtral-8x7b-sft",
]);

const modelPatterns: [ProviderFamily, RegExp][] = [
  ["Claude", /^claude-(?:\d|(?:opus|sonnet|haiku|fable|instant)-\d)/],
  ["GPT", /^(?:(?:openai-)?gpt-(?:\d|oss\b)|o[134](?:-|$))/],
  ["Gemini", /^gemini-(?:\d|pro\b|flash\b)/],
  ["Grok", /^grok-(?:\d|code-|beta\b|vision-)/],
  ["Kimi", /^kimi-(?:k\d|for-coding\b|latest\b|thinking-|dev-)/],
  ["DeepSeek", /^deepseek-(?:[vr]\d|(?:chat|reasoner|coder|flash|pro)\b)/],
  ["MiniMax", /^minimax-(?:m?\d|text-\d|vl-\d)/],
  ["GLM", /^glm-?\d/],
];

export function modelFamily(modelId: unknown): ProviderFamily | undefined {
  if (typeof modelId !== "string" || modelId.includes("://")) return undefined;
  const id = normalizeModelsDevModelId(modelId);
  if (!/^[a-z0-9._-]+$/.test(id)) return undefined;
  if (hermesModels.has(id)) {
    return /^(?:(?:nousresearch|nous-research|nous)\/)?[^/]+$/i.test(
      modelId.trim(),
    )
      ? "Hermes"
      : undefined;
  }
  // Bedrock 和部分聚合平台在 Claude ID 前加了平台标记。
  const normalized = id.replace(
    /^(?:(?:(?:global|us|eu|apac)\.)?anthropic[.-]|gemini-)(?=claude-)/,
    "",
  );
  return modelPatterns.find(([, pattern]) => pattern.test(normalized))?.[0];
}

// 表单的 parseGrokBuildConfig 会补默认模型。这里仅取选中配置的上游 ID。
function grokModel(config: unknown): unknown {
  if (typeof config !== "string" || !config.trim()) return undefined;
  try {
    const { models, model } = parseToml(config);
    if (typeof model === "string") return model;
    const profile = isPlainObject(models) ? models.default : undefined;
    if (typeof profile !== "string" || !isPlainObject(model)) return undefined;
    const selected = model[profile];
    return isPlainObject(selected) ? selected.model : undefined;
  } catch {
    return undefined;
  }
}

// 可选的模型字段可以留空，但目录里已经列出的每一项都需要可确认的 ID。
const missingId = Symbol("missing model ID");
function listedId(id: unknown) {
  return typeof id === "string" && id.trim() ? id : missingId;
}

function catalogIds(rows: unknown, field: "id" | "model") {
  if (!Array.isArray(rows)) return [];
  return rows.map((row) => listedId(row?.[field]));
}

function configuredModels(provider: Provider, appId: AppId): unknown[] {
  const { config, env, gateway, model, models, modelCatalog } =
    provider.settingsConfig ?? {};
  const { meta } = provider;
  const list = Array.isArray(models) ? models : [];
  const keyed = isPlainObject(models) ? models : {};
  switch (appId) {
    case "claude":
    case "claude-desktop":
      return [
        env?.ANTHROPIC_MODEL,
        env?.ANTHROPIC_DEFAULT_OPUS_MODEL,
        env?.ANTHROPIC_DEFAULT_SONNET_MODEL,
        env?.ANTHROPIC_DEFAULT_HAIKU_MODEL,
        env?.ANTHROPIC_DEFAULT_FABLE_MODEL,
        env?.ANTHROPIC_SMALL_FAST_MODEL,
        env?.CLAUDE_CODE_SUBAGENT_MODEL,
        ...catalogIds(meta?.stackModels, "model"),
        ...catalogIds(
          Object.values(meta?.claudeDesktopModelRoutes ?? {}),
          "model",
        ),
      ];
    case "codex":
      return [
        extractCodexModelName(config),
        ...catalogIds(modelCatalog?.models, "model"),
      ];
    case "grokbuild":
      return [grokModel(config)];
    case "gemini":
    case "agy":
      return [
        env?.GEMINI_MODEL,
        config?.model?.name,
        gateway?.defaultModel,
        ...(Array.isArray(gateway?.models) ? gateway.models.map(listedId) : []),
      ];
    case "kimi":
      // Kimi 的键是本地别名，真正的 ID 在值里。
      return catalogIds(Object.values(keyed), "model");
    case "opencode":
      return Object.entries(keyed).map(([id, entry]) =>
        listedId(isPlainObject(entry) ? (entry.modelID ?? entry.id ?? id) : id),
      );
    case "dsh":
    case "mcode":
    case "zcode":
      return Object.keys(keyed).map(listedId);
    case "hermes":
      return [
        isPlainObject(model) ? model.default : model,
        ...Object.keys(keyed).map(listedId),
        ...catalogIds(models, "id"),
      ];
    case "openclaw":
    case "pi":
    case "omp":
    case "workbuddy":
      return catalogIds(models, "id");
    case "copilot":
      return list.length
        ? list.map((entry) =>
            listedId(entry?.wireModel ?? entry?.modelId ?? entry?.id),
          )
        : [
            env?.COPILOT_PROVIDER_WIRE_MODEL ??
              env?.COPILOT_PROVIDER_MODEL_ID ??
              env?.COPILOT_MODEL,
          ];
    case "codebuddy":
      // CodeBuddy 的本地卡片直接用 models.json 的模型 ID 作供应商 ID。
      return meta?.cloudrelay || provider.category === "official"
        ? []
        : [provider.id];
    case "cursor":
      return [model];
    default:
      return [];
  }
}

export function providerFamily(
  provider: Provider,
  appId: AppId,
): ProviderFamily | undefined {
  const { meta } = provider;
  const relay = meta?.cloudrelay;
  let family: ProviderFamily | undefined;
  // nativeModel 可能只是目录的第一项。只要存在未知或跨系列的 ID 就不归组。
  for (const id of [relay?.nativeModel, ...configuredModels(provider, appId)]) {
    if (id == null || (typeof id === "string" && !id.trim())) continue;
    const next = modelFamily(id);
    if (!next || (family && next !== family)) return undefined;
    family = next;
  }
  if (family) return family;
  if (relay) return relay.detached ? undefined : platformFamily(relay.platform);

  const binding = meta?.authBinding;
  const account =
    meta?.providerType ??
    (binding?.source === "managed_account" ? binding.authProvider : undefined);
  if (account === "codex_oauth") return "GPT";
  if (account === "xai_oauth") return "Grok";
  if (account === "claude_official") return "Claude";
  if (account === "github_copilot") return undefined;
  if (appId === "gemini" && meta?.authKind) {
    return meta.authKind === "google_official" ? "Gemini" : undefined;
  }
  if (provider.category === "official" && appId !== "hermes") {
    return preferredFamily(appId);
  }
  return undefined;
}
