import { invoke } from "@tauri-apps/api/core";

export interface CodexDesktopConnection {
  installationId: string;
  phase: "idle" | "starting" | "connected" | "needsRestart" | "disconnected";
  message: string | null;
  revision: number;
}

export const codexDesktopApi = {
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
