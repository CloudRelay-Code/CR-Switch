import { describe, expect, it } from "vitest";
import type { AppId } from "@/lib/api/types";
import {
  modelFamily,
  platformFamily,
  preferredFamily,
  providerFamily,
  type ProviderFamily,
} from "@/lib/cloudrelay/providerFamilies";
import type { Provider } from "@/types";

function card(patch: Partial<Provider> = {}): Provider {
  return { id: "fixture", name: "Fixture", settingsConfig: {}, ...patch };
}

const mappings: [AppId, string, ProviderFamily][] = [
  ["claude", "anthropic", "Claude"],
  ["claude-desktop", "anthropic", "Claude"],
  ["codex", "openai", "GPT"],
  ["gemini", "gemini", "Gemini"],
  ["grokbuild", "grok", "Grok"],
  ["kimi", "kimi", "Kimi"],
  ["dsh", "deepseek", "DeepSeek"],
  ["mcode", "minimax", "MiniMax"],
  ["zcode", "zhipu", "GLM"],
];

describe("provider family preferences and fallbacks", () => {
  it.each(mappings)("maps %s and managed %s to %s", (app, platform, family) => {
    expect(preferredFamily(app)).toBe(family);
    expect(platformFamily(platform)).toBe(family);
    const managed = card({ meta: { cloudrelay: { platform } } });
    expect(providerFamily(managed, "hermes")).toBe(family);
    expect(providerFamily(card({ category: "official" }), app)).toBe(family);
    expect(providerFamily(card(), app)).toBeUndefined();
  });

  it("keeps unknown and multi-family sources unclassified", () => {
    expect(preferredFamily("hermes")).toBe("Hermes");
    expect(preferredFamily("opencode")).toBeUndefined();
    expect(preferredFamily("constructor" as AppId)).toBeUndefined();
    for (const platform of [
      null,
      undefined,
      "constructor",
      "composite",
      "antigravity",
      "hermes",
      "nous",
    ]) {
      expect(platformFamily(platform)).toBeUndefined();
    }
    const detached = card({
      meta: { cloudrelay: { platform: "openai", detached: true } },
    });
    expect(providerFamily(detached, "codex")).toBeUndefined();
    expect(
      providerFamily(card({ category: "cn_official" }), "claude"),
    ).toBeUndefined();
  });

  it("recognizes explicit account identities independently of the client", () => {
    const xai = card({ meta: { providerType: "xai_oauth" } });
    const codex = card({
      meta: {
        authBinding: { source: "managed_account", authProvider: "codex_oauth" },
      },
    });
    const google = card({ meta: { authKind: "google_official" } });
    expect(providerFamily(xai, "codex")).toBe("Grok");
    expect(providerFamily(codex, "claude")).toBe("GPT");
    expect(providerFamily(google, "gemini")).toBe("Gemini");
  });
});

describe("explicit model evidence", () => {
  it.each([
    ["global.anthropic.claude-haiku-4-5-20251001-v1:0", "Claude"],
    ["openai/gpt-5.4-mini", "GPT"],
    ["o4-mini", "GPT"],
    ["google/gemini-3.8-flash", "Gemini"],
    ["x-ai/grok-4.7", "Grok"],
    ["moonshotai/Kimi-K3[1m]", "Kimi"],
    ["deepseek-ai/DeepSeek-V4-Flash", "DeepSeek"],
    [" NousResearch/Hermes-4-405B:free ", "Hermes"],
    ["nousresearch/hermes-3-llama-3.1-405b", "Hermes"],
    ["nous/hermes-4.3-36b", "Hermes"],
    ["MiniMaxAI/MiniMax-M3.1-Flash[1M]", "MiniMax"],
    ["zai-org/GLM-5.3:baseten", "GLM"],
  ])("prefers %s over a platform hint", (nativeModel, family) => {
    expect(modelFamily(nativeModel)).toBe(family);
    const platform = family === "GPT" ? "anthropic" : "openai";
    const managed = card({ meta: { cloudrelay: { platform, nativeModel } } });
    expect(providerFamily(managed, "codex")).toBe(family);
  });

  it.each([
    "hermes",
    "hermes-agent",
    "hermes-4-999b",
    "nousresearch/other",
    "other/hermes-4-70b",
    "my-gpt-5",
    "gpt-compatible",
    "https://example.test/gpt-5",
  ])(
    "does not fall back to a platform for an unconfirmed model %s",
    (nativeModel) => {
      const managed = card({
        meta: { cloudrelay: { platform: "openai", nativeModel } },
      });
      expect(providerFamily(managed, "hermes")).toBeUndefined();
    },
  );

  it("ignores names, credentials, endpoints, client and protocol", () => {
    const provider = card({
      id: "hermes-4-70b",
      name: "Hermes-4-405B",
      category: "official",
      icon: "hermes",
      websiteUrl: "https://nousresearch.com",
      meta: { apiFormat: "openai_chat" },
      settingsConfig: {
        name: "nous",
        api_mode: "chat_completions",
        api_key: "gpt-5.4",
        base_url: "https://inference-api.nousresearch.com/v1",
      },
    });
    expect(providerFamily(provider, "hermes")).toBeUndefined();
    provider.settingsConfig.models = [
      { id: "deepseek-chat", name: "Hermes-4-405B" },
    ];
    expect(providerFamily(provider, "hermes")).toBe("DeepSeek");
    provider.settingsConfig.models = [
      { id: "Hermes-4-405B" },
      { id: "Hermes-4-70B" },
    ];
    expect(providerFamily(provider, "hermes")).toBe("Hermes");
  });
});

describe("provider configuration formats", () => {
  const cases: [AppId, Provider["settingsConfig"], ProviderFamily][] = [
    [
      "claude",
      {
        env: {
          ANTHROPIC_DEFAULT_FABLE_MODEL: "kimi-for-coding",
          ANTHROPIC_DEFAULT_FABLE_MODEL_NAME: "GPT",
        },
      },
      "Kimi",
    ],
    [
      "codex",
      {
        config:
          "model = 'MiniMax-M3'\n[model_providers.custom]\nmodel = 'gpt-5'",
      },
      "MiniMax",
    ],
    [
      "codex",
      {
        modelCatalog: { models: [{ model: "glm-5.3", displayName: "Claude" }] },
      },
      "GLM",
    ],
    [
      "grokbuild",
      {
        config:
          '[models]\ndefault = "grok-4"\n[model.grok-4]\nmodel = "gpt-5"\n[model.unrelated]\nmodel = "grok-4"',
      },
      "GPT",
    ],
    [
      "gemini",
      { config: { model: { name: "google/gemini-3.8-flash" } } },
      "Gemini",
    ],
    [
      "agy",
      { gateway: { models: ["claude-opus-5", "claude-sonnet-5"] } },
      "Claude",
    ],
    [
      "kimi",
      { models: { "kimi-k3": { model: "deepseek-reasoner" } } },
      "DeepSeek",
    ],
    [
      "mcode",
      { models: { "MiniMax-M3": {}, "MiniMax-M3.1-Flash": {} } },
      "MiniMax",
    ],
    ["dsh", { models: { "gpt-oss-20b": {} } }, "GPT"],
    ["zcode", { models: { "glm-5.3-flash": {} } }, "GLM"],
    [
      "opencode",
      { models: { "gpt-5": { modelID: "claude-sonnet-5" } } },
      "Claude",
    ],
    ["hermes", { models: { "Hermes-4-70B": {} } }, "Hermes"],
    ["openclaw", { models: [{ id: "grok-code-fast-1" }] }, "Grok"],
    ["pi", { models: [{ id: "MiniMax-M3", name: "GPT" }] }, "MiniMax"],
    ["omp", { models: [{ id: "deepseek-v4-pro" }] }, "DeepSeek"],
    ["workbuddy", { models: [{ id: "kimi-k3" }] }, "Kimi"],
    ["copilot", { models: [{ id: "gpt-5", wireModel: "glm-5.3" }] }, "GLM"],
    ["cursor", { model: "Hermes-4-405B" }, "Hermes"],
  ];
  it.each(cases)("reads %s model IDs", (app, settingsConfig, family) => {
    expect(
      providerFamily(card({ category: "local", settingsConfig }), app),
    ).toBe(family);
  });

  it("uses Claude Desktop route targets and local CodeBuddy model IDs", () => {
    const routes = {
      "claude-opus-5": { model: "gpt-5.4", labelOverride: "Claude" },
    };
    const desktop = card({ meta: { claudeDesktopModelRoutes: routes } });
    expect(providerFamily(desktop, "claude-desktop")).toBe("GPT");
    expect(providerFamily(card({ id: "kimi-k3" }), "codebuddy")).toBe("Kimi");
  });

  it("does not invent a default for incomplete or invalid TOML", () => {
    for (const config of ["", "[broken", '[models]\ndefault = "grok-4.7"']) {
      expect(
        providerFamily(card({ settingsConfig: { config } }), "grokbuild"),
      ).toBeUndefined();
    }
  });

  const ambiguous: [AppId, Partial<Provider>][] = [
    [
      "claude",
      {
        category: "official",
        settingsConfig: {
          env: {
            ANTHROPIC_MODEL: "claude-sonnet-5",
            ANTHROPIC_DEFAULT_HAIKU_MODEL: "gpt-5",
          },
        },
      },
    ],
    [
      "claude",
      { meta: { stackModels: [{ model: "gpt-5" }, { model: "unknown" }] } },
    ],
    [
      "codex",
      {
        meta: { cloudrelay: { nativeModel: "gpt-5", platform: "openai" } },
        settingsConfig: {
          modelCatalog: { models: [{ model: "gpt-5" }, { model: "glm-5" }] },
        },
      },
    ],
    [
      "gemini",
      {
        settingsConfig: {
          env: { GEMINI_MODEL: "gemini-3.8-flash" },
          config: { model: { name: "claude-sonnet-5" } },
        },
      },
    ],
    [
      "hermes",
      { settingsConfig: { model: "Hermes-4-70B", models: [{ id: "qwen3" }] } },
    ],
    [
      "mcode",
      { settingsConfig: { models: { "MiniMax-M3": {}, "kimi-k3": {} } } },
    ],
    [
      "hermes",
      {
        settingsConfig: {
          models: [{ id: "Hermes-4-70B" }, { name: "Hermes-4-405B" }],
        },
      },
    ],
    [
      "codex",
      {
        meta: { cloudrelay: { platform: "openai" } },
        settingsConfig: { modelCatalog: { models: [{ model: "  " }] } },
      },
    ],
  ];
  it.each(ambiguous)(
    "leaves mixed or unknown %s models unclassified",
    (app, patch) => {
      expect(providerFamily(card(patch), app)).toBeUndefined();
    },
  );
});
