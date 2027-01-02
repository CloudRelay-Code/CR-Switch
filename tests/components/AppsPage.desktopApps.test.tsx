import {
  act,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { emitTauriEvent } from "../msw/tauriMocks";
import { renderWithQueryClient } from "../utils/testQueryClient";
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
  applyCodex: vi.fn(),
  codexConnection: vi.fn(),
  codexStatus: vi.fn(),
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
    apply: mocks.applyCodex,
    getConnection: mocks.codexConnection,
    getStatus: mocks.codexStatus,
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
  mocks.codexStatus
    .mockReset()
    .mockImplementation(async (installationId: string) => ({
      installationId,
      running: "notRunning",
      instance: null,
      message: null,
    }));
  mocks.codexConnection
    .mockReset()
    .mockImplementation(async (installationId: string) => ({
      installationId,
      phase: "idle",
      message: null,
      revision: 0,
    }));
  mocks.applyCodex
    .mockReset()
    .mockImplementation(async (installationId: string) => {
      mocks.codexStatus.mockResolvedValue({
        installationId,
        running: "running",
        instance: "next",
        message: null,
      });
      return { installationId, phase: "starting", message: null, revision: 1 };
    });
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
  it("starts only the selected native installation and keeps its connection status independent", async () => {
    statuses[chatgpt] = desktopStatus(chatgpt, {
      installations: [
        desktopInstallation("first"),
        desktopInstallation("second"),
      ],
      userManaged: ["first", "second"],
    });
    mocks.applyCodex.mockImplementationOnce(async (installationId: string) => {
      mocks.codexStatus.mockResolvedValue({
        installationId,
        running: "running",
        instance: "next",
        message: null,
      });
      return { installationId, phase: "idle", message: null, revision: 1 };
    });
    await renderApps();
    const row = desktopRow(chatgpt);
    expect(mocks.codexStatus).not.toHaveBeenCalled();
    fireEvent.change(row.getByRole("combobox"), {
      target: { value: "second" },
    });
    expect(await row.findByText("appsPage.desktop.notRunning")).toBeVisible();
    expect(row.queryByText("appsPage.desktop.restartHint")).toBeNull();
    fireEvent.click(
      row.getByRole("button", { name: "appsPage.desktop.start" }),
    );
    await waitFor(() =>
      expect(mocks.applyCodex).toHaveBeenCalledWith("second", null),
    );
    expect(await row.findByText("appsPage.desktop.running")).toBeVisible();
    expect(
      row.getByRole("button", { name: "appsPage.desktop.restart" }),
    ).toBeEnabled();
    expect(row.queryByText("appsPage.desktop.connection.connected")).toBeNull();
    expect(row.queryByText("appsPage.desktop.openWithCrs")).toBeNull();
  });

  it("offers restart for a running desktop, blocks repeat actions and reports the backend error", async () => {
    mocks.codexStatus.mockResolvedValue({
      installationId: "native",
      running: "running",
      instance: "first",
      message: null,
    });
    const result = deferred<never>();
    mocks.applyCodex.mockReturnValue(result.promise);
    await renderApps();
    const row = desktopRow(chatgpt);
    expect(await row.findByText("appsPage.desktop.running")).toBeVisible();
    const restart = row.getByRole("button", {
      name: "appsPage.desktop.restart",
    });
    expect(row.getByText("appsPage.desktop.restartHint")).toBeVisible();
    expect(restart).toHaveAccessibleDescription("appsPage.desktop.restartHint");
    fireEvent.click(restart);
    const progress = await row.findByRole("button", {
      name: "appsPage.desktop.restarting",
    });
    expect(progress).toBeDisabled();
    expect(
      row.getByRole("button", { name: "settings.toolUpdate" }),
    ).toBeDisabled();
    fireEvent.click(progress);
    expect(
      row.queryByRole("button", { name: "appsPage.desktop.openWithCrs" }),
    ).toBeNull();
    await act(async () =>
      result.reject(new Error("The installed desktop changed during restart.")),
    );
    expect((await row.findByRole("alert")).textContent).toBe(
      "The installed desktop changed during restart.",
    );
    expect(mocks.applyCodex.mock.calls).toEqual([["native", "first"]]);
  });

  it.each([
    ["running", "restart", "restarting"],
    ["notRunning", "start", "starting"],
  ])(
    "retains the shared %s action label across remounts",
    async (running, label, pending) => {
      const { AppsPage } = await import("@/components/apps/AppsPage");
      mocks.codexStatus.mockResolvedValue({
        installationId: "native",
        running,
        instance: running === "running" ? "first" : null,
        message: null,
      });
      const result = deferred<never>();
      mocks.applyCodex.mockReturnValue(result.promise);
      const view = renderWithQueryClient(<AppsPage key="first" />);
      fireEvent.click(
        await screen.findByRole("button", {
          name: "appsPage.desktop." + label,
        }),
      );
      await waitFor(() => expect(mocks.applyCodex).toHaveBeenCalledOnce());
      view.rerender(<AppsPage key="second" />);
      try {
        expect(
          await screen.findByRole("button", {
            name: "appsPage.desktop." + pending,
          }),
        ).toBeDisabled();
        expect(mocks.codexStatus).toHaveBeenCalledOnce();
      } finally {
        await act(async () => result.reject(new Error("changed")));
      }
      expect(
        await screen.findByRole("button", {
          name: "appsPage.desktop." + label,
        }),
      ).toBeEnabled();
      expect(mocks.applyCodex).toHaveBeenCalledOnce();
    },
  );

  it("shows a shared registration error once and never starts an unknown desktop", async () => {
    const message =
      "Cannot identify a unique registered Codex desktop application";
    mocks.codexStatus.mockResolvedValue({
      installationId: "native",
      running: "unknown",
      message,
    });
    mocks.codexConnection.mockResolvedValue({
      installationId: "native",
      phase: "disconnected",
      message,
      revision: 2,
    });
    await renderApps();
    const row = desktopRow(chatgpt);
    await row.findByText("appsPage.desktop.runningUnknown");
    expect(row.getAllByText(message)).toHaveLength(1);
    fireEvent.click(
      row.getByRole("button", { name: "appsPage.desktop.checkRunning" }),
    );
    expect(mocks.applyCodex).not.toHaveBeenCalled();
  });

  it("offers a status check when the selected native process cannot be identified", async () => {
    mocks.codexStatus.mockResolvedValueOnce({
      installationId: "native",
      running: "unknown",
      message: "Two installations matched.",
    });
    await renderApps();
    const row = desktopRow(chatgpt);
    expect(await row.findByText("Two installations matched.")).toBeVisible();
    expect(
      row.queryByRole("button", { name: "appsPage.desktop.restart" }),
    ).toBeNull();
    fireEvent.click(
      row.getByRole("button", { name: "appsPage.desktop.checkRunning" }),
    );
    expect(await row.findByText("appsPage.desktop.notRunning")).toBeVisible();
    expect(
      row.getByRole("button", { name: "appsPage.desktop.start" }),
    ).toBeEnabled();
    expect(mocks.applyCodex).not.toHaveBeenCalled();
  });

  it("only rechecks a running process with no verified instance", async () => {
    mocks.codexStatus.mockResolvedValueOnce({
      installationId: "native",
      running: "running",
      instance: null,
      message: null,
    });
    await renderApps();
    const row = desktopRow(chatgpt);
    await row.findByText("appsPage.desktop.runningUnknown");
    fireEvent.click(
      row.getByRole("button", { name: "appsPage.desktop.checkRunning" }),
    );
    expect(await row.findByText("appsPage.desktop.notRunning")).toBeVisible();
    expect(mocks.applyCodex).not.toHaveBeenCalled();
  });

  it("keeps a launch result when the next process check fails", async () => {
    mocks.applyCodex.mockImplementationOnce(async (installationId: string) => {
      mocks.codexStatus.mockRejectedValueOnce(new Error("Probe unavailable"));
      return {
        installationId,
        phase: "needsRestart",
        message: "Management handshake timed out.",
        revision: 2,
      };
    });
    await renderApps();
    const row = desktopRow(chatgpt);
    fireEvent.click(
      await row.findByRole("button", { name: "appsPage.desktop.start" }),
    );
    expect(await row.findByText("Probe unavailable")).toBeVisible();
    expect(row.getByText("appsPage.desktop.runningUnknown")).toBeVisible();
    expect(
      await row.findByText("appsPage.desktop.connection.needsRestart"),
    ).toBeVisible();
    expect(row.getByText("Management handshake timed out.")).toBeVisible();
    expect(row.queryByRole("alert")).toBeNull();
    expect(mocks.applyCodex.mock.calls).toEqual([["native", null]]);
  });

  it("tracks external desktop launches and exits while the page is visible", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      await renderApps();
      const row = desktopRow(chatgpt);
      expect(await row.findByText("appsPage.desktop.notRunning")).toBeVisible();
      const visibility = vi.spyOn(document, "visibilityState", "get");
      const beforeHide = mocks.codexStatus.mock.calls.length;
      try {
        visibility.mockReturnValue("hidden");
        await act(async () => {
          document.dispatchEvent(new Event("visibilitychange"));
          await vi.advanceTimersByTimeAsync(15000);
        });
        expect(mocks.codexStatus).toHaveBeenCalledTimes(beforeHide);
      } finally {
        visibility.mockRestore();
        await act(async () => {
          document.dispatchEvent(new Event("visibilitychange"));
        });
      }
      mocks.codexStatus.mockResolvedValueOnce({
        installationId: "native",
        running: "running",
        instance: "first",
        message: null,
      });
      await act(async () => vi.advanceTimersByTimeAsync(5000));
      expect(
        await row.findByRole("button", { name: "appsPage.desktop.restart" }),
      ).toBeEnabled();
      await act(async () => vi.advanceTimersByTimeAsync(5000));
      expect(
        await row.findByRole("button", { name: "appsPage.desktop.start" }),
      ).toBeEnabled();
      expect(mocks.applyCodex).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps the verified launch result when a process check finishes late", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      await renderApps();
      const row = desktopRow(chatgpt);
      expect(await row.findByText("appsPage.desktop.notRunning")).toBeVisible();
      const probe = deferred<{
        installationId: string;
        running: string;
        message: null;
      }>();
      mocks.applyCodex.mockImplementationOnce(
        async (installationId: string) => {
          mocks.codexStatus.mockResolvedValue({
            installationId,
            running: "running",
            instance: "next",
            message: null,
          });
          return {
            installationId,
            phase: "connected",
            revision: 2,
            message: null,
          };
        },
      );
      mocks.codexStatus.mockReturnValueOnce(probe.promise);
      await act(async () => vi.advanceTimersByTimeAsync(5000));
      expect(mocks.codexStatus).toHaveBeenCalledTimes(2);
      fireEvent.click(
        row.getByRole("button", { name: "appsPage.desktop.start" }),
      );
      expect(await row.findByText("appsPage.desktop.running")).toBeVisible();
      await act(async () =>
        probe.resolve({
          installationId: "native",
          running: "notRunning",
          message: null,
        }),
      );
      expect(
        row.getByRole("button", { name: "appsPage.desktop.restart" }),
      ).toBeEnabled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("recovers the terminal connection message when the completion event is missed", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      await renderApps();
      const row = desktopRow(chatgpt);
      fireEvent.click(
        await row.findByRole("button", {
          name: "appsPage.desktop.start",
        }),
      );
      expect(
        await row.findByText("appsPage.desktop.connection.starting"),
      ).toBeVisible();
      mocks.codexConnection.mockResolvedValue({
        installationId: "native",
        phase: "disconnected",
        message: "The desktop connection closed.",
        revision: 3,
      });
      await act(async () => vi.advanceTimersByTimeAsync(5000));
      expect(
        await row.findByText("The desktop connection closed."),
      ).toBeVisible();
      expect(
        row.getByRole("button", { name: "appsPage.desktop.restart" }),
      ).toBeEnabled();
      expect(mocks.applyCodex).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });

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
    const label = "appsPage.desktop.start";
    expect(row.queryByRole("button", { name: label })).toBeNull();
    fireEvent.change(row.getByRole("combobox"), {
      target: { value: "second" },
    });
    expect(mocks.applyCodex).not.toHaveBeenCalled();
    fireEvent.click(await row.findByRole("button", { name: label }));
    await waitFor(() =>
      expect(mocks.applyCodex).toHaveBeenCalledWith("second", null),
    );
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
    mocks.applyCodex.mockReturnValue(result.promise);
    await renderApps();
    const row = desktopRow(chatgpt);
    fireEvent.click(
      await row.findByRole("button", { name: "appsPage.desktop.start" }),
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
    const downloading = desktopRow(chatgpt).getByRole("progressbar", {
      name: "appsPage.desktop.phase.downloading",
    });
    expect(downloading).toHaveAttribute("value", "1024");
    expect(downloading).toHaveAttribute("max", "4096");
    expect(
      desktopRow(chatgpt).getByText("1.0 KB / 4.0 KB"),
    ).toBeInTheDocument();
    expect(desktopRow(chatgpt).getByText("25%")).toBeInTheDocument();

    const fullDownload = { received: 4096, total: 4096 };
    act(() =>
      emitTauriEvent(
        "desktop-app-progress",
        desktopOperation("verifying", 3, fullDownload),
      ),
    );
    expect(
      desktopRow(chatgpt).getByText("appsPage.desktop.phase.verifying"),
    ).toBeInTheDocument();
    expect(desktopRow(chatgpt).getByText("100%")).toBeInTheDocument();
    act(() =>
      emitTauriEvent(
        "desktop-app-progress",
        desktopOperation("awaitingExit", 4, fullDownload),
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
      emitTauriEvent(
        "desktop-app-progress",
        desktopOperation("rechecking", 5, fullDownload),
      ),
    );
    expect(
      desktopRow(chatgpt).getByText("appsPage.desktop.phase.rechecking"),
    ).toBeInTheDocument();
    expect(
      desktopRow(chatgpt).getByRole("progressbar", {
        name: "appsPage.desktop.downloadComplete",
      }),
    ).toHaveAttribute("value", "4096");
    expect(
      desktopRow(chatgpt).queryByText("appsPage.desktop.phase.completed"),
    ).toBeNull();
    statuses[chatgpt] = desktopStatus(chatgpt, {
      installations: [desktopInstallation("native", { version: "7.2.0" })],
      remoteVersions: { native: "7.2.0" },
      operation: desktopOperation("completed", 6, fullDownload),
    });
    act(() =>
      emitTauriEvent(
        "desktop-app-progress",
        desktopOperation("completed", 6, fullDownload),
      ),
    );
    await waitFor(() =>
      expect(desktopRow(chatgpt).getByText("7.2.0")).toBeInTheDocument(),
    );
    expect(
      desktopRow(chatgpt).getByText("appsPage.desktop.upToDate"),
    ).toBeInTheDocument();
    expect(desktopRow(chatgpt).queryByRole("progressbar")).toBeNull();
  });

  it("restores a finished download while checking a fresh installation", async () => {
    statuses[chatgpt] = desktopStatus(chatgpt, {
      operation: desktopOperation("rechecking", 8, {
        received: 4096,
        total: 4096,
      }),
    });
    await renderApps();
    const row = desktopRow(chatgpt);
    expect(
      row.getByText("appsPage.desktop.phase.rechecking"),
    ).toBeInTheDocument();
    expect(
      row.getByRole("progressbar", {
        name: "appsPage.desktop.downloadComplete",
      }),
    ).toHaveAttribute("value", "4096");
    expect(row.queryByText("common.notInstalled")).toBeNull();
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
