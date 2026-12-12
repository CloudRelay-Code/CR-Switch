import type { ConsoleProps, useCopy } from "@/lib/api/relayConsole";
import { supportText } from "./SupportPrivacy";

type Copy = ReturnType<typeof useCopy>;
export type UsageProps = Pick<ConsoleProps, "status" | "navigate">;
export interface UsageFilters {
  start_date: string;
  end_date: string;
  timezone: string;
  api_key_id?: number;
  model?: string;
}
interface UsageTotals {
  requests: number;
  total_tokens: number;
  actual_cost: number;
}
export interface UsagePoint extends UsageTotals {
  date: string;
}
export interface ModelUsage extends UsageTotals {
  model: string;
}
export interface Charges {
  today_actual_cost: number;
  total_actual_cost: number;
}
export interface AccountCharges extends Charges {
  recorded_actual_cost?: number;
  consumption_history_since?: string;
}

interface RecordBase {
  id: number;
  created_at: string;
  model: string;
  inbound_endpoint?: string | null;
}
export interface UsageLog extends RecordBase {
  request_id?: string;
  response_model?: string;
  api_key_id: number;
  api_key?: { name?: string };
  group?: { name?: string };
  group_id?: number | null;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_creation_tokens: number;
  image_count?: number;
  total_cost: number;
  actual_cost: number;
  rate_multiplier: number;
  billing_type: number;
  request_type?: string;
  stream: boolean;
  duration_ms?: number | null;
  first_token_ms?: number | null;
}
export interface UsageError extends RecordBase {
  status_code: number;
  category: string;
  key_name?: string;
  key_deleted?: boolean;
  group_name?: string;
  message?: string;
  upstream_status_code?: number;
  error_body?: string;
}

export function localDay(date: Date): string {
  return [
    date.getFullYear(),
    String(date.getMonth() + 1).padStart(2, "0"),
    String(date.getDate()).padStart(2, "0"),
  ].join("-");
}

export function currentMonth(today = new Date()) {
  return {
    start_date: localDay(new Date(today.getFullYear(), today.getMonth(), 1)),
    end_date: localDay(today),
  };
}

export function recentDays(days: number, today = new Date()) {
  const start = new Date(today);
  start.setDate(today.getDate() - days + 1);
  return { start_date: localDay(start), end_date: localDay(today) };
}

// Empty days are omitted by the server. Never drop a returned bucket (the
// server's grouping time zone can differ from the requested date boundaries).
export function chartPoints(points: UsagePoint[], range: UsageFilters) {
  if (!points.length) return [];
  const { start_date, end_date } = range;
  const byDate = new Map(points.map((p) => [p.date, p]));
  const hourly = start_date === end_date;
  const cursor = new Date(`${start_date}T00:00:00`);
  const end = new Date(`${end_date}T23:59:59`);
  if (+end - +cursor > 366 * 86400000) return points;
  const now = new Date();
  while (cursor <= end && cursor <= now) {
    const date =
      localDay(cursor) +
      (hourly ? ` ${String(cursor.getHours()).padStart(2, "0")}:00` : "");
    if (!byDate.has(date))
      byDate.set(date, { date, actual_cost: 0, requests: 0, total_tokens: 0 });
    if (hourly) cursor.setHours(cursor.getHours() + 1);
    else cursor.setDate(cursor.getDate() + 1);
  }
  return [...byDate.values()].sort((a, b) => a.date.localeCompare(b.date));
}

const creditFormat = new Intl.NumberFormat(undefined, {
  maximumFractionDigits: 8,
});
export function credits(cost?: number | null) {
  if (cost == null || !Number.isFinite(cost)) return "—";
  if (cost !== 0 && Math.abs(cost) < 1e-8) return `${cost.toExponential(2)}✦`;
  return `${creditFormat.format(cost)}✦`;
}

export function cloudId(value: string) {
  const id = Number(value);
  return /^\d+$/.test(value) && Number.isSafeInteger(id) && id > 0
    ? id
    : undefined;
}

export function diagnosis(
  row: UsageError,
  t: Copy,
): {
  label: string;
  action: "pay" | "key" | "group" | "wait" | "params" | "support";
} {
  if (row.key_deleted)
    return { label: t("Key 已删除", "Deleted key"), action: "key" };
  if (row.category === "quota" || row.status_code === 402)
    return {
      label: t("余额或额度不足", "Balance or quota exhausted"),
      action: "pay",
    };
  if (row.category === "auth" || row.status_code === 401)
    return { label: t("认证失败", "Authentication failed"), action: "key" };
  if (row.category === "rate_limit" || row.status_code === 429)
    return { label: t("请求过于频繁", "Rate limit reached"), action: "wait" };
  switch (row.category) {
    case "service_unavailable":
      return {
        label: t("暂无可用线路", "No route available"),
        action: "group",
      };
    case "upstream":
      return { label: t("上游服务异常", "Upstream failure"), action: "group" };
    case "invalid_request":
      return { label: t("请求参数有误", "Invalid request"), action: "params" };
    case "cyber":
      return {
        label: t("请求受策略限制", "Policy restriction"),
        action: "support",
      };
    case "internal":
      return { label: t("服务内部错误", "Internal error"), action: "support" };
    default:
      return row.status_code === 403
        ? { label: t("无访问权限", "Access denied"), action: "group" }
        : { label: t("请求失败", "Request failed"), action: "support" };
  }
}

// Only send identifiers and typed diagnostics. Never serialize a row, raw
// message, upstream body, key metadata, user agent, IP or client session.
export function usagePrefill(row: UsageLog | UsageError, t: Copy) {
  const error = "status_code" in row;
  const fields =
    Number.isSafeInteger(row.id) && row.id > 0
      ? [
          `${error ? t("云端错误 ID", "Cloud error ID") : t("云端用量 ID", "Cloud usage ID")} #${row.id}`,
        ]
      : [];
  const time = new Date(row.created_at);
  if (!Number.isNaN(+time)) fields.push(time.toISOString());
  if (error) {
    fields.push(
      `${Number.isInteger(row.status_code) ? `HTTP ${row.status_code} · ` : ""}${diagnosis(row, t).label}`,
    );
  } else {
    const requestId = row.request_id;
    if (
      requestId &&
      /^[a-zA-Z0-9_.:-]{1,128}$/.test(requestId) &&
      supportText(requestId) === requestId
    ) {
      fields.push(`${t("请求 ID", "Request ID")} ${requestId}`);
    }
    fields.push(
      `${t("实际扣费", "Actual charge")} ${credits(row.actual_cost)}`,
    );
  }
  if (
    row.model &&
    /^[\w./:-]{1,96}$/.test(row.model) &&
    supportText(row.model) === row.model
  ) {
    fields.push(`${t("模型", "Model")} ${row.model}`);
  }
  return fields.join("\n");
}
