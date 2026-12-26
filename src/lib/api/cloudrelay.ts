import { invoke } from "@tauri-apps/api/core";
import type { AppId } from "./types";
import type { FetchedModel } from "./model-fetch";

export interface CloudRelayKeyMetadata {
  name?: string | null;
  groupId?: string | null;
  cursorModels?: Record<string, "chat" | "responses">;
  groupName?: string | null;
  platform?: string | null;
  groupRateMultiplier?: string | null;
  detached?: boolean;
  activationDisabledReason?: string | null;
  nativeModel?: string | null;
}

export function isCloudRelayReenableReason(
  reason: CloudRelayKeyMetadata["activationDisabledReason"],
) {
  return reason === "credentialChanged" || reason === "protocolChanged";
}

export interface CloudRelayKey extends CloudRelayKeyMetadata {
  id: string;
  providerId?: string;
  // Local saved connections only. Missing means usage could not be determined.
  usedByApps?: AppId[];
  name: string;
  maskedKey: string;
  status: string;
  expiresAt?: string | null;
  clients?: {
    appId: AppId;
    compatible: boolean;
    reason?: string | null;
  }[];
}

export interface CloudRelayGroup {
  id: string;
  name: string;
  platform: string;
  rateMultiplier: string;
  description?: string | null;
}

export interface CloudRelayStatus {
  phase:
    | "checking"
    | "signedOut"
    | "signedIn"
    | "totpRequired"
    | "browserPending"
    | "offline";
  account?: { id: string; email: string } | null;
  rememberedAccounts?: { id: string; email: string }[];
  keys: CloudRelayKey[];
  browserAvailable: boolean;
  passwordAvailable: boolean;
  capabilitiesKnown?: boolean;
  canChangeGroup?: boolean;
  canUseConsole?: boolean;
  canReadGroupStatus?: boolean;
  sessionRevision?: number;
  browserConsoleAvailable?: boolean;
  noticePending: boolean;
  generation: number;
  persistent: boolean;
  sessionRestorable?: boolean;
  syncing: boolean;
  synchronizedAt?: string | null;
  error?: string | null;
}

const errorKeys = new Set([
  "invalidCredentials",
  "invalidTotp",
  "browserDenied",
  "browserTimedOut",
  "sessionExpired",
  "refreshUncertain",
  "network",
  "rateLimited",
  "credentialStoreUnavailable",
  "clipboardUnavailable",
  "revocationFailed",
]);

export function cloudRelayErrorKey(error: unknown): string {
  if (error === "passwordUnavailable" || error === "browserUnavailable") {
    return `cloudrelay.${error}`;
  }
  return `cloudrelay.errors.${typeof error === "string" && errorKeys.has(error) ? error : "generic"}`;
}

export const cloudRelayApi = {
  models: (app: AppId, providerId: string) =>
    invoke<FetchedModel[]>("cloudrelay_get_provider_models", {
      app,
      providerId,
    }),
  status: () => invoke<CloudRelayStatus>("cloudrelay_get_status"),
  acknowledgeStartupPrompt: () =>
    invoke<void>("cloudrelay_acknowledge_startup_prompt"),
  password: (email: string, password: string) =>
    invoke<CloudRelayStatus>("cloudrelay_login_password", { email, password }),
  verifyTotp: (totpCode: string) =>
    invoke<CloudRelayStatus>("cloudrelay_verify_totp", { totpCode }),
  browser: () => invoke<CloudRelayStatus>("cloudrelay_start_browser_login"),
  cancel: () => invoke<CloudRelayStatus>("cloudrelay_cancel_login"),
  sync: () => invoke<CloudRelayStatus>("cloudrelay_sync_keys"),
  listKeyGroups: (generation: number, keyId: string) =>
    invoke<CloudRelayGroup[]>("cloudrelay_list_key_groups", {
      generation,
      keyId,
    }),
  changeKeyGroup: (generation: number, keyId: string, groupId: string) =>
    invoke<{ status: CloudRelayStatus; synchronized: boolean }>(
      "cloudrelay_change_key_group",
      { generation, keyId, groupId },
    ),
  logout: () => invoke<CloudRelayStatus>("cloudrelay_logout"),
  switchAccount: (generation: number, accountId: string | null) =>
    invoke<CloudRelayStatus>("cloudrelay_switch_account", {
      generation,
      accountId,
    }),
  forgetAccount: (generation: number, accountId: string) =>
    invoke<CloudRelayStatus>("cloudrelay_forget_account", {
      generation,
      accountId,
    }),
  copy: (generation: number, keyId: string, cursorProviderId?: string) =>
    invoke<void>("cloudrelay_copy_key", {
      generation,
      keyId,
      ...(cursorProviderId === undefined ? {} : { cursorProviderId }),
    }),
};
