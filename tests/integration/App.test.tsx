import { Suspense, type ComponentType } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  render,
  screen,
  waitFor,
  fireEvent,
  within,
} from "@testing-library/react";
import { describe, it, expect, beforeEach, vi } from "vitest";
import { http, HttpResponse } from "msw";
import { providersApi } from "@/lib/api/providers";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";
import { consoleKey, credits } from "@/lib/api/relayConsole";
import type { AppMode } from "@/types/proxy";
import { version as appVersion } from "../../package.json";
import {
  getProviders,
  resetProviderState,
  setCurrentProviderId,
  setLiveProviderIds,
  setProviders,
  setSettings,
} from "../msw/state";
import { emitTauriEvent } from "../msw/tauriMocks";
import { server } from "../msw/server";

const toastSuccessMock = vi.fn();
const toastErrorMock = vi.fn();
const toastInfoMock = vi.fn();
const skillsPanelMocks = vi.hoisted(() => ({
  initialViews: [] as string[],
}));
const windowMocks = vi.hoisted(() => ({
  mainWindowVisible: vi.fn<() => boolean | undefined>(),
  isLinux: vi.fn(() => false),
  isMaximized: vi.fn(),
  isFullscreen: vi.fn(),
  isResizable: vi.fn(),
  scaleFactor: vi.fn(),
  setDecorations: vi.fn(async () => {}),
  resizeListeners: new Set<() => void>(),
  onResized: vi.fn(),
  onScaleChanged: vi.fn(),
}));

vi.mock("@/lib/platform", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/platform")>()),
  isLinux: windowMocks.isLinux,
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => windowMocks,
}));

vi.mock("@tauri-apps/api/app", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/app")>()),
  getVersion: async () => appVersion,
}));

vi.mock("@/lib/windowActivity", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/windowActivity")>()),
  getWindowVisibility: windowMocks.mainWindowVisible,
}));

vi.mock("sonner", () => ({
  toast: {
    success: (...args: unknown[]) => toastSuccessMock(...args),
    error: (...args: unknown[]) => toastErrorMock(...args),
    info: (...args: unknown[]) => toastInfoMock(...args),
  },
}));

vi.mock("@/components/providers/ProviderList", () => ({
  ProviderList: ({
    providers,
    appId,
    recommendedProviderIds,
    currentProviderId,
    onSwitch,
    onEdit,
    onDuplicate,
    onConfigureUsage,
    onOpenWebsite,
    onCreate,
    onDelete,
    onRemoveFromConfig,
  }: any) => (
    <div>
      <div
        data-testid="provider-list"
        data-app={appId}
        data-recommended={JSON.stringify(
          Array.from(recommendedProviderIds ?? []).sort(),
        )}
      >
        {JSON.stringify(providers)}
      </div>
      <div data-testid="current-provider">{currentProviderId}</div>
      <button onClick={() => onSwitch(providers[currentProviderId])}>
        switch
      </button>
      <button onClick={() => onEdit(providers[currentProviderId])}>edit</button>
      <button onClick={() => onDuplicate(providers[currentProviderId])}>
        duplicate
      </button>
      <button onClick={() => onConfigureUsage(providers[currentProviderId])}>
        usage
      </button>
      <button onClick={() => onOpenWebsite("https://example.com")}>
        open-website
      </button>
      <button onClick={() => onDelete(Object.values(providers)[0])}>
        delete
      </button>
      <button onClick={() => onRemoveFromConfig?.(Object.values(providers)[0])}>
        remove
      </button>
      <button onClick={() => onCreate?.()}>create</button>
    </div>
  ),
}));

vi.mock("@/components/providers/AddProviderDialog", () => ({
  AddProviderDialog: ({ open, onOpenChange, onSubmit, appId }: any) =>
    open ? (
      <div data-testid="add-provider-dialog" data-app={appId}>
        <button
          onClick={() =>
            onSubmit({
              name: `New ${appId} Provider`,
              settingsConfig: {},
              category: "custom",
              sortIndex: 99,
            })
          }
        >
          confirm-add
        </button>
        <button onClick={() => onOpenChange(false)}>close-add</button>
      </div>
    ) : null,
}));

vi.mock("@/components/providers/EditProviderDialog", async () => {
  const { useUnsavedChangesTracker } = await vi.importActual<
    typeof import("@/lib/unsavedChanges")
  >("@/lib/unsavedChanges");
  // 和真的编辑页一样登记改动（真的由 FullScreenPanel 的 trackUnsavedChanges 负责）
  const Body = ({ provider, appId, modeView, onSubmit, onOpenChange }: any) => (
    <div
      data-testid="edit-provider-dialog"
      data-app={appId}
      data-provider={provider.id}
      data-mode={modeView}
      {...useUnsavedChangesTracker()}
    >
      <input aria-label="edit-field" />
      <button
        onClick={() =>
          onSubmit({
            provider: {
              ...provider,
              name: `${provider.name}-edited`,
            },
            originalId: provider.id,
          })
        }
      >
        confirm-edit
      </button>
      <button onClick={() => onOpenChange(false)}>close-edit</button>
    </div>
  );
  return {
    EditProviderDialog: (props: any) =>
      props.open ? <Body {...props} /> : null,
  };
});

vi.mock("@/components/UsageScriptModal", () => ({
  default: ({ isOpen, provider, onSave, onClose }: any) =>
    isOpen ? (
      <div data-testid="usage-modal">
        <span data-testid="usage-provider">{provider?.id}</span>
        <button onClick={() => onSave("script-code")}>save-script</button>
        <button onClick={() => onClose()}>close-usage</button>
      </div>
    ) : null,
}));

vi.mock("@/components/ConfirmDialog", () => ({
  ConfirmDialog: ({ isOpen, message, onConfirm, onCancel }: any) =>
    isOpen ? (
      <div data-testid="confirm-dialog">
        <div data-testid="confirm-message">{message}</div>
        <button onClick={() => onConfirm()}>confirm-delete</button>
        <button onClick={() => onCancel()}>cancel-delete</button>
      </div>
    ) : null,
}));

vi.mock("@/components/theme-provider", () => ({
  useTheme: () => ({ theme: "system", setTheme: vi.fn() }),
}));

// 设置页要 ThemeProvider，这里只看导航进去时发生了什么
vi.mock("@/components/settings/SettingsPage", () => ({
  SettingsPage: () => <div data-testid="settings-page" />,
}));

vi.mock("@/components/skills/UnifiedSkillsPanel", () => ({
  // v7：Skills 的页头（添加 / 检查更新 / 存储与同步）在面板自己里面
  default: ({ initialView }: { initialView?: string }) => {
    skillsPanelMocks.initialViews.push(initialView ?? "installed");
    return <div data-testid="unified-skills-panel">{initialView}</div>;
  },
}));

vi.mock("@/components/mcp/McpPanel", () => ({
  default: ({ open, onOpenChange }: any) =>
    open ? (
      <div data-testid="mcp-panel">
        <button onClick={() => onOpenChange(false)}>close-mcp</button>
      </div>
    ) : (
      <button onClick={() => onOpenChange(true)}>open-mcp</button>
    ),
}));

vi.mock("@/components/mcp/UnifiedMcpPanel", async () => {
  const { useUnsavedChangesTracker } = await vi.importActual<
    typeof import("@/lib/unsavedChanges")
  >("@/lib/unsavedChanges");
  // 当作一直开着的 MCP 编辑页：输入即登记未保存的修改
  const Body = () => (
    <div data-testid="mcp-editor" {...useUnsavedChangesTracker()}>
      <input aria-label="mcp-field" />
    </div>
  );
  return { default: Body };
});

/** 侧栏里的应用行（v7 侧栏取代了原来页头的应用切换器） */
const sidebarApp = (name: string) =>
  // 首次启动提示是模态对话框，会把侧栏标成 aria-hidden，所以带上 hidden
  within(document.querySelector("nav") as HTMLElement).getByRole("button", {
    name,
    hidden: true,
  });

const renderApp = (AppComponent: ComponentType) => {
  const client = new QueryClient();
  const result = render(
    <QueryClientProvider client={client}>
      <Suspense fallback={<div data-testid="loading">loading</div>}>
        <AppComponent />
      </Suspense>
    </QueryClientProvider>,
  );
  return { ...result, client };
};

function cloudRelayStatus(keys: CloudRelayStatus["keys"]): CloudRelayStatus {
  return {
    phase: "signedIn",
    account: { id: "42", email: "fixture@example.invalid" },
    keys,
    browserAvailable: false,
    passwordAvailable: true,
    noticePending: false,
    generation: 7,
    persistent: true,
    syncing: false,
  };
}

describe("App integration with MSW", () => {
  beforeEach(() => {
    resetProviderState();
    toastSuccessMock.mockReset();
    toastErrorMock.mockReset();
    toastInfoMock.mockReset();
    skillsPanelMocks.initialViews = [];
    windowMocks.mainWindowVisible.mockReset();
    windowMocks.isLinux.mockReturnValue(false);
    windowMocks.isMaximized.mockResolvedValue(false);
    windowMocks.isFullscreen.mockResolvedValue(false);
    windowMocks.isResizable.mockResolvedValue(true);
    windowMocks.scaleFactor.mockResolvedValue(1);
    windowMocks.resizeListeners.clear();
    const listen = async (handler: () => void) => {
      windowMocks.resizeListeners.add(handler);
      return () => windowMocks.resizeListeners.delete(handler);
    };
    windowMocks.onResized.mockImplementation(listen);
    windowMocks.onScaleChanged.mockImplementation(listen);
    localStorage.removeItem("cc-switch-last-view");
    server.use(
      http.post("http://tauri.local/get_route_metrics", () =>
        HttpResponse.json([]),
      ),
      http.post("http://tauri.local/get_usage_trends", () =>
        HttpResponse.json([]),
      ),
    );
    // This suite exercises the full provider-management interface.
    localStorage.setItem("cr-switch-interface", "advanced");
    localStorage.removeItem("cc-switch-last-app");
  });

  async function renderAgy() {
    const i18n = (await import("i18next")).default;
    const zh = (await import("@/i18n/locales/zh.json")).default;
    i18n.addResourceBundle("zh", "translation", { agy: zh.agy }, true, true);
    setSettings({
      firstRunNoticeConfirmed: true,
      newLayoutNoticeConfirmed: true,
      whatsNewSeenVersion: appVersion,
    });
    localStorage.setItem("cc-switch-last-app", "agy");
    const { default: App } = await import("@/App");
    return renderApp(App);
  }

  it("hands the pending agy tray action to the main window exactly once", async () => {
    const pending = [{ app: "agy", intent: "agyNative", token: "opaque" }];
    const writes: unknown[] = [];
    server.use(
      http.post("http://tauri.local/take_tray_navigation", () =>
        HttpResponse.json(pending.shift() ?? null),
      ),
      http.post(
        "http://tauri.local/restore_agy_native_login",
        async ({ request }) => {
          writes.push(await request.json());
          return HttpResponse.json({ kind: "applied" });
        },
      ),
    );
    setSettings({
      firstRunNoticeConfirmed: true,
      newLayoutNoticeConfirmed: true,
      whatsNewSeenVersion: appVersion,
    });
    const { default: App } = await import("@/App");
    const { client } = renderApp(App);
    await screen.findByTestId("confirm-dialog");
    expect(screen.getByTestId("provider-list")).toHaveAttribute(
      "data-app",
      "agy",
    );
    expect(writes).toEqual([]);
    fireEvent.click(screen.getByText("confirm-delete"));
    await waitFor(() =>
      expect(screen.queryByTestId("confirm-dialog")).toBeNull(),
    );
    expect(writes).toEqual([{ token: "opaque" }]);
    await waitFor(() => expect(toastSuccessMock).toHaveBeenCalled());
    await waitFor(() =>
      expect(client.isFetching({ queryKey: ["providers", "agy"] })).toBe(0),
    );
    const invalidate = vi.spyOn(client, "invalidateQueries");
    emitTauriEvent("provider-switched", { appType: "agy", providerId: "" });
    await waitFor(() =>
      expect(invalidate).toHaveBeenCalledWith({
        queryKey: ["providers", "agy"],
      }),
    );
    invalidate.mockRestore();
  }, 15_000);

  it("keeps native login above an empty agy list without enabling a card", async () => {
    await renderAgy();
    const row = await screen.findByTestId("agy-native");
    expect(await within(row).findByText("当前使用")).toBeDisabled();
    const list = await screen.findByTestId("provider-list");
    expect(
      row.compareDocumentPosition(list) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(within(row).getAllByRole("button")).toHaveLength(1);
    expect(list).toHaveTextContent("{}");
  });

  it("restores agy once and keeps the only key card available", async () => {
    setProviders("agy", {
      key: { id: "key", name: "Relay", settingsConfig: {} },
    });
    setCurrentProviderId("agy", "key");
    const calls: unknown[] = [];
    let mode = "gateway";
    server.use(
      http.post("http://tauri.local/get_agy_login_mode", () =>
        HttpResponse.json(mode),
      ),
      http.post(
        "http://tauri.local/restore_agy_native_login",
        async ({ request }) => {
          calls.push(await request.json());
          mode = "native";
          setCurrentProviderId("agy", "");
          return HttpResponse.json({ kind: "applied" });
        },
      ),
    );
    const { client } = await renderAgy();
    await waitFor(() =>
      expect(screen.getByTestId("current-provider")).toHaveTextContent("key"),
    );
    const button = await screen.findByRole("button", { name: "切回官方登录" });
    const invalidate = vi.spyOn(client, "invalidateQueries");
    const tray = vi.spyOn(providersApi, "updateTrayMenu");
    try {
      fireEvent.click(button);
      fireEvent.click(button);
      await waitFor(() =>
        expect(screen.getByTestId("current-provider")).toBeEmptyDOMElement(),
      );
      expect(
        await screen.findByRole("button", { name: "当前使用" }),
      ).toBeDisabled();
      expect(screen.getByTestId("provider-list")).toHaveTextContent("Relay");
      expect(screen.queryByTestId("confirm-dialog")).toBeNull();
      expect(calls).toEqual([{ token: null }]);
      expect(invalidate).toHaveBeenCalledWith({
        queryKey: ["providers", "agy"],
      });
      await waitFor(() => expect(tray).toHaveBeenCalled());
      expect(toastSuccessMock).toHaveBeenCalledWith(
        expect.stringMatching(/新开的 agy.*桌面版请重启.*如未登录/),
        expect.anything(),
      );
    } finally {
      invalidate.mockRestore();
      tray.mockRestore();
    }
  });

  it("cancels without writing, then rejects an expired agy confirmation", async () => {
    const tokens: Array<string | null> = [];
    server.use(
      http.post("http://tauri.local/get_agy_login_mode", () =>
        HttpResponse.json("check"),
      ),
      http.post(
        "http://tauri.local/restore_agy_native_login",
        async ({ request }) => {
          const { token } = (await request.json()) as { token: string | null };
          tokens.push(token);
          return HttpResponse.json(
            token
              ? { kind: "stale" }
              : { kind: "confirm", token: "opaque-" + tokens.length },
          );
        },
      ),
    );
    await renderAgy();
    const button = await screen.findByRole("button", { name: "切回官方登录" });
    fireEvent.click(button);
    expect(await screen.findByTestId("confirm-message")).toHaveTextContent(
      "网关和模型",
    );
    fireEvent.click(screen.getByText("cancel-delete"));
    expect(tokens).toEqual([null]);
    expect(screen.queryByTestId("confirm-dialog")).toBeNull();
    fireEvent.click(button);
    fireEvent.click(await screen.findByText("confirm-delete"));
    await waitFor(() =>
      expect(toastErrorMock).toHaveBeenCalledWith(
        "配置已变化或确认已过期，请重新切回。",
      ),
    );
    await waitFor(() => expect(button).toBeEnabled());
    expect(tokens).toEqual([null, null, "opaque-2"]);
    expect(screen.queryByTestId("confirm-dialog")).toBeNull();
    expect(toastSuccessMock).not.toHaveBeenCalled();
  });

  it.each([
    { failure: "failed write", body: "fixture-private-details", status: 500 },
    {
      failure: "malformed confirmation",
      body: { kind: "confirm" },
      status: 200,
    },
    { failure: "unknown outcome", body: { kind: "other" }, status: 200 },
  ])(
    "keeps the agy action after a $failure and hides backend details",
    async ({ body, status }) => {
      server.use(
        http.post("http://tauri.local/get_agy_login_mode", () =>
          HttpResponse.json("gateway"),
        ),
        http.post("http://tauri.local/restore_agy_native_login", () =>
          HttpResponse.json(body, { status }),
        ),
      );
      await renderAgy();
      const button = await screen.findByRole("button", {
        name: "切回官方登录",
      });
      fireEvent.click(button);
      await waitFor(() =>
        expect(toastErrorMock).toHaveBeenCalledWith(
          "切回官方登录失败，请检查 Antigravity 配置后重试。",
        ),
      );
      await waitFor(() => expect(button).toBeEnabled());
      expect(toastSuccessMock).not.toHaveBeenCalled();
      expect(screen.queryByTestId("confirm-dialog")).toBeNull();
      expect(JSON.stringify(toastErrorMock.mock.calls)).not.toContain(
        "fixture-private-details",
      );
    },
  );

  it.each([
    { failure: "read failure", body: "AGY_READ_FAILED", status: 500 },
    { failure: "unknown mode", body: "unknown", status: 200 },
  ])(
    "allows retry after an agy $failure without claiming native login",
    async ({ body, status }) => {
      let fail = true;
      server.use(
        http.post("http://tauri.local/get_agy_login_mode", () =>
          fail
            ? HttpResponse.json(body, { status })
            : HttpResponse.json("officialCard"),
        ),
      );
      await renderAgy();
      const row = () => within(screen.getByTestId("agy-native"));
      const retry = () => row().getByRole("button", { name: "common.retry" });
      await waitFor(() => {
        expect(row().getByText("无法读取 Antigravity 配置")).toBeVisible();
        expect(row().queryByText("当前使用")).toBeNull();
        expect(row().queryByText("切回官方登录")).toBeNull();
        expect(retry()).toBeEnabled();
      });
      fail = false;
      fireEvent.click(retry());
      await waitFor(() =>
        expect(row().getByRole("button", { name: "官方模式" })).toBeDisabled(),
      );
    },
  );

  it("does not show the agy action for Claude", async () => {
    const { default: App } = await import("@/App");
    renderApp(App);
    expect(await screen.findByTestId("provider-list")).toHaveAttribute(
      "data-app",
      "claude",
    );
    expect(screen.queryByTestId("agy-native")).toBeNull();
  });

  it("drops a late agy confirmation after leaving and returning to the provider page", async () => {
    let release!: () => void;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    server.use(
      http.post("http://tauri.local/get_agy_login_mode", () =>
        HttpResponse.json("check"),
      ),
      http.post("http://tauri.local/restore_agy_native_login", async () => {
        await pending;
        return HttpResponse.json({ kind: "confirm", token: "late" });
      }),
    );
    await renderAgy();
    const button = await screen.findByRole("button", { name: "切回官方登录" });
    const restore = vi.spyOn(providersApi, "restoreAgyNativeLogin");
    try {
      fireEvent.click(button);
      expect(restore).toHaveBeenCalledWith(null);
      fireEvent.click(sidebarApp("Codex"));
      expect(screen.queryByTestId("agy-native")).toBeNull();
      fireEvent.click(sidebarApp("Antigravity"));
      const next = await screen.findByRole("button", { name: "切回官方登录" });
      await waitFor(() => expect(next).toBeEnabled());
      await act(async () => {
        release();
        await restore.mock.results[0].value;
      });
      expect(screen.queryByTestId("confirm-dialog")).toBeNull();
      expect(next).toBeEnabled();
    } finally {
      release();
      restore.mockRestore();
    }
  });

  it("clears an open agy confirmation on page exit without approving it", async () => {
    const calls: unknown[] = [];
    server.use(
      http.post("http://tauri.local/get_agy_login_mode", () =>
        HttpResponse.json("check"),
      ),
      http.post(
        "http://tauri.local/restore_agy_native_login",
        async ({ request }) => {
          calls.push(await request.json());
          return HttpResponse.json({ kind: "confirm", token: "abandoned" });
        },
      ),
    );
    await renderAgy();
    fireEvent.click(
      await screen.findByRole("button", { name: "切回官方登录" }),
    );
    expect(await screen.findByTestId("confirm-dialog")).toBeVisible();
    fireEvent.click(sidebarApp("Codex"));
    expect(screen.queryByTestId("confirm-dialog")).toBeNull();
    fireEvent.click(sidebarApp("Antigravity"));
    const next = await screen.findByRole("button", { name: "切回官方登录" });
    await waitFor(() => expect(next).toBeEnabled());
    expect(screen.queryByTestId("confirm-dialog")).toBeNull();
    expect(calls).toEqual([{ token: null }]);
  });

  it("reports an agy tray refresh failure separately from a successful switch", async () => {
    let mode = "gateway";
    server.use(
      http.post("http://tauri.local/get_agy_login_mode", () =>
        HttpResponse.json(mode),
      ),
      http.post("http://tauri.local/restore_agy_native_login", () => {
        mode = "native";
        return HttpResponse.json({ kind: "applied" });
      }),
      http.post("http://tauri.local/update_tray_menu", () =>
        HttpResponse.json(false),
      ),
    );
    await renderAgy();
    fireEvent.click(
      await screen.findByRole("button", { name: "切回官方登录" }),
    );
    await waitFor(() =>
      expect(toastInfoMock).toHaveBeenCalledWith(
        "托盘刷新失败，请重新打开托盘。",
      ),
    );
    expect(
      await screen.findByRole("button", { name: "当前使用" }),
    ).toBeDisabled();
    expect(toastSuccessMock).toHaveBeenCalledTimes(1);
    expect(toastErrorMock).not.toHaveBeenCalled();
  });

  it("opens proxy groups without launching tools and lets users switch interfaces", async () => {
    localStorage.removeItem("cr-switch-interface");
    setSettings({
      firstRunNoticeConfirmed: true,
      newLayoutNoticeConfirmed: true,
      whatsNewSeenVersion: appVersion,
    });
    server.use(
      http.post("http://tauri.local/cloudrelay_cancel_login", () =>
        HttpResponse.json({
          ...cloudRelayStatus([]),
          account: null,
          phase: "signedOut",
          persistent: false,
        }),
      ),
    );
    const { default: App } = await import("@/App");
    renderApp(App);
    expect(
      await screen.findByRole("heading", { name: "代理组" }, { timeout: 5000 }),
    ).toBeVisible();
    expect(screen.queryByTestId("provider-list")).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(
      screen.queryByText(/一键启动|最近项目|应用中心|打开文件夹/),
    ).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "登录 / 注册" }));
    expect(
      await screen.findByRole("button", { name: "注册账号" }),
    ).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "cloudrelay.later" }));
    fireEvent.click(screen.getByRole("button", { name: "高级模式" }));
    expect(await screen.findByTestId("provider-list")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "返回代理组" }));
    expect(
      await screen.findByRole("heading", { name: "代理组" }),
    ).toBeVisible();
    expect(localStorage.getItem("cr-switch-interface")).toBe("connections");
  }, 15000);

  it("prepares a missing route once, shows the selected line and restores direct mode", async () => {
    localStorage.removeItem("cr-switch-interface");
    let status = cloudRelayStatus([]);
    let route: string | null = null;
    const calls: unknown[] = [];
    server.use(
      http.post("http://tauri.local/cloudrelay_get_status", () =>
        HttpResponse.json(status),
      ),
      http.post("http://tauri.local/get_app_mode", async ({ request }) => {
        const { appType } = (await request.json()) as { appType: string };
        const selected = appType === "codex" ? route : null;
        return HttpResponse.json({
          mode: selected ? "route" : "direct",
          attached: !!selected,
          takeoverDeferred: false,
          routeProviderId: selected,
          directProviderId: null,
        });
      }),
      http.post(
        "http://tauri.local/cloudrelay_prepare_route",
        async ({ request }) => {
          calls.push(await request.json());
          status = {
            ...status,
            generation: 8,
            keys: [
              {
                id: "12",
                providerId: "relay",
                name: "Cloud",
                groupName: "Standard",
                maskedKey: "private-mask",
                platform: "openai",
                status: "active",
                clients: [{ appId: "codex", compatible: true }],
              },
            ],
          };
          setProviders("codex", {
            relay: {
              id: "relay",
              name: "Cloud",
              settingsConfig: {},
              meta: { cloudrelay: { platform: "openai" } },
            },
          });
          return HttpResponse.json(status);
        },
      ),
      http.post(
        "http://tauri.local/set_proxy_takeover_for_app",
        async ({ request }) => {
          const data = (await request.json()) as { route: string | null };
          calls.push(data);
          route = data.route;
          return HttpResponse.json(null);
        },
      ),
    );
    const { default: App } = await import("@/App");
    renderApp(App);
    const auto = await screen.findByRole("button", {
      name: "Codex · 自动配置",
    });
    fireEvent.click(auto);
    fireEvent.click(auto);
    const active = await screen.findByRole("button", {
      name: "Codex · Standard",
      pressed: true,
    });
    await waitFor(() => expect(active).toBeEnabled());
    const sidebar = within(screen.getByRole("navigation", { name: "主导航" }));
    expect(
      sidebar
        .getAllByRole("button")
        .map((button) => button.getAttribute("aria-label")),
    ).toEqual([
      "代理",
      "用量与账单",
      "钱包余额",
      "邀请好友",
      "手机控制",
      "设置",
    ]);
    expect(screen.getByRole("button", { name: "同步线路" })).toBeEnabled();
    fireEvent.click(sidebar.getByRole("button", { name: "用量与账单" }));
    expect(
      await screen.findByRole("heading", { name: "用量与账单" }),
    ).toBeVisible();
    expect(
      await screen.findByRole("button", { name: "用量明细" }),
    ).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Codex · Standard" }),
    ).toBeNull();
    fireEvent.click(sidebar.getByRole("button", { name: "代理" }));
    expect(
      await screen.findByRole("button", {
        name: "Codex · Standard",
        pressed: true,
      }),
    ).toBeVisible();
    expect(document.body.textContent).not.toContain("private-mask");
    fireEvent.click(
      await screen.findByRole("button", { name: "Codex · 直连" }),
    );
    await screen.findByRole("button", { name: "Codex · 直连", pressed: true });
    expect(calls).toEqual([
      { app: "codex", accountId: "42", generation: 7 },
      { appType: "codex", enabled: true, stack: false, route: "relay" },
      { appType: "codex", enabled: false, stack: false, route: null },
    ]);
  });

  it("binds route editors to the clicked app, including a provider shared across apps", async () => {
    localStorage.removeItem("cr-switch-interface");
    localStorage.setItem("cc-switch-last-app", "claude");
    for (const app of ["claude", "codex"] as const) {
      setProviders(app, {
        shared: {
          id: "shared",
          name: "DeepSeek",
          settingsConfig: {},
          category: "custom",
        },
      });
    }
    const { default: App } = await import("@/App");
    renderApp(App);
    const target = await screen.findByRole("button", {
      name: "Codex · DeepSeek",
    });
    fireEvent.contextMenu(target, { button: 2, clientX: 80, clientY: 50 });
    fireEvent.click(await screen.findByRole("menuitem", { name: "编辑线路" }));
    const editor = await screen.findByTestId("edit-provider-dialog");
    expect(editor).toHaveAttribute("data-app", "codex");
    expect(editor).toHaveAttribute("data-provider", "shared");
    expect(editor).toHaveAttribute("data-mode", "route");
    fireEvent.click(screen.getByText("confirm-edit"));
    await waitFor(() =>
      expect(getProviders("codex").shared.name).toBe("DeepSeek-edited"),
    );
    expect(getProviders("claude").shared.name).toBe("DeepSeek");
    fireEvent.click(screen.getByText("close-edit"));
    const group = screen.getByRole("button", {
      name: /^Claude Code/,
      expanded: true,
    });
    fireEvent.contextMenu(group, { button: 2 });
    fireEvent.click(await screen.findByRole("menuitem", { name: "添加线路" }));
    expect(await screen.findByTestId("add-provider-dialog")).toHaveAttribute(
      "data-app",
      "claude",
    );
  });

  it("only retries failed groups and leaves imported routes pending approval alone", async () => {
    localStorage.removeItem("cr-switch-interface");
    const status = cloudRelayStatus([
      {
        id: "1",
        providerId: "shared",
        name: "Shared",
        maskedKey: "hidden",
        status: "active",
        clients: [
          { appId: "claude", compatible: true },
          { appId: "codex", compatible: false, reason: "requiresRouting" },
        ],
      },
    ]);
    for (const app of ["claude", "codex"] as const) {
      setProviders(app, {
        shared: {
          id: "shared",
          name: "Shared",
          settingsConfig: {},
          meta: { cloudrelay: { platform: "composite" } },
        },
      });
    }
    let failed = true;
    const selected = new Set<string>();
    const calls: string[] = [];
    server.use(
      http.post("http://tauri.local/cloudrelay_get_status", () =>
        HttpResponse.json(status),
      ),
      http.post("http://tauri.local/get_app_mode", async ({ request }) => {
        const { appType } = (await request.json()) as { appType: string };
        const active = selected.has(appType);
        return HttpResponse.json({
          mode: active ? "route" : "direct",
          attached: active,
          takeoverDeferred: appType === "gemini",
          routeProviderId: active ? "shared" : null,
          directProviderId: null,
        });
      }),
      http.post(
        "http://tauri.local/set_proxy_takeover_for_app",
        async ({ request }) => {
          const { appType, enabled } = (await request.json()) as {
            appType: string;
            enabled: boolean;
          };
          calls.push(appType);
          if (enabled && (!failed || appType !== "codex"))
            selected.add(appType);
          else selected.delete(appType);
          return HttpResponse.json(null);
        },
      ),
    );
    const { default: App } = await import("@/App");
    renderApp(App);
    const all = await screen.findByRole("button", { name: "全部代理" });
    await waitFor(() => expect(all).toBeEnabled());
    fireEvent.click(all);
    expect(await screen.findByRole("alert")).toHaveTextContent("Codex");
    expect(calls).toEqual(["claude", "codex"]);
    await screen.findByRole("button", {
      name: "Claude Code · Shared",
      pressed: true,
    });
    failed = false;
    await waitFor(() => expect(all).toBeEnabled());
    fireEvent.click(all);
    await screen.findByRole("button", {
      name: "Codex · Shared",
      pressed: true,
    });
    expect(calls).toEqual(["claude", "codex", "codex"]);
    expect(screen.queryByRole("alert")).toBeNull();
    await waitFor(() => expect(all).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "全部直连" }));
    await screen.findByRole("button", { name: "Codex · 直连", pressed: true });
    expect(calls).toEqual(["claude", "codex", "codex", "claude", "codex"]);
    expect(selected.size).toBe(0);
  });

  it("opens the provider page and tells the user which imported routes await confirmation", async () => {
    const i18n = (await import("i18next")).default;
    i18n.addResource(
      "zh",
      "translation",
      "dbUpgrade.takeoverNotice",
      "待接管 {{apps}}",
    );
    server.use(
      http.post("http://tauri.local/get_db_recovery_notice", () =>
        HttpResponse.json(["claude", "codex"]),
      ),
    );
    const { default: App } = await import("@/App");
    renderApp(App);
    expect(await screen.findByTestId("provider-list")).toBeVisible();
    await waitFor(() =>
      expect(toastInfoMock).toHaveBeenCalledWith(
        expect.stringMatching(/Claude.*Codex/),
        expect.objectContaining({ id: "database-recovery-routes" }),
      ),
    );
  }, 15000);

  it.each(["advanced", "connections"])("keeps the database fallback warning visible in %s", async (mode) => {
    localStorage.setItem("cr-switch-interface", mode);
    const { default: App } = await import("@/App");
    const path = "/profiles/old/cc-switch.db";
    renderApp(() => (
      <App databaseWarning={{ kind: "database_warning", path }} />
    ));

    const currentPage = mode === "connections"
      ? await screen.findByRole("heading", { name: "代理组" })
      : await screen.findByTestId("provider-list");
    const originalFolder = within(document.querySelector<HTMLElement>("#content-area")!).getByTitle(path);
    expect(originalFolder).toBeVisible();
    const notice = originalFolder.closest('[role="status"]') as HTMLElement;
    fireEvent.click(
      within(notice).getByRole("button", { name: /关闭|close/i }),
    );
    expect(screen.queryByTitle(path)).toBeNull();
    expect(currentPage).toBeVisible();
  }, 15000);

  it.each(["advanced", "connections"])("switches CloudRelay accounts in %s without launching a browser", async (mode) => {
    localStorage.setItem("cr-switch-interface", mode);
    setSettings({
      firstRunNoticeConfirmed: true,
      newLayoutNoticeConfirmed: true,
      whatsNewSeenVersion: appVersion,
    });
    const first = { id: "42", email: "first@example.invalid" };
    const second = { id: "84", email: "second@example.invalid" };
    let status: CloudRelayStatus = {
      ...cloudRelayStatus([]),
      account: first,
      browserAvailable: true,
      sessionRestorable: true,
      rememberedAccounts: [second],
    };
    const select = vi.fn();
    const browser = vi.fn();
    server.use(
      http.post("http://tauri.local/cloudrelay_get_status", () =>
        HttpResponse.json(status),
      ),
      http.post(
        "http://tauri.local/cloudrelay_switch_account",
        async ({ request }) => {
          select(await request.json());
          status = {
            ...status,
            account: second,
            generation: 8,
            rememberedAccounts: [first],
          };
          return HttpResponse.json(status);
        },
      ),
      http.post("http://tauri.local/cloudrelay_start_browser_login", () => {
        browser();
        return HttpResponse.json(status);
      }),
    );
    localStorage.setItem("cc-switch-last-view", "cloudrelay");
    const { default: App } = await import("@/App");
    renderApp(App);
    if (mode === "connections") {
      fireEvent.click(await screen.findByRole("button", { name: first.email }));
      fireEvent.click(await screen.findByRole("button", { name: "切换账号" }));
    } else {
      await screen.findByText(first.email);
      fireEvent.keyDown(screen.getByRole("button", { name: "更多账户操作" }), {
        key: "Enter",
      });
      fireEvent.click(await screen.findByRole("menuitem", { name: "切换账号" }));
    }
    const picker = await screen.findByRole("dialog", { name: "切换账号" });
    await act(async () => emitTauriEvent("cloudrelay-status-changed", null));
    expect(select).not.toHaveBeenCalled();
    fireEvent.click(
      within(picker).getByRole("button", {
        name: /second@example.invalid.*一键登录/,
      }),
    );
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "切换账号" })).toBeNull(),
    );
    expect(await screen.findByText(second.email)).toBeVisible();
    expect(select).toHaveBeenCalledOnce();
    expect(select).toHaveBeenCalledWith({ generation: 7, accountId: "84" });
    expect(browser).not.toHaveBeenCalled();
  }, 15_000);

  it("opens Help without leaving the provider page and copies the author's WeChat ID", async () => {
    setSettings({
      firstRunNoticeConfirmed: true,
      newLayoutNoticeConfirmed: true,
      whatsNewSeenVersion: appVersion,
    });
    const copy = vi.fn();
    server.use(
      http.post(
        "http://tauri.local/copy_text_to_clipboard",
        async ({ request }) => {
          copy(await request.json());
          return HttpResponse.json(null);
        },
      ),
    );
    const { default: App } = await import("@/App");
    renderApp(App);
    expect(await screen.findByTestId("provider-list")).toBeVisible();

    const navigation = within(
      screen.getByRole("navigation", { name: "nav.mainLabel" }),
    );
    const help = navigation.getByRole("button", { name: "help.title" });
    fireEvent.click(help);
    const dialog = await screen.findByRole("dialog", { name: "help.title" });
    expect(within(dialog).getByText("wyhh233")).toBeVisible();
    fireEvent.click(
      within(dialog).getByRole("button", { name: "help.copyWechat" }),
    );
    await waitFor(() => expect(copy).toHaveBeenCalledWith({ text: "wyhh233" }));
    expect(await within(dialog).findByText("help.copied")).toBeVisible();
    fireEvent.click(
      within(dialog).getByRole("button", { name: "common.close" }),
    );
    await waitFor(() => expect(dialog).not.toBeInTheDocument());
    expect(help).toHaveFocus();
    expect(await screen.findByTestId("provider-list")).toBeVisible();

    fireEvent.click(navigation.getByRole("button", { name: "nav.settings" }));
    fireEvent.click(navigation.getByRole("button", { name: "help.title" }));
    expect(
      await screen.findByRole("dialog", { name: "help.title" }),
    ).toBeVisible();
  });

  it("keeps the provider switch error and offers the author's WeChat ID", async () => {
    setSettings({
      firstRunNoticeConfirmed: true,
      newLayoutNoticeConfirmed: true,
      whatsNewSeenVersion: appVersion,
    });
    server.use(
      http.post("http://tauri.local/switch_provider", () =>
        HttpResponse.text("cannot write client config", { status: 500 }),
      ),
    );
    const { default: App } = await import("@/App");
    renderApp(App);
    await waitFor(() =>
      expect(screen.getByTestId("current-provider")).toHaveTextContent(
        /^claude-1$/,
      ),
    );
    fireEvent.click(await screen.findByRole("button", { name: "switch" }));

    await waitFor(() => {
      const [title, options] = toastErrorMock.mock.lastCall ?? [];
      expect(title).toBe("切换失败");
      expect(options.description).toContain("cannot write client config");
      expect(options.description).toContain("wyhh233");
      expect(options.action.label).toBe("复制");
    });
  }, 15_000);

  it("covers basic provider flows via real hooks", async () => {
    const { default: App } = await import("@/App");
    renderApp(App);

    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "claude-1",
      ),
    );

    fireEvent.click(sidebarApp("Codex"));
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "codex-1",
      ),
    );

    fireEvent.click(screen.getByText("usage"));
    expect(await screen.findByTestId("usage-modal")).toBeInTheDocument();
    fireEvent.click(screen.getByText("save-script"));
    fireEvent.click(screen.getByText("close-usage"));

    fireEvent.click(screen.getByText("create"));
    expect(
      await screen.findByTestId("add-provider-dialog"),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByText("confirm-add"));
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toMatch(
        /New codex Provider/,
      ),
    );

    fireEvent.click(screen.getByText("edit"));
    expect(
      await screen.findByTestId("edit-provider-dialog"),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByText("confirm-edit"));
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toMatch(
        /-edited/,
      ),
    );

    fireEvent.click(screen.getByText("switch"));
    fireEvent.click(screen.getByText("duplicate"));
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toMatch(/copy/),
    );

    fireEvent.click(screen.getByText("open-website"));

    emitTauriEvent("provider-switched", {
      appType: "codex",
      providerId: "codex-2",
    });

    expect(toastErrorMock).not.toHaveBeenCalled();
    expect(toastSuccessMock).toHaveBeenCalled();
  }, 10_000);

  it.each(["advanced", "connections"])("opens checkout once in %s and refreshes credits after payment", async (mode) => {
    localStorage.setItem("cr-switch-interface", mode);
    const balanceText = (value: number) =>
      mode === "connections" ? credits(value, 6) + " ✦" : credits(value) + "✦";
    setSettings({
      firstRunNoticeConfirmed: true,
      newLayoutNoticeConfirmed: true,
      whatsNewSeenVersion: appVersion,
    });
    windowMocks.mainWindowVisible.mockReturnValue(true);
    const status = {
      ...cloudRelayStatus([]),
      account: { id: "42", email: "fixture@example.invalid" },
      canUseConsole: true,
      sessionRevision: 1,
    };
    let balance = 1;
    const createOrder = vi.fn();
    const order = {
      id: 21,
      out_trade_no: "fixture-order",
      status: "PENDING",
      amount: 6,
      pay_amount: 30,
      currency: "CNY",
      payment_type: "alipay",
      expires_at: "2099-01-01T00:00:00Z",
    };
    server.use(
      http.post("http://tauri.local/cloudrelay_get_status", () =>
        HttpResponse.json(status),
      ),
      http.post("http://tauri.local/cloudrelay_public_request", () =>
        HttpResponse.json({ payment_enabled: true }),
      ),
      http.post(
        "http://tauri.local/cloudrelay_console_request",
        async ({ request }) => {
          const { path, data } = (await request.json()) as {
            path: string;
            data: object;
          };
          switch (path) {
            case "/user/profile":
              return HttpResponse.json({ balance });
            case "/support/summary":
              return HttpResponse.json({ unread_tickets: 0 });
            case "/announcements":
              return HttpResponse.json([]);
            case "/payment/checkout-info":
              return HttpResponse.json({
                methods: { alipay: { single_min: 10, currency: "CNY" } },
                balance_recharge_multiplier: 0.2,
              });
            case "/payment/orders":
              createOrder(data);
              return HttpResponse.json({
                ...order,
                order_id: order.id,
                qr_code: "https://pay.example.invalid/scan",
              });
            case "/payment/orders/21":
              return HttpResponse.json(order);
            case "/payment/orders/verify":
              balance = 6;
              return HttpResponse.json({ ...order, status: "COMPLETED" });
            default:
              throw new Error("Unexpected CloudRelay request " + path);
          }
        },
      ),
    );
    const { default: App } = await import("@/App");
    const { client } = renderApp(App);
    const profileKey = [...consoleKey(status), "/user/profile", {}];
    const refreshBalance = (next: number) =>
      act(async () => {
        balance = next;
        await client.invalidateQueries({ queryKey: profileKey });
      });
    const dialog = { name: "CloudRelay 余额不足" };
    await waitFor(() =>
      expect(client.getQueryData(profileKey)).toEqual({ balance: 1 }),
    );
    expect(screen.queryByRole("dialog", dialog)).toBeNull();

    await refreshBalance(0);
    const firstPrompt = await screen.findByRole("dialog", dialog);
    expect(createOrder).not.toHaveBeenCalled();
    fireEvent.click(within(firstPrompt).getByRole("button", { name: "稍后" }));
    await refreshBalance(0);
    expect(screen.queryByRole("dialog", dialog)).toBeNull();

    await refreshBalance(0.1);
    await screen.findByText(balanceText(0.1));
    await refreshBalance(-0.1);
    const checkout = within(await screen.findByRole("dialog", dialog));
    expect(await checkout.findByLabelText("充值金额 (CNY)")).toHaveValue("30");
    expect(createOrder).not.toHaveBeenCalled();
    fireEvent.click(checkout.getByRole("button", { name: "创建充值订单" }));
    expect(
      await checkout.findByRole("img", { name: "付款二维码" }),
    ).toBeVisible();
    expect(createOrder).toHaveBeenCalledTimes(1);
    expect(createOrder).toHaveBeenCalledWith(
      expect.objectContaining({
        amount: 30,
        payment_type: "alipay",
        order_type: "balance",
      }),
    );
    fireEvent.click(checkout.getByRole("button", { name: "查询到账" }));
    expect(await checkout.findByText("已到账")).toBeVisible();
    expect(await screen.findByText(balanceText(6))).toBeInTheDocument();
    fireEvent.click(checkout.getByRole("button", { name: "关闭" }));
    if (mode === "connections") {
      fireEvent.click(screen.getByRole("button", { name: "钱包余额" }));
      await screen.findByRole("heading", { name: "钱包余额" });
      await refreshBalance(0);
      expect(screen.queryByRole("dialog", dialog)).toBeNull();
    } else {
      expect(screen.getByTestId("provider-list")).toBeVisible();
    }
  }, 10_000);

  it("refreshes recommendations after saving a CloudRelay provider edit", async () => {
    const { default: App } = await import("@/App");
    const providers = getProviders("claude");
    providers["claude-1"] = {
      ...providers["claude-1"],
      meta: { cloudrelay: { name: "Fixture CloudRelay Card" } },
    };
    setProviders("claude", providers);
    setCurrentProviderId("claude", "claude-1");
    let compatible = true;
    server.use(
      http.post("http://tauri.local/cloudrelay_get_status", () =>
        HttpResponse.json(
          cloudRelayStatus([
            {
              id: "1",
              providerId: "claude-1",
              name: "Fixture CloudRelay Key",
              maskedKey: "••••",
              status: "active",
              platform: "anthropic",
              clients: [{ appId: "claude", compatible }],
            },
          ]),
        ),
      ),
      http.post("http://tauri.local/update_provider", () => {
        compatible = false;
        return HttpResponse.json(true);
      }),
    );
    renderApp(App);

    await waitFor(() => {
      expect(screen.getByTestId("provider-list")).toHaveTextContent(
        "Fixture CloudRelay Card",
      );
      expect(screen.getByTestId("provider-list")).toHaveAttribute(
        "data-recommended",
        '["claude-1"]',
      );
    });
    fireEvent.click(screen.getByText("edit"));
    await screen.findByTestId("edit-provider-dialog");
    fireEvent.click(screen.getByText("confirm-edit"));
    await waitFor(() =>
      expect(screen.getByTestId("provider-list")).toHaveAttribute(
        "data-recommended",
        "[]",
      ),
    );
  });

  it("recommends current-account cards on both list paths using the effective mode", async () => {
    setSettings({
      firstRunNoticeConfirmed: true,
      newLayoutNoticeConfirmed: true,
      whatsNewSeenVersion: appVersion,
    });
    setProviders("codex", {
      "cr-codex-a": {
        id: "cr-codex-a",
        name: "Current account",
        settingsConfig: {},
        meta: { cloudrelay: {} },
      },
      "cr-codex-b": {
        id: "cr-codex-b",
        name: "Previous account",
        settingsConfig: {},
        meta: { cloudrelay: {} },
      },
    });
    setCurrentProviderId("codex", "cr-codex-a");
    setProviders("kimi", {
      "cr-kimi": {
        id: "cr-kimi",
        name: "Kimi Key",
        settingsConfig: {},
        meta: { cloudrelay: {} },
      },
      "cr-kimi-secondary": {
        id: "cr-kimi-secondary",
        name: "Secondary Kimi Key",
        settingsConfig: {},
        meta: { cloudrelay: {} },
      },
    });
    let codexMode: AppMode = "direct";
    let kimiCompatible = false;
    server.use(
      http.post("http://tauri.local/get_app_mode", async ({ request }) => {
        const { appType } = (await request.json()) as { appType: string };
        if (appType !== "codex") return;
        return HttpResponse.json({
          mode: codexMode,
          attached: codexMode !== "direct",
          routeProviderId: "cr-codex-a",
          directProviderId: "cr-codex-a",
        });
      }),
      http.post("http://tauri.local/cloudrelay_get_status", () =>
        HttpResponse.json(
          cloudRelayStatus([
            {
              id: "1",
              providerId: "cr-codex-a",
              name: "OpenAI Key",
              maskedKey: "••••",
              status: "active",
              platform: "openai",
              clients: [
                {
                  appId: "codex",
                  compatible: codexMode === "route",
                  reason: codexMode === "direct" ? "requiresRouting" : null,
                },
              ],
            },
            {
              id: "2",
              providerId: "cr-kimi",
              name: "Kimi Key",
              maskedKey: "••••",
              status: "active",
              platform: "kimi",
              clients: [{ appId: "kimi", compatible: kimiCompatible }],
            },
            {
              id: "3",
              providerId: "cr-kimi-secondary",
              name: "Secondary Kimi Key",
              maskedKey: "••••",
              status: "active",
              platform: "kimi",
              clients: [{ appId: "kimi", compatible: kimiCompatible }],
            },
          ]),
        ),
      ),
    );
    const { default: App } = await import("@/App");
    const { client } = renderApp(App);

    fireEvent.click(sidebarApp("Codex"));
    await waitFor(() => {
      const list = screen.getByTestId("provider-list");
      expect(list).toHaveAttribute("data-app", "codex");
      expect(list).toHaveTextContent("cr-codex-a");
      expect(list).toHaveTextContent("cr-codex-b");
    });
    fireEvent.click(
      await screen.findByRole("button", { name: /mode\.names\.route/ }),
    );
    await screen.findByRole("button", { name: "mode.activate.route" });
    expect(screen.getByTestId("provider-list")).toHaveAttribute(
      "data-recommended",
      "[]",
    );

    codexMode = "route";
    await act(async () => {
      await client.invalidateQueries({
        queryKey: ["providers", "codex", "mode"],
      });
    });
    await waitFor(() =>
      expect(screen.getByTestId("provider-list")).toHaveAttribute(
        "data-recommended",
        '["cr-codex-a"]',
      ),
    );

    fireEvent.click(
      screen.getByRole("button", { name: /mode\.names\.direct/ }),
    );
    await screen.findByRole("button", { name: "mode.activate.direct" });
    expect(screen.getByTestId("provider-list")).toHaveAttribute(
      "data-recommended",
      '["cr-codex-a"]',
    );

    kimiCompatible = true;
    fireEvent.click(sidebarApp("Kimi Code"));
    await waitFor(() => {
      const list = screen.getByTestId("provider-list");
      expect(list).toHaveAttribute("data-app", "kimi");
      expect(list).toHaveAttribute(
        "data-recommended",
        '["cr-kimi","cr-kimi-secondary"]',
      );
    });

    const statusQueryKey = ["cloudrelay", "status"] as const;
    vi.useFakeTimers();
    try {
      const expiresAt = new Date(Date.now() + 100).toISOString();
      act(() => {
        client.setQueryData<CloudRelayStatus>(
          statusQueryKey,
          (status) =>
            status && {
              ...status,
              keys: status.keys.map((key) =>
                key.providerId === "cr-kimi" ? { ...key, expiresAt } : key,
              ),
            },
        );
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1);
      });
      expect(screen.getByTestId("provider-list")).toHaveAttribute(
        "data-recommended",
        '["cr-kimi","cr-kimi-secondary"]',
      );
      await act(async () => {
        await vi.advanceTimersByTimeAsync(100);
      });
      expect(screen.getByTestId("provider-list")).toHaveAttribute(
        "data-recommended",
        '["cr-kimi-secondary"]',
      );
    } finally {
      vi.useRealTimers();
    }
  });

  it("reads CloudRelay client compatibility again after reopening the page", async () => {
    const { default: App } = await import("@/App");
    setSettings({
      firstRunNoticeConfirmed: true,
      newLayoutNoticeConfirmed: true,
      whatsNewSeenVersion: appVersion,
    });
    const statusQueryKey = ["cloudrelay", "status"] as const;
    let compatible = false;
    let staleResponseBarrier: Promise<void> | undefined;
    let capturedStaleStatus = false;
    server.use(
      http.post("http://tauri.local/cloudrelay_get_status", async () => {
        const compatibleAtDispatch = compatible;
        if (staleResponseBarrier) {
          const barrier = staleResponseBarrier;
          staleResponseBarrier = undefined;
          capturedStaleStatus = true;
          await barrier;
        }

        return HttpResponse.json({
          phase: "signedIn",
          account: { id: "42", email: "fixture@example.invalid" },
          keys: [
            {
              id: "12",
              name: "Claude route fixture",
              maskedKey: "••••",
              status: "active",
              platform: "anthropic",
              clients: [
                {
                  appId: "claude",
                  compatible: compatibleAtDispatch,
                  reason: compatibleAtDispatch ? undefined : "requiresRouting",
                },
              ],
            },
          ],
          browserAvailable: false,
          passwordAvailable: true,
          noticePending: false,
          generation: 7,
          persistent: true,
          syncing: false,
        });
      }),
    );
    const { client } = renderApp(App);
    fireEvent.click(sidebarApp("CloudRelay"));
    fireEvent.click(await screen.findByText("Claude route fixture"));
    expect(await screen.findByText(/保持 CR-Switch 运行/)).toBeInTheDocument();
    await waitFor(() =>
      expect(client.isFetching({ queryKey: statusQueryKey })).toBe(0),
    );

    fireEvent.click(sidebarApp("Codex"));
    await screen.findByTestId("provider-list");

    let releaseStaleStatus!: () => void;
    staleResponseBarrier = new Promise<void>((resolve) => {
      releaseStaleStatus = resolve;
    });
    const pendingStatus = client.refetchQueries({ queryKey: statusQueryKey });
    try {
      await waitFor(() => expect(capturedStaleStatus).toBe(true));
      compatible = true;
      fireEvent.click(sidebarApp("CloudRelay"));
      fireEvent.click(await screen.findByText("Claude route fixture"));
      await waitFor(() =>
        expect(
          client.getQueryData<CloudRelayStatus>(statusQueryKey)?.keys[0]
            ?.clients?.[0]?.compatible,
        ).toBe(true),
      );
      expect(screen.getByRole("combobox")).toHaveValue("claude");
      expect(screen.queryByText(/保持 CR-Switch 运行/)).not.toBeInTheDocument();
    } finally {
      releaseStaleStatus();
      await pendingStatus;
    }
  });

  it("refreshes the route pointer when the proxy fails over to another provider", async () => {
    let routeProviderId = "claude-1";
    let modeRequests = 0;
    server.use(
      http.post("http://tauri.local/get_app_mode", async ({ request }) => {
        const { appType } = (await request.json()) as { appType: string };
        if (appType !== "claude") return;
        modeRequests += 1;
        return HttpResponse.json({
          mode: "route",
          attached: true,
          routeProviderId,
          directProviderId: "claude-1",
        });
      }),
    );

    const { default: App } = await import("@/App");
    renderApp(App);

    await waitFor(() => expect(modeRequests).toBeGreaterThan(0));
    const before = modeRequests;

    // 故障转移只改后端的路由指针，再发 provider-switched
    routeProviderId = "claude-2";
    emitTauriEvent("provider-switched", {
      appType: "claude",
      providerId: "claude-2",
      source: "failover",
    });

    await waitFor(() => expect(modeRequests).toBeGreaterThan(before));
  });

  // 托盘切到绑号的 Grok 官方卡时，后端可能把原 CLI 登录收进授权中心再换号
  it("refreshes the xAI account list and Grok CLI quota after a grokbuild switch", async () => {
    const { default: App } = await import("@/App");
    const { client } = renderApp(App);

    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "claude-1",
      ),
    );

    // 授权中心状态在界面上有观察者，失效后会立刻重查，所以看 invalidateQueries 的调用
    const invalidateSpy = vi.spyOn(client, "invalidateQueries");

    emitTauriEvent("provider-switched", {
      appType: "grokbuild",
      providerId: "grok-official",
    });

    await waitFor(() => {
      expect(invalidateSpy).toHaveBeenCalledWith({
        queryKey: ["managed-auth-status", "xai_oauth"],
      });
      expect(invalidateSpy).toHaveBeenCalledWith({
        queryKey: ["subscription", "quota", "grokbuild"],
      });
    });
  });

  it("resets provider view scroll when switching apps", async () => {
    const { default: App } = await import("@/App");
    const { container } = renderApp(App);

    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "claude-1",
      ),
    );

    const mainScrollContainer = container.querySelector("main") as HTMLElement;
    // 列表的滚动区在模式行下面（切换式应用每个应用一份）
    const providerScrollContainer = () =>
      container.querySelector<HTMLElement>("#main-content");

    expect(mainScrollContainer).not.toBeNull();
    expect(providerScrollContainer()).not.toBeNull();

    mainScrollContainer.scrollTop = 320;
    mainScrollContainer.scrollLeft = 12;
    providerScrollContainer()!.scrollTop = 640;
    providerScrollContainer()!.scrollLeft = 24;

    fireEvent.click(sidebarApp("Codex"));

    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "codex-1",
      ),
    );

    expect(mainScrollContainer.scrollTop).toBe(0);
    expect(mainScrollContainer.scrollLeft).toBe(0);
    expect(providerScrollContainer()!.scrollTop).toBe(0);
    expect(providerScrollContainer()!.scrollLeft).toBe(0);
  }, 10_000);

  it("closes provider panels when navigating away from the app page", async () => {
    const { default: App } = await import("@/App");
    renderApp(App);

    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "claude-1",
      ),
    );

    // 面板只盖住内容区，侧栏还能点：切应用时编辑面板必须关掉，否则 Claude 的
    // 供应商会以 appId=codex 保存进 Codex
    fireEvent.click(screen.getByText("edit"));
    expect(
      await screen.findByTestId("edit-provider-dialog"),
    ).toBeInTheDocument();
    fireEvent.click(sidebarApp("Codex"));
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "codex-1",
      ),
    );
    expect(
      screen.queryByTestId("edit-provider-dialog"),
    ).not.toBeInTheDocument();

    fireEvent.click(screen.getByText("usage"));
    expect(await screen.findByTestId("usage-modal")).toBeInTheDocument();
    fireEvent.click(sidebarApp("nav.usage"));
    await waitFor(() =>
      expect(screen.queryByTestId("usage-modal")).not.toBeInTheDocument(),
    );

    fireEvent.click(sidebarApp("Codex"));
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "codex-1",
      ),
    );
    fireEvent.click(screen.getByText("create"));
    expect(
      await screen.findByTestId("add-provider-dialog"),
    ).toBeInTheDocument();
    fireEvent.keyDown(window, { key: ",", metaKey: true });
    expect(await screen.findByTestId("settings-page")).toBeInTheDocument();
    expect(screen.queryByTestId("add-provider-dialog")).not.toBeInTheDocument();
  }, 10_000);

  it("asks before leaving an editor page with unsaved changes", async () => {
    const { default: App } = await import("@/App");
    renderApp(App);
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "claude-1",
      ),
    );

    // 没改过：照常离开，不问
    fireEvent.click(screen.getByText("edit"));
    fireEvent.click(sidebarApp("Codex"));
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "codex-1",
      ),
    );
    expect(screen.queryByTestId("confirm-dialog")).not.toBeInTheDocument();

    // 改过：先问；继续编辑就留在原页
    // （ConfirmDialog 在这个文件里是 mock：只渲染消息和 confirm-delete / cancel-delete）
    fireEvent.click(screen.getByText("edit"));
    fireEvent.input(screen.getByLabelText("edit-field"), {
      target: { value: "draft" },
    });
    fireEvent.click(sidebarApp("Claude Code"));
    expect(await screen.findByTestId("confirm-message")).toHaveTextContent(
      "common.unsavedLeaveMessage",
    );
    fireEvent.click(screen.getByText("cancel-delete"));
    expect(
      await screen.findByTestId("edit-provider-dialog"),
    ).toBeInTheDocument();
    expect(screen.getByTestId("provider-list").textContent).toContain(
      "codex-1",
    );

    // ⌘, 也问；放弃后才离开
    fireEvent.keyDown(window, { key: ",", metaKey: true });
    expect(await screen.findByTestId("confirm-message")).toHaveTextContent(
      "common.unsavedLeaveMessage",
    );
    fireEvent.click(screen.getByText("confirm-delete"));
    expect(await screen.findByTestId("settings-page")).toBeInTheDocument();
    expect(
      screen.queryByTestId("edit-provider-dialog"),
    ).not.toBeInTheDocument();
  }, 10_000);

  it("keeps the unsaved guard when re-clicking the current page", async () => {
    const { default: App } = await import("@/App");
    renderApp(App);
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "claude-1",
      ),
    );

    fireEvent.click(sidebarApp("MCP"));
    fireEvent.input(await screen.findByLabelText("mcp-field"), {
      target: { value: "draft" },
    });

    // 再点当前页：不离开，所以不问，也不能把未保存登记清掉
    fireEvent.click(sidebarApp("MCP"));
    expect(screen.queryByTestId("confirm-dialog")).not.toBeInTheDocument();
    expect(await screen.findByTestId("mcp-editor")).toBeInTheDocument();

    // 之后真的离开时照样要问
    fireEvent.click(sidebarApp("nav.usage"));
    expect(await screen.findByTestId("confirm-message")).toHaveTextContent(
      "common.unsavedLeaveMessage",
    );
    fireEvent.click(screen.getByText("cancel-delete"));
    expect(await screen.findByTestId("mcp-editor")).toBeInTheDocument();
  }, 10_000);

  it("shows toast when auto sync fails in background", async () => {
    const { default: App } = await import("@/App");
    renderApp(App);

    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "claude-1",
      ),
    );

    expect(() => {
      emitTauriEvent("webdav-sync-status-updated", null);
    }).not.toThrow();
    expect(toastErrorMock).not.toHaveBeenCalled();

    emitTauriEvent("webdav-sync-status-updated", {
      source: "auto",
      status: "error",
      error: "network timeout",
    });

    await waitFor(() => {
      expect(toastErrorMock).toHaveBeenCalled();
    });

    toastErrorMock.mockReset();
    expect(() => {
      emitTauriEvent("s3-sync-status-updated", null);
    }).not.toThrow();
    expect(toastErrorMock).not.toHaveBeenCalled();

    emitTauriEvent("s3-sync-status-updated", {
      source: "auto",
      status: "error",
      error: "s3 timeout",
    });

    await waitFor(() => {
      expect(toastErrorMock).toHaveBeenCalled();
    });
  });

  it("duplicates openclaw providers with a generated key that avoids live-only ids", async () => {
    setProviders("openclaw", {
      deepseek: {
        id: "deepseek",
        name: "DeepSeek",
        websiteUrl: "https://apinebula.ai/VjM74M",
        settingsConfig: {
          baseUrl: "https://api.deepseek.com",
          apiKey: "test-key",
          api: "openai-completions",
          models: [],
        },
        category: "custom",
        sortIndex: 0,
        createdAt: Date.now(),
      },
    });
    setCurrentProviderId("openclaw", "deepseek");
    setLiveProviderIds("openclaw", ["deepseek-copy"]);

    const { default: App } = await import("@/App");
    renderApp(App);

    fireEvent.click(sidebarApp("OpenClaw"));

    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "deepseek",
      ),
    );

    fireEvent.click(screen.getByText("duplicate"));

    await waitFor(() => {
      const providerList = screen.getByTestId("provider-list").textContent;
      expect(providerList).toContain("deepseek-copy-2");
      expect(providerList).toContain("DeepSeek copy");
    });
    const saved = getProviders("openclaw");
    expect(saved["deepseek-copy-2"].websiteUrl).toBe("https://apinebula.ai");
    expect(saved.deepseek.websiteUrl).toBe("https://apinebula.ai/VjM74M");

    expect(toastErrorMock).not.toHaveBeenCalledWith(
      expect.stringContaining("Provider key is required for openclaw"),
    );
  });

  it.each([
    { options: { apiKey: "test-key" } },
    { npm: "@ai-sdk/openai-compatible", models: {} },
    { models: { "glm-5": { name: "GLM 5" } } },
  ])(
    "blocks incomplete OpenCode copies before saving or sorting: %j",
    async (settingsConfig) => {
      localStorage.setItem("cc-switch-last-app", "opencode");
      setProviders("opencode", {
        "opencode-go": {
          id: "opencode-go",
          name: "OpenCode Go",
          settingsConfig,
          sortIndex: 0,
        },
        other: { id: "other", name: "Other", settingsConfig: {}, sortIndex: 1 },
      });
      setCurrentProviderId("opencode", "opencode-go");
      setLiveProviderIds("opencode", ["opencode-go"]);
      const add = vi.spyOn(providersApi, "add");
      const sort = vi.spyOn(providersApi, "updateSortOrder");
      try {
        const { default: App } = await import("@/App");
        renderApp(App);
        await waitFor(() =>
          expect(screen.getByTestId("provider-list").textContent).toContain(
            "opencode-go",
          ),
        );
        fireEvent.click(screen.getByText("duplicate"));
        await waitFor(() =>
          expect(toastErrorMock).toHaveBeenCalledWith(
            "opencode.duplicateRequiresDefinition",
          ),
        );
        expect(add).not.toHaveBeenCalled();
        expect(sort).not.toHaveBeenCalled();
        expect(screen.getByTestId("provider-list").textContent).not.toContain(
          "opencode-go-copy",
        );
      } finally {
        add.mockRestore();
        sort.mockRestore();
      }
    },
  );

  it("duplicates complete OpenCode providers using an unused ID", async () => {
    localStorage.setItem("cc-switch-last-app", "opencode");
    setProviders("opencode", {
      custom: {
        id: "custom",
        name: "Custom",
        sortIndex: 0,
        settingsConfig: {
          npm: "@ai-sdk/openai-compatible",
          models: { "glm-5": { name: "GLM 5" } },
        },
      },
    });
    setCurrentProviderId("opencode", "custom");
    setLiveProviderIds("opencode", ["custom-copy"]);
    const { default: App } = await import("@/App");
    renderApp(App);
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "custom",
      ),
    );
    fireEvent.click(screen.getByText("duplicate"));
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "custom-copy-2",
      ),
    );
    expect(toastErrorMock).not.toHaveBeenCalled();
  });

  it.each([
    { settingsConfig: { settings: { baseURL: "https://native.example" } } },
    {
      settingsConfig: { models: { "glm-5": { name: "GLM 5" } } },
      meta: { opencodeConfigFormat: "v2" as const },
    },
  ])(
    "blocks incomplete native OpenCode copies with a V2 message: %j",
    async ({ settingsConfig, meta }) => {
      localStorage.setItem("cc-switch-last-app", "opencode");
      setProviders("opencode", {
        native: {
          id: "native",
          name: "Native",
          settingsConfig,
          meta,
          sortIndex: 0,
        },
      });
      setCurrentProviderId("opencode", "native");
      setLiveProviderIds("opencode", ["native"]);
      const add = vi.spyOn(providersApi, "add");
      try {
        const { default: App } = await import("@/App");
        renderApp(App);
        await waitFor(() =>
          expect(screen.getByTestId("provider-list").textContent).toContain(
            "native",
          ),
        );
        fireEvent.click(screen.getByText("duplicate"));
        await waitFor(() =>
          expect(toastErrorMock).toHaveBeenCalledWith(
            "opencode.duplicateRequiresNativeDefinition",
          ),
        );
        expect(add).not.toHaveBeenCalled();
      } finally {
        add.mockRestore();
      }
    },
  );

  it("duplicates complete native OpenCode providers using an unused ID", async () => {
    localStorage.setItem("cc-switch-last-app", "opencode");
    setProviders("opencode", {
      native: {
        id: "native",
        name: "Native",
        sortIndex: 0,
        settingsConfig: {
          package: "@opencode/ai/providers/openai",
          models: { "gpt-5": { name: "GPT 5" } },
        },
        meta: { opencodeConfigFormat: "v2" },
      },
    });
    setCurrentProviderId("opencode", "native");
    setLiveProviderIds("opencode", ["native-copy"]);
    const { default: App } = await import("@/App");
    renderApp(App);
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "native",
      ),
    );
    fireEvent.click(screen.getByText("duplicate"));
    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "native-copy-2",
      ),
    );
    expect(toastErrorMock).not.toHaveBeenCalled();
  });

  it("duplicates MiniMax Code providers under a generated unused key", async () => {
    localStorage.setItem("cc-switch-last-app", "mcode");
    const provider = (id: string, name: string) => ({
      id,
      name,
      settingsConfig: {},
      category: "custom" as const,
      sortIndex: 0,
      createdAt: Date.now(),
    });
    setProviders("mcode", {
      kimi: provider("kimi", "Kimi"),
      "kimi-copy": provider("kimi-copy", "Kimi copy"),
    });
    setCurrentProviderId("mcode", "kimi");

    const { default: App } = await import("@/App");
    renderApp(App);

    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "kimi-copy",
      ),
    );
    fireEvent.click(screen.getByText("duplicate"));

    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "kimi-copy-2",
      ),
    );
    expect(toastErrorMock).not.toHaveBeenCalledWith(
      expect.stringContaining("Provider key is required for mcode"),
    );
  });

  it("refreshes MiniMax Code provider membership after removing it from live config", async () => {
    localStorage.setItem("cc-switch-last-app", "mcode");
    let liveConfigManaged = true;
    let providerRequests = 0;
    server.use(
      http.post("http://tauri.local/get_providers", async ({ request }) => {
        const { app } = (await request.json()) as { app: string };
        if (app !== "mcode") return;
        providerRequests += 1;
        return HttpResponse.json({
          custom: {
            id: "custom",
            name: "Custom MiniMax Code",
            settingsConfig: {},
            meta: { liveConfigManaged },
          },
        });
      }),
      http.post(
        "http://tauri.local/remove_provider_from_live_config",
        async ({ request }) => {
          expect(await request.json()).toEqual({ id: "custom", app: "mcode" });
          liveConfigManaged = false;
          return HttpResponse.json(true);
        },
      ),
    );

    const { default: App } = await import("@/App");
    renderApp(App);

    await waitFor(() =>
      expect(screen.getByTestId("provider-list")).toHaveTextContent(
        '"liveConfigManaged":true',
      ),
    );
    const requestsBeforeRemoval = providerRequests;
    fireEvent.click(screen.getByText("remove"));
    fireEvent.click(screen.getByText("confirm-delete"));

    await waitFor(() =>
      expect(screen.queryByTestId("confirm-dialog")).not.toBeInTheDocument(),
    );
    expect(liveConfigManaged).toBe(false);
    await waitFor(() =>
      expect(screen.getByTestId("provider-list")).toHaveTextContent(
        '"liveConfigManaged":false',
      ),
    );
    expect(providerRequests).toBeGreaterThan(requestsBeforeRemoval);
    expect(screen.getByTestId("provider-list")).toHaveTextContent(
      "Custom MiniMax Code",
    );
  });

  it("rereads Kimi's default after a removal is refused for a stale default", async () => {
    localStorage.setItem("cc-switch-last-app", "kimi");
    let kimiCurrent = "kimi-sub";
    let currentRequests = 0;
    server.use(
      http.post("http://tauri.local/get_providers", async ({ request }) => {
        const { app } = (await request.json()) as { app: string };
        if (app !== "kimi") return;
        return HttpResponse.json({
          go: {
            id: "go",
            name: "OpenCode Go",
            settingsConfig: {},
            meta: { liveConfigManaged: true },
          },
          "kimi-sub": {
            id: "kimi-sub",
            name: "Kimi subscription",
            settingsConfig: {},
            meta: { liveConfigManaged: true },
          },
        });
      }),
      http.post(
        "http://tauri.local/get_current_provider",
        async ({ request }) => {
          const { app } = (await request.json()) as { app: string };
          if (app !== "kimi") return;
          currentRequests += 1;
          return HttpResponse.json(kimiCurrent);
        },
      ),
      http.post("http://tauri.local/remove_provider_from_live_config", () =>
        HttpResponse.json(
          "无效输入: Select another default model in Kimi Code before removing this model or provider",
          { status: 500 },
        ),
      ),
    );

    const { default: App } = await import("@/App");
    renderApp(App);

    await waitFor(() =>
      expect(screen.getByTestId("current-provider")).toHaveTextContent(
        "kimi-sub",
      ),
    );
    // 用户在 Kimi Code 里用 /model 换到了 OpenCode Go 的模型，页面还没重读
    kimiCurrent = "go";
    const requestsBeforeRemoval = currentRequests;
    fireEvent.click(screen.getByText("remove"));
    fireEvent.click(screen.getByText("confirm-delete"));

    await waitFor(() =>
      expect(toastErrorMock).toHaveBeenCalledWith(
        "notifications.removeFromConfigFailed",
        expect.objectContaining({
          description: expect.stringMatching(
            /^kimi\.error\.defaultModelInUse\s+.*wyhh233/,
          ),
        }),
      ),
    );
    await waitFor(() =>
      expect(screen.getByTestId("current-provider")).toHaveTextContent("go"),
    );
    expect(currentRequests).toBeGreaterThan(requestsBeforeRemoval);
  });

  it("warns without blocking when removing Pi's global default provider", async () => {
    localStorage.setItem("cc-switch-last-app", "pi");
    setProviders("pi", {
      custom: {
        id: "custom",
        name: "Custom Pi",
        settingsConfig: {
          baseUrl: "https://api.example.com/v1",
          apiKey: "test-key",
          api: "openai-completions",
          models: [{ id: "model-a" }],
        },
        category: "custom",
        sortIndex: 0,
        createdAt: Date.now(),
      },
    });
    server.use(
      http.post("http://tauri.local/get_pi_current_state", () =>
        HttpResponse.json({
          enabledProviderIds: ["custom"],
          defaultProviderId: "custom",
        }),
      ),
    );

    const { default: App } = await import("@/App");
    renderApp(App);

    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "Custom Pi",
      ),
    );
    fireEvent.click(screen.getByText("remove"));

    expect(screen.getByTestId("confirm-message")).toHaveTextContent(
      "confirm.piDefaultProviderWarning",
    );
    fireEvent.click(screen.getByText("confirm-delete"));
    await waitFor(() =>
      expect(screen.queryByTestId("confirm-dialog")).not.toBeInTheDocument(),
    );
  });

  it("shows toast when duplicate cannot load live provider ids", async () => {
    setProviders("openclaw", {
      deepseek: {
        id: "deepseek",
        name: "DeepSeek",
        settingsConfig: {
          baseUrl: "https://api.deepseek.com",
          apiKey: "test-key",
          api: "openai-completions",
          models: [],
        },
        category: "custom",
        sortIndex: 0,
        createdAt: Date.now(),
      },
    });
    setCurrentProviderId("openclaw", "deepseek");

    const liveIdsSpy = vi
      .spyOn(providersApi, "getOpenClawLiveProviderIds")
      .mockRejectedValueOnce(new Error("broken config"));

    const { default: App } = await import("@/App");
    renderApp(App);

    fireEvent.click(sidebarApp("OpenClaw"));

    await waitFor(() =>
      expect(screen.getByTestId("provider-list").textContent).toContain(
        "deepseek",
      ),
    );

    fireEvent.click(screen.getByText("duplicate"));

    await waitFor(() => {
      expect(toastErrorMock).toHaveBeenCalledWith(
        expect.stringContaining("读取配置中的供应商标识失败"),
      );
    });

    expect(screen.getByTestId("provider-list").textContent).not.toContain(
      "deepseek-copy",
    );

    liveIdsSpy.mockRestore();
  });

  it("renders the Skills page with its own header", async () => {
    localStorage.setItem("cc-switch-last-view", "skills");
    const { default: App } = await import("@/App");
    renderApp(App);

    expect(await screen.findByTestId("unified-skills-panel")).toHaveTextContent(
      "installed",
    );
  });

  it("navigates OpenClaw and Hermes pages with underline tabs", async () => {
    const { default: App } = await import("@/App");
    renderApp(App);

    fireEvent.click(sidebarApp("OpenClaw"));
    // 首次启动提示是模态对话框，页面其余部分是 aria-hidden，所以带上 hidden
    const openclawTabs = await screen.findByRole("tablist", {
      name: "OpenClaw",
      hidden: true,
    });
    const pageTabs = within(openclawTabs).getAllByRole("tab", { hidden: true });
    expect(pageTabs.map((tab) => tab.textContent)).toEqual([
      "appPage.providers",
      "appPage.workspace",
      "appPage.openclawConfig",
    ]);
    expect(pageTabs[0]).toHaveAttribute("aria-selected", "true");
    expect(
      screen.queryByRole("group", { name: "OpenClaw", hidden: true }),
    ).not.toBeInTheDocument();

    fireEvent.click(pageTabs[2]);
    const configTabs = await screen.findByRole("tablist", {
      name: "appPage.openclawConfig",
      hidden: true,
    });
    const subTabs = within(configTabs).getAllByRole("tab", { hidden: true });
    expect(subTabs).toHaveLength(3);
    expect(subTabs[0]).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tabpanel", { hidden: true })).toHaveAttribute(
      "aria-labelledby",
      "openclaw-config-env",
    );

    fireEvent.click(sidebarApp("Hermes"));
    const hermesTabs = await screen.findByRole("tablist", {
      name: "Hermes",
      hidden: true,
    });
    const hermesPageTabs = within(hermesTabs).getAllByRole("tab", {
      hidden: true,
    });
    expect(hermesPageTabs.map((tab) => tab.textContent)).toEqual([
      "appPage.providers",
      "appPage.memory",
    ]);

    // 记忆页：页头的 solid 主操作换成「保存」，两份记忆用二级页签
    fireEvent.click(hermesPageTabs[1]);
    const header = document.querySelector("header") as HTMLElement;
    const save = await within(header).findByRole("button", {
      name: "common.save",
      hidden: true,
    });
    expect(save).toHaveAttribute("aria-disabled", "true");
    expect(
      within(header).queryByRole("button", {
        name: /provider.addProvider/,
        hidden: true,
      }),
    ).not.toBeInTheDocument();
    const memoryTabs = await screen.findByRole("tablist", {
      name: "hermes.memory.fileTabs",
      hidden: true,
    });
    expect(
      within(memoryTabs).getAllByRole("tab", { hidden: true }),
    ).toHaveLength(2);
    await waitFor(() =>
      expect(
        screen.getAllByRole("textbox", {
          name: "hermes.memory.editorLabel",
          hidden: true,
        })[0],
      ).toHaveValue("agent notes"),
    );
  });

  it("opens the old skillsDiscovery view as the Discover segment", async () => {
    localStorage.setItem("cc-switch-last-view", "skillsDiscovery");
    const { default: App } = await import("@/App");
    renderApp(App);

    expect(await screen.findByTestId("unified-skills-panel")).toHaveTextContent(
      "discover",
    );
  });

  it("shows all eight native resize cursors and restores existing inline styles", async () => {
    windowMocks.isLinux.mockReturnValue(true);
    setSettings({ useAppWindowControls: true });
    const { default: App } = await import("@/App");
    const { unmount } = renderApp(App);
    const header = document.querySelector("header")!;
    header.style.setProperty("cursor", "help", "important");
    const x = window.innerWidth;
    const y = window.innerHeight;

    await waitFor(() => {
      fireEvent.mouseMove(header, { clientX: x / 2, clientY: 1 });
      expect(header.style.cursor).toBe("ns-resize");
    });
    for (const [clientX, clientY, cursor] of [
      [x / 2, y - 1, "ns-resize"],
      [1, y / 2, "ew-resize"],
      [x - 1, y / 2, "ew-resize"],
      [1, 1, "nwse-resize"],
      [x - 1, y - 1, "nwse-resize"],
      [x - 1, 1, "nesw-resize"],
      [1, y - 1, "nesw-resize"],
    ] as const) {
      fireEvent.mouseMove(header, { clientX, clientY });
      expect(header.style.cursor).toBe(cursor);
      expect(header.style.getPropertyPriority("cursor")).toBe("important");
    }
    fireEvent.mouseMove(header, { clientX: x / 2, clientY: 30 });
    expect(header.style.cursor).toBe("help");
    expect(header.style.getPropertyPriority("cursor")).toBe("important");

    const icon = header.querySelector("svg")!;
    fireEvent.mouseMove(header, { clientX: x / 2, clientY: 1 });
    fireEvent.mouseMove(icon, { clientX: x / 2, clientY: 1 });
    expect(header.style.cursor).toBe("help");
    expect(icon.style.cursor).toBe("ns-resize");
    fireEvent.blur(window);
    expect(icon.style.cursor).toBe("");
    vi.stubGlobal("devicePixelRatio", 2);
    windowMocks.scaleFactor.mockResolvedValue(2);
    try {
      await act(async () => {
        windowMocks.resizeListeners.forEach((handler) => handler());
      });
      fireEvent.mouseMove(header, { clientX: x / 2, clientY: 9 });
      expect(header.style.cursor).toBe("ns-resize");
      fireEvent.mouseMove(header, { clientX: x / 2, clientY: 10 });
      expect(header.style.cursor).toBe("help");
      fireEvent.mouseMove(header, { clientX: x / 2, clientY: 1 });
      unmount();
    } finally {
      vi.unstubAllGlobals();
    }
    expect(header.style.cursor).toBe("help");
  });

  it("lets the top edge resize before Tauri dragging without blocking inner-header or button events", async () => {
    windowMocks.isLinux.mockReturnValue(true);
    setSettings({ useAppWindowControls: true });
    const { default: App } = await import("@/App");
    renderApp(App);
    const header = document.querySelector("header")!;
    await waitFor(() => {
      fireEvent.mouseMove(header, { clientX: 500, clientY: 1 });
      expect(header.style.cursor).toBe("ns-resize");
    });

    // Tauri's drag-region script listens during document bubbling.
    const startDragging = vi.fn();
    const documentMouseDown = vi.fn((event: MouseEvent) => {
      const drag = (event.target as Element).getAttribute(
        "data-tauri-drag-region",
      );
      if (
        drag !== null &&
        drag !== "false" &&
        event.button === 0 &&
        (event.detail === 1 || event.detail === 2)
      ) {
        startDragging();
      }
    });
    document.addEventListener("mousedown", documentMouseDown);
    try {
      for (const detail of [1, 2]) {
        const edgePress = new MouseEvent("mousedown", {
          bubbles: true,
          cancelable: true,
          button: 0,
          detail,
          clientX: 500,
          clientY: 1,
        });
        header.dispatchEvent(edgePress);
        expect(edgePress.defaultPrevented).toBe(false);
      }
      expect(documentMouseDown).not.toHaveBeenCalled();
      expect(startDragging).not.toHaveBeenCalled();
      fireEvent.mouseDown(header, {
        button: 0,
        detail: 1,
        clientX: 500,
        clientY: 30,
      });
      fireEvent.mouseDown(header, { button: 2, clientX: 500, clientY: 1 });
      fireEvent.mouseDown(header.querySelector("button")!, {
        button: 0,
        clientX: 500,
        clientY: 1,
      });
      expect(documentMouseDown).toHaveBeenCalledTimes(3);
      expect(startDragging).toHaveBeenCalledTimes(1);
    } finally {
      document.removeEventListener("mousedown", documentMouseDown);
    }
  });

  it("clears resize hints and leaves events alone when native resizing is unavailable", async () => {
    windowMocks.isLinux.mockReturnValue(true);
    setSettings({ useAppWindowControls: true });
    const { default: App } = await import("@/App");
    renderApp(App);
    const header = document.querySelector("header")!;
    const moveToEdge = () =>
      fireEvent.mouseMove(header, { clientX: 500, clientY: 1 });
    await waitFor(() => {
      moveToEdge();
      expect(header.style.cursor).toBe("ns-resize");
    });
    const documentMouseDown = vi.fn();
    document.addEventListener("mousedown", documentMouseDown);
    try {
      for (const [method, disabledValue] of [
        [windowMocks.isMaximized, true],
        [windowMocks.isFullscreen, true],
        [windowMocks.isResizable, false],
      ] as const) {
        method.mockResolvedValue(disabledValue);
        await act(async () => {
          windowMocks.resizeListeners.forEach((handler) => handler());
        });
        moveToEdge();
        expect(header.style.cursor).toBe("");
        fireEvent.mouseDown(header, { button: 0, clientX: 500, clientY: 1 });
        method.mockResolvedValue(!disabledValue);
        await act(async () => {
          windowMocks.resizeListeners.forEach((handler) => handler());
        });
        moveToEdge();
        expect(header.style.cursor).toBe("ns-resize");
      }
      expect(documentMouseDown).toHaveBeenCalledTimes(3);
    } finally {
      document.removeEventListener("mousedown", documentMouseDown);
    }
  });
});
