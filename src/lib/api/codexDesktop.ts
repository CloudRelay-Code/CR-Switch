import { invoke } from "@tauri-apps/api/core";

export interface CodexDesktopConnection {
  installationId: string;
  phase: "idle" | "starting" | "connected" | "needsRestart" | "disconnected";
  message: string | null;
  revision: number;
}

export interface CodexDesktopStatus {
  installationId: string;
  running: "running" | "notRunning" | "unknown";
  message: string | null;
}

export const codexDesktopApi = {
  getStatus(installationId: string) {
    return invoke<CodexDesktopStatus>("get_codex_desktop_status", {
      installationId,
    });
  },
  openNative(installationId: string) {
    return invoke<CodexDesktopStatus>("open_native_codex_desktop", {
      installationId,
    });
  },
  restart(installationId: string) {
    return invoke<CodexDesktopStatus>("restart_codex_desktop", {
      installationId,
    });
  },
  start(installationId: string) {
    return invoke<CodexDesktopConnection>("start_codex_desktop", {
      installationId,
    });
  },
  getConnection(installationId: string) {
    return invoke<CodexDesktopConnection>("get_codex_desktop_connection", {
      installationId,
    });
  },
};
