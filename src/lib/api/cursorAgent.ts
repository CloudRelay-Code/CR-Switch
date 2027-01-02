import { invoke } from "@tauri-apps/api/core";
import type { GatewayStrategy } from "./cursorGateway";

export interface AgentRow {
  id: string;
  providerId: string;
  model: string;
  slotIds: string[];
  auto: boolean;
}

export interface AgentProfile {
  quick?: {
    providerId: string;
    groupId?: string;
    // Resolved by the backend. Older single-model saves have no modelIds.
    model?: string;
    id?: string;
    modelIds?: Record<string, string>;
  };
  revision: number;
  strategy: GatewayStrategy;
  retries: number;
  control: string;
  rows: AgentRow[];
}

export interface AgentStatus {
  lastRequestId?: string;
  phase:
    | "stopped"
    | "starting"
    | "waitingForExit"
    | "waiting"
    | "connected"
    | "failed";
  protocol?: string | null;
  catalogRequested?: boolean;
  code?: string | null;
  clients?: { id: string; name: string }[];
}

export interface AgentAttempt {
  channelId: string;
  slotId: string;
  channelLabel: string | null;
  model: string | null;
  slotLabel: string | null;
  result: string;
  durationMs: number;
  errorCode: string | null;
  inputTokens: number | null;
  outputTokens: number | null;
}

export interface AgentRecord {
  turn: string;
  requestId: string;
  atMs: number;
  result: string;
  errorCode: string | null;
  attempts: AgentAttempt[];
}

export const cursorAgentApi = {
  load: () => invoke<AgentProfile | null>("cursor_agent_load"),
  save: (profile: AgentProfile) =>
    invoke<AgentProfile>("cursor_agent_save", { profile }),
  start: (revision: number, client?: string) =>
    invoke<AgentStatus>(
      "cursor_agent_start",
      client ? { revision, client } : { revision },
    ),
  stop: () => invoke<void>("cursor_agent_stop"),
  status: () => invoke<AgentStatus>("cursor_agent_status"),
  recent: () => invoke<AgentRecord[]>("cursor_agent_recent"),
  clear: () => invoke<void>("cursor_agent_clear"),
};

export const agentStrategies: GatewayStrategy[] = [
  "manual",
  "balanced",
  "latency",
  "cost",
  "stability",
];

export function validDraft({
  revision,
  rows,
  control,
  retries,
  strategy,
}: AgentProfile): boolean {
  if (
    !Number.isSafeInteger(revision) ||
    revision < 0 ||
    !agentStrategies.includes(strategy) ||
    !Number.isInteger(retries) ||
    retries < 0 ||
    retries > 5 ||
    !rows.length ||
    rows.length > 512
  )
    return false;

  const pairs = new Set<string>();
  const ids = new Set<string>();
  for (const { id, providerId, model, slotIds } of rows) {
    const pair = JSON.stringify([providerId, model]);
    if (
      !providerId ||
      providerId.trim() !== providerId ||
      !model ||
      model.trim() !== model ||
      pairs.has(pair) ||
      !slotIds.length ||
      slotIds.length > 64 ||
      slotIds.some((slot) => !slot || slot.trim() !== slot) ||
      new Set(slotIds).size !== slotIds.length ||
      ids.has(id)
    )
      return false;
    pairs.add(pair);
    // Newly checked channels receive an ID only after their first save.
    if (id) ids.add(id);
  }
  return control === "auto"
    ? rows.some((r) => r.auto)
    : control === "native" || ids.has(control);
}
