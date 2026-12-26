import { describe, expect, it } from "vitest";
import {
  displayRate,
  displaySpeed,
  displayTtft,
  metricLookup,
  rankRoutes,
  type LocalMetrics,
  type Snapshot,
} from "@/components/connections/performance";
import type { CloudRelayKey } from "@/lib/api/cloudrelay";

const key: CloudRelayKey = {
  id: "7",
  platform: "openai",
  groupId: "5",
  providerId: "relay",
  name: "Route",
  maskedKey: "…",
  status: "active",
};
const group = {
  id: 5,
  platform: "openai",
  output_tps: 81.25,
  ttft_p50_ms: 351,
  success_rate: 0.999,
};
const detail: Snapshot = { range: "24h", groups: [group] };
const local: LocalMetrics = {
  appType: "codex",
  providerId: "relay",
  windowStart: 400,
  requestCount: 10,
  outputTps: 54.4,
  successRate: 0.9,
  ttftP50Ms: 220,
  hourlySuccess: [1, 0.9, 0, ...Array(21).fill(null)],
};

describe("24h route performance", () => {
  it("joins cloud groups on platform as well as group id", () => {
    const lookup = metricLookup({
      groups: [group, { ...group, platform: "gemini", output_tps: 34 }],
    });
    expect(lookup("codex", "relay", key)).toMatchObject({
      tps: 81.25,
      availability: 0.999,
      ttft: 351,
      localTps: false,
    });
    expect(lookup("codex", "relay", { ...key, platform: "gemini" }).tps).toBe(
      34,
    );
    expect(
      lookup("codex", "relay", { ...key, platform: "other" }).tps,
    ).toBeUndefined();
  });
  it("matches observed traffic only to the same client and provider", () => {
    const lookup = metricLookup(undefined, undefined, [
      local,
      { ...local, appType: "gemini", outputTps: 81 },
    ]);
    expect(lookup("codex", "relay")).toMatchObject({
      tps: 54.4,
      localRate: true,
      availability: 0.9,
      start: 400000,
    });
    expect(lookup("claude", "relay").tps).toBeUndefined();
    expect(lookup("codex", "other").tps).toBeUndefined();
    expect(lookup("gemini", "relay", key).tps).toBe(81);
    expect(lookup("codex", "relay").hours.slice(0, 4)).toEqual([
      "good",
      "minor",
      "down",
      "unknown",
    ]);
  });
  it("keeps the active monitor's availability and adds output speed from the full snapshot", () => {
    const compact = {
      groups: [
        {
          group_id: 5,
          platform: "openai",
          ttft_p50_ms: 500,
          success_rate: 0.97,
        },
      ],
    };
    expect(
      metricLookup(detail, compact, [local])("codex", "relay", key),
    ).toMatchObject({
      tps: 81.25,
      ttft: 500,
      availability: 0.97,
      localTps: false,
      localRate: false,
      localTtft: false,
    });
  });
  it("fills missing TPS locally without hiding zero availability or zero TTFT", () => {
    const compact = {
      groups: [
        { group_id: 5, platform: "openai", ttft_p50_ms: 0, success_rate: 0 },
      ],
    };
    const metrics = metricLookup(undefined, compact, [local])(
      "codex",
      "relay",
      key,
    );
    expect(metrics).toMatchObject({
      tps: 54.4,
      localTps: true,
      ttft: 0,
      availability: 0,
      localRate: false,
      requests: 10,
    });
    expect(displayRate(metrics.availability)).toBe("0.0%");
    expect(displayTtft(metrics.ttft)).toBe("0 ms");
  });
  it("never treats a missing window or invalid readings as a successful request", () => {
    const bad = { ...group, output_tps: NaN, success_rate: 9, ttft_p50_ms: -1 };
    for (const snapshot of [
      { range: "90m", groups: [group] },
      { groups: [bad] },
      undefined,
    ]) {
      const row = metricLookup(snapshot, undefined, [
        { ...local, requestCount: 0 },
      ])("codex", "relay", key);
      expect([
        displayRate(row.availability),
        displaySpeed(row.tps),
        displayTtft(row.ttft),
      ]).toEqual(["—", "—", "—"]);
      expect(row.hours).toEqual([]);
    }
  });
  it("keeps uncovered and insufficient-sample intervals gray", () => {
    const bars = [
      { status: "ok", covered: false },
      { status: "ok", success_rate: null },
      "major",
      "warning",
      "critical",
      ...Array(19).fill("healthy"),
    ];
    const metrics = metricLookup({
      window_start: "2026-12-18T09:00:00Z",
      groups: [{ ...group, bars }],
    })("codex", "relay", key);
    expect(metrics.hours.slice(0, 6)).toEqual([
      "unknown",
      "unknown",
      "major",
      "minor",
      "down",
      "good",
    ]);
    expect(metrics.start).toBe(Date.parse("2026-12-18T09:00:00Z"));
  });
  it("does not round a failing route up to 100%", () => {
    expect(displayRate(0.99999)).toBe("99.9%");
    expect(displayRate(0.0001)).toBe("<0.1%");
    expect(displayRate(1)).toBe("100%");
    expect(displaySpeed(128.4)).toBe("128.4");
    expect(displayTtft(1120)).toBe("1.12 s");
  });
  it("orders speed and availability high first, TTFT low first, unknown last without changing defaults", () => {
    const base = metricLookup()("codex");
    const rows = [
      { id: "unknown", metrics: base },
      { id: "b", metrics: { ...base, tps: 99, availability: 0.98, ttft: 30 } },
      { id: "a", metrics: { ...base, tps: 75, availability: 1, ttft: 50 } },
      { id: "c", metrics: { ...base, tps: 75, availability: 0, ttft: 10 } },
    ];
    expect(rankRoutes(rows, "tps").map((r) => r.id)).toEqual([
      "b",
      "a",
      "c",
      "unknown",
    ]);
    expect(rankRoutes(rows, "availability").map((r) => r.id)).toEqual([
      "a",
      "b",
      "c",
      "unknown",
    ]);
    expect(rankRoutes(rows, "ttft").map((r) => r.id)).toEqual([
      "c",
      "b",
      "a",
      "unknown",
    ]);
    expect(rankRoutes(rows, "default").map((r) => r.id)).toEqual([
      "unknown",
      "b",
      "a",
      "c",
    ]);
  });
});
