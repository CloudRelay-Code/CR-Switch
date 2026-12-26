import { fireEvent, screen, waitFor } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { describe, expect, it, vi } from "vitest";
import { CloudRelayPage } from "@/components/cloudrelay/CloudRelayPage";
import { todayByKey } from "@/components/cloudrelay/console/AccountHub";
import { lowBalance, type ConsoleStatus } from "@/lib/api/relayConsole";
import { parseTrayNavigation } from "@/hooks/useTrayNavigation";
import { server } from "../msw/server";
import { renderWithQueryClient } from "../utils/testQueryClient";

const status: ConsoleStatus = {
  phase: "signedIn",
  account: { id: "11", email: "test@example.test" },
  keys: [{ id: "42", name: "Office", maskedKey: "••••1234", status: "active" }],
  canUseConsole: true,
  generation: 3,
  sessionRevision: 1,
  browserAvailable: true,
  passwordAvailable: true,
  noticePending: false,
  syncing: false,
  persistent: true,
  synchronizedAt: "2026-12-01T12:00:00Z",
};

function fixture() {
  const requests = vi.fn();
  server.use(
    http.post("http://tauri.local/cloudrelay_public_request", () =>
      HttpResponse.json({ payment_enabled: true }),
    ),
    http.post(
      "http://tauri.local/cloudrelay_console_request",
      async ({ request }) => {
        const args = (await request.json()) as {
          accountId: string;
          generation: number;
          method: string;
          path: string;
          data: Record<string, unknown>;
        };
        requests(args);
        const reply: Record<string, unknown> = {
          "/user/profile": {
            balance: args.accountId === "11" ? 124.51 : 21.12,
          },
          "/channel-monitors/group-availability": {
            groups: [
              {
                group_id: 2,
                platform: "anthropic",
                success_rate: 0.968,
                bars: [
                  "healthy",
                  "minor",
                  "down",
                  ...Array(21).fill("unknown"),
                ],
              },
              {
                group_id: 2,
                platform: "openai",
                success_rate: 0,
                bars: Array(24).fill("critical"),
              },
            ],
          },
          "/usage/dashboard/stats": { today_actual_cost: 0.34 },
          "/support/summary": { enabled: true, unread_tickets: 2 },
          "/announcements": [{ id: 5, title: "System update" }],
          "/usage/dashboard/api-keys-usage": {
            stats: Object.fromEntries(
              ((args.data.api_key_ids ?? []) as number[]).map((id) => [
                id,
                { today_actual_cost: id / 100 },
              ]),
            ),
          },
          "/usage/dashboard/trend": { trend: [] },
          "/usage/dashboard/models": { models: [] },
          "/usage": { items: [], total: 0, pages: 1 },
        };
        return HttpResponse.json(reply[args.path] ?? {});
      },
    ),
  );
  const props = {
    status,
    onLogin: vi.fn(),
    onLogout: vi.fn(),
    onCopy: vi.fn(),
    onOpenClient: vi.fn(),
    onSync: vi.fn(),
    synchronize: vi.fn().mockResolvedValue(status),
    onManageKeys: vi.fn(),
  };
  return { requests, props };
}

describe("CloudRelay account navigation", () => {
  it("opens account switching separately from signing out in the console", async () => {
    const { props } = fixture();
    renderWithQueryClient(
      <CloudRelayPage
        {...props}
        status={{ ...status, sessionRestorable: true }}
      />,
    );
    fireEvent.keyDown(screen.getByRole("button", { name: "更多账户操作" }), {
      key: "Enter",
    });
    fireEvent.click(await screen.findByRole("menuitem", { name: "切换账号" }));
    expect(props.onLogin).toHaveBeenCalledOnce();
    expect(props.onLogout).not.toHaveBeenCalled();
  });

  it("keeps browser grants in the same compact key list without requesting new permissions", () => {
    const { requests, props } = fixture();
    renderWithQueryClient(
      <CloudRelayPage
        {...props}
        status={{
          ...status,
          keys: [
            {
              ...status.keys[0],
              platform: "openai",
              clients: [
                { appId: "codex", compatible: true },
                { appId: "hermes", compatible: true },
              ],
            },
          ],
          canUseConsole: false,
          browserConsoleAvailable: true,
        }}
      />,
    );
    expect(screen.queryByText("充值")).toBeNull();
    expect(screen.queryByText(/重新授权/)).toBeNull();
    expect(screen.queryByText(/^适合/)).toBeNull();
    expect(screen.queryByText("Hermes")).toBeNull();
    expect(screen.queryByRole("combobox")).toBeNull();
    fireEvent.click(screen.getByText("Office"));
    expect(screen.getByRole("option", { name: "Hermes" })).toBeInTheDocument();
    expect(screen.queryByText("编辑")).toBeNull();
    expect(screen.queryByText(/今日消费/)).toBeNull();
    expect(requests).not.toHaveBeenCalled();
  });
  it.each([false, true])(
    "shares one 24h snapshot for all keys, matching both provider and group (console %s)",
    async (canUseConsole) => {
      const { props, requests } = fixture();
      const keys = ["anthropic", "openai", "kimi"].map((platform, id) => ({
        ...status.keys[0],
        id: String(id + 1),
        name: platform,
        platform,
        groupId: "2",
        groupName: "Team",
      }));
      const view = renderWithQueryClient(
        <CloudRelayPage
          {...props}
          status={{ ...status, canUseConsole, canChangeGroup: true, keys }}
        />,
      );
      await screen.findByText("96.8%");
      expect(screen.getByText("0.0%")).toBeInTheDocument();
      expect(
        screen.getByRole("img", { name: "近 24 小时暂无监测数据" }),
      ).toBeInTheDocument();
      expect(screen.queryByText(/^适合/)).toBeNull();
      expect(
        requests.mock.calls.filter(
          ([r]) => r.path === "/channel-monitors/group-availability",
        ),
      ).toHaveLength(1);
      if (!canUseConsole) expect(requests).toHaveBeenCalledTimes(1);
      const bars = view.container.querySelectorAll("[data-group-history]");
      expect(bars).toHaveLength(3);
      expect(bars[0].children).toHaveLength(24);
      expect(bars[0].children[2]).toHaveClass("bg-rose-500");
      expect(bars[2].children[0]).toHaveClass("bg-border-strong");
    },
  );
  it("creates the first Key without sending the user to the site and switches balance with accounts", async () => {
    const { props } = fixture();
    const view = renderWithQueryClient(
      <CloudRelayPage {...props} status={{ ...status, keys: [] }} />,
    );
    await screen.findByText("124.51");
    expect(
      screen.getByRole("button", { name: "创建 Key" }),
    ).toBeInTheDocument();
    expect(screen.queryByText("System update")).toBeNull();
    expect(screen.queryByText("渠道与模型")).toBeNull();
    expect(screen.queryByText("退出账号")).toBeNull();
    expect(
      screen.getByRole("button", { name: /消息公告，1 条未读/ }),
    ).toBeInTheDocument();
    expect(props.onManageKeys).not.toHaveBeenCalled();
    view.rerender(
      <CloudRelayPage
        {...props}
        status={{
          ...status,
          keys: [],
          account: { id: "12", email: "second@example.test" },
          generation: 5,
        }}
      />,
    );
    expect(screen.queryByText("124.51")).toBeNull();
    await screen.findByText("21.12");
  });
  it("opens the account bill for the chosen Key using the account and directory generation", async () => {
    const { requests, props } = fixture();
    renderWithQueryClient(<CloudRelayPage {...props} />);
    fireEvent.click(
      await screen.findByRole("button", { name: /今日消费 0.42/ }),
    );
    await waitFor(
      () =>
        expect(requests).toHaveBeenCalledWith(
          expect.objectContaining({
            path: "/usage",
            accountId: "11",
            generation: 3,
            method: "GET",
            data: expect.objectContaining({ api_key_id: 42 }),
          }),
        ),
      { timeout: 4500 },
    );
  });
  it("batches long directories into at most 100 Key IDs per request", async () => {
    const { requests } = fixture();
    const keys = Array.from({ length: 205 }, (_, i) => ({
      ...status.keys[0],
      id: String(i + 1),
    }));
    const costs = await todayByKey({ ...status, keys });
    expect(costs[205]).toBe(2.05);
    expect(
      requests.mock.calls.map(([args]) => args.data.api_key_ids.length),
    ).toEqual([100, 100, 5]);
  });
  it("applies fixed and percentage thresholds only when both switches permit alerts", () => {
    const settings = {
      balance_low_notify_enabled: true,
      balance_low_notify_threshold: 10,
    };
    const profile = { balance: 9, balance_notify_enabled: true };
    expect(lowBalance(profile, settings)).toBe(true);
    expect(lowBalance({ ...profile, balance: 10 }, settings)).toBe(false);
    expect(
      lowBalance(
        {
          ...profile,
          balance_notify_threshold_type: "percentage",
          total_recharged: 80,
        },
        settings,
      ),
    ).toBe(false);
    expect(
      lowBalance({ ...profile, balance_notify_enabled: false }, settings),
    ).toBe(false);
    expect(lowBalance(profile, {})).toBe(false);
    expect(parseTrayNavigation({ intent: "cloudrelay" })).toEqual({
      intent: "cloudrelay",
    });
  });
});
