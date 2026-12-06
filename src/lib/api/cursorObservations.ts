import type { RouteCandidate, GatewayStrategy } from "./cursorGateway";

export interface GatewayTokenUsage {
  inputTokens?: number | null;
  outputTokens?: number | null;
  cacheReadTokens?: number | null;
  cacheWriteTokens?: number | null;
  reasoningTokens?: number | null;
}

export interface ObservedAttempt {
  providerId: string;
  slotId: string;
  status: number;
  result: string;
  errorCode?: string;
  durationMs: number;
  ttftMs?: number;
  estimatedCost?: number;
  currency?: string;
  usage: GatewayTokenUsage;
}
export interface ObservedDecision {
  decisionId: string;
  strategy: GatewayStrategy | "";
  selectedChannelId?: string;
  candidates: RouteCandidate[];
  attemptCount?: number;
  durationMs?: number;
  inputTokens?: number;
  outputTokens?: number;
  estimatedCostMicrosUsd?: number;
  result?: string;
  timestampUnixMs?: number;
  modelId?: string;
}
export interface GatewayObservation {
  requestId: string;
  modelId: string;
  sessionHash?: string;
  timestampUnixMs: number;
  durationMs: number;
  result: string;
  errorCode?: string;
  attempts: ObservedAttempt[];
  usage: GatewayTokenUsage;
  decision: ObservedDecision;
}
export interface GatewayObservationPage {
  rows: GatewayObservation[];
  nextCursor?: number | null;
}
export interface GatewayTotals extends GatewayTokenUsage {
  requests: number;
  attempts: number;
  withUsage: number;
  pricedAttempts?: number;
  estimatedCosts?: Record<string, number>;
}
export interface GatewayFilter {
  model?: string;
  provider?: string;
  session?: string;
  from?: string;
  before?: string;
  cursor?: string;
  limit?: string;
}
export interface GatewayBalance {
  status: "available" | "unsupported" | "unavailable";
  currency?: string;
  remaining?: number;
  used?: number;
  total?: number;
  fetchedAt?: string;
  windows?: {
    id: string;
    usedFraction?: number;
    remainingFraction?: number;
    resetsAt?: string;
    status?: string;
  }[];
}

export const TOKEN_COLUMNS = [
  "inputTokens",
  "outputTokens",
  "cacheReadTokens",
  "cacheWriteTokens",
  "reasoningTokens",
] as const;
const diagnosticCodes = new Set([
  "upstream_error",
  "upstream_auth",
  "upstream_quota",
  "upstream_rate_limit",
  "upstream_rejected",
  "upstream_timeout",
  "upstream_unavailable",
  "invalid_request",
  "invalid_upstream",
  "invalid_upstream_response",
  "model_not_found",
  "protocol_mismatch",
  "no_eligible_slot",
  "stream_interrupted",
  "canceled",
  "client_write_failed",
]);
const results = new Set(["succeeded", "failed", "interrupted", "canceled"]);
const reasons = new Set([
  "manual_order",
  "balanced",
  "latency",
  "cost",
  "stability",
  "unavailable",
  "cooldown",
  "missing_capability",
  "insufficient_balance",
]);
const strategies = new Set([
  "manual",
  "balanced",
  "latency",
  "cost",
  "stability",
]);
function number(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value)
    ? value
    : undefined;
}
function identifier(value: unknown, limit = 512): string {
  if (
    typeof value !== "string" ||
    value.length > limit ||
    /[\u0000-\u001f\u007f]/u.test(value)
  )
    return "";
  return value;
}
function tokens(value: GatewayTokenUsage | undefined): GatewayTokenUsage {
  return Object.fromEntries(
    TOKEN_COLUMNS.map((k) => [k, number(value?.[k]) ?? null]),
  );
}
function code(value: string | undefined, known: Set<string>) {
  return value && known.has(value) ? value : undefined;
}
function currency(value: string | undefined) {
  return value && /^[A-Z]{3,8}$/.test(value) ? value : undefined;
}
function candidate(v: RouteCandidate): RouteCandidate {
  return {
    channelId: identifier(v.channelId, 3073),
    eligible: v.eligible === true,
    score: number(v.score) ?? 0,
    reasonCodes: Array.isArray(v.reasonCodes)
      ? v.reasonCodes.filter((c) => reasons.has(c))
      : [],
    recentTtftMs: number(v.recentTtftMs),
    recentSuccessBasisPoints: number(v.recentSuccessBasisPoints),
    estimatedCostMicrosUsd: number(v.estimatedCostMicrosUsd),
    pricingKnown: v.pricingKnown === true,
  };
}

// Construct fresh metadata objects. Remote additions, raw error strings and chat content never reach the export IPC.
export function observationMetadata(
  row: GatewayObservation,
): GatewayObservation {
  const d = row.decision;
  return {
    requestId: identifier(row.requestId),
    modelId: identifier(row.modelId),
    sessionHash: identifier(row.sessionHash) || undefined,
    timestampUnixMs: number(row.timestampUnixMs) ?? 0,
    durationMs: number(row.durationMs) ?? 0,
    result: code(row.result, results) ?? "unknown",
    errorCode: code(row.errorCode, diagnosticCodes),
    usage: tokens(row.usage),
    attempts: (Array.isArray(row.attempts) ? row.attempts : []).map((a) => ({
      providerId: identifier(a.providerId),
      slotId: identifier(a.slotId),
      status: number(a.status) ?? 0,
      result: code(a.result, results) ?? "unknown",
      errorCode: code(a.errorCode, diagnosticCodes),
      durationMs: number(a.durationMs) ?? 0,
      ttftMs: number(a.ttftMs),
      estimatedCost: number(a.estimatedCost),
      currency: currency(a.currency),
      usage: tokens(a.usage),
    })),
    decision: {
      decisionId: identifier(d?.decisionId),
      strategy: strategies.has(d?.strategy) ? d.strategy : "",
      selectedChannelId: identifier(d?.selectedChannelId, 3073) || undefined,
      candidates: (Array.isArray(d?.candidates) ? d.candidates : []).map(
        candidate,
      ),
      attemptCount: number(d?.attemptCount),
      durationMs: number(d?.durationMs),
      inputTokens: number(d?.inputTokens),
      outputTokens: number(d?.outputTokens),
      estimatedCostMicrosUsd: number(d?.estimatedCostMicrosUsd),
      result: code(d?.result, results),
      timestampUnixMs: number(d?.timestampUnixMs),
      modelId: identifier(d?.modelId) || undefined,
    },
  };
}

export function appendPage(
  current: GatewayObservation[],
  incoming: GatewayObservation[],
): GatewayObservation[] {
  const seen = new Set(current.map((r) => r.requestId));
  return [...current, ...newObservationRows(incoming, seen)];
}

export function newObservationRows(
  incoming: GatewayObservation[],
  seen: Set<string>,
): GatewayObservation[] {
  const rows: GatewayObservation[] = [];
  for (const value of incoming) {
    const row = observationMetadata(value);
    if (row.requestId && !seen.has(row.requestId)) {
      seen.add(row.requestId);
      rows.push(row);
    }
  }
  return rows;
}

export function nextPageCursor(
  previous: number | undefined,
  next: number | null | undefined,
): number | undefined {
  if (next == null) return undefined;
  if (
    !Number.isSafeInteger(next) ||
    next <= 0 ||
    (previous !== undefined && next >= previous)
  )
    throw new Error("cursorGatewayInvalidResponse");
  return next;
}
