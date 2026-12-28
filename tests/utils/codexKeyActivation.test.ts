import { describe, expect, it } from "vitest";
import type { Provider } from "@/types";
import { needsCodexDesktop } from "@/utils/codexKeyActivation";

const key: Provider = {
  id: "manual",
  name: "fixture",
  settingsConfig: { auth: { OPENAI_API_KEY: "example" } },
};
const relay: Provider = {
  ...key,
  settingsConfig: {},
  meta: { cloudrelay: { platform: "openai" } },
};
describe("Codex key activation", () => {
  it("recognizes managed, manual, official API and bearer keys", () => {
    for (const row of [
      key,
      relay,
      {
        ...relay,
        meta: { cloudrelay: { activationDisabledReason: "credentialChanged" } },
      },
      {
        ...relay,
        meta: { cloudrelay: { activationDisabledReason: "protocolChanged" } },
      },
      { ...key, category: "official" as const },
      {
        ...key,
        settingsConfig: { config: 'experimental_bearer_token = "fixture"' },
      },
    ])
      expect(needsCodexDesktop("codex", row)).toBe(true);
  });
  it("excludes native login, managed OAuth, blanks and unrelated clients", () => {
    expect(needsCodexDesktop("claude", key)).toBe(false);
    expect(needsCodexDesktop("codex", undefined)).toBe(false);
    for (const row of [
      { ...key, id: "codex-official", category: "official" as const },
      { ...key, settingsConfig: { auth: { OPENAI_API_KEY: " " } } },
      { ...key, meta: { providerType: "codex_oauth" } },
      {
        ...key,
        meta: {
          authBinding: {
            source: "managed_account" as const,
            authProvider: "codex_oauth",
            accountId: "acct",
          },
        },
      },
      {
        ...key,
        settingsConfig: { auth: { tokens: {} } },
        category: "official" as const,
      },
    ])
      expect(needsCodexDesktop("codex", row)).toBe(false);
  });
  it.each(["remembered", "route", "stack"] as const)(
    "uses the actual %s contract",
    (kind) => {
      for (const clientConfigChanged of [true, false]) {
        expect(
          needsCodexDesktop("codex", relay, {
            warnings: [],
            route: { kind, clientConfigChanged },
          }),
        ).toBe(kind !== "remembered" && clientConfigChanged);
      }
    },
  );
});
