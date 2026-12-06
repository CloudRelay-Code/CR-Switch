import { invoke } from "@tauri-apps/api/core";

export interface CursorProbeResult {
  id: string;
  ok: boolean;
  status: number;
  code?: string;
  testedAt: string;
  version: string;
  totalDurationMS: number;
  firstResponseMS?: number;
  metrics?: {
    firstResponseMS: number;
    firstTextTokenMS: number;
    totalDurationMS: number;
    tokensPerSecond: number;
    visibleTokensPerSecond: number;
    outputTokens: number;
    visibleOutputTokens: number;
    reasoningTokens: number;
    tokensEstimated: boolean;
  };
}

export interface CursorToolModel {
  id: string;
  configuredWindow: number;
  effectiveWindow: number;
  source: string;
  knownWindow?: number;
  reportedWindow?: number;
  maxInputTokens?: number;
  maxOutputTokens?: number;
  manualDisabled: boolean;
  autoDisabled: boolean;
  stale: boolean;
  saved?: boolean;
  last?: CursorProbeResult;
}

export interface CursorToolsState {
  catalogNotice?: string;
  version: string;
  autoDisable: boolean;
  models: CursorToolModel[];
}

function notifyModelChange(view: CursorToolsState): CursorToolsState {
  window.dispatchEvent(new Event("cursor-model-tools-changed"));
  return view;
}

export const cursorToolsApi = {
  state: (providerId: string) =>
    invoke<CursorToolsState>("cursor_model_tools_state", { providerId }),
  catalog: (
    providerId: string,
    version: string,
    force: boolean,
    batch: string,
  ) =>
    invoke<CursorToolsState>("cursor_model_catalog", {
      providerId,
      version,
      force,
      batch,
    }),
  probe: (
    providerId: string,
    version: string,
    batch: string,
    models: string[],
  ) =>
    invoke<CursorToolsState>("cursor_probe_models", {
      providerId,
      version,
      batch,
      models,
    }).then(notifyModelChange),
  cancel: (providerId: string, batch: string) =>
    invoke<void>("cursor_cancel_probe", { providerId, batch }),
  setEnabled: (
    providerId: string,
    version: string,
    model: string,
    enabled: boolean,
  ) =>
    invoke<CursorToolsState>("cursor_set_model_enabled", {
      providerId,
      version,
      model,
      enabled,
    }).then(notifyModelChange),
  setAutoDisable: (providerId: string, enabled: boolean) =>
    invoke<CursorToolsState>("cursor_set_auto_disable", {
      providerId,
      enabled,
    }).then(notifyModelChange),
  saveModel: (
    providerId: string,
    version: string,
    model: string,
    configuredWindow: number,
  ) =>
    invoke<CursorToolsState>("cursor_save_model", {
      providerId,
      version,
      model,
      configuredWindow,
    }).then(notifyModelChange),
};
