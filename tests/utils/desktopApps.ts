import type {
  DesktopAppId,
  DesktopAppStatus,
  DesktopInstallation,
  DesktopOperation,
} from "@/lib/api/desktopApps";

export function desktopInstallation(
  id = "native",
  overrides: Partial<DesktopInstallation> = {},
): DesktopInstallation {
  return {
    id,
    version: "7.1.0",
    build: null,
    location: "/Applications/ChatGPT.app",
    channel: "stable",
    ...overrides,
  };
}

export function desktopStatus(
  id: DesktopAppId,
  overrides: Partial<DesktopAppStatus> = {},
): DesktopAppStatus {
  return {
    id,
    supported: true,
    recoveryPending: false,
    installations: [],
    remoteVersion: "7.2.0",
    remoteVersions: {},
    updates: [],
    userManaged: [],
    unavailable: [],
    localError: null,
    error: null,
    operation: null,
    ...overrides,
  };
}

export function desktopOperation(
  phase: DesktopOperation["phase"],
  sequence: number,
  overrides: Partial<DesktopOperation> = {},
): DesktopOperation {
  return {
    product: "chatgpt-desktop",
    installationId: null,
    id: "first-operation",
    phase,
    sequence,
    received: 0,
    total: null,
    message: null,
    ...overrides,
  };
}
