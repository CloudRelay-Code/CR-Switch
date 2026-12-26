import type { CloudRelayKey } from "@/lib/api/cloudrelay";
import type { Client } from "./routes";

type CloudHour =
  | string
  | { covered?: boolean; status?: string; success_rate?: number | null };
export interface Snapshot {
  range?: string;
  window_start?: string;
  data_through?: string | null;
  groups: {
    id?: number;
    group_id?: number;
    platform: string;
    output_tps?: number | null;
    success_rate: number | null;
    ttft_p50_ms: number | null;
    bars?: CloudHour[];
  }[];
}
export interface LocalMetrics {
  windowStart: number;
  providerId: string;
  appType: Client;
  requestCount: number;
  outputTps: number | null;
  successRate: number;
  ttftP50Ms: number | null;
  hourlySuccess: (number | null)[];
}
export type MetricOrder = "default" | "tps" | "availability" | "ttft";
export type Health = "good" | "minor" | "major" | "down" | "unknown";
export type Metrics = {
  tps?: number;
  availability?: number;
  ttft?: number;
  localTps: boolean;
  localRate: boolean;
  localTtft: boolean;
  requests?: number;
  start?: number;
  hours: Health[];
  localHistory: boolean;
};

function positive(value?: number | null) {
  return value != null && Number.isFinite(value) && value > 0
    ? value
    : undefined;
}
function rate(value?: number | null) {
  return value != null && Number.isFinite(value) && value >= 0 && value <= 1
    ? value
    : undefined;
}
function timing(value?: number | null) {
  return value != null && Number.isFinite(value) && value >= 0
    ? value
    : undefined;
}

function cloudHealth(hour: CloudHour): Health {
  if (
    !hour ||
    (typeof hour !== "string" &&
      (hour.covered === false || hour.success_rate === null))
  )
    return "unknown";
  switch (typeof hour === "string" ? hour : hour.status) {
    case "ok":
    case "healthy":
      return "good";
    case "warning":
    case "minor":
      return "minor";
    case "major":
      return "major";
    case "critical":
    case "down":
      return "down";
    default:
      return "unknown";
  }
}

function localHealth(value: number | null): Health {
  if (rate(value) == null) return "unknown";
  return value === 1 ? "good" : value === 0 ? "down" : "minor";
}

function cloudIndex(snapshot?: Snapshot) {
  const index = new Map<string, Snapshot["groups"][number]>();
  if (
    !Array.isArray(snapshot?.groups) ||
    (snapshot.range && snapshot.range !== "24h")
  )
    return index;
  for (const group of snapshot.groups) {
    const id = group.group_id ?? group.id;
    if (group.platform && id != null && Number.isSafeInteger(id))
      index.set(group.platform + ":" + id, group);
  }
  return index;
}

// A CloudRelay group is scoped by both platform and group ID. A local route
// is scoped by app and provider ID. Names are display text, never join keys.
export function metricLookup(
  detailed?: Snapshot,
  compact?: Snapshot,
  local?: LocalMetrics[],
) {
  const status = cloudIndex(detailed);
  const availability = cloudIndex(compact);
  const device = new Map(
    local?.map((row) => [row.appType + ":" + row.providerId, row]),
  );
  return (app: Client, id?: string, key?: CloudRelayKey): Metrics => {
    const group = key?.platform + ":" + key?.groupId;
    const detail = status.get(group);
    const summary = availability.get(group);
    // The site's compact snapshot honors its active monitoring mode.
    const cloud = summary ?? detail;
    const observed = id && device.get(app + ":" + id);
    const here = observed && observed.requestCount > 0 ? observed : undefined;
    const tps = positive(cloud?.output_tps) ?? positive(detail?.output_tps);
    const success = rate(cloud?.success_rate);
    const ttft = timing(cloud?.ttft_p50_ms);
    const localTps = positive(here?.outputTps);
    const localRate = rate(here?.successRate);
    const localTtft = timing(here?.ttftP50Ms);
    const history =
      Array.isArray(cloud?.bars) && cloud.bars.length === 24
        ? cloud.bars.map(cloudHealth)
        : undefined;
    const localHours =
      here?.hourlySuccess?.length === 24
        ? here.hourlySuccess.map(localHealth)
        : [];
    return {
      tps: tps ?? localTps,
      availability: success ?? localRate,
      ttft: ttft ?? localTtft,
      localTps: tps == null && localTps != null,
      localRate: success == null && localRate != null,
      localTtft: ttft == null && localTtft != null,
      requests: here?.requestCount,
      start: history
        ? Date.parse((summary ? compact : detailed)?.window_start ?? "")
        : here && here.windowStart * 1000,
      hours: history ?? localHours,
      localHistory: !history && !!localHours.length,
    };
  };
}

export function rankRoutes<T extends { metrics: Metrics }>(
  rows: T[],
  order: MetricOrder,
) {
  if (order === "default") return rows;
  return [...rows].sort((a, b) => {
    const left = a.metrics[order],
      right = b.metrics[order];
    if (left == null || right == null)
      return Number(left == null) - Number(right == null);
    return order === "ttft" ? left - right : right - left;
  });
}

export function displayRate(value?: number) {
  if (value == null) return "—";
  if (value === 1) return "100%";
  if (value > 0 && value < 0.001) return "<0.1%";
  // Never round a failing sample up to perfect availability.
  return (Math.floor(value * 1000 + 1e-8) / 10).toFixed(1) + "%";
}

export function displaySpeed(value?: number) {
  if (value == null) return "—";
  if (value < 0.1) return "<0.1";
  return value.toFixed(value >= 1000 ? 0 : 1);
}

export function displayTtft(value?: number) {
  if (value == null) return "—";
  return value >= 1000
    ? (value / 1000).toFixed(2) + " s"
    : Math.round(value) + " ms";
}
