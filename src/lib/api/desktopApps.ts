import { invoke } from "@tauri-apps/api/core";

export const DESKTOP_APP_IDS = ["claude-desktop", "chatgpt-desktop"] as const;
export type DesktopAppId = (typeof DESKTOP_APP_IDS)[number];
export type DesktopAction = "install" | "update" | "recover";

export interface DesktopInstallation {
  id: string;
  version: string | null;
  build: string | null;
  channel: string;
  location: string;
}

export interface DesktopOperation {
  id: string;
  product: DesktopAppId;
  installationId: string | null;
  sequence: number;
  phase:
    | "queued"
    | "downloading"
    | "verifying"
    | "awaitingExit"
    | "installing"
    | "rechecking"
    | "completed"
    | "failed"
    | "cancelled";
  received: number;
  total: number | null;
  message: string | null;
}

export interface DesktopAppStatus {
  id: DesktopAppId;
  supported: boolean;
  recoveryPending: boolean;
  installations: DesktopInstallation[];
  remoteVersion: string | null;
  remoteVersions: Record<string, string>;
  updates: string[];
  userManaged: string[];
  unavailable: string[];
  localError: string | null;
  error: string | null;
  errorCode?: "mirrorPackageUnavailable" | null;
  operation: DesktopOperation | null;
}

export const desktopAppsApi = {
  getStatus(id: DesktopAppId, force: boolean, localOnly = false) {
    return invoke<DesktopAppStatus>(
      "get_desktop_app_status",
      localOnly ? { id, force, localOnly: true } : { id, force },
    );
  },
  start(
    id: DesktopAppId,
    action: DesktopAction,
    installationId: string | null,
    expectedVersion: string | null,
  ) {
    return invoke<DesktopOperation>("start_desktop_app_action", {
      id,
      action,
      installationId,
      expectedVersion,
    });
  },
  continueAction(operationId: string) {
    return invoke<DesktopOperation>("continue_desktop_app_action", {
      operationId,
    });
  },
};
