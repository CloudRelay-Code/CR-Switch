import { describe, expect, it } from "vitest";
import type { ProviderMeta } from "@/types";
import {
  mergeProviderMeta,
  providerMetaForSave,
} from "@/utils/providerMetaUtils";

const buildEndpoint = (url: string) => ({
  url,
  addedAt: 1,
});

describe("mergeProviderMeta", () => {
  it("returns undefined when no initial meta and no endpoints", () => {
    expect(mergeProviderMeta(undefined, null)).toBeUndefined();
    expect(mergeProviderMeta(undefined, undefined)).toBeUndefined();
  });

  it("creates meta when endpoints are provided for new provider", () => {
    const result = mergeProviderMeta(undefined, {
      "https://example.com": buildEndpoint("https://example.com"),
    });

    expect(result).toEqual({
      custom_endpoints: {
        "https://example.com": buildEndpoint("https://example.com"),
      },
    });
  });

  it("overrides custom endpoints but preserves other fields", () => {
    const initial: ProviderMeta = {
      usage_script: {
        enabled: true,
        language: "javascript",
        code: "console.log(1);",
      },
      custom_endpoints: {
        "https://old.com": buildEndpoint("https://old.com"),
      },
    };

    const result = mergeProviderMeta(initial, {
      "https://new.com": buildEndpoint("https://new.com"),
    });

    expect(result).toEqual({
      usage_script: initial.usage_script,
      custom_endpoints: {
        "https://new.com": buildEndpoint("https://new.com"),
      },
    });
  });

  it("removes custom endpoints when result is empty but keeps other meta", () => {
    const initial: ProviderMeta = {
      usage_script: {
        enabled: true,
        language: "javascript",
        code: "console.log(1);",
      },
      custom_endpoints: {
        "https://example.com": buildEndpoint("https://example.com"),
      },
    };

    const result = mergeProviderMeta(initial, null);

    expect(result).toEqual({
      usage_script: initial.usage_script,
    });
  });

  it("returns undefined when removing last field", () => {
    const initial: ProviderMeta = {
      custom_endpoints: {
        "https://example.com": buildEndpoint("https://example.com"),
      },
    };

    expect(mergeProviderMeta(initial, null)).toBeUndefined();
  });
});

describe("provider metadata written from old records", () => {
  it("normalizes a shared or Gemini provider without mutating the old object", () => {
    const old = {
      isPartner: true,
      partnerPromotionKey: "google-official",
      billingMultiplier: "1.5",
    };
    for (const app of ["gemini", undefined] as const) {
      expect(providerMetaForSave(app, old)).toEqual({
        authKind: "google_official",
        billingMultiplier: "1.5",
      });
    }
    expect(providerMetaForSave("claude", old)).toEqual({
      billingMultiplier: "1.5",
    });
    expect(old.partnerPromotionKey).toBe("google-official");
  });

  it("retains an explicit PackyCode identity over older metadata", () => {
    expect(
      providerMetaForSave("agy", {
        authKind: "packycode",
        partnerPromotionKey: "google-official",
      }),
    ).toEqual({ authKind: "packycode" });
  });
});
