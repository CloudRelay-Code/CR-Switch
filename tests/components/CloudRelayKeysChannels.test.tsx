import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { describe, expect, it, vi } from "vitest";
import { CloudRelayGroupDialog } from "@/components/cloudrelay/CloudRelayGroupDialog";
import { Channels } from "@/components/cloudrelay/console/Channels";
import { groupRate } from "@/components/cloudrelay/console/ChannelsGroups";
import { KeyCreate, KeyEdit } from "@/components/cloudrelay/console/Keys";
import type { ConsoleProps } from "@/lib/api/relayConsole";
import { server } from "../msw/server";
import { renderWithQueryClient } from "../utils/testQueryClient";

const item = {
  id: "17",
  name: "Laptop",
  maskedKey: "••••",
  usedByApps: [],
  status: "active",
  groupId: "2",
};
const status: ConsoleProps["status"] = {
  phase: "signedIn",
  account: { id: "9", email: "tester@example.com" },
  keys: [item],
  generation: 6,
  passwordAvailable: true,
  browserAvailable: true,
  noticePending: false,
  syncing: false,
  persistent: true,
};
const groups = [
  { id: 1, name: "Sonnet", platform: "anthropic", rate_multiplier: 3 },
  { id: 2, name: "Responses", platform: "openai", rate_multiplier: 2 },
  { id: 3, name: "Untested", platform: "gemini", rate_multiplier: 1 },
];
const detail = {
  id: 17,
  name: item.name,
  status: "active",
  quota: 20,
  quota_used: 4.5,
  expires_at: "2030-07-01T10:30:37Z",
};

function fixture(extra: Record<string, unknown> = {}) {
  const replies: Record<string, unknown> = {
    "/groups/available": groups,
    "/groups/rates": { 1: 0 },
    "/channel-monitors/group-availability": {
      groups: [
        {
          group_id: 1,
          platform: "anthropic",
          success_rate: 0.872,
          ttft_p50_ms: 102,
        },
        { group_id: 2, platform: "openai", success_rate: 1, ttft_p50_ms: 353 },
        {
          group_id: 1,
          platform: "gemini",
          success_rate: 0.3,
          ttft_p50_ms: 999,
        },
      ],
    },
    "/keys/17": detail,
    ...extra,
  };
  const writes = vi.fn();
  const reads = vi.fn();
  server.use(
    http.post("http://tauri.local/cloudrelay_public_request", () =>
      HttpResponse.json({ server_utc_offset: "+08:00" }),
    ),
    http.post(
      "http://tauri.local/cloudrelay_console_request",
      async ({ request }) => {
        const { method, path, data } = (await request.json()) as {
          method: string;
          path: string;
          data: object;
        };
        if (method !== "GET") {
          writes(method, path, data);
          return HttpResponse.json({ id: 17 });
        }
        reads(path);
        return path in replies
          ? new HttpResponse(JSON.stringify(replies[path]))
          : HttpResponse.error();
      },
    ),
    http.post("http://tauri.local/cloudrelay_list_key_groups", () =>
      HttpResponse.json(
        groups.map((group) => ({
          ...group,
          id: String(group.id),
          rateMultiplier: String(group.rate_multiplier),
        })),
      ),
    ),
  );
  const props = {
    status,
    navigate: vi.fn(),
    refresh: vi.fn<() => Promise<void>>().mockResolvedValue(undefined),
  };
  return { props, writes, reads };
}

const click = (name: string) =>
  fireEvent.click(screen.getByRole("button", { name }));
const change = (label: RegExp, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

describe("console Key management", () => {
  it("uses the selected client's group and retries a failed refresh without replaying creation", async () => {
    const { props, writes } = fixture();
    const onCreated = vi.fn();
    props.refresh.mockRejectedValueOnce(new Error("syncFailed"));
    renderWithQueryClient(<KeyCreate {...props} onCreated={onCreated} />);
    click("创建 Key");
    const group = screen.getByRole("combobox", { name: "可用分组" });
    await waitFor(() => expect(group).toHaveValue("2"));
    change(/^客户端/, "claude");
    expect(group).toHaveValue("1");
    change(/^Key 名称/, "  Desk  ");
    change(/^额度上限/, "12.5");
    change(/^有效天数/, "7");
    click("创建");
    expect(await screen.findByRole("alert")).toHaveTextContent("站点已保存");
    expect(writes).toHaveBeenCalledWith("POST", "/keys", {
      name: "Desk",
      group_id: 1,
      quota: 12.5,
      expires_in_days: 7,
    });
    expect(onCreated).not.toHaveBeenCalled();
    click("重试同步");
    await waitFor(() => expect(onCreated).toHaveBeenCalledWith("17", "claude"));
    expect(writes).toHaveBeenCalledTimes(1);
    expect(props.refresh).toHaveBeenCalledTimes(2);
  });

  it("keeps all three creation limits when the section is collapsed again", async () => {
    const { props, writes } = fixture();
    renderWithQueryClient(<KeyCreate {...props} />);
    click("创建 Key");
    await waitFor(() =>
      expect(screen.getByRole("combobox", { name: "可用分组" })).toHaveValue(
        "2",
      ),
    );
    change(/^Key 名称/, "Work");
    const toggle = screen.getByText("周期上限（USD）");
    expect(toggle.closest("details")).not.toHaveAttribute("open");
    fireEvent.click(toggle);
    change(/^5 小时上限/, "1.25");
    change(/^1 天上限/, "4");
    change(/^7 天上限/, "21.5");
    fireEvent.click(toggle);
    click("创建");
    await waitFor(() => expect(props.refresh).toHaveBeenCalledOnce());
    expect(writes).toHaveBeenCalledWith("POST", "/keys", {
      name: "Work",
      group_id: 2,
      rate_limit_5h: 1.25,
      rate_limit_1d: 4,
      rate_limit_7d: 21.5,
    });
  });

  it("shows effective usage, only server-provided reset times, and changes just the cleared cap", async () => {
    const reset5h = "2030-05-02T12:00:00Z";
    const reset7d = "2030-05-07T18:00:00+08:00";
    const { props, writes } = fixture({
      "/keys/17": {
        ...detail,
        name: "  Laptop  ",
        rate_limit_5h: 2,
        rate_limit_1d: 4,
        rate_limit_7d: 28,
        usage_5h: 0.0125,
        usage_1d: 0,
        usage_7d: 3.75,
        reset_5h_at: reset5h,
        window_1d_start: "2025-01-01T00:00:00Z",
        reset_7d_at: reset7d,
      },
    });
    renderWithQueryClient(<KeyEdit {...props} item={item} />);
    click("编辑 Key Laptop");
    expect(await screen.findByText("剩余总额度 $15.5")).toBeVisible();
    fireEvent.click(screen.getByText("周期上限（USD）"));
    for (const usage of ["$0.0125", "$0", "$3.75"]) {
      expect(screen.getByText(`已用 ${usage}`)).toBeVisible();
    }
    const times = screen.getAllByText(/^恢复时间/);
    expect(times).toHaveLength(2);
    expect(times[0]).toHaveAttribute("datetime", reset5h);
    expect(times[1]).toHaveAttribute("datetime", reset7d);
    expect(screen.getByLabelText(/^5 小时上限/)).toHaveValue(2);
    expect(screen.getByLabelText(/^1 天上限/)).toHaveValue(4);
    expect(screen.getByLabelText(/^7 天上限/)).toHaveValue(28);
    change(/^1 天上限/, "");
    click("保存");
    await waitFor(() =>
      expect(writes).toHaveBeenCalledWith("PUT", "/keys/17", {
        rate_limit_1d: 0,
      }),
    );
  });

  it.each(["expired", "quota_exhausted"])(
    "leaves %s under server control when changing a period limit",
    async (keyStatus) => {
      const { props, writes } = fixture({
        "/keys/17": {
          ...detail,
          status: keyStatus,
          quota_used: 20.01,
          rate_limit_5h: 3,
          usage_5h: 3,
          expires_at: "2024-05-01T12:00:37.999Z",
        },
      });
      renderWithQueryClient(<KeyEdit {...props} item={item} />);
      click("编辑 Key Laptop");
      expect(await screen.findByText("剩余总额度 $0")).toBeVisible();
      expect(screen.queryByRole("switch", { name: "站点启用" })).toBeNull();
      fireEvent.click(screen.getByText("周期上限（USD）"));
      change(/^5 小时上限/, "6");
      click("保存");
      await waitFor(() =>
        expect(writes).toHaveBeenCalledWith("PUT", "/keys/17", {
          rate_limit_5h: 6,
        }),
      );
    },
  );

  it("removes an exhausted quota without forcing active or inactive", async () => {
    const { props, writes } = fixture({
      "/keys/17": { ...detail, quota_used: 20, status: "quota_exhausted" },
    });
    renderWithQueryClient(<KeyEdit {...props} item={item} />);
    click("编辑 Key Laptop");
    await screen.findByLabelText(/^额度上限/);
    change(/^额度上限/, "");
    expect(screen.getByText("调整后剩余 不限额")).toBeVisible();
    click("保存");
    await waitFor(() =>
      expect(writes).toHaveBeenCalledWith("PUT", "/keys/17", { quota: 0 }),
    );
  });

  it("leaves reactivation to the site when clearing an expired Key's date", async () => {
    const { props, writes } = fixture({
      "/keys/17": {
        ...detail,
        expires_at: "2024-05-01T12:00:37.999Z",
        status: "expired",
        rate_limit_7d: 22,
      },
    });
    renderWithQueryClient(<KeyEdit {...props} item={item} />);
    click("编辑 Key Laptop");
    await screen.findByLabelText(/^到期时间/);
    change(/^到期时间/, "");
    click("保存");
    await waitFor(() =>
      expect(writes).toHaveBeenCalledWith("PUT", "/keys/17", {
        expires_at: "",
      }),
    );
  });

  it("rejects a negative cap without modifying the Key", async () => {
    const { props, writes } = fixture();
    renderWithQueryClient(<KeyEdit {...props} item={item} />);
    click("编辑 Key Laptop");
    fireEvent.click(await screen.findByText("周期上限（USD）"));
    change(/^7 天上限/, "-1");
    // Force a submit past native validation to check the request guard too.
    fireEvent.submit(screen.getByLabelText(/^7 天上限/).closest("form")!);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "额度不能为负数",
    );
    expect(writes).not.toHaveBeenCalled();
    expect(props.refresh).not.toHaveBeenCalled();
  });

  it("does not write when an inactive Key's edits are reverted", async () => {
    const { props, writes } = fixture({
      "/keys/17": { ...detail, quota: 0, status: "inactive", rate_limit_7d: 5 },
    });
    renderWithQueryClient(<KeyEdit {...props} item={item} />);
    click("编辑 Key Laptop");
    expect(await screen.findByText("剩余总额度 不限额")).toBeVisible();
    fireEvent.click(screen.getByText("周期上限（USD）"));
    change(/^7 天上限/, "8");
    change(/^7 天上限/, "5");
    const toggle = screen.getByRole("switch", { name: "站点启用" });
    fireEvent.click(toggle);
    fireEvent.click(toggle);
    click("保存");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(writes).not.toHaveBeenCalled();
    expect(props.refresh).not.toHaveBeenCalled();
  });

  it("reads details only on edit and clears quota and expiry without resending other fields", async () => {
    const { props, writes, reads } = fixture();
    renderWithQueryClient(<KeyEdit {...props} item={item} />);
    expect(reads).not.toHaveBeenCalled();
    click("编辑 Key Laptop");
    expect(await screen.findByLabelText(/^额度上限/)).toHaveValue(20);
    change(/^额度上限/, "");
    change(/^到期时间/, "");
    fireEvent.click(screen.getByRole("switch", { name: "站点启用" }));
    click("保存");
    await waitFor(() => expect(props.refresh).toHaveBeenCalledOnce());
    expect(writes).toHaveBeenCalledWith("PUT", "/keys/17", {
      status: "inactive",
      quota: 0,
      expires_at: "",
    });
  });

  it("sends an ISO instant when a local expiry changes", async () => {
    const { props, writes } = fixture();
    renderWithQueryClient(<KeyEdit {...props} item={item} />);
    click("编辑 Key Laptop");
    await screen.findByLabelText(/^到期时间/);
    const date = "2031-02-03T14:20";
    change(/^到期时间/, date);
    click("保存");
    await waitFor(() =>
      expect(writes).toHaveBeenCalledWith("PUT", "/keys/17", {
        expires_at: new Date(date).toISOString(),
      }),
    );
  });

  it("preserves server-managed expired status and expiry seconds on a rename", async () => {
    const { props, writes } = fixture({
      "/keys/17": { ...detail, status: "expired" },
    });
    renderWithQueryClient(<KeyEdit {...props} item={item} />);
    click("编辑 Key Laptop");
    await screen.findByLabelText(/^Key 名称/);
    change(/^Key 名称/, "Desktop");
    click("保存");
    await waitFor(() =>
      expect(writes).toHaveBeenCalledWith("PUT", "/keys/17", {
        name: "Desktop",
      }),
    );
  });
});

describe("group health and pricing", () => {
  it("replaces the group rate before applying a half-open peak in server time", () => {
    const group = {
      ...groups[0],
      subscription_type: "subscription",
      peak_rate_enabled: true,
      peak_start: "08:00",
      peak_end: "10:00",
      peak_rate_multiplier: 2,
    };
    const start = Date.parse("2026-04-01T00:00:00Z");
    expect(groupRate(group, { 1: 0.7 }, "+08:00", start)).toMatchObject({
      base: 0.7,
      current: 1.4,
      peak: { active: true },
    });
    expect(
      groupRate(group, { 1: 0.7 }, "+08:00", start + 7200000).current,
    ).toBe(0.7);
    expect(groupRate(group, { 1: 0 }, "+08:00", start).current).toBe(0);
    expect(
      groupRate({ ...group, peak_rate_multiplier: 0 }, null, "+08:00", start)
        .current,
    ).toBe(0);
    expect(groupRate(group, null, undefined, start).current).toBe(3);
  });

  const dialogProps = () => ({
    item,
    generation: status.generation,
    accountId: status.account.id,
    canChangeGroup: true,
    onClose: vi.fn(),
    onOpenWebsite: vi.fn(),
    onSync: vi.fn(),
    onChange: vi.fn().mockResolvedValue(true),
  });

  it("uses platform and id, sorts missing observations last and keeps the desktop change command", async () => {
    fixture({
      "/groups/available": [
        ...groups,
        { id: 4, name: "Not allowed", platform: "openai", rate_multiplier: 4 },
      ],
    });
    const dialog = dialogProps();
    renderWithQueryClient(
      <CloudRelayGroupDialog {...dialog} consoleStatus={status} />,
    );
    await screen.findByText(/87\.2%/);
    expect(screen.getByRole("img", { name: /87\.2%.*102 ms/ })).toBeVisible();
    expect(screen.queryByText("Not allowed")).toBeNull();
    const rows = () =>
      screen
        .getAllByRole("button")
        .filter((button) => button.querySelector("[title]"));
    click("稳定");
    expect(rows()[0]).toHaveTextContent("Responses");
    expect(rows()[2]).toHaveTextContent("Untested");
    click("速度");
    expect(rows()[0]).toHaveTextContent("Sonnet");
    expect(rows()[2]).toHaveTextContent("Untested");
    await screen.findByText(/专属 0×/);
    click("价格");
    expect(rows()[0]).toHaveTextContent("Sonnet");
    fireEvent.click(rows()[0]);
    expect(dialog.onChange).not.toHaveBeenCalled();
    click("所有应用一起换组");
    await waitFor(() =>
      expect(dialog.onChange).toHaveBeenCalledWith(6, "17", "1"),
    );
  });

  it("shows availability to a group-only session without loading console rates", async () => {
    const { reads } = fixture();
    renderWithQueryClient(
      <CloudRelayGroupDialog
        {...dialogProps()}
        groupStatus={{ ...status, canUseConsole: false, canChangeGroup: true }}
      />,
    );
    await screen.findByText("87.2%");
    expect(screen.getByText("100.0%")).toBeVisible();
    expect(screen.queryByText("速度")).toBeNull();
    expect(reads.mock.calls.map(([path]) => path)).toEqual([
      "/channel-monitors/group-availability",
    ]);
  });
  it("keeps legacy desktop options without issuing console queries", async () => {
    const { reads } = fixture();
    renderWithQueryClient(<CloudRelayGroupDialog {...dialogProps()} />);
    expect(await screen.findByText("Responses")).toBeVisible();
    expect(screen.queryByText("速度")).toBeNull();
    expect(reads).not.toHaveBeenCalled();
  });

  it("reads nested models, token tiers and group-specific media prices with zero values", async () => {
    const { props } = fixture({
      "/channels/available": [
        {
          name: "US",
          platforms: [
            {
              platform: "openai",
              groups: [groups[1]],
              supported_models: [
                {
                  name: "text",
                  pricing: {
                    billing_mode: "token",
                    input_price: 0.000003,
                    output_price: 0.00001,
                    intervals: [{ tier_label: "Long", input_multiplier: 2 }],
                  },
                },
                {
                  name: "picture",
                  pricing: { billing_mode: "image", per_request_price: 9 },
                  pricing_by_group: {
                    2: { billing_mode: "image", image_output_price: 0.04 },
                  },
                },
                {
                  name: "movie",
                  pricing: { billing_mode: "video", per_request_price: 0 },
                },
              ],
            },
          ],
        },
      ],
    });
    renderWithQueryClient(<Channels {...props} initialAction="prices" />);
    const table = within(await screen.findByRole("table"));
    expect(table.getByText(/输入 \$3 · 输出 \$10/)).toBeVisible();
    expect(table.getByText(/Long · 输入 \$6/)).toBeVisible();
    expect(table.getByText("$0.04 / 次")).toBeVisible();
    expect(table.getByText("$0 / 秒")).toBeVisible();
  });

  it("switches readings without a series key and keeps community ratings independent", async () => {
    const { props } = fixture({
      "/model-radar": {
        iq: {
          primary: {
            label: "A",
            latest: { date: "2026-10-03", score: 98, status: "yellow" },
          },
          comparisons: [
            {
              label: "B",
              latest: null,
              recent_days: [{ date: "2026-10-01", score: 101 }],
            },
          ],
        },
        ratings: {
          window_hours: 24,
          models: [{ id: "b", label: "Beta", average: 8.7, count: 4 }],
        },
      },
    });
    renderWithQueryClient(<Channels {...props} initialAction="radar" />);
    expect(await screen.findByText("98.0")).toBeVisible();
    change(/^评测模型/, "B");
    expect(screen.getByText("101.0")).toBeVisible();
    expect(screen.getByText("8.7")).toBeVisible();
  });
});
