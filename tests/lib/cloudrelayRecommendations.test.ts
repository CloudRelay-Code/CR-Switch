import { describe, expect, it } from "vitest";
import type { CloudRelayKey } from "@/lib/api/cloudrelay";
import type { AppId } from "@/lib/api/types";
import { isCloudRelayKeyRecommended } from "@/lib/cloudrelay/recommendations";

const now = Date.parse("2026-12-02T00:00:00Z");
const pairs: [AppId, string][] = [
  ["claude", "anthropic"],
  ["claude-desktop", "anthropic"],
  ["codex", "openai"],
  ["gemini", "gemini"],
  ["grokbuild", "grok"],
  ["kimi", "kimi"],
  ["dsh", "deepseek"],
  ["zcode", "zhipu"],
];

function fixture(appId: AppId, platform: string): CloudRelayKey {
  return {
    id: "1",
    name: "Fixture",
    maskedKey: "••••",
    status: "active",
    platform,
    clients: [{ appId, compatible: true }],
  };
}

describe("isCloudRelayKeyRecommended", () => {
  it.each(pairs)("recommends %s for %s", (appId, platform) => {
    expect(
      isCloudRelayKeyRecommended(fixture(appId, platform), appId, now),
    ).toBe(true);
  });

  const ineligibleKeys: [string, Partial<CloudRelayKey>][] = [
    ["inactive", { status: "inactive" }],
    ["expired", { expiresAt: new Date(now).toISOString() }],
    ["ungrouped", { platform: null }],
    ["composite", { platform: "composite" }],
    ["different platform", { platform: "anthropic" }],
    ["unevaluated", { clients: undefined }],
    ["different client", { clients: [{ appId: "claude", compatible: true }] }],
    [
      "requires routing",
      {
        clients: [
          { appId: "codex", compatible: false, reason: "requiresRouting" },
        ],
      },
    ],
  ];

  it.each(ineligibleKeys)("excludes a %s Key", (_, patch) => {
    expect(
      isCloudRelayKeyRecommended(
        { ...fixture("codex", "openai"), ...patch },
        "codex",
        now,
      ),
    ).toBe(false);
  });

  it.each(["hermes", "constructor" as AppId] as const)(
    "excludes an unmapped %s client even when compatible",
    (appId) => {
      expect(
        isCloudRelayKeyRecommended(fixture(appId, "openai"), appId, now),
      ).toBe(false);
    },
  );

  it.each([null, "invalid", new Date(now + 1).toISOString()])(
    "preserves eligibility with expiry %s",
    (expiresAt) => {
      expect(
        isCloudRelayKeyRecommended(
          { ...fixture("codex", "openai"), expiresAt },
          "codex",
          now,
        ),
      ).toBe(true);
    },
  );
});
