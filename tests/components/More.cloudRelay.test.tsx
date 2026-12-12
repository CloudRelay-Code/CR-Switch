import { QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { More } from "@/components/cloudrelay/console/More";
import { consoleKey, type ConsoleProps } from "@/lib/api/relayConsole";
import { createTestQueryClient } from "../utils/testQueryClient";

const { invoke, copyText } = vi.hoisted(() => ({
  invoke: vi.fn(),
  copyText: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@/lib/clipboard", () => ({ copyText }));

const status: ConsoleProps["status"] = {
  phase: "signedIn",
  account: { id: "12", email: "user@example.org" },
  keys: [],
  passwordAvailable: true,
  browserAvailable: true,
  noticePending: false,
  generation: 9,
  persistent: true,
  syncing: false,
  canUseConsole: true,
};
const detail = {
  aff_code: "A+B&7",
  aff_count: 4,
  effective_rebate_rate_percent: 12.5,
  aff_quota: 20,
  aff_frozen_quota: 8,
  aff_history_quota: 31,
  invitees: [
    { user_id: 25, email: "u***@example.net", username: "", total_rebate: 6 },
  ],
};
const button = (name: string | RegExp) => screen.getByRole("button", { name });

function show(initialAction?: string) {
  const client = createTestQueryClient();
  const refresh = vi.fn(() =>
    client.invalidateQueries({ queryKey: consoleKey(status) }),
  );
  const ui = (session: typeof status) => (
    <QueryClientProvider client={client}>
      <More
        status={session}
        initialAction={initialAction}
        navigate={vi.fn()}
        refresh={refresh}
      />
    </QueryClientProvider>
  );
  const view = render(ui(status));
  return {
    refresh,
    changeSession: (next: typeof status) => view.rerender(ui(next)),
  };
}

beforeEach(() => {
  invoke.mockReset();
  copyText.mockReset().mockResolvedValue(undefined);
});

describe("CloudRelay More", () => {
  it("opens an announcement as text and updates only confirmed read states", async () => {
    const posts: string[] = [];
    const announcements = [1, 2, 3, 4].map((id) => ({
      id,
      title: `公告 ${id}`,
      content: "<img src='fake'>",
      created_at: "2026-01-01T00:00:00Z",
      read_at: id === 3 ? "2026-01-02T00:00:00Z" : null,
    }));
    invoke.mockImplementation(async (_command, { method, path }) => {
      if (path === "/announcements") return announcements;
      if (method === "POST") posts.push(path);
      if (path === "/announcements/2/read" && posts.length === 2)
        throw new Error("offline");
      return { message: "ok" };
    });
    show("announcements");
    await screen.findByText("3 条未读");
    expect(posts).toEqual([]);
    fireEvent.click(button(/公告 1/));
    expect(screen.getByText("<img src='fake'>")).toBeVisible();
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    await screen.findByText("2 条未读");
    expect(invoke).toHaveBeenCalledWith("cloudrelay_console_request", {
      method: "POST",
      path: "/announcements/1/read",
      data: {},
      accountId: "12",
      generation: 9,
    });
    fireEvent.click(button("全部标为已读"));
    expect(await screen.findByRole("alert")).toHaveTextContent("未能标为已读");
    expect(button(/公告 2/)).toHaveTextContent("未读");
    expect(button(/公告 4/)).toHaveTextContent("已读");
    fireEvent.click(button("重试"));
    await screen.findByText("全部已读");
    expect(posts).toEqual([
      "/announcements/1/read",
      "/announcements/2/read",
      "/announcements/4/read",
      "/announcements/2/read",
    ]);
  });

  it("copies the website link, confirms a full transfer, and displays the server receipt", async () => {
    const transfer = vi.fn(async () => ({
      transferred_quota: 21,
      balance: 41,
    }));
    invoke.mockImplementation(async (_command, { path }) => {
      if (path === "/settings/public") return { affiliate_enabled: true };
      if (path === "/user/aff/transfer") return transfer();
      if (path === "/user/aff")
        return {
          ...detail,
          aff_quota: transfer.mock.calls.length ? 0 : detail.aff_quota,
        };
      throw new Error(path);
    });
    const { refresh } = show("affiliate");
    await screen.findByText("u***@example.net");
    expect(screen.getByText("12.5%")).toBeVisible();
    fireEvent.click(button("复制邀请链接"));
    expect(copyText).toHaveBeenCalledWith(
      "https://vpsairobot.com/register?aff=A%2BB%267",
    );
    fireEvent.click(button("转入余额"));
    expect(screen.getByRole("dialog")).toHaveTextContent(
      /20\.00✦.*user@example.org/,
    );
    fireEvent.click(button("取消"));
    expect(transfer).not.toHaveBeenCalled();
    fireEvent.click(button("转入余额"));
    fireEvent.click(button("确认转入"));
    await screen.findByText(/已转入 21\.00✦，转入后余额 41\.00✦/);
    expect(transfer).toHaveBeenCalledOnce();
    expect(invoke).toHaveBeenCalledWith("cloudrelay_console_request", {
      method: "POST",
      path: "/user/aff/transfer",
      data: {},
      accountId: "12",
      generation: 9,
    });
    expect(refresh).toHaveBeenCalledOnce();
    await waitFor(() => expect(button("转入余额")).toBeDisabled());
    await screen.findByText("0.00✦");
  });

  it("does not replay an unconfirmed transfer and refreshes the account", async () => {
    invoke.mockImplementation(async (_command, { path }) => {
      if (path === "/settings/public") return { affiliate_enabled: true };
      if (path === "/user/aff/transfer") throw new Error("network");
      return detail;
    });
    const { refresh } = show("affiliate");
    fireEvent.click(await screen.findByRole("button", { name: "转入余额" }));
    fireEvent.click(button("确认转入"));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "转入结果未确认",
    );
    expect(refresh).toHaveBeenCalledOnce();
    expect(
      invoke.mock.calls.filter(([, args]) => args.method === "POST"),
    ).toHaveLength(1);
    expect(screen.queryByText(/已转入/)).not.toBeInTheDocument();
  });

  it("drops a transfer confirmation when the account changes and respects the feature flag", async () => {
    let enabled = true;
    invoke.mockImplementation(async (_command, { path }) =>
      path === "/settings/public" ? { affiliate_enabled: enabled } : detail,
    );
    const { changeSession } = show("affiliate");
    fireEvent.click(await screen.findByRole("button", { name: "转入余额" }));
    expect(screen.getByRole("dialog")).toBeVisible();
    enabled = false;
    changeSession({
      ...status,
      generation: 10,
      account: { id: "13", email: "another@example.org" },
    });
    await screen.findByText("暂未开放邀请返利。");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(
      invoke.mock.calls.filter(([cmd]) => cmd === "cloudrelay_console_request"),
    ).toHaveLength(1);
  });

  it("shows the effective read-only alert threshold and verified, enabled recipients", async () => {
    invoke.mockImplementation(async (_command, { path }) =>
      path === "/settings/public"
        ? { balance_low_notify_enabled: true, balance_low_notify_threshold: 10 }
        : {
            id: 12,
            username: "Cloud",
            email: "user@example.org",
            balance: 5,
            concurrency: 3,
            created_at: "2026-01-01T00:00:00Z",
            balance_notify_enabled: true,
            total_recharged: 200,
            balance_notify_threshold_type: "percentage",
            balance_notify_threshold: null,
            balance_notify_extra_emails: [
              { email: "notify@example.org", verified: true, disabled: false },
              { email: "off@example.org", verified: true, disabled: true },
              {
                email: "pending@example.org",
                verified: false,
                disabled: false,
              },
            ],
          },
    );
    show("profile");
    expect(
      await screen.findByText(/余额低于 20\.00✦ 时提醒/),
    ).toHaveTextContent("站点默认");
    expect(screen.getByText(/notify@example.org/)).toBeVisible();
    expect(screen.queryByText(/off@|pending@/)).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    expect(invoke.mock.calls.map(([, args]) => args.method)).toEqual([
      "GET",
      "GET",
    ]);
  });
});
