import {
  act,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { emitTauriEvent } from "../msw/tauriMocks";
import {
  desktopInstallation,
  desktopOperation,
  desktopStatus,
} from "../utils/desktopApps";
import {
  card,
  createToolState,
  deferred,
  renderApps,
  resetAppsPageMocks,
  updateAllButton,
} from "./appsPageTestHelpers";
import type { DesktopAppId, DesktopAppStatus } from "@/lib/api/desktopApps";

const mocks = vi.hoisted(() => ({
  getToolVersions: vi.fn(),
  getConfigStatus: vi.fn(),
  getAgyDesktopStatus: vi.fn(),
  probeToolInstallations: vi.fn(),
  listToolInstallations: vi.fn(),
  runToolLifecycleAction: vi.fn(),
  prepareToolUninstall: vi.fn(),
  copyText: vi.fn(),
  info: vi.fn(),
  success: vi.fn(),
  warning: vi.fn(),
  error: vi.fn(),
  settings: {},
  updateSettings: vi.fn(),
  autoSaveSettings: vi.fn(),
  dragEndHandlers: [],
  desktopStatus: { supported: true, installed: true, configured: true },
  agyDesktopStatus: {
    supported: true,
    installed: false,
    version: null,
    installPath: null,
    dataDirExists: false,
  },
  linux: false,
  getStatus: vi.fn(),
  start: vi.fn(),
  continueAction: vi.fn(),
  startCodex: vi.fn(),
  codexConnection: vi.fn(),
}));
vi.mock("@/lib/api", () => ({ settingsApi: mocks }));
vi.mock("@/lib/api/providers", () => ({
  providersApi: { getClaudeDesktopStatus: async () => mocks.desktopStatus },
}));
vi.mock("@/lib/api/desktopApps", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api/desktopApps")>()),
  desktopAppsApi: {
    getStatus: mocks.getStatus,
    start: mocks.start,
    continueAction: mocks.continueAction,
  },
}));
vi.mock("@/lib/api/codexDesktop", () => ({
  codexDesktopApi: {
    start: mocks.startCodex,
    getConnection: mocks.codexConnection,
  },
}));
vi.mock("@/hooks/useSettings", () => ({
  useSettings: () => ({
    settings: mocks.settings,
    updateSettings: mocks.updateSettings,
    autoSaveSettings: mocks.autoSaveSettings,
  }),
}));
vi.mock("sonner", () => ({ toast: mocks }));
vi.mock("@/lib/platform", async (actual) => ({
  ...(await actual<typeof import("@/lib/platform")>()),
  isLinux: () => mocks.linux,
}));

const state = createToolState();
const claude = "claude-desktop";
const chatgpt = "chatgpt-desktop";
const chatName = "ChatGPT Desktop (Codex App)";
let statuses: Record<DesktopAppId, DesktopAppStatus>;

function desktopRow(id: DesktopAppId) {
  const el = document.querySelector<HTMLElement>(`[data-desktop-app="${id}"]`);
  expect(el).not.toBeNull();
  return within(el!);
}

beforeEach(() => {
  resetAppsPageMocks(mocks, state);
  mocks.codexConnection
    .mockReset()
    .mockImplementation(async (installationId: string) => ({
      installationId,
      phase: "idle",
      message: null,
      revision: 0,
    }));
  mocks.startCodex
    .mockReset()
    .mockImplementation(async (installationId: string) => ({
      installationId,
      phase: "starting",
      message: null,
      revision: 1,
    }));
  mocks.linux = false;
  statuses = {
    [claude]: desktopStatus(claude),
    [chatgpt]: desktopStatus(chatgpt, {
      installations: [desktopInstallation()],
      updates: ["native"],
      remoteVersions: { native: "7.2.0" },
    }),
  };
  mocks.getStatus
    .mockReset()
    .mockImplementation(async (id: DesktopAppId) => statuses[id]);
  mocks.start
    .mockReset()
    .mockImplementation(
      async (
        id: DesktopAppId,
        _action: string,
        installationId: string | null,
      ) => desktopOperation("queued", 1, { product: id, installationId }),
    );
  mocks.continueAction
    .mockReset()
    .mockResolvedValue(desktopOperation("awaitingExit", 3));
});

describe("Apps desktop clients", () => {
  it("starts only the explicitly selected Codex desktop and follows its verified connection", async () => {
    statuses[chatgpt] = desktopStatus(chatgpt, {
      installations: [
        desktopInstallation("first"),
        desktopInstallation("second"),
      ],
      userManaged: ["first", "second"],
    });
    await renderApps();
    const row = desktopRow(chatgpt);
    const label = "appsPage.desktop.openWithCrs";
    expect(row.queryByRole("button", { name: label })).toBeNull();
    fireEvent.change(row.getByRole("combobox"), {
      target: { value: "second" },
    });
    expect(mocks.startCodex).not.toHaveBeenCalled();
    fireEvent.click(await row.findByRole("button", { name: label }));
    expect(mocks.startCodex).toHaveBeenCalledWith("second");
    expect(
      await row.findByText("appsPage.desktop.connection.starting"),
    ).toBeInTheDocument();
    act(() =>
      emitTauriEvent("codex-desktop-connection", {
        installationId: "first",
        phase: "connected",
        message: null,
        revision: 4,
      }),
    );
    expect(row.queryByText("appsPage.desktop.connection.connected")).toBeNull();
    act(() =>
      emitTauriEvent("codex-desktop-connection", {
        installationId: "second",
        phase: "needsRestart",
        message: "Finish active work, then quit Codex.",
        revision: 3,
      }),
    );
    expect(
      await row.findByText("Finish active work, then quit Codex."),
    ).toBeInTheDocument();
    expect(
      desktopRow(claude).queryByRole("button", { name: label }),
    ).toBeNull();
    expect(mocks.start).not.toHaveBeenCalled();
  });

  it("ignores a late startup result when the verified window already disconnected", async () => {
    const result = deferred<{
      installationId: string;
      phase: string;
      revision: number;
      message: null;
    }>();
    mocks.startCodex.mockReturnValue(result.promise);
    await renderApps();
    const row = desktopRow(chatgpt);
    fireEvent.click(
      await row.findByRole("button", { name: "appsPage.desktop.openWithCrs" }),
    );
    act(() =>
      emitTauriEvent("codex-desktop-connection", {
        installationId: "native",
        phase: "disconnected",
        message: null,
        revision: 5,
      }),
    );
    await act(async () => {
      result.resolve({
        installationId: "native",
        phase: "starting",
        message: null,
        revision: 4,
      });
    });
    expect(
      row.getByText("appsPage.desktop.connection.disconnected"),
    ).toBeInTheDocument();
    expect(row.queryByText("appsPage.desktop.connection.starting")).toBeNull();
  });

  it("uses real installations for grouping and keeps provider state, CLI actions and sidebar switches independent", async () => {
    state.missing.add("codex");
    await renderApps();
    const installed = within(
      screen.getByRole("region", { name: "appsPage.sectionInstalled" }),
    );
    const absent = within(
      screen.getByRole("region", { name: "appsPage.sectionNotInstalled" }),
    );
    expect(installed.getByText("Codex")).toBeInTheDocument();
    expect(installed.getByText(chatName)).toBeInTheDocument();
    expect(absent.getByText("Claude Desktop")).toBeInTheDocument();
    expect(
      desktopRow(claude).getByText("appsPage.desktopConnected"),
    ).toBeInTheDocument();
    expect(
      desktopRow(claude).getByText("common.notInstalled"),
    ).toBeInTheDocument();
    expect(card("Codex").getAllByRole("switch")).toHaveLength(1);
    expect(
      card("Codex").getByRole("button", { name: "settings.toolInstall" }),
    ).toBeEnabled();
    expect(desktopRow(chatgpt).getByText("7.1.0")).toBeInTheDocument();
    expect(
      desktopRow(chatgpt).getByRole("button", { name: "settings.toolUpdate" }),
    ).toBeEnabled();
  });

  it("confirms a desktop update, reports actual progress and waits for exit and the verified new version", async () => {
    await renderApps();
    expect(card("Codex").getByText("1.0.0")).toBeInTheDocument();
    fireEvent.click(
      desktopRow(chatgpt).getByRole("button", { name: "settings.toolUpdate" }),
    );
    let dialog = within(screen.getByRole("dialog"));
    expect(
      dialog.getByText("appsPage.desktop.mirrorNotice"),
    ).toBeInTheDocument();
    expect(
      dialog.getByText("appsPage.desktop.permissionNotice"),
    ).toBeInTheDocument();
    expect(dialog.queryByText("appsPage.desktop.linuxDependencies")).toBeNull();
    expect(dialog.getByText("7.2.0")).toBeInTheDocument();
    fireEvent.click(dialog.getByRole("button", { name: "common.cancel" }));
    expect(mocks.start).not.toHaveBeenCalled();

    fireEvent.click(
      desktopRow(chatgpt).getByRole("button", { name: "settings.toolUpdate" }),
    );
    dialog = within(screen.getByRole("dialog"));
    await act(async () => {
      fireEvent.click(
        dialog.getByRole("button", { name: "settings.toolUpdate" }),
      );
    });
    expect(mocks.start).toHaveBeenCalledWith(
      chatgpt,
      "update",
      "native",
      "7.2.0",
    );
    expect(mocks.runToolLifecycleAction).not.toHaveBeenCalled();
    expect(
      await desktopRow(chatgpt).findByText("appsPage.desktop.phase.queued"),
    ).toBeInTheDocument();
    act(() =>
      emitTauriEvent(
        "desktop-app-progress",
        desktopOperation("downloading", 2, { received: 1024, total: 4096 }),
      ),
    );
    expect(desktopRow(chatgpt).getByRole("progressbar")).toHaveAttribute(
      "value",
      "1024",
    );
    act(() =>
      emitTauriEvent(
        "desktop-app-progress",
        desktopOperation("awaitingExit", 3),
      ),
    );
    fireEvent.click(
      desktopRow(chatgpt).getByRole("button", {
        name: "appsPage.desktop.continue",
      }),
    );
    await waitFor(() =>
      expect(mocks.continueAction).toHaveBeenCalledWith("first-operation"),
    );
    expect(
      desktopRow(chatgpt).getByText("appsPage.desktop.phase.awaitingExit"),
    ).toBeInTheDocument();
    expect(desktopRow(chatgpt).getByText("7.1.0")).toBeInTheDocument();
    act(() =>
      emitTauriEvent("desktop-app-progress", desktopOperation("rechecking", 4)),
    );
    expect(
      desktopRow(chatgpt).queryByText("appsPage.desktop.phase.completed"),
    ).toBeNull();
    statuses[chatgpt] = desktopStatus(chatgpt, {
      installations: [desktopInstallation("native", { version: "7.2.0" })],
      remoteVersions: { native: "7.2.0" },
      operation: desktopOperation("completed", 5),
    });
    act(() =>
      emitTauriEvent("desktop-app-progress", desktopOperation("completed", 5)),
    );
    await waitFor(() =>
      expect(desktopRow(chatgpt).getByText("7.2.0")).toBeInTheDocument(),
    );
    expect(
      desktopRow(chatgpt).getByText("appsPage.desktop.upToDate"),
    ).toBeInTheDocument();
  });

  it.each(["failed", "cancelled"] as const)(
    "shows the previous local version after a %s operation",
    async (phase) => {
      await renderApps();
      const message =
        phase === "cancelled"
          ? "System authorization cancelled"
          : "Package verification failed";
      act(() =>
        emitTauriEvent(
          "desktop-app-progress",
          desktopOperation(phase, 4, { installationId: "native", message }),
        ),
      );
      await waitFor(() =>
        expect(
          desktopRow(chatgpt).getByRole("button", {
            name: "settings.toolUpdate",
          }),
        ).toBeEnabled(),
      );
      expect(desktopRow(chatgpt).getByText("7.1.0")).toBeInTheDocument();
      expect(desktopRow(chatgpt).getByText(message)).toBeInTheDocument();
      expect(
        desktopRow(chatgpt).queryByText("appsPage.desktop.phase.completed"),
      ).toBeNull();
    },
  );

  it("displays the verified local version immediately after a terminal event while the remote check is pending", async () => {
    await renderApps();
    const remote = deferred<DesktopAppStatus>();
    const completed = desktopOperation("completed", 10, {
      product: chatgpt,
      installationId: "native",
    });
    const local = desktopStatus(chatgpt, {
      installations: [desktopInstallation("native", { version: "7.2.0" })],
      remoteVersion: null,
      operation: completed,
    });
    mocks.getStatus.mockImplementation(
      (id: DesktopAppId, _force: boolean, localOnly?: boolean) =>
        id === chatgpt && localOnly ? Promise.resolve(local) : remote.promise,
    );
    act(() => emitTauriEvent("desktop-app-progress", completed));
    await waitFor(() =>
      expect(desktopRow(chatgpt).getByText("7.2.0")).toBeInTheDocument(),
    );
    expect(mocks.getStatus).toHaveBeenCalledWith(chatgpt, false, true);
    expect(
      desktopRow(chatgpt).getByText("appsPage.desktop.phase.completed"),
    ).toBeInTheDocument();
    expect(
      desktopRow(chatgpt).queryByText("appsPage.desktop.noRelease"),
    ).toBeNull();
    expect(
      desktopRow(chatgpt).queryByRole("button", {
        name: "settings.toolUpdate",
      }),
    ).toBeNull();
    await act(async () => {
      remote.resolve({
        ...local,
        remoteVersion: "7.2.0",
        remoteVersions: { native: "7.2.0" },
      });
    });
    expect(
      desktopRow(chatgpt).getByText("appsPage.desktop.upToDate"),
    ).toBeInTheDocument();
  });

  it("does not show historical completion after the local installation disappeared", async () => {
    statuses[claude] = desktopStatus(claude, {
      operation: desktopOperation("completed", 9, { product: claude }),
    });
    await renderApps();
    expect(
      desktopRow(claude).getByText("common.notInstalled"),
    ).toBeInTheDocument();
    expect(
      desktopRow(claude).queryByText("appsPage.desktop.phase.completed"),
    ).toBeNull();
  });

  it("recovers an interrupted system update through authorization without selecting a release or waiting for the mirror", async () => {
    const old = desktopStatus(claude, {
      installations: [
        desktopInstallation("website", {
          location: "/Applications/Claude.app",
        }),
        desktopInstallation("user", {
          location: "/Users/me/Applications/Claude.app",
        }),
      ],
      recoveryPending: true,
      localError: "Pending system transaction",
      error: "Mirror offline",
      remoteVersion: null,
    });
    statuses[claude] = old;
    const slowerCheck = deferred<DesktopAppStatus>();
    let waitForRefresh = true;
    mocks.getStatus.mockImplementation(
      async (id: DesktopAppId, force: boolean) => {
        if (id === claude && force && waitForRefresh) {
          waitForRefresh = false;
          return slowerCheck.promise;
        }
        return statuses[id];
      },
    );
    await renderApps();
    fireEvent.click(
      screen.getByRole("button", { name: "appsPage.checkUpdates" }),
    );
    const row = desktopRow(claude);
    expect(row.queryByRole("combobox")).toBeNull();
    expect(
      row.queryByRole("button", { name: "settings.toolUpdate" }),
    ).toBeNull();
    fireEvent.click(
      row.getByRole("button", { name: "appsPage.desktop.recover" }),
    );
    let dialog = within(screen.getByRole("dialog"));
    expect(
      dialog.getByText("appsPage.desktop.recoveryNotice"),
    ).toBeInTheDocument();
    expect(
      dialog.getByText("appsPage.desktop.permissionNotice"),
    ).toBeInTheDocument();
    expect(dialog.queryByText("appsPage.desktop.mirrorNotice")).toBeNull();
    fireEvent.click(dialog.getByRole("button", { name: "common.cancel" }));
    expect(mocks.start).not.toHaveBeenCalled();
    mocks.start.mockResolvedValueOnce(
      desktopOperation("awaitingExit", 10, { product: claude, id: "recovery" }),
    );
    fireEvent.click(
      row.getByRole("button", { name: "appsPage.desktop.recover" }),
    );
    dialog = within(screen.getByRole("dialog"));
    await act(async () => {
      fireEvent.click(
        dialog.getByRole("button", { name: "appsPage.desktop.recover" }),
      );
    });
    expect(mocks.start).toHaveBeenCalledWith(claude, "recover", null, null);
    mocks.continueAction.mockResolvedValueOnce(
      desktopOperation("rechecking", 11, { product: claude, id: "recovery" }),
    );
    await act(async () => {
      fireEvent.click(
        row.getByRole("button", { name: "appsPage.desktop.continue" }),
      );
    });
    expect(mocks.continueAction).toHaveBeenCalledWith("recovery");
    statuses[claude] = desktopStatus(claude, {
      installations: [
        desktopInstallation("website", {
          version: "4.1",
          location: "/Applications/Claude.app",
        }),
      ],
      remoteVersions: { website: "4.1" },
    });
    const terminalStatus = deferred<DesktopAppStatus>();
    mocks.getStatus.mockImplementationOnce(() => terminalStatus.promise);
    act(() =>
      emitTauriEvent(
        "desktop-app-progress",
        desktopOperation("completed", 12, { product: claude, id: "recovery" }),
      ),
    );
    expect(
      desktopRow(claude).getByRole("button", {
        name: "appsPage.desktop.recover",
      }),
    ).toBeDisabled();
    await act(async () => {
      terminalStatus.resolve(statuses[claude]);
    });
    await waitFor(() =>
      expect(desktopRow(claude).getByText("4.1")).toBeInTheDocument(),
    );
    await act(async () => {
      slowerCheck.resolve(old);
    });
    expect(
      desktopRow(claude).queryByRole("button", {
        name: "appsPage.desktop.recover",
      }),
    ).toBeNull();
  });

  it("requires a target when two installation identities coexist and preserves each channel's availability", async () => {
    statuses[claude] = desktopStatus(claude, {
      installations: [
        desktopInstallation("website", {
          version: "4.1.0.0",
          channel: "claude-direct",
          location: "Claude_pzs8sxrjxfjjc",
        }),
        desktopInstallation("store", {
          version: "3.9.0.0",
          channel: "claude-store",
          location: "AnthropicPBC.Claude_fnn82j28hfe8t",
        }),
      ],
      updates: ["website"],
      userManaged: ["store"],
      remoteVersion: "4.2.0",
      remoteVersions: { website: "4.2.0.0" },
    });
    await renderApps();
    const row = desktopRow(claude);
    const picker = row.getByRole("combobox", {
      name: "appsPage.desktop.selectInstallation",
    });
    expect(picker).toHaveValue("");
    expect(
      row.getByRole("option", { name: /appsPage\.desktop\.directChannel/ }),
    ).toHaveValue("website");
    expect(row.getByRole("option", { name: /Microsoft Store/ })).toHaveValue(
      "store",
    );
    fireEvent.change(picker, { target: { value: "store" } });
    expect(row.getByText("3.9.0.0")).toBeInTheDocument();
    expect(row.getByText("appsPage.desktop.userManaged")).toBeInTheDocument();
    expect(row.queryByText("appsPage.desktop.channelUnavailable")).toBeNull();
    expect(row.queryByRole("button", { name: "common.retry" })).toBeNull();
    expect(
      row.queryByRole("button", { name: "settings.toolUpdate" }),
    ).toBeNull();
    fireEvent.change(picker, { target: { value: "website" } });
    fireEvent.click(row.getByRole("button", { name: "settings.toolUpdate" }));
    const dialog = within(screen.getByRole("dialog"));
    expect(dialog.getByText("4.2.0.0")).toBeInTheDocument();
    expect(dialog.queryByText("appsPage.desktop.claudeApt")).toBeNull();
    await act(async () => {
      fireEvent.click(
        dialog.getByRole("button", { name: "settings.toolUpdate" }),
      );
    });
    expect(mocks.start).toHaveBeenCalledWith(
      claude,
      "update",
      "website",
      "4.2.0.0",
    );
  });

  it("shows a catalog failure only for the managed Windows Claude installation", async () => {
    statuses[claude] = desktopStatus(claude, {
      installations: [
        desktopInstallation("website", { channel: "claude-direct" }),
        desktopInstallation("store", { channel: "claude-store" }),
      ],
      userManaged: ["store"],
      unavailable: ["website"],
      remoteVersion: null,
      error: "Website mirror timed out",
    });
    await renderApps();
    const row = desktopRow(claude);
    const picker = row.getByRole("combobox");
    fireEvent.change(picker, { target: { value: "store" } });
    expect(row.getByText("appsPage.desktop.userManaged")).toBeInTheDocument();
    expect(row.queryByText("Website mirror timed out")).toBeNull();
    expect(row.queryByRole("button", { name: "common.retry" })).toBeNull();
    fireEvent.change(picker, { target: { value: "website" } });
    expect(row.getByText("Website mirror timed out")).toBeInTheDocument();
    expect(row.getByRole("button", { name: "common.retry" })).toBeEnabled();
  });

  it("keeps the Store channel, last known version and local probe error visible for a sole self-managed copy", async () => {
    statuses[claude] = desktopStatus(claude, {
      installations: [
        desktopInstallation("store", {
          version: "3.9.0.0",
          channel: "claude-store",
          location: "AnthropicPBC.Claude_fnn82j28hfe8t",
        }),
      ],
      userManaged: ["store"],
      remoteVersion: null,
      localError: "Could not read AppX registrations",
    });
    await renderApps();
    const row = desktopRow(claude);
    expect(row.getByText("3.9.0.0")).toBeInTheDocument();
    expect(row.getByText("Microsoft Store")).toBeInTheDocument();
    expect(
      row.getByTitle("AnthropicPBC.Claude_fnn82j28hfe8t"),
    ).toBeInTheDocument();
    expect(row.getByText("appsPage.desktop.userManaged")).toBeInTheDocument();
    expect(
      row.getByText("Could not read AppX registrations"),
    ).toBeInTheDocument();
    expect(
      row.queryByRole("button", { name: "settings.toolUpdate" }),
    ).toBeNull();
    expect(row.queryByRole("button", { name: "common.retry" })).toBeNull();
  });

  it.each([true, false])(
    "leaves installed Linux ChatGPT updates to the user (supported host = %s)",
    async (supported) => {
      mocks.linux = true;
      statuses[chatgpt] = desktopStatus(chatgpt, {
        supported,
        installations: [
          desktopInstallation("chatgpt:amd64", {
            version: "26.1",
            channel: "codex-stable",
            location: "chatgpt:amd64",
          }),
        ],
        userManaged: ["chatgpt:amd64"],
        remoteVersion: null,
      });
      await renderApps();
      const row = desktopRow(chatgpt);
      expect(row.getByText("26.1")).toBeInTheDocument();
      expect(
        row.getByText("appsPage.desktop.linuxPreview"),
      ).toBeInTheDocument();
      expect(row.getByTitle("chatgpt:amd64")).toBeInTheDocument();
      expect(row.getByText("appsPage.desktop.userManaged")).toBeInTheDocument();
      expect(row.queryByText("appsPage.desktopUnsupported")).toBeNull();
      expect(row.queryByText("appsPage.desktop.channelUnavailable")).toBeNull();
      expect(
        row.queryByRole("button", { name: "settings.toolInstall" }),
      ).toBeNull();
      expect(
        row.queryByRole("button", { name: "settings.toolUpdate" }),
      ).toBeNull();
      expect(row.queryByRole("button", { name: "common.retry" })).toBeNull();
    },
  );

  it("recovers the exact target installation when a multi-installation job is already running", async () => {
    statuses[claude] = desktopStatus(claude, {
      installations: [
        desktopInstallation("first", {
          version: "4.0",
          location: "/Applications/Claude.app",
        }),
        desktopInstallation("second", {
          version: "3.0",
          location: "/Users/me/Applications/Claude.app",
        }),
      ],
      updates: ["first", "second"],
      remoteVersions: { first: "4.1", second: "4.1" },
      operation: desktopOperation("verifying", 7, {
        product: claude,
        installationId: "second",
      }),
    });
    await renderApps();
    expect(desktopRow(claude).getByRole("combobox")).toHaveValue("second");
    expect(desktopRow(claude).getByRole("combobox")).toBeDisabled();
    expect(desktopRow(claude).getByText("3.0")).toBeInTheDocument();
    expect(mocks.start).not.toHaveBeenCalled();
  });

  it("keeps the last known version visible on mirror failure and retries the affected product", async () => {
    statuses[chatgpt] = desktopStatus(chatgpt, {
      installations: [desktopInstallation()],
      remoteVersion: null,
      error: "mirror offline",
    });
    statuses[claude] = desktopStatus(claude, {
      localError: "package database unavailable",
    });
    await renderApps();
    expect(desktopRow(chatgpt).getByText("mirror offline")).toBeInTheDocument();
    expect(desktopRow(chatgpt).getByText("7.1.0")).toBeInTheDocument();
    expect(desktopRow(claude).queryByText("common.notInstalled")).toBeNull();
    expect(
      desktopRow(claude).queryByRole("button", {
        name: "settings.toolInstall",
      }),
    ).toBeNull();
    expect(
      desktopRow(claude).getByText("package database unavailable"),
    ).toBeInTheDocument();
    statuses[chatgpt] = desktopStatus(chatgpt, {
      installations: [desktopInstallation()],
      remoteVersions: { native: "7.1.0" },
    });
    fireEvent.click(
      desktopRow(chatgpt).getByRole("button", { name: "common.retry" }),
    );
    await waitFor(() =>
      expect(
        desktopRow(chatgpt).getByText("appsPage.desktop.upToDate"),
      ).toBeInTheDocument(),
    );
    expect(mocks.getStatus).toHaveBeenCalledWith(chatgpt, true);
  });

  it("explains the Claude DEB repository and system dependencies and identifies the unavailable ChatGPT Linux preview", async () => {
    mocks.linux = true;
    statuses[chatgpt] = desktopStatus(chatgpt, {
      remoteVersion: null,
      errorCode: "mirrorPackageUnavailable",
      error: "No regional Linux package",
    });
    await renderApps();
    expect(
      desktopRow(chatgpt).getByText("appsPage.desktop.linuxPreview"),
    ).toBeInTheDocument();
    expect(
      desktopRow(chatgpt).getByText("appsPage.desktop.channelUnavailable"),
    ).toBeInTheDocument();
    expect(
      desktopRow(chatgpt).queryByText("No regional Linux package"),
    ).toBeNull();
    expect(
      desktopRow(chatgpt).queryByRole("button", {
        name: "settings.toolInstall",
      }),
    ).toBeNull();
    fireEvent.click(
      desktopRow(claude).getByRole("button", { name: "settings.toolInstall" }),
    );
    const dialog = within(screen.getByRole("dialog"));
    expect(
      dialog.getByText("appsPage.desktop.linuxDependencies"),
    ).toBeInTheDocument();
    expect(dialog.getByText("appsPage.desktop.claudeApt")).toBeInTheDocument();
    fireEvent.click(dialog.getByRole("button", { name: "common.cancel" }));
    expect(mocks.start).not.toHaveBeenCalled();
  });

  it("keeps unsupported systems and unknown installed versions distinct from missing releases", async () => {
    statuses[claude] = desktopStatus(claude, {
      supported: false,
      remoteVersion: null,
    });
    statuses[chatgpt] = desktopStatus(chatgpt, {
      installations: [
        desktopInstallation("native", { version: null, build: "32706" }),
      ],
      unavailable: ["native"],
      error: "Mirror timeout",
      errorCode: null,
      remoteVersion: null,
    });
    await renderApps();
    expect(
      desktopRow(claude).getByText("appsPage.desktopUnsupported"),
    ).toBeInTheDocument();
    expect(
      desktopRow(claude).queryByRole("button", {
        name: "settings.toolInstall",
      }),
    ).toBeNull();
    expect(
      desktopRow(chatgpt).getByText("appsPage.desktop.versionUnknown"),
    ).toBeInTheDocument();
    expect(desktopRow(chatgpt).getByText("Mirror timeout")).toBeInTheDocument();
    expect(
      desktopRow(chatgpt).queryByText("appsPage.desktop.channelUnavailable"),
    ).toBeNull();
  });

  it("only updates CLI tools from the batch button and checks both desktops upon manual refresh", async () => {
    const { checkToolUpdatesInBackground } = await import(
      "@/components/apps/useToolManagement"
    );
    await checkToolUpdatesInBackground();
    expect(mocks.getStatus).not.toHaveBeenCalled();
    await renderApps();
    fireEvent.click(updateAllButton());
    await waitFor(() =>
      expect(mocks.runToolLifecycleAction).toHaveBeenCalledTimes(3),
    );
    expect(
      mocks.runToolLifecycleAction.mock.calls.map(([names]) => names),
    ).toEqual([["claude"], ["codex"], ["gemini"]]);
    expect(mocks.start).not.toHaveBeenCalled();
    const refresh = screen.getByRole("button", {
      name: "appsPage.checkUpdates",
    });
    await waitFor(() => expect(refresh).toBeEnabled());
    fireEvent.click(refresh);
    await waitFor(() =>
      expect(mocks.getStatus).toHaveBeenCalledWith(chatgpt, true),
    );
    expect(mocks.getStatus).toHaveBeenCalledWith(claude, true);
  });
});
