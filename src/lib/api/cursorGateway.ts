import { invoke } from "@tauri-apps/api/core";
import type {
  GatewayBalance,
  GatewayFilter,
  GatewayObservation,
  GatewayObservationPage,
  GatewayTotals,
} from "./cursorObservations";

export interface CursorGateway {
  id: string;
  name: string;
  address: string;
  hasChatToken: boolean;
}

export interface GatewaySelection {
  providerId: string;
  model: string;
  publicModel: string;
  slotIds: string[];
}

export interface GatewayRoute {
  id: string;
  providerId?: string;
  model: string;
  upstreamModel: string;
  protocol: string;
  baseUrl: string;
  enabled: boolean;
  slots: { id: string }[];
}

export type GatewayStrategy =
  | "manual"
  | "balanced"
  | "latency"
  | "cost"
  | "stability";
export interface GatewayPolicy {
  strategy: GatewayStrategy;
  enabled: boolean;
  sessionAffinity: boolean;
  maxFailoverAttempts: number;
  latencyWeight: number;
  costWeight: number;
  reliabilityWeight: number;
  balanceWeight: number;
  dailyBudgetMicrosUsd?: number;
  sessionBudgetMicrosUsd?: number;
  minimumBalanceMicrosUsd?: number;
  maximumThinkingEffort?: string;
  capabilityRules?: {
    capability: string;
    required: boolean;
    preferredChannelIds?: string[];
  }[];
}

export interface GatewayConfig {
  revision: number;
  routes: GatewayRoute[];
  policy: GatewayPolicy;
}

export interface GatewayReplacement {
  operationId: string;
  address: string;
  expectedRevision: number;
  routes: GatewayRoute[];
  previousRoutes: GatewayRoute[];
  previousPolicy?: GatewayPolicy;
  policy: GatewayPolicy;
}

export interface RouteCandidate {
  channelId: string;
  eligible: boolean;
  score: number;
  reasonCodes: string[];
  recentTtftMs?: number;
  recentSuccessBasisPoints?: number;
  estimatedCostMicrosUsd?: number;
  pricingKnown: boolean;
}
export interface GatewayRoutePreview {
  decisionId: string;
  candidates: RouteCandidate[];
  effectiveThinkingEffort?: string;
}

export const cursorGatewayApi = {
  requests: (gatewayId: string, filter: GatewayFilter) =>
    invoke<GatewayObservationPage>("cursor_gateway_metadata", {
      gatewayId,
      kind: "requests",
      filter,
    }),
  usage: (gatewayId: string, filter: GatewayFilter) =>
    invoke<GatewayTotals>("cursor_gateway_metadata", {
      gatewayId,
      kind: "usage",
      filter,
    }),
  saveExport: (rows: GatewayObservation[]) =>
    invoke<string | null>("cursor_gateway_save_export", { rows }),
  balance: (
    gatewayId: string,
    providerId: string,
    model: string,
    slotId: string,
  ) =>
    invoke<GatewayBalance>("cursor_gateway_balance", {
      gatewayId,
      providerId,
      model,
      slotId,
    }),
  list: () => invoke<CursorGateway[]>("cursor_gateway_list"),
  connect: (
    address: string,
    name: string,
    adminToken: string,
    chatToken: string | null,
  ) =>
    invoke<CursorGateway>("cursor_gateway_connect", {
      address,
      name,
      adminToken,
      chatToken,
    }),
  disconnect: (gatewayId: string) =>
    invoke<void>("cursor_gateway_disconnect", { gatewayId }),
  copyChat: (gatewayId: string) =>
    invoke<void>("cursor_gateway_copy_chat", { gatewayId }),
  config: (gatewayId: string) =>
    invoke<GatewayConfig>("cursor_gateway_metadata", {
      gatewayId,
      kind: "config",
    }),
  prepare: (
    gatewayId: string,
    selections: GatewaySelection[],
    policy: GatewayPolicy,
    draftId: string | null,
  ) =>
    invoke<GatewayReplacement>("cursor_gateway_prepare", {
      gatewayId,
      selections,
      policy,
      draftId,
    }),
  publish: (gatewayId: string, operationId: string) =>
    invoke<{ revision: number }>("cursor_gateway_publish", {
      gatewayId,
      operationId,
    }),
  routePreview: (gatewayId: string, model: string) =>
    invoke<GatewayRoutePreview>("cursor_gateway_preview_route", {
      gatewayId,
      model,
    }),
  addBackup: (providerId: string, label: string, apiKey: string) =>
    invoke<string>("cursor_add_backup_key", { providerId, label, apiKey }),
  removeBackup: (providerId: string, slotId: string) =>
    invoke<void>("cursor_remove_backup_key", { providerId, slotId }),
};
