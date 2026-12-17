import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CursorAgentPanel } from "@/components/cursor/CursorAgentPanel";
import { CursorWorkspace } from "@/components/cursor/CursorWorkspace";
import type {
  AgentProfile,
  AgentRecord,
  AgentStatus,
} from "@/lib/api/cursorAgent";
import type { Provider } from "@/types";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const east: Provider = {
  id: "east",
  name: "East",
  settingsConfig: {
    baseUrl: "https://east.example.test/v1",
    upstreamProtocol: "responses",
    credentialRef: "PRIVATE-ref",
    credentialSlots: [
      { id: "spare", label: "Backup", reference: "PRIVATE-backup" },
    ],
  },
};
const west: Provider = {
  id: "west",
  name: "West",
  settingsConfig: {
    connectionMode: "anthropic",
    baseUrl: "https://west.example.test",
    credentialRef: "PRIVATE-other",
  },
};
const saved: AgentProfile = {
  revision: 4,
  strategy: "manual",
  retries: 5,
  control: "native",
  rows: [
    {
      id: "A",
      providerId: "east",
      model: "alpha",
      slotIds: ["primary"],
      auto: false,
    },
  ],
};
const models = {
  version: "v1",
  autoDisable: true,
  models: [
    { id: "alpha", saved: true },
    { id: "disabled", saved: true, manualDisabled: true },
    { id: "catalog", saved: false },
  ],
};
const stopped: AgentStatus = { phase: "stopped" };
const waiting: AgentStatus = { phase: "waiting" };
const connected: AgentStatus = { phase: "connected", protocol: "inference" };
const history: AgentRecord[] = [
  {
    turn: "turn-1",
    requestId: "req-a",
    atMs: 1000,
    result: "succeeded",
    errorCode: null,
    attempts: [
      {
        channelId: "A",
        slotId: "primary",
        channelLabel: "Old card",
        slotLabel: "Main",
        model: "old-alpha",
        result: "failed",
        errorCode: "upstream_rate_limit",
        durationMs: 45,
        inputTokens: null,
        outputTokens: null,
      },
      {
        channelId: "B",
        slotId: "spare",
        channelLabel: "Other card",
        slotLabel: "Lab",
        model: "beta",
        result: "succeeded",
        errorCode: null,
        durationMs: 600,
        inputTokens: 10,
        outputTokens: 0,
      },
    ],
  },
  {
    turn: "turn-1",
    requestId: "req-b",
    atMs: 2000,
    result: "interrupted",
    errorCode: "PRIVATE-error",
    attempts: [],
  },
];
const ipc = {
  cursor_gateway_list: vi.fn(),
  cursor_agent_load: vi.fn(),
  cursor_agent_status: vi.fn(),
  cursor_agent_recent: vi.fn(),
  cursor_agent_save: vi.fn(),
  cursor_agent_start: vi.fn(),
  cursor_agent_stop: vi.fn(),
  cursor_agent_clear: vi.fn(),
  cursor_model_tools_state: vi.fn(),
};
const mount = () => render(<CursorAgentPanel providers={{ east, west }} />);
const start = () =>
  screen.getByRole("button", { name: "启动代理并打开 Cursor" });
const stop = () => screen.getByRole("button", { name: "停止代理" });
const save = () => screen.getByRole("button", { name: "保存配置" });
const check = (name: string) =>
  fireEvent.click(screen.getByRole("checkbox", { name }));
const selectControl = (value: string) =>
  fireEvent.change(screen.getByRole("combobox", { name: "控制来源" }), {
    target: { value },
  });
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { resolve, promise };
}

describe("CursorAgentPanel", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    ipc.cursor_gateway_list.mockResolvedValue([]);
    ipc.cursor_agent_load.mockResolvedValue(null);
    ipc.cursor_agent_status.mockResolvedValue(stopped);
    ipc.cursor_agent_recent.mockResolvedValue([]);
    ipc.cursor_agent_start.mockResolvedValue(waiting);
    ipc.cursor_model_tools_state.mockResolvedValue(models);
    invoke.mockImplementation(async (command: keyof typeof ipc, payload) => {
      return ipc[command](payload);
    });
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("only reads local state on mount and explains manual and multi-card scope", async () => {
    render(<CursorAgentPanel providers={{}} />);
    expect(await screen.findByText("已停止")).toBeVisible();
    expect(
      screen.getByRole("button", { name: "启动代理并打开 Cursor" }),
    ).toBeDisabled();
    expect(screen.getByRole("button", { name: "保存配置" })).toBeDisabled();
    expect(screen.getByText(/手选只使用该卡.*Auto.*上下文/)).toBeVisible();
    expect(screen.getByText(/集成终端.*继承.*代理.*证书/)).toBeVisible();
    expect(screen.queryByRole("combobox", { name: "选路策略" })).toBeNull();
    expect(invoke.mock.calls.map(([command]) => command).sort()).toEqual([
      "cursor_agent_load",
      "cursor_agent_recent",
      "cursor_agent_status",
    ]);
  });

  it("restores a running session on workspace re-entry without starting, stopping or publishing", async () => {
    ipc.cursor_agent_status.mockResolvedValue({
      ...connected,
      protocol: "classic",
    });
    const first = render(<CursorWorkspace providers={{}} />);
    await screen.findByText("AgentService");
    first.unmount();
    render(<CursorWorkspace providers={{}} />);
    const panel = await screen.findByRole("region", {
      name: "桌面 Agent 代理",
    });
    await within(panel).findByText("已接入");
    expect(stop()).toBeEnabled();
    expect(ipc.cursor_agent_start).not.toHaveBeenCalled();
    expect(ipc.cursor_agent_stop).not.toHaveBeenCalled();
    expect(ipc.cursor_agent_save).not.toHaveBeenCalled();
  });

  it("shows the single client without an inert selector and passes its public ID", async () => {
    ipc.cursor_agent_load.mockResolvedValue(saved);
    ipc.cursor_agent_status.mockResolvedValue({
      ...stopped,
      clients: [{ id: "system-grok-build", name: "Grok Build 3.4" }],
    });
    mount();
    await waitFor(() => expect(start()).toBeEnabled());
    expect(screen.getByText("Grok Build 3.4")).toBeVisible();
    expect(screen.queryByRole("combobox", { name: "客户端" })).toBeNull();
    fireEvent.click(start());
    await screen.findByText("等待首个 Agent 请求");
    expect(ipc.cursor_agent_start).toHaveBeenCalledWith({
      revision: 4,
      client: "system-grok-build",
    });
  });

  it("disambiguates two installations with the same name and version", async () => {
    ipc.cursor_agent_load.mockResolvedValue(saved);
    ipc.cursor_agent_status.mockResolvedValue({
      ...stopped,
      clients: [
        { id: "system-cursor", name: "Cursor 3.5" },
        { id: "user-cursor", name: "Cursor 3.5" },
      ],
    });
    mount();
    const select = await screen.findByRole("combobox", { name: "客户端" });
    expect(
      within(select).getByRole("option", { name: /Cursor 3.5.*user-cursor/ }),
    ).toBeVisible();
    expect(
      within(select).getByRole("option", { name: /Cursor 3.5.*system-cursor/ }),
    ).toBeVisible();
    expect(start()).toBeDisabled();
  });

  it("prevents launch when no installation is identified and reloads the list on request", async () => {
    ipc.cursor_agent_load.mockResolvedValue(saved);
    ipc.cursor_agent_status
      .mockResolvedValueOnce({ ...stopped, clients: [] })
      .mockResolvedValue({
        ...stopped,
        clients: [{ id: "user-cursor", name: "Cursor 3.5" }],
      });
    mount();
    expect(await screen.findByRole("alert")).toHaveTextContent(/客户端/);
    expect(start()).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "重新加载" }));
    await waitFor(() => expect(start()).toBeEnabled());
    expect(ipc.cursor_agent_start).not.toHaveBeenCalled();
  });

  it("preserves an unsaved selection when the model tools update and shows that it is not applied yet", async () => {
    ipc.cursor_agent_load.mockResolvedValue(saved);
    ipc.cursor_agent_status.mockResolvedValue(connected);
    mount();
    await screen.findByRole("checkbox", { name: "East / alpha / Backup" });
    check("East / alpha / Backup");
    act(() => {
      window.dispatchEvent(new Event("cursor-model-tools-changed"));
    });
    expect(
      await screen.findByRole("checkbox", { name: "East / alpha / Backup" }),
    ).toBeChecked();
    expect(screen.getByText(/未保存.*下一轮/)).toBeVisible();
    expect(ipc.cursor_agent_save).not.toHaveBeenCalled();
    expect(ipc.cursor_agent_start).not.toHaveBeenCalled();
    expect(stop()).toBeEnabled();
  });

  it("only offers safe destinations and does not display URL paths or credential references", async () => {
    const card = (id: string, baseUrl: string): Provider => ({
      ...east,
      id,
      name: id,
      settingsConfig: { ...east.settingsConfig, baseUrl },
    });
    render(
      <CursorAgentPanel
        providers={{
          unsafe: card("unsafe", "http://example.test"),
          user: card("user", "https://PRIVATE-user@example.test/v1"),
          query: card("query", "https://example.test/v1?token=PRIVATE"),
          loopback: card("loopback", "http://127.0.0.1:4242/PRIVATE-path"),
          unbound: {
            id: "unbound",
            name: "unbound",
            settingsConfig: { baseUrl: "https://example.test" },
          },
        }}
      />,
    );
    expect(await screen.findByText(/127.0.0.1:4242/)).toBeVisible();
    expect(screen.getAllByRole("checkbox")).toHaveLength(1);
    expect(screen.queryByText(/PRIVATE/)).toBeNull();
  });

  it("requires explicit slots, keeps same-name channels separate and never publishes or launches on save", async () => {
    ipc.cursor_agent_save.mockResolvedValue(saved);
    mount();
    fireEvent.click(
      await screen.findByRole("checkbox", { name: "East / alpha" }),
    );
    expect(
      screen.getByRole("checkbox", { name: "West / alpha" }),
    ).not.toBeChecked();
    expect(screen.getByText(/east.example.test/)).toHaveTextContent(
      "Responses",
    );
    expect(screen.getByText(/west.example.test/)).toHaveTextContent("Messages");
    expect(screen.queryByText(/PRIVATE|disabled|catalog|\/v1/)).toBeNull();
    expect(save()).toBeDisabled();
    expect(
      screen.getByRole("option", { name: "CR-Switch 多卡路由" }),
    ).toBeDisabled();
    check("East / alpha / 主 Key");
    expect(start()).toBeDisabled();
    fireEvent.click(save());
    await waitFor(() => expect(start()).toBeEnabled());
    expect(ipc.cursor_agent_save).toHaveBeenCalledWith({
      profile: {
        revision: 0,
        strategy: "manual",
        retries: 5,
        control: "native",
        rows: [
          {
            providerId: "east",
            id: "",
            model: "alpha",
            slotIds: ["primary"],
            auto: false,
          },
        ],
      },
    });
    expect(ipc.cursor_agent_start).not.toHaveBeenCalled();
    expect(JSON.stringify(invoke.mock.calls)).not.toContain("PRIVATE");
    fireEvent.click(start());
    expect(await screen.findByText("等待首个 Agent 请求")).toBeVisible();
    expect(ipc.cursor_agent_start).toHaveBeenCalledWith({ revision: 4 });
    expect(start()).toBeDisabled();
  });

  it("caps the preview at the number of approved keys even if retries are higher", async () => {
    mount();
    await screen.findByRole("checkbox", { name: "East / alpha" });
    check("East / alpha");
    check("East / alpha / Backup");
    check("East / alpha / 加入 Auto");
    const preview = screen.getByRole("region", { name: "Auto 尝试顺序" });
    expect(preview).toHaveTextContent(/最多.*1 次.*1 个候选/);
    expect(preview).not.toHaveTextContent("主 Key");
  });

  it("previews the primary first and retains saved backup order after a card refresh", async () => {
    const settingsConfig = {
      ...east.settingsConfig,
      credentialSlots: [
        { id: "second", label: "Second", reference: "PRIVATE-2" },
        { id: "first", label: "First", reference: "PRIVATE-1" },
      ],
    };
    ipc.cursor_agent_load.mockResolvedValue({
      ...saved,
      rows: [
        {
          ...saved.rows[0],
          auto: true,
          slotIds: ["first", "primary", "second"],
        },
      ],
    });
    render(
      <CursorAgentPanel providers={{ east: { ...east, settingsConfig } }} />,
    );
    const preview = await screen.findByRole("region", {
      name: "Auto 尝试顺序",
    });
    expect(preview).toHaveTextContent(/主 Key.*First.*Second/);
  });

  it("previews primary before spares, truncates excess Auto attempts and saves explicit ordering", async () => {
    ipc.cursor_agent_load.mockResolvedValue(saved);
    ipc.cursor_agent_save.mockRejectedValue("PRIVATE");
    mount();
    await waitFor(() => expect(start()).toBeEnabled());
    check("East / alpha / Backup");
    check("East / alpha / 加入 Auto");
    check("West / alpha");
    check("West / alpha / 主 Key");
    check("West / alpha / 加入 Auto");
    selectControl("auto");
    const retries = screen.getByRole("spinbutton");
    fireEvent.change(retries, { target: { value: "1.5" } });
    expect(save()).toBeDisabled();
    fireEvent.change(retries, { target: { value: "1" } });
    const preview = screen.getByRole("region", { name: "Auto 尝试顺序" });
    expect(preview).toHaveTextContent(/East.*主 Key.*East.*Backup/);
    expect(preview).not.toHaveTextContent("West");
    expect(preview).toHaveTextContent(/最多.*2.*3/);
    fireEvent.click(screen.getByRole("button", { name: "上移 West / alpha" }));
    expect(preview).toHaveTextContent(/West.*East/);
    fireEvent.change(screen.getByRole("combobox", { name: "选路策略" }), {
      target: { value: "latency" },
    });
    expect(start()).toBeDisabled();
    fireEvent.click(save());
    expect(ipc.cursor_agent_save).toHaveBeenCalledWith({
      profile: {
        revision: 4,
        control: "auto",
        strategy: "latency",
        retries: 1,
        rows: [
          {
            id: "",
            providerId: "west",
            model: "alpha",
            auto: true,
            slotIds: ["primary"],
          },
          {
            id: "A",
            providerId: "east",
            model: "alpha",
            auto: true,
            slotIds: ["primary", "spare"],
          },
        ],
      },
    });
    expect(await screen.findByRole("alert")).not.toHaveTextContent("PRIVATE");
    expect(start()).toBeDisabled();
    expect(save()).toBeEnabled();
  });

  it("rejects removed manual channels and does not quietly reset to native or Auto", async () => {
    ipc.cursor_agent_load.mockResolvedValue(saved);
    mount();
    await waitFor(() => expect(start()).toBeEnabled());
    selectControl("A");
    check("West / alpha");
    check("West / alpha / 主 Key");
    check("East / alpha");
    expect(screen.getByRole("alert")).toHaveTextContent(/渠道/);
    expect(save()).toBeDisabled();
    selectControl("native");
    expect(save()).toBeEnabled();
  });

  it("refuses to shrink a saved grant when a model or slot disappears", async () => {
    ipc.cursor_agent_load.mockResolvedValue({
      ...saved,
      rows: [{ ...saved.rows[0], slotIds: ["primary", "retired"] }],
    });
    mount();
    expect(await screen.findByRole("alert")).toHaveTextContent(/授权/);
    expect(start()).toBeDisabled();
    check("West / alpha");
    check("West / alpha / 主 Key");
    expect(save()).toBeDisabled();
    check("East / alpha");
    expect(save()).toBeEnabled();
    ipc.cursor_model_tools_state.mockResolvedValue({ ...models, models: [] });
    act(() => {
      window.dispatchEvent(new Event("cursor-model-tools-changed"));
    });
    await screen.findByRole("alert");
    expect(save()).toBeDisabled();
    expect(ipc.cursor_agent_save).not.toHaveBeenCalled();
    expect(ipc.cursor_agent_start).not.toHaveBeenCalled();
  });

  it("never overwrites a partially loaded selection and still permits stopping", async () => {
    ipc.cursor_agent_load.mockResolvedValue(saved);
    ipc.cursor_agent_status.mockResolvedValue(connected);
    ipc.cursor_model_tools_state
      .mockResolvedValueOnce(models)
      .mockRejectedValueOnce("PRIVATE");
    mount();
    expect(await screen.findByRole("alert")).not.toHaveTextContent("PRIVATE");
    expect(save()).toBeDisabled();
    expect(stop()).toBeEnabled();
    expect(screen.getByRole("status")).toHaveTextContent("InferenceService");
    ipc.cursor_agent_status.mockResolvedValue(stopped);
    fireEvent.click(stop());
    await screen.findByText("已停止");
    expect(ipc.cursor_agent_stop).toHaveBeenCalledOnce();
    expect(start()).toBeDisabled();
  });

  it("keeps the stop control available with unreadable status, profile and journal", async () => {
    ipc.cursor_agent_load.mockRejectedValue("PRIVATE-profile");
    ipc.cursor_agent_status.mockRejectedValue("PRIVATE-status");
    ipc.cursor_agent_recent.mockRejectedValue("PRIVATE-history");
    mount();
    await waitFor(() =>
      expect(screen.getAllByRole("alert").length).toBeGreaterThan(1),
    );
    expect(screen.queryByText(/PRIVATE/)).toBeNull();
    expect(save()).toBeDisabled();
    expect(start()).toBeDisabled();
    expect(stop()).toBeEnabled();
    fireEvent.click(stop());
    await waitFor(() => expect(ipc.cursor_agent_stop).toHaveBeenCalledOnce());
  });

  it("requires a choice of verified clients and gives a local recovery message for an existing instance", async () => {
    ipc.cursor_agent_load.mockResolvedValue(saved);
    ipc.cursor_agent_status.mockResolvedValue({
      ...stopped,
      clients: [
        { id: "cursor", name: "Cursor 3.3" },
        { id: "grok", name: "Grok Build 3.4" },
      ],
    });
    ipc.cursor_agent_start.mockRejectedValue("cursorAlreadyRunning");
    mount();
    await screen.findByRole("option", { name: "Grok Build 3.4" });
    expect(start()).toBeDisabled();
    fireEvent.change(screen.getByRole("combobox", { name: "客户端" }), {
      target: { value: "grok" },
    });
    fireEvent.click(start());
    expect(await screen.findByRole("alert")).toHaveTextContent(/完全退出/);
    expect(ipc.cursor_agent_start).toHaveBeenCalledWith({
      revision: 4,
      client: "grok",
    });
  });

  it("can stop during launch and ignores a delayed success after cancellation", async () => {
    const pending = deferred<AgentStatus>();
    ipc.cursor_agent_load.mockResolvedValue(saved);
    ipc.cursor_agent_start.mockReturnValue(pending.promise);
    mount();
    await waitFor(() => expect(start()).toBeEnabled());
    fireEvent.click(start());
    expect(screen.getByRole("status")).toHaveTextContent("启动中");
    expect(stop()).toBeEnabled();
    fireEvent.click(stop());
    await screen.findByText("已停止");
    await act(async () => pending.resolve(waiting));
    expect(screen.getByRole("status")).toHaveTextContent("已停止");
    expect(ipc.cursor_agent_stop).toHaveBeenCalledOnce();
  });

  it("keeps each card identifiable even when both saved models are disabled", async () => {
    ipc.cursor_agent_load.mockResolvedValue({
      ...saved,
      rows: [...saved.rows, { ...saved.rows[0], id: "B", providerId: "west" }],
    });
    ipc.cursor_model_tools_state.mockResolvedValue({ ...models, models: [] });
    mount();
    await screen.findByRole("alert");
    expect(screen.getByLabelText("East / alpha")).toBeChecked();
    expect(screen.getByLabelText("West / alpha")).toBeChecked();
    expect(start()).toBeDisabled();
  });

  it("does not substitute internal provider IDs for names after a card is deleted", async () => {
    ipc.cursor_agent_load.mockResolvedValue({
      ...saved,
      rows: [{ ...saved.rows[0], providerId: "PRIVATE-removed" }],
    });
    mount();
    await screen.findByRole("alert");
    expect(screen.queryByText(/PRIVATE/)).toBeNull();
    expect(start()).toBeDisabled();
  });

  it("requires a fresh save when authorization changes and never launches implicitly", async () => {
    ipc.cursor_agent_load.mockResolvedValue(saved);
    ipc.cursor_agent_start.mockRejectedValue("cursorAgentBinding");
    ipc.cursor_agent_save.mockResolvedValue({ ...saved, revision: 5 });
    mount();
    await waitFor(() => expect(start()).toBeEnabled());
    fireEvent.click(start());
    expect(await screen.findByRole("alert")).toHaveTextContent(/授权.*保存/);
    expect(start()).toBeDisabled();
    fireEvent.click(save());
    await waitFor(() => expect(start()).toBeEnabled());
    expect(ipc.cursor_agent_start).toHaveBeenCalledOnce();
    fireEvent.click(start());
    await waitFor(() =>
      expect(ipc.cursor_agent_start).toHaveBeenLastCalledWith({ revision: 5 }),
    );
    await screen.findByRole("alert");
  });

  it("locks a stale revision until an explicit reload completes", async () => {
    const pending = deferred<AgentProfile>();
    ipc.cursor_agent_load
      .mockResolvedValueOnce(saved)
      .mockReturnValue(pending.promise);
    ipc.cursor_agent_save.mockRejectedValue("cursorAgentRevision");
    mount();
    await waitFor(() => expect(start()).toBeEnabled());
    check("East / alpha / Backup");
    fireEvent.click(save());
    expect(await screen.findByRole("alert")).toHaveTextContent(/版本/);
    expect(save()).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "重新加载" }));
    await act(async () => {});
    expect(start()).toBeDisabled();
    await act(async () => pending.resolve({ ...saved, revision: 9 }));
    expect(start()).toBeEnabled();
    fireEvent.click(start());
    await screen.findByText("等待首个 Agent 请求");
    expect(ipc.cursor_agent_start).toHaveBeenCalledWith({ revision: 9 });
  });

  it("lets a reloaded revision start even when the backend still reports the previous failed launch", async () => {
    ipc.cursor_agent_load
      .mockResolvedValueOnce(saved)
      .mockResolvedValue({ ...saved, revision: 7 });
    ipc.cursor_agent_status.mockResolvedValue({
      phase: "failed",
      code: "cursorAgentRevision",
    });
    mount();
    await screen.findByText(/版本已变化/);
    expect(start()).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "重新加载" }));
    await screen.findByText(/当前版本 7/);
    expect(start()).toBeEnabled();
  });

  it("allows retry after the desktop process acknowledges repaired credentials", async () => {
    ipc.cursor_agent_load.mockResolvedValue(saved);
    ipc.cursor_agent_status
      .mockResolvedValueOnce({ phase: "failed", code: "cursorAgentBinding" })
      .mockResolvedValue(stopped);
    ipc.cursor_agent_save.mockResolvedValue({ ...saved, revision: 5 });
    mount();
    await screen.findByText(/授权已变化/);
    fireEvent.click(save());
    await screen.findByText(/当前版本 5/);
    expect(start()).toBeEnabled();
  });

  it("does not hide a stop failure behind an independent profile or status load failure", async () => {
    ipc.cursor_agent_load.mockRejectedValue("PRIVATE-load");
    ipc.cursor_agent_status.mockRejectedValue("PRIVATE-status");
    ipc.cursor_agent_stop.mockRejectedValue("PRIVATE-stop");
    mount();
    await screen.findByText(/无法读取已保存的配置/);
    fireEvent.click(stop());
    await waitFor(() => expect(ipc.cursor_agent_stop).toHaveBeenCalledOnce());
    expect(screen.getByText(/无法确认代理已停止/)).toBeVisible();
    expect(screen.getByText(/无法获取代理状态/)).toBeVisible();
    expect(stop()).toBeEnabled();
    expect(screen.queryByText(/PRIVATE/)).toBeNull();
  });

  it("reads one last snapshot after stop so a cancellation between polls is visible", async () => {
    ipc.cursor_agent_status
      .mockResolvedValueOnce(waiting)
      .mockResolvedValue(stopped);
    ipc.cursor_agent_recent
      .mockResolvedValueOnce([])
      .mockResolvedValue(history);
    mount();
    await screen.findByText("等待首个 Agent 请求");
    fireEvent.click(stop());
    await screen.findByText("已停止");
    expect(screen.getByText("req-b")).toBeVisible();
  });

  it("allows an unreadable journal to be cleared explicitly and handles failures privately", async () => {
    ipc.cursor_agent_recent.mockRejectedValue("PRIVATE-journal");
    ipc.cursor_agent_clear.mockRejectedValueOnce("PRIVATE-clear");
    mount();
    await screen.findByText(/无法读取本机记录/);
    const clear = () =>
      fireEvent.click(screen.getByRole("button", { name: "清空本机记录" }));
    clear();
    fireEvent.click(screen.getByRole("button", { name: "确认清空" }));
    await screen.findByText(/清空失败/);
    expect(screen.queryByText(/PRIVATE/)).toBeNull();
    clear();
    fireEvent.click(screen.getByRole("button", { name: "确认清空" }));
    expect(await screen.findByText("暂无本机记录。")).toBeVisible();
  });

  it("polls only while running, discards stale status and journal responses, and stops polling on unmount", async () => {
    vi.useFakeTimers();
    const lateStatus = deferred<AgentStatus>();
    const lateRecords = deferred<AgentRecord[]>();
    ipc.cursor_agent_status.mockResolvedValue(waiting);
    let view!: ReturnType<typeof mount>;
    await act(async () => {
      view = mount();
    });
    ipc.cursor_agent_status
      .mockReturnValueOnce(lateStatus.promise)
      .mockResolvedValue(connected);
    ipc.cursor_agent_recent
      .mockReturnValueOnce(lateRecords.promise)
      .mockResolvedValue(history);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1999);
    });
    expect(ipc.cursor_agent_status).toHaveBeenCalledOnce();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2001);
    });
    expect(ipc.cursor_agent_status).toHaveBeenCalledTimes(3);
    await act(async () => {
      lateStatus.resolve(stopped);
      lateRecords.resolve([]);
    });
    expect(screen.getByRole("status")).toHaveTextContent("已接入");
    expect(screen.getByText("req-b")).toBeVisible();
    view.unmount();
    vi.clearAllMocks();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(invoke).not.toHaveBeenCalled();
  });

  it("distinguishes local diagnostics without exposing arbitrary error, status or protocol fields", async () => {
    ipc.cursor_agent_status.mockResolvedValue({
      phase: "failed",
      code: "PRIVATE-error",
      protocol: "PRIVATE-protocol",
    });
    const diagnostics = [
      ["upstream_timeout", "超时"],
      ["upstream_auth", "凭据"],
      ["upstream_quota", "额度"],
      ["invalid_request", "请求与模型"],
      ["invalid_upstream", "上游"],
      ["no_eligible_slot", "可用的 Key"],
      ["invalid_stream", "格式无效"],
      ["client_write_failed", "客户端"],
      ["PRIVATE-body", "未知"],
    ];
    ipc.cursor_agent_recent.mockResolvedValue(
      diagnostics.map(([errorCode], index) => ({
        ...history[1],
        requestId: "test-" + index,
        errorCode,
        result: index === 8 ? "PRIVATE-result" : "failed",
      })),
    );
    mount();
    await screen.findByRole("region", { name: "turn-1" });
    for (const [index, [, expected]] of diagnostics.entries()) {
      expect(
        screen.getByRole("group", { name: "test-" + index }),
      ).toHaveTextContent(expected);
    }
    expect(screen.queryByText(/PRIVATE/)).toBeNull();
    expect(stop()).toBeEnabled();
  });

  it("groups calls by turn, retains historical labels and zero counts, and confirms local erasure", async () => {
    ipc.cursor_agent_recent.mockResolvedValue(history);
    mount();
    const turn = await screen.findByRole("region", { name: "turn-1" });
    expect(within(turn).getByText("req-b")).toBeVisible();
    const request = within(turn).getByRole("group", { name: "req-a" });
    expect(request).toHaveTextContent(
      /Old card.*old-alpha.*Main.*上游限流.*45 ms/,
    );
    expect(request).toHaveTextContent(/输入 Token.*未知.*输出 Token.*未知/);
    expect(request).toHaveTextContent(
      /Other card.*beta.*Lab.*600 ms.*输入 Token.*10.*输出 Token.*0/,
    );
    expect(screen.queryByText(/PRIVATE/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "清空本机记录" }));
    expect(ipc.cursor_agent_clear).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "确认清空" }));
    await waitFor(() => expect(screen.queryByText("req-a")).toBeNull());
    expect(ipc.cursor_agent_clear).toHaveBeenCalledOnce();
  });
});
