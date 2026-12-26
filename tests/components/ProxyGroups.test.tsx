import { afterEach, describe, expect, it, vi } from "vitest";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { ProxyGroups } from "@/components/connections/ProxyGroups";
import { lineIcon, RouteIcon } from "@/components/connections/RouteIcon";
import { availableLines, type Client } from "@/components/connections/routes";
import type { Group, RouteControls } from "@/components/connections/useRoutes";
import { metricLookup } from "@/components/connections/performance";
import { copyText } from "@/lib/clipboard";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";
import { streamCheckProvider } from "@/lib/api/connectivity-check";
import type { Provider } from "@/types";
import { pngDataUri } from "../fixtures/customIcon";

vi.mock("@/lib/clipboard", () => ({ copyText: vi.fn(async () => {}) }));
vi.mock("@/lib/api/connectivity-check", () => ({
  streamCheckProvider: vi.fn(async () => ({
    status: "operational",
    responseTimeMs: 32,
  })),
}));
vi.mock("@/lib/toast", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

const key: CloudRelayStatus["keys"][number] = {
  id: "23",
  providerId: "relay",
  groupId: "9",
  groupName: "GPT 高速",
  platform: "openai",
  status: "active",
  name: "private label",
  maskedKey: "private mask",
  clients: [
    { appId: "codex", compatible: true },
    { appId: "claude", compatible: true },
  ],
};
const status: CloudRelayStatus = {
  phase: "signedIn",
  account: { id: "customer", email: "demo@example.invalid" },
  keys: [key],
  persistent: true,
  syncing: false,
  generation: 5,
  canUseConsole: true,
  noticePending: false,
  browserAvailable: true,
  passwordAvailable: true,
};
const providers: Record<string, Provider> = {
  relay: {
    id: "relay",
    name: key.name,
    settingsConfig: {},
    meta: { cloudrelay: { platform: key.platform } },
  },
  local: {
    id: "local",
    name: "DeepSeek",
    icon: "deepseek",
    settingsConfig: { apiKey: "private secret" },
  },
};
function group(app: Client): Group {
  const lines = availableLines(app, status, providers, Date.now());
  return {
    app,
    lines,
    mode: {
      mode: "route",
      attached: true,
      takeoverDeferred: false,
      routeProviderId: "relay",
      directProviderId: "native",
    },
    locked: false,
    busy: false,
    current: lines[0],
    directName: "Official",
    providerFor: (id) => providers[id],
  };
}
function setup(groups = [group("codex")], activeStatus = status) {
  const routes: RouteControls = {
    groups,
    apply: vi.fn(async () => {}),
    setAll: vi.fn(async () => {}),
    sync: vi.fn(async () => {}),
    busy: false,
    pending: undefined,
    issue: undefined,
    dismiss: vi.fn(),
    allDirect: false,
    allRouted: true,
    bulkDisabled: false,
  };
  const onUsage = vi.fn(),
    onConfigure = vi.fn(),
    onAdvanced = vi.fn();
  const lookup = metricLookup(
    {
      groups: [
        {
          id: 9,
          platform: "openai",
          output_tps: 123.5,
          success_rate: 0.987,
          ttft_p50_ms: 330,
        },
      ],
    },
    undefined,
    undefined,
  );
  const view = render(
    <ProxyGroups
      routes={routes}
      status={activeStatus}
      onUsage={onUsage}
      onConfigure={onConfigure}
      onAdvanced={onAdvanced}
      onLogin={vi.fn()}
      performance={{
        lookup,
        through: undefined,
        cloudFailed: false,
        localFailed: false,
      }}
      order="tps"
      setOrder={vi.fn()}
    />,
  );
  return { routes, onUsage, onConfigure, onAdvanced, ...view };
}
const button = (name: string) => screen.getByRole("button", { name });
const menu = (name: string) => screen.getByRole("menuitem", { name });
const right = (node: HTMLElement) =>
  fireEvent.contextMenu(node, { button: 2, clientX: 150, clientY: 88 });
const local = "Codex · DeepSeek",
  cloud = "Codex · GPT 高速";
afterEach(() => {
  localStorage.removeItem("cr-switch.pinned-route.codex");
  vi.unstubAllGlobals();
});

describe("route icons", () => {
  it.each([
    ["anthropic", "claude"],
    ["openai", "openai"],
    ["gemini", "gemini"],
    ["moonshot", "kimi"],
  ])("matches %s by platform", (platform, expected) => {
    expect(
      lineIcon({ id: "a", title: "Auto", key: { ...key, platform } }),
    ).toBe(expected);
  });
  it("uses valid custom and configured icons ahead of the platform, and falls back safely", () => {
    const line = { id: "a", title: "本地 Ollama", key };
    const icon = pngDataUri(96, 96);
    expect(lineIcon({ ...line, icon })).toBe(icon);
    expect(lineIcon({ ...line, icon: "DeepSeek" })).toBe("deepseek");
    expect(lineIcon({ ...line, icon: pngDataUri(40000, 40000) })).toBe(
      "openai",
    );
    expect(lineIcon({ id: "b", title: "本地 Ollama" })).toBe("ollama");
    expect(lineIcon({ id: "b", title: "Kimi K2" })).toBe("kimi");
    expect(lineIcon({ id: "b", title: "通义千问" })).toBe("qwen");
    expect(lineIcon({ id: "b", title: "OpenRouter" })).toBe("openrouter");
    expect(
      lineIcon({
        id: "b",
        title: "Office",
        key: { ...key, platform: "composite", nativeModel: "claude-sonnet" },
      }),
    ).toBe("claude");
    const unknown = {
      id: "b",
      title: "Work",
      icon: "https://example.invalid/image.png",
    };
    const { container } = render(<RouteIcon line={unknown} />);
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("svg")).toBeInTheDocument();
  });
});
describe("proxy group actions", () => {
  it("does not switch on right click and applies a choice only to its own app", () => {
    const { routes } = setup([group("claude"), group("codex")]);
    expect(right(button(local))).toBe(false);
    expect(routes.apply).not.toHaveBeenCalled();
    expect(button(cloud)).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(menu("使用此线路"));
    expect(routes.apply).toHaveBeenCalledWith([routes.groups[1]], {
      kind: "line",
      line: routes.groups[1].lines[1],
    });
    right(button(cloud));
    fireEvent.click(menu("切回直连"));
    expect(routes.apply).toHaveBeenLastCalledWith([routes.groups[1]], {
      kind: "direct",
    });
    fireEvent.click(button(local));
    expect(routes.apply).toHaveBeenCalledTimes(3);
  });
  it("restores the previous route from the direct card", () => {
    const g = group("codex");
    g.mode = { ...g.mode!, mode: "direct", attached: false };
    g.current = undefined;
    const { routes } = setup([g]);
    right(button("Codex · 直连"));
    fireEvent.click(menu("使用 GPT 高速"));
    expect(routes.apply).toHaveBeenCalledWith([g], {
      kind: "line",
      line: g.lines[0],
    });
  });
  it("persists a pin independently of the route and sort order for each app", () => {
    const list = (name: string) =>
      within(screen.getByRole("region", { name }))
        .getAllByRole("button")
        .filter((el) => el.hasAttribute("aria-pressed"));
    const { routes, unmount } = setup();
    expect(list("Codex")[0]).toBe(button(cloud));
    right(button(local));
    fireEvent.click(menu("置顶线路"));
    expect(list("Codex")[0]).toBe(button(local));
    expect(button(cloud)).toHaveAttribute("aria-pressed", "true");
    expect(routes.apply).not.toHaveBeenCalled();
    unmount();
    setup([group("codex"), group("claude")]);
    expect(list("Codex")[0]).toBe(button(local));
    expect(list("Claude Code")[0]).toBe(button("Claude Code · GPT 高速"));
    right(button(local));
    fireEvent.click(menu("取消置顶"));
    expect(list("Codex")[0]).toBe(button(cloud));
  });
  it("routes usage to the correct key or local provider and only checks supported local endpoints", async () => {
    const { onUsage, routes } = setup();
    right(button(cloud));
    expect(screen.queryByRole("menuitem", { name: "检测连通性" })).toBeNull();
    fireEvent.click(menu("查看线路账单"));
    expect(onUsage).toHaveBeenCalledWith({
      kind: "cloud",
      accountId: "customer",
      keyId: "23",
    });
    right(button(local));
    fireEvent.click(menu("查看本机用量"));
    expect(onUsage).toHaveBeenLastCalledWith({
      kind: "local",
      app: "codex",
      providerName: "DeepSeek",
    });
    right(button(local));
    await act(async () => {
      fireEvent.click(menu("检测连通性"));
    });
    expect(streamCheckProvider).toHaveBeenCalledWith("codex", "local");
    expect(routes.apply).not.toHaveBeenCalled();
  });
  it("keeps the local usage option when console access is unavailable", () => {
    const { onUsage } = setup([group("codex")], {
      ...status,
      canUseConsole: false,
    });
    right(button(cloud));
    expect(screen.queryByRole("menuitem", { name: "查看线路账单" })).toBeNull();
    fireEvent.click(menu("查看本机用量"));
    expect(onUsage).toHaveBeenCalledWith({
      kind: "local",
      app: "codex",
      providerName: key.name,
    });
  });
  it("never offers a route change on a group managed in advanced mode", () => {
    const { routes } = setup([{ ...group("codex"), locked: true }]);
    right(screen.getByRole("button", { expanded: true, name: /^Codex/ }));
    expect(screen.queryByRole("menuitem", { name: "切回直连" })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: "添加线路" })).toBeNull();
    fireEvent.click(menu("同步线路"));
    expect(routes.sync).toHaveBeenCalledOnce();
    expect(routes.apply).not.toHaveBeenCalled();
  });
  it("only sets up an empty cloud group after an explicit selection", () => {
    const g = group("codex");
    const { routes } = setup([
      {
        ...g,
        lines: [],
        current: undefined,
        mode: { ...g.mode!, mode: "direct", attached: false },
      },
    ]);
    const target = button("Codex · 自动配置");
    fireEvent.keyDown(target, { key: "ContextMenu" });
    expect(routes.apply).not.toHaveBeenCalled();
    fireEvent.click(menu("自动配置并使用"));
    expect(routes.apply).toHaveBeenCalledWith(routes.groups, { kind: "auto" });
  });
  it("copies only route labels and performance figures", () => {
    setup();
    for (const name of [cloud, local]) {
      right(button(name));
      fireEvent.click(menu("复制线路信息"));
      const value = vi.mocked(copyText).mock.lastCall![0];
      expect(value).toContain(name);
      expect(value).not.toMatch(/private|customer|apiKey|@/);
      if (name === cloud)
        expect(value).toContain("123.5 TPS · 可用率 98.7% · 首字 P50 330 ms");
    }
  });
  it("restores focus after keyboard dismissal", async () => {
    setup();
    const target = button(local);
    target.focus();
    fireEvent.keyDown(target, { key: "F10", shiftKey: true });
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    await waitFor(() => expect(target).toHaveFocus());
  });
  it("opens the editor from the more button without switching", () => {
    vi.stubGlobal("PointerEvent", MouseEvent);
    const { routes, onConfigure } = setup();
    fireEvent.pointerDown(button("更多操作 · " + local), {
      button: 0,
      ctrlKey: false,
    });
    fireEvent.click(menu("编辑线路"));
    expect(onConfigure).toHaveBeenCalledWith("codex", providers.local);
    expect(routes.apply).not.toHaveBeenCalled();
  });
  it("supports folding and managing from the group, including adding to an empty group", () => {
    const { onAdvanced, onConfigure, routes, unmount } = setup();
    const heading = screen.getByRole("button", {
      expanded: true,
      name: /^Codex/,
    });
    right(heading);
    fireEvent.click(menu("收起分组"));
    expect(heading).toHaveAttribute("aria-expanded", "false");
    right(heading);
    fireEvent.click(menu("添加线路"));
    expect(onConfigure).toHaveBeenCalledWith("codex");
    right(heading);
    fireEvent.click(menu("管理线路"));
    expect(onAdvanced).toHaveBeenCalledWith(undefined, "codex");
    expect(routes.apply).not.toHaveBeenCalled();
    unmount();
    const g = group("codex");
    const empty = setup(
      [
        {
          ...g,
          lines: [],
          current: undefined,
          mode: { ...g.mode!, mode: "direct", attached: false },
        },
      ],
      { ...status, account: undefined, keys: [], phase: "signedOut" },
    );
    right(screen.getByRole("heading", { name: /Codex/ }));
    fireEvent.click(menu("添加线路"));
    expect(empty.onConfigure).toHaveBeenCalledWith("codex");
  });
});
