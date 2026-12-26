import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { describe, expect, it, vi } from "vitest";
import Connections from "@/components/connections/Connections";
import { DEFAULT_VISIBLE_APPS } from "@/config/appConfig";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";
import { server } from "../msw/server";

const status: CloudRelayStatus = {
  phase: "signedIn",
  account: { id: "42", email: "preview@example.invalid" },
  canUseConsole: true,
  browserAvailable: true,
  passwordAvailable: true,
  generation: 7,
  keys: [],
  syncing: false,
  persistent: true,
  noticePending: false,
};
const button = (name: string) => screen.getByRole("button", { name });
const click = (name: string) => fireEvent.click(button(name));

function mount(session = status, enabled = true) {
  const calls: string[] = [];
  const onLogin = vi.fn();
  const onAdvanced = vi.fn();
  const open = vi.fn();
  const copy = vi.fn();
  let balance = 0;
  server.use(
    http.get(
      "https://vpsairobot.com/assets/docs/cr-switch/zh.json",
      () => new HttpResponse(null, { status: 404 }),
    ),
    http.post("http://tauri.local/get_usage_trends", () =>
      HttpResponse.json([]),
    ),
    http.post("http://tauri.local/get_route_metrics", () =>
      HttpResponse.json([]),
    ),
    http.post("http://tauri.local/open_external", async ({ request }) => {
      open(await request.json());
      return HttpResponse.json(true);
    }),
    http.post(
      "http://tauri.local/copy_text_to_clipboard",
      async ({ request }) => {
        copy(await request.json());
        return HttpResponse.json(true);
      },
    ),
    http.post("http://tauri.local/cloudrelay_public_request", () =>
      HttpResponse.json({
        affiliate_enabled: enabled,
        payment_enabled: enabled,
      }),
    ),
    http.post(
      "http://tauri.local/cloudrelay_console_request",
      async ({ request }) => {
        const { method, path } = (await request.json()) as {
          method: string;
          path: string;
        };
        calls.push(method + " " + path);
        switch (path) {
          case "/user/profile":
            return HttpResponse.json({ balance });
          case "/user/aff":
            return HttpResponse.json({
              aff_code: "A+6",
              aff_count: 0,
              effective_rebate_rate_percent: 10,
              aff_quota: 0,
              aff_frozen_quota: 0,
              aff_history_quota: 0,
              invitees: [],
            });
          case "/support/summary":
            return HttpResponse.json({ enabled, unread_tickets: 0 });
          case "/payment/checkout-info":
            return HttpResponse.json({
              methods: { alipay: { currency: "CNY" } },
            });
          default:
            return HttpResponse.json({ items: [], total: 0, pages: 1 });
        }
      },
    ),
  );
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const ui = (current: CloudRelayStatus) => (
    <QueryClientProvider client={client}>
      <Connections
        status={current}
        visibleApps={DEFAULT_VISIBLE_APPS}
        onLogin={onLogin}
        onLogout={vi.fn()}
        onAdvanced={onAdvanced}
        synchronize={vi.fn()}
        refreshStatus={vi.fn()}
        onConfigure={vi.fn()}
      />
    </QueryClientProvider>
  );
  const { rerender } = render(ui(session));
  return {
    calls,
    onLogin,
    onAdvanced,
    open,
    copy,
    setBalance: (value: number) => {
      balance = value;
    },
    changeSession: (next: CloudRelayStatus) => rerender(ui(next)),
  };
}

describe("Connections account and help shortcuts", () => {
  it("shows zero, refreshes credits in both places and opens real wallet tabs", async () => {
    const { setBalance, calls, onAdvanced } = mount();
    await waitFor(() => expect(button("钱包余额")).toHaveTextContent("0.00"));
    click("钱包余额");
    expect(await screen.findByText("支付方式")).toBeVisible();
    setBalance(19.75);
    click("刷新余额");
    expect(await screen.findByText("19.75")).toBeVisible();
    expect(button("钱包余额")).toHaveTextContent("19.75");
    click("充值订单");
    expect(await screen.findByText("暂无记录")).toBeVisible();
    click("兑换码");
    expect(await screen.findByPlaceholderText("输入兑换码")).toBeVisible();
    expect(calls).toContain("GET /payment/orders/my");
    expect(calls.every((item) => item.startsWith("GET "))).toBe(true);
    expect(onAdvanced).not.toHaveBeenCalled();
  });

  it("copies the account invitation and starts a ticket in place", async () => {
    const { copy, calls, onAdvanced } = mount();
    click("邀请好友");
    fireEvent.click(
      await screen.findByRole("button", { name: "复制邀请链接" }),
    );
    await waitFor(() =>
      expect(copy).toHaveBeenCalledWith({
        text: "https://vpsairobot.com/register?aff=A%2B6",
      }),
    );
    expect(button("邀请好友")).toHaveAttribute("aria-current", "page");
    click("客服");
    expect(await screen.findByText("暂无工单。")).toBeVisible();
    expect(button("客服")).toHaveAttribute("aria-current", "page");
    click("新建工单");
    expect(await screen.findByRole("textbox", { name: "主题" })).toBeVisible();
    expect(calls).toContain("GET /support/tickets");
    expect(calls.every((item) => item.startsWith("GET "))).toBe(true);
    expect(onAdvanced).not.toHaveBeenCalled();
  });

  it("opens the guide without signing in and only launches the website on request", async () => {
    const { calls, open, onLogin, onAdvanced } = mount({
      ...status,
      phase: "signedOut",
      account: null,
      canUseConsole: false,
    });
    click("文档");
    expect(
      await screen.findByRole("article", { name: "CR-Switch 使用指南" }),
    ).toBeVisible();
    expect(button("文档")).toHaveAttribute("aria-current", "page");
    expect(
      screen.getByRole("heading", { name: "连接第一条线路" }),
    ).toBeVisible();
    expect(screen.getAllByRole("table")[0]).toHaveTextContent(
      "https://vpsairobot.com/v1",
    );
    for (const link of screen.getAllByRole("link", { name: "API 密钥" })) {
      expect(link).toHaveAttribute("href", "https://vpsairobot.com/keys");
    }
    click("常见问题");
    expect(screen.getByRole("heading", { name: "常见问题" })).toHaveFocus();
    expect(open).not.toHaveBeenCalled();
    expect(onLogin).not.toHaveBeenCalled();
    expect(onAdvanced).not.toHaveBeenCalled();
    expect(calls).toEqual([]);
    click("在浏览器打开");
    await waitFor(() =>
      expect(open).toHaveBeenCalledWith({
        url: "https://vpsairobot.com/docs/tools/cr-switch",
      }),
    );
    expect(open).toHaveBeenCalledTimes(1);
    expect(button("文档")).toHaveAttribute("aria-current", "page");
    click("代理");
    expect(screen.queryByRole("article")).toBeNull();
    expect(button("代理")).toHaveAttribute("aria-current", "page");
  });

  it("clears private content when the session changes", async () => {
    const { calls, changeSession, onLogin } = mount({
      ...status,
      phase: "signedOut",
      account: null,
      canUseConsole: false,
    });
    click("邀请好友");
    expect(onLogin).toHaveBeenCalledTimes(1);
    expect(
      await screen.findByRole("button", { name: "登录 / 注册" }),
    ).toBeVisible();
    expect(calls).toEqual([]);
    changeSession(status);
    expect(await screen.findByText(/register\?aff=/)).toBeVisible();
    changeSession({ ...status, canUseConsole: false, generation: 8 });
    expect(screen.queryByText(/register\?aff=/)).toBeNull();
    expect(button("钱包余额")).not.toHaveTextContent("0.00");
    click("客服");
    expect(
      await screen.findByRole("button", { name: "管理账户" }),
    ).toBeVisible();
    expect(calls).not.toContain("GET /support/summary");
  });

  it("honors disabled referral and ticket settings before requesting private data", async () => {
    const { calls } = mount(status, false);
    click("邀请好友");
    expect(await screen.findByText("暂未开放邀请返利。")).toBeVisible();
    click("客服");
    expect(await screen.findByText("站点暂未开放工单。")).toBeVisible();
    expect(calls).not.toContain("GET /user/aff");
    expect(calls).not.toContain("GET /support/tickets");
  });
});
