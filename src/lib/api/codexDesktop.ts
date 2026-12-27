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
  instance: string | null;
  message: string | null;
}

export const codexDesktopApi = {
  getStatus(installationId: string) {
    return invoke<CodexDesktopStatus>("get_codex_desktop_status", {
      installationId,
    });
  },
  apply(installationId: string, expectedInstance: string | null) {
    return invoke<CodexDesktopConnection>("apply_codex_desktop", {
      installationId,
      expectedInstance,
    });
  },
  getConnection(installationId: string) {
    return invoke<CodexDesktopConnection>("get_codex_desktop_connection", {
      installationId,
    });
  },
};
