import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

type PanelWindow = Window & {
  __crsDesktopRequest: (
    route: string,
    payload: Record<string, unknown>,
  ) => Promise<unknown>;
  __crsDesktopOpenPanel: (page?: string) => void;
  __crsDesktopClosePanel: () => void;
};

const desktop = window as PanelWindow & typeof globalThis;
const defaultRequest = async (
  route: string,
  input: Record<string, unknown>,
) => {
  if (route === "/providers/list") {
    return {
      status: "ok",
      providers: [{ id: "desk", name: "Desktop model" }],
      current: "desk",
    };
  }
  if (route === "/weixin-connect" && input.action === "state") {
    return {
      status: "ok",
      settings: {},
      loggedIn: false,
      connection: { state: "stopped" },
    };
  }
  if (route === "/weixin-connect" && input.action === "catalog")
    return { status: "ok", catalog: { models: [] } };
  if (route === "/remote-control" && input.action === "status") {
    return { status: "ok", running: false, lan: {}, devices: [] };
  }
  if (route === "/remote-control/robots") return { status: "ok" };
  throw new Error("Unexpected test route " + route);
};
const request = vi.fn(defaultRequest);

beforeEach(async () => {
  vi.resetModules();
  request.mockReset().mockImplementation(defaultRequest);
  document.body.innerHTML = "<aside></aside><main></main>";
  desktop.__crsDesktopRequest = request;
  await import("../../src-tauri/src/codex_desktop/renderer/panel.js");
  await import("../../src-tauri/src/codex_desktop/renderer/providers.js");
  await import("../../src-tauri/src/codex_desktop/renderer/weixin.js");
  await import("../../src-tauri/src/codex_desktop/renderer/remote.js");
});

afterEach(() => {
  desktop.__crsDesktopClosePanel?.();
  vi.restoreAllMocks();
});

it("opens the CRS providers in Codex and switches to the actual Weixin and remote pages", async () => {
  desktop.__crsDesktopOpenPanel();
  expect(await screen.findByText("Desktop model")).toBeTruthy();
  const panel = document.getElementById("crs-desktop-panel")!;
  fireEvent.click(within(panel).getByRole("button", { name: "微信连接" }));
  await waitFor(() =>
    expect(request).toHaveBeenCalledWith("/weixin-connect", {
      action: "state",
    }),
  );
  expect(within(panel).getByRole("region", { name: "微信连接" })).toBeTruthy();
  fireEvent.click(within(panel).getByRole("button", { name: "远程控制" }));
  await waitFor(() =>
    expect(request).toHaveBeenCalledWith("/remote-control", {
      action: "status",
    }),
  );
  expect(document.querySelectorAll("#crs-desktop-panel")).toHaveLength(1);
  desktop.__crsDesktopClosePanel();
  expect(document.getElementById("crs-desktop-panel")).toBeNull();
});

it("shows the CloudRelay public entry and pairs over it from the remote page", async () => {
  const relayStatus = {
    status: "ok",
    enabled: true,
    running: true,
    lan: { enabled: false, running: false, addresses: [] },
    relay: {
      enabled: true,
      running: true,
      connected: true,
      host: "abc.remote.cloudrelay.cn",
      url: "https://abc.remote.cloudrelay.cn/",
    },
    devices: [],
    pairing: {
      code: "ABCD2345",
      role: "message",
      expiresAt: Math.floor(Date.now() / 1000) + 300,
      links: [
        {
          address: "abc.remote.cloudrelay.cn",
          kind: "relay",
          url: "https://abc.remote.cloudrelay.cn/#pair=ABCD2345",
          qrSvg: "<svg xmlns='http://www.w3.org/2000/svg'></svg>",
        },
      ],
    },
  };
  const backend = vi.fn(
    async (route: string, input: Record<string, unknown>) => {
      if (route === "/remote-control") return relayStatus;
      return defaultRequest(route, input);
    },
  );
  desktop.__crsDesktopRequest = backend;
  desktop.__crsDesktopOpenPanel("remote");
  const panel = await waitFor(() => {
    const element = document.querySelector("[data-crs-remote-panel]");
    if (!element || !element.textContent?.includes("通过CloudRelay公网访问"))
      throw new Error("remote page not rendered yet");
    return element as HTMLElement;
  });
  // 公网入口显示已连接，并给出分配到的 HTTPS 地址。
  expect(within(panel).getByText("已连接")).toBeTruthy();
  expect(
    within(panel).getByText("https://abc.remote.cloudrelay.cn/"),
  ).toBeTruthy();
  // 配对二维码标注为 CloudRelay 公网入口，局域网关掉时也能加设备。
  expect(
    within(panel).getByText(/^CloudRelay 公网/, { selector: "figcaption" }),
  ).toBeTruthy();
  expect(
    within(panel).getByRole("button", { name: "重新生成" }),
  ).toBeTruthy();
  fireEvent.click(
    within(panel).getByRole("switch", { name: "通过CloudRelay公网访问" }),
  );
  await waitFor(() =>
    expect(backend).toHaveBeenCalledWith("/remote-control", {
      action: "disableRelay",
    }),
  );
});

it("keeps the whole expanded Codex sidebar visible when its icon rail also has a width", async () => {
  document.body.innerHTML =
    '<div class="app-shell-left-panel"><nav data-app-navigation-rail></nav></div><main></main>';
  const sidebar = document.querySelector(".app-shell-left-panel")!;
  const rail = document.querySelector("nav")!;
  vi.spyOn(sidebar, "getBoundingClientRect").mockReturnValue(
    new DOMRect(0, 28, 260, 560),
  );
  vi.spyOn(rail, "getBoundingClientRect").mockReturnValue(
    new DOMRect(0, 28, 48, 560),
  );
  desktop.__crsDesktopOpenPanel();
  await screen.findByText("Desktop model");
  const panel = document.getElementById("crs-desktop-panel")!;
  expect(panel.style.left).toBe("260px");
  expect(panel.style.top).toBe("28px");
});

it("opens the manager mobile route without reading provider records", async () => {
  desktop.__crsDesktopOpenPanel("weixin");
  await waitFor(() =>
    expect(request).toHaveBeenCalledWith("/weixin-connect", {
      action: "state",
    }),
  );
  expect(request).not.toHaveBeenCalledWith(
    "/providers/list",
    expect.anything(),
  );
});

it("opens the panel without asking the backend for a visibility acknowledgement", async () => {
  desktop.__crsDesktopOpenPanel();
  await screen.findByText("Desktop model");
  expect(request).not.toHaveBeenCalledWith(
    "/panel/visibility",
    expect.anything(),
  );
});

it("keeps a Weixin login in this window and permits rescanning after expiry", async () => {
  const fallback = defaultRequest;
  let polls = 0;
  const qr = {
    status: "ok",
    qrStatus: "wait",
    qrContent: "https://liteapp.weixin.qq.com/q/fixture",
  };
  const backend = vi.fn(
    async (route: string, input: Record<string, unknown>) => {
      if (route === "/weixin-connect" && input.action === "qrStart") return qr;
      if (route === "/weixin-connect" && input.action === "qrStatus") {
        polls++;
        return { ...qr, qrStatus: polls === 1 ? "scaned" : "expired" };
      }
      return fallback(route, input);
    },
  );
  desktop.__crsDesktopRequest = backend;
  desktop.__crsDesktopOpenPanel("weixin");
  fireEvent.click(await screen.findByRole("button", { name: "扫码登录" }));
  await screen.findByRole("heading", { name: "微信扫码登录" });
  await screen.findByRole(
    "heading",
    { name: "已扫码，请在手机上确认" },
    { timeout: 2500 },
  );
  await screen.findByText(
    "二维码已过期，请重新扫码登录。",
    {},
    { timeout: 2500 },
  );
  fireEvent.click(screen.getByRole("button", { name: "扫码登录" }));
  fireEvent.click(await screen.findByRole("button", { name: "取消" }));
  expect(screen.queryByRole("heading", { name: "微信扫码登录" })).toBeNull();
  expect(
    backend.mock.calls.filter(
      ([route, body]) =>
        route === "/weixin-connect" && body.action === "qrStart",
    ),
  ).toHaveLength(2);
});

it("saves basic and advanced provider fields together while leaving a saved API key alone", async () => {
  const fallback = defaultRequest;
  const backend = vi.fn(
    async (route: string, input: Record<string, unknown>) => {
      if (route === "/providers/edit")
        return {
          status: "ok",
          ticket: "fixture-ticket",
          id: "desk",
          name: "Desktop model",
          hasKey: true,
          config: 'model = "first"',
          basic: {
            model: "first",
            effort: "",
            baseUrl: "https://fixture.invalid/v1",
            headers: { Authorization: "••••••••" },
          },
          metadata: { apiFormat: "openai_responses" },
          catalog: { models: [{ model: "first" }] },
        };
      if (route === "/providers/commit") return { status: "ok" };
      return fallback(route, input);
    },
  );
  desktop.__crsDesktopRequest = backend;
  desktop.__crsDesktopOpenPanel();
  fireEvent.click(await screen.findByRole("button", { name: "Desktop model" }));
  fireEvent.input(await screen.findByLabelText("默认模型"), {
    target: { value: "second" },
  });
  // Codex and its isolated management controller share DOM, so a DOM-only change
  // must not overwrite the value the editor received from the user's input.
  (screen.getByLabelText("默认模型") as HTMLInputElement).value = "unexpected";

  fireEvent.change(screen.getByLabelText("上游 API 协议"), {
    target: { value: "openai_chat" },
  });
  fireEvent.click(screen.getByRole("button", { name: "保存" }));
  await screen.findByText("供应商已保存。");
  expect(backend).toHaveBeenCalledWith(
    "/providers/commit",
    expect.objectContaining({
      basic: { model: "second" },
      metadata: { apiFormat: "openai_chat" },
      clearKey: false,
      catalog: { models: [{ model: "first" }] },
      ticket: "fixture-ticket",
    }),
  );
  expect(
    backend.mock.calls.find(([route]) => route === "/providers/commit")![1],
  ).not.toHaveProperty("apiKey");
});

it("edits the ticket's candidate endpoints without overwriting unsaved provider fields", async () => {
  const backend = vi.fn(
    async (route: string, payload: Record<string, unknown>) => {
      if (route === "/providers/edit") {
        return {
          ticket: "edit-provider",
          name: "Endpoint fixture",
          id: "desk",
          config: 'model = "initial"',
          metadata: {
            custom_endpoints: { "••••••••-1": { url: "••••••••", addedAt: 1 } },
          },
          endpointOptions: [
            { id: "private-opaque-id", label: "已隐藏的端点 1" },
          ],
          endpointsPersisted: true,
        };
      }
      if (route === "/providers/endpoints")
        return {
          endpointOptions:
            payload.action === "add"
              ? [
                  { id: "private-opaque-id", label: "已隐藏的端点 1" },
                  { id: "new-opaque-id", label: "https://fixture.invalid/v1" },
                ]
              : [{ id: "new-opaque-id", label: "https://fixture.invalid/v1" }],
        };
      if (route === "/providers/commit") return { status: "ok" };
      return defaultRequest(route, payload);
    },
  );
  desktop.__crsDesktopRequest = backend;
  desktop.__crsDesktopOpenPanel();
  fireEvent.click(await screen.findByRole("button", { name: "Desktop model" }));
  await screen.findByText("已隐藏的端点 1");
  fireEvent.input(screen.getByLabelText("名称"), {
    target: { value: "Unsaved name" },
  });
  fireEvent.click(screen.getByText("高级配置", { selector: "summary" }));
  fireEvent.input(screen.getByLabelText("新增端点地址"), {
    target: { value: "https://fixture.invalid/v1" },
  });
  fireEvent.click(screen.getByRole("button", { name: "添加端点" }));
  await screen.findByText("https://fixture.invalid/v1");
  expect(backend).toHaveBeenCalledWith("/providers/endpoints", {
    ticket: "edit-provider",
    action: "add",
    url: "https://fixture.invalid/v1",
  });
  const secretRow = screen.getByText("已隐藏的端点 1").closest("li")!;
  fireEvent.click(within(secretRow).getByRole("button", { name: "移除" }));
  await waitFor(() => expect(screen.queryByText("已隐藏的端点 1")).toBeNull());
  expect(backend).toHaveBeenCalledWith("/providers/endpoints", {
    ticket: "edit-provider",
    action: "remove",
    id: "private-opaque-id",
  });
  fireEvent.click(screen.getByRole("button", { name: "保存" }));
  await screen.findByText("供应商已保存。");
  expect(backend).toHaveBeenCalledWith(
    "/providers/commit",
    expect.objectContaining({
      name: "Unsaved name",
      metadata: {},
    }),
  );
});
