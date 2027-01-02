import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ConsoleProps } from "@/lib/api/relayConsole";
import { CloudUsage } from "./Usage";
import {
  chartPoints,
  credits,
  diagnosis,
  recentDays,
  usagePrefill,
} from "./UsageData";
import { Support } from "./Support";
import { supportText } from "./SupportPrivacy";

interface Request {
  method: string;
  path: string;
  data: Record<string, unknown>;
}
const invoke = vi.hoisted(() =>
  vi.fn<(_command: string, request: Request) => Promise<unknown>>(),
);
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => false }));
vi.mock("@tauri-apps/plugin-log", () => ({ info: vi.fn(), error: vi.fn() }));
// jsdom has no layout. Check the actual chart input and rendered totals separately.
vi.mock("recharts", () => ({
  ResponsiveContainer: () => null,
  BarChart: () => null,
  CartesianGrid: () => null,
  XAxis: () => null,
  YAxis: () => null,
  Tooltip: () => null,
  Bar: () => null,
}));

const props: ConsoleProps = {
  status: {
    phase: "signedIn",
    account: { id: "18", email: "private@example.test" },
    keys: [
      { id: "42", name: "Office", maskedKey: "private-mask", status: "active" },
    ],
    persistent: true,
    browserAvailable: true,
    passwordAvailable: true,
    noticePending: false,
    generation: 1,
    syncing: false,
    canChangeGroup: true,
  },
  refresh: vi.fn(async () => {}),
  navigate: vi.fn(),
};
const time = "2026-01-02T03:04:05Z";
const errorRow = {
  id: 73,
  created_at: time,
  model: "model-a",
  category: "quota",
  status_code: 402,
  key_name: "private-name",
  message: "balance low",
  client_ip: "192.0.2.1",
  session_id: "private-session",
};
const log = {
  id: 7,
  created_at: time,
  model: "model-a",
  request_id: "req_demo12",
  api_key_id: 42,
  actual_cost: 0.00001234,
  total_cost: 5,
  billing_type: 0,
  rate_multiplier: 0.5,
  input_tokens: 3,
  output_tokens: 4,
  cache_creation_tokens: 0,
  cache_read_tokens: 1,
  stream: true,
  session_id: "private-session",
};
const ticket = {
  id: 51,
  subject: "请核实账单",
  status: "pending",
  last_message_at: time,
  message_count: 1,
  unread: true,
  messages: [{ id: 1, sender: "staff", content: "已收到", created_at: time }],
};
const pageOf = (item: object) => ({ items: [item], total: 1, pages: 1 });
const calls = () => invoke.mock.calls.map(([, request]) => request);
const posts = () => calls().filter((r) => r.method === "POST");
const button = (name: string | RegExp) => screen.getByRole("button", { name });
const click = (name: string | RegExp) => fireEvent.click(button(name));

function mount(
  Component: typeof CloudUsage | typeof Support,
  initialAction?: string,
) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <Component {...props} initialAction={initialAction} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation(async (_command, { path, method, data }) => {
    switch (path) {
      case "/usage/dashboard/stats":
        return {
          today_actual_cost: 1,
          recorded_actual_cost: 82,
          total_actual_cost: 40,
        };
      case "/usage/dashboard/models":
        return {
          models: [
            {
              model: "model-a",
              requests: 9,
              total_tokens: 77,
              actual_cost: 0.125,
            },
          ],
        };
      case "/usage/dashboard/trend":
        return {
          trend: [
            {
              date: data.start_date,
              requests: 9,
              total_tokens: 77,
              cost: 99,
              actual_cost: 0.125,
            },
          ],
        };
      case "/usage/dashboard/api-keys-usage":
        return {
          stats: { 42: { today_actual_cost: 1, total_actual_cost: 21 } },
        };
      case "/usage":
        return pageOf(log);
      case "/usage/errors":
        return pageOf(errorRow);
      case "/usage/errors/73":
        return {
          ...errorRow,
          error_body: "private-error-body",
          upstream_status_code: 429,
        };
      case "/support/summary":
        return { enabled: true, unread_tickets: 1 };
      case "/support/tickets":
        return method === "GET" ? pageOf(ticket) : ticket;
      case "/support/tickets/51":
        return ticket;
      case "/support/tickets/51/close":
        return { ...ticket, status: "closed" };
      case "/support/tickets/51/messages":
        return {
          ...ticket,
          message_count: 2,
          messages: [
            ...ticket.messages,
            { id: 2, created_at: time, sender: "user", content: data.content },
          ],
        };
      default:
        throw new Error(`Unexpected console path ${path}`);
    }
  });
});

describe("CloudUsage", () => {
  it("uses actual charges at each scope and shares the date, key and requested model filters", async () => {
    mount(CloudUsage, "key:42");
    expect(await screen.findByText(credits(log.actual_cost))).toBeVisible();
    expect(await screen.findByText(credits(0.125))).toBeVisible();
    expect(await screen.findByText(/已记录消费.*82/)).toBeVisible();
    expect(screen.queryByText(credits(99))).not.toBeInTheDocument();
    expect(screen.getByLabelText("API Key")).toHaveValue("42");
    click("详情");
    expect(screen.getByText("req_demo12")).toBeVisible();
    expect(screen.getByText(credits(5))).toBeVisible();
    expect(calls().some((r) => r.path === "/usage/7")).toBe(false);
    click("今天");
    await screen.findByRole("option", { name: "model-a" });
    fireEvent.change(screen.getByLabelText("请求模型"), {
      target: { value: "model-a" },
    });
    await waitFor(() =>
      expect(calls()).toContainEqual(
        expect.objectContaining({
          path: "/usage/dashboard/trend",
          data: expect.objectContaining({
            ...recentDays(1),
            granularity: "hour",
            api_key_id: 42,
            model: "model-a",
          }),
        }),
      ),
    );
    click("错误诊断");
    await screen.findByText(/余额或额度不足/);
    expect(calls()).toContainEqual(
      expect.objectContaining({
        path: "/usage/errors",
        data: expect.objectContaining({
          api_key_id: 42,
          model: "model-a",
          page: 1,
          ...recentDays(1),
        }),
      }),
    );
    click("按 Key");
    expect(await screen.findByText(credits(21))).toBeVisible();
    expect(posts()).toMatchObject([
      { path: "/usage/dashboard/api-keys-usage", data: { api_key_ids: [42] } },
    ]);
    expect(JSON.stringify(calls())).not.toContain("private-mask");
  });

  it("loads failed request details on demand and only drafts allowlisted information", async () => {
    mount(CloudUsage, "errors");
    await screen.findByText(/余额或额度不足/);
    expect(calls().some((r) => r.path === "/usage/errors/73")).toBe(false);
    click("详情");
    expect(await screen.findByText("429")).toBeVisible();
    click("去充值");
    expect(props.navigate).toHaveBeenCalledWith("wallet", "pay");
    fireEvent.click(await screen.findByRole("button", { name: "填写工单" }));
    const draft = vi
      .mocked(props.navigate)
      .mock.calls.find(([section]) => section === "support")?.[1];
    expect(draft).toContain("#73");
    expect(draft).toContain("HTTP 402");
    expect(draft).not.toMatch(/private|192\.0\.2|balance low/);
    expect(posts()).toHaveLength(0);
  });

  it("keeps missing days, tiny charges, safe request IDs and diagnosis categories distinct", () => {
    const range = { ...recentDays(3, new Date(2026, 0, 2)), timezone: "UTC" };
    const points = chartPoints(
      [{ date: "2026-01-01", requests: 1, actual_cost: 1, total_tokens: 2 }],
      range,
    );
    expect(points.map((p) => p.actual_cost)).toEqual([0, 1, 0]);
    expect(credits(1e-8)).not.toBe(credits(0));
    expect(credits(undefined)).toBe("—");
    const t = (zh: string) => zh;
    expect(usagePrefill(log, t)).toContain("req_demo12");
    expect(
      usagePrefill({ ...log, request_id: "sk-privateexample" }, t),
    ).not.toContain("private");
    expect(
      diagnosis({ ...errorRow, category: "auth", status_code: 401 }, t).action,
    ).toBe("key");
    expect(
      diagnosis(
        { ...errorRow, category: "service_unavailable", status_code: 503 },
        t,
      ).action,
    ).toBe("group");
  });
});

describe("Support", () => {
  it("does not open a ticket or request a list until support is enabled", async () => {
    invoke.mockResolvedValueOnce({ enabled: false, unread_tickets: 0 });
    mount(Support, "draft");
    expect(await screen.findByText("站点暂未开放工单。")).toBeVisible();
    expect(calls().map((r) => r.path)).toEqual(["/support/summary"]);
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
  });

  it("lets the user edit a redacted draft, then posts only the confirmed text", async () => {
    mount(
      Support,
      "云端错误 ID #73\nAuthorization: Bearer secret-1\nX-Session-Id: secret-2\nCookie: sid=secret-3\nsk-testexample",
    );
    const content = await screen.findByLabelText("问题描述");
    const preview = (content as HTMLTextAreaElement).value;
    expect(preview).toContain("#73");
    expect(preview).not.toMatch(/secret|sk-test/);
    fireEvent.change(screen.getByLabelText("主题"), {
      target: { value: "请核实账单" },
    });
    fireEvent.change(content, {
      target: { value: "云端错误 ID #73\n我已充值\napi_key=secret-4" },
    });
    click("预览工单");
    expect(screen.getByText(/我已充值/)).toHaveTextContent("[REDACTED]");
    expect(posts()).toHaveLength(0);
    click("确认发送");
    expect(await screen.findByText("已收到")).toBeVisible();
    expect(posts()).toHaveLength(1);
    expect(posts()[0].path).toBe("/support/tickets");
    expect(posts()[0].data).toEqual({
      subject: "请核实账单",
      category: "api",
      content: "云端错误 ID #73\n我已充值\n[REDACTED]",
    });
    expect(JSON.stringify(posts())).not.toMatch(/secret|private|sk-test/);
  });

  it("reads on demand, confirms close and supports reopening with a reply", async () => {
    mount(Support);
    const item = await screen.findByRole("button", { name: /请核实账单/ });
    expect(calls().find((r) => r.path === "/support/tickets")?.data).toEqual({
      page: 1,
      page_size: 20,
    });
    expect(calls().some((r) => r.path === "/support/tickets/51")).toBe(false);
    fireEvent.click(item);
    await screen.findByText("已收到");
    click("关闭工单");
    expect(posts()).toHaveLength(0);
    click("确认关闭");
    expect(await screen.findByText("已关闭")).toBeVisible();
    fireEvent.change(screen.getByLabelText("回复内容"), {
      target: { value: "还有问题" },
    });
    click("预览回复");
    click("确认回复并重新打开");
    await waitFor(() => expect(screen.getByText("待处理")).toBeVisible());
    expect(posts().map((r) => [r.path, r.data])).toEqual([
      ["/support/tickets/51/close", {}],
      ["/support/tickets/51/messages", { content: "还有问题" }],
    ]);
    expect(screen.getByLabelText("回复内容")).toHaveValue("");
  });

  it("keeps a failed submission editable and follows character rather than UTF-16 limits", async () => {
    mount(Support, "trace #73");
    const subject = await screen.findByLabelText("主题");
    fireEvent.change(subject, { target: { value: "测".repeat(121) } });
    expect(button("预览工单")).toBeDisabled();
    fireEvent.change(subject, { target: { value: "🧾".repeat(120) } });
    click("预览工单");
    invoke.mockRejectedValueOnce("rateLimited");
    click("确认发送");
    expect(await screen.findByRole("alert")).toHaveTextContent("请稍后再试");
    click("返回编辑");
    expect(screen.getByLabelText("问题描述")).toHaveValue("trace #73");
  });

  it("clears the visible draft and prefill when accounts change", async () => {
    const client = new QueryClient();
    const prefill = "云端错误 ID #73";
    const renderAccount = (id: string) => (
      <QueryClientProvider client={client}>
        <Support
          {...props}
          status={{
            ...props.status,
            account: { id, email: `${id}@example.test` },
          }}
          initialAction={prefill}
        />
      </QueryClientProvider>
    );
    const view = render(renderAccount("18"));
    const description = await screen.findByLabelText("问题描述");
    expect(description).toHaveValue(prefill);
    fireEvent.change(description, {
      target: { value: "previous draft" },
    });
    view.rerender(renderAccount("19"));
    await screen.findByRole("button", { name: "新建工单" });
    click("新建工单");
    expect(screen.getByLabelText("问题描述")).toHaveValue("");
    expect(posts()).toHaveLength(0);
  });

  it("discards pasted conversations and multi-line credentials", () => {
    expect(
      supportText('错误 #42\n{"messages":[\n{"content":"private"}]}'),
    ).toBe("错误 #42\n[REDACTED]");
    expect(
      supportText(
        "X-Api-Key: private\nsession_id=private\nuser: private\nmore",
      ),
    ).not.toMatch(/private|more/);
  });
});
