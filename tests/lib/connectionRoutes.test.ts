import { beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import {
  cloudRelayApi,
  type CloudRelayStatus,
  type CloudRelayKey,
} from "@/lib/api/cloudrelay";
import { providersApi } from "@/lib/api/providers";
import { proxyApi } from "@/lib/api/proxy";
import {
  availableLines,
  preferredLine,
  changeRoute,
} from "@/components/connections/routes";
import { initialView, rememberInterface, storeView } from "@/lib/navigation";
import type { Provider } from "@/types";
import type { AppModeView } from "@/types/proxy";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@/lib/api/providers", () => ({
  providersApi: { getAll: vi.fn() },
}));
vi.mock("@/lib/api/proxy", () => ({
  proxyApi: {
    getAppMode: vi.fn(),
    setProxyTakeoverForApp: vi.fn(),
    setProxyRoute: vi.fn(),
  },
}));
vi.mock("@/lib/api/cloudrelay", () => ({ cloudRelayApi: { status: vi.fn() } }));

const direct: AppModeView = {
  mode: "direct",
  attached: false,
  takeoverDeferred: false,
  directProviderId: "original",
  routeProviderId: null,
};
const routed: AppModeView = {
  ...direct,
  mode: "route",
  attached: true,
  routeProviderId: "relay7",
};
const key: CloudRelayKey = {
  id: "7",
  name: "demo",
  platform: "openai",
  providerId: "relay7",
  status: "active",
  maskedKey: "…",
  clients: [{ appId: "codex", compatible: true }],
};
const status: CloudRelayStatus = {
  phase: "signedIn",
  account: { id: "demo", email: "demo@example.test" },
  keys: [key],
  generation: 4,
  persistent: true,
  syncing: false,
  noticePending: false,
  browserAvailable: false,
  passwordAvailable: true,
};
const local = { id: "local", name: "Local", settingsConfig: {} };
const cloud = {
  id: "relay7",
  name: "demo",
  settingsConfig: {},
  meta: { cloudrelay: { platform: "openai" } },
};
const rows: Record<string, Provider> = { local, relay7: cloud };
const options = {
  app: "codex" as const,
  accountId: "demo",
  expected: direct,
  choice: {
    kind: "line" as const,
    line: { id: cloud.id, title: cloud.name, key },
  },
  isCurrent: () => true,
};
const choose = (k: CloudRelayKey) =>
  availableLines("codex", { ...status, keys: [k] }, rows, Date.now()).map(
    (line) => line.id,
  );

describe("proxy groups", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    vi.mocked(cloudRelayApi.status).mockResolvedValue(status);
    vi.mocked(providersApi.getAll).mockResolvedValue(rows);
    vi.mocked(proxyApi.getAppMode).mockResolvedValue(direct);
    vi.mocked(proxyApi.setProxyRoute).mockResolvedValue({
      kind: "route",
      clientConfigChanged: false,
    });
  });
  it("keeps advanced navigation independent of the default proxy screen", () => {
    localStorage.removeItem("cr-switch-interface");
    storeView("mcp");
    expect(initialView()).toBe("connections");
    rememberInterface("advanced");
    storeView("connections");
    expect(initialView()).toBe("mcp");
    rememberInterface("connections");
    expect(initialView()).toBe("connections");
  });
  it.each([
    { status: "inactive" },
    { expiresAt: "2000-01-01" },
    { expiresAt: "bad-date" },
    { detached: true },
    { clients: [] },
    { activationDisabledReason: "credentialChanged" },
    { activationDisabledReason: "protocolChanged" },
  ])("omits unusable lines %o", (change) => {
    expect(choose({ ...key, ...change })).toEqual(["local"]);
  });
  it("accepts a route that needs protocol translation", () => {
    expect(
      choose({
        ...key,
        activationDisabledReason: "requiresRouting",
        clients: [
          { appId: "codex", compatible: false, reason: "requiresRouting" },
        ],
      }),
    ).toEqual(["relay7", "local"]);
  });
  it("orders cloud routes by compatibility and resumes a remembered local route", () => {
    const other = {
      ...key,
      id: "8",
      name: "Second",
      providerId: "other",
      platform: "composite",
    };
    const lines = availableLines(
      "codex",
      { ...status, keys: [other, key] },
      { other: { ...cloud, id: "other" }, ...rows },
      Date.now(),
    );
    expect(preferredLine(lines, direct)?.id).toBe("relay7");
    expect(
      preferredLine(lines, { ...direct, routeProviderId: "local" })?.id,
    ).toBe("local");
    expect(
      preferredLine(
        lines.filter((line) => !line.key),
        direct,
      ),
    ).toBeUndefined();
  });
  it("rejects an official Claude subscription as a proxy target", () => {
    expect(
      availableLines(
        "claude",
        undefined,
        { first: { ...local, category: "official" } },
        Date.now(),
      ),
    ).toEqual([]);
  });
  it("does not change a direct provider when enabling routing", async () => {
    vi.mocked(proxyApi.getAppMode)
      .mockResolvedValueOnce(direct)
      .mockResolvedValueOnce(direct)
      .mockResolvedValue(routed);
    expect(await changeRoute(options)).toBe(true);
    expect(proxyApi.setProxyTakeoverForApp).toHaveBeenCalledWith(
      "codex",
      true,
      false,
      "relay7",
    );
    expect(proxyApi.setProxyRoute).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalled();
  });
  it("switches a running proxy in place, without a direct-mode detour", async () => {
    const before = { ...routed, routeProviderId: "local" };
    vi.mocked(proxyApi.getAppMode)
      .mockResolvedValueOnce(before)
      .mockResolvedValueOnce(before)
      .mockResolvedValue(routed);
    expect(await changeRoute({ ...options, expected: before })).toBe(false);
    expect(proxyApi.setProxyRoute).toHaveBeenCalledWith("codex", "relay7");
    expect(proxyApi.setProxyTakeoverForApp).not.toHaveBeenCalled();
  });
  it("restores direct mode without requiring a cloud session", async () => {
    vi.mocked(proxyApi.getAppMode).mockResolvedValueOnce(routed);
    await changeRoute({
      ...options,
      expected: routed,
      choice: { kind: "direct" },
      accountId: undefined,
    });
    expect(proxyApi.setProxyTakeoverForApp).toHaveBeenCalledWith(
      "codex",
      false,
    );
    expect(cloudRelayApi.status).not.toHaveBeenCalled();
    expect(providersApi.getAll).not.toHaveBeenCalled();
  });
  it("lets signed-out users select a saved route and sends no credentials", async () => {
    vi.mocked(proxyApi.getAppMode)
      .mockResolvedValueOnce(direct)
      .mockResolvedValueOnce(direct)
      .mockResolvedValue({ ...routed, routeProviderId: "local" });
    await changeRoute({
      ...options,
      accountId: undefined,
      choice: { kind: "line", line: { id: "local", title: "Local" } },
    });
    expect(cloudRelayApi.status).not.toHaveBeenCalled();
    expect(proxyApi.setProxyTakeoverForApp).toHaveBeenCalledWith(
      "codex",
      true,
      false,
      "local",
    );
  });
  it("only provisions on an explicit request to set up a missing subscription", async () => {
    vi.mocked(providersApi.getAll).mockResolvedValueOnce({ local });
    vi.mocked(invoke).mockResolvedValueOnce(status);
    vi.mocked(proxyApi.getAppMode)
      .mockResolvedValueOnce(direct)
      .mockResolvedValueOnce(direct)
      .mockResolvedValue(routed);
    await changeRoute({ ...options, choice: { kind: "auto" } });
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("cloudrelay_prepare_route", {
      app: "codex",
      accountId: "demo",
      generation: 4,
    });
  });
  it("does not replace a missing manual selection with a different line", async () => {
    vi.mocked(providersApi.getAll).mockResolvedValue({ local });
    await expect(changeRoute(options)).rejects.toThrow("configurationChanged");
    expect(invoke).not.toHaveBeenCalled();
    expect(proxyApi.setProxyTakeoverForApp).not.toHaveBeenCalled();
  });
  it.each([
    { ...routed, mode: "stack" as const },
    { ...routed, attached: false },
    { ...direct, takeoverDeferred: true },
  ])(
    "leaves advanced, detached or unconfirmed configurations alone",
    async (mode) => {
      vi.mocked(proxyApi.getAppMode).mockResolvedValue(mode);
      await expect(changeRoute({ ...options, expected: mode })).rejects.toThrow(
        "modePending",
      );
      expect(proxyApi.setProxyTakeoverForApp).not.toHaveBeenCalled();
      expect(proxyApi.setProxyRoute).not.toHaveBeenCalled();
    },
  );
  it("stops if the account changes during selection", async () => {
    vi.mocked(cloudRelayApi.status)
      .mockResolvedValueOnce(status)
      .mockResolvedValue({
        ...status,
        account: { id: "other", email: "other@example.com" },
      });
    await expect(changeRoute(options)).rejects.toThrow("staleSession");
    expect(proxyApi.setProxyTakeoverForApp).not.toHaveBeenCalled();
  });
  it("stops if the live selection changed before the write", async () => {
    vi.mocked(proxyApi.getAppMode)
      .mockResolvedValueOnce(direct)
      .mockResolvedValue(routed);
    await expect(changeRoute(options)).rejects.toThrow("configurationChanged");
    expect(proxyApi.setProxyTakeoverForApp).not.toHaveBeenCalled();
  });
  it("does not report success if a requested switch was not applied", async () => {
    await expect(changeRoute(options)).rejects.toThrow("configurationChanged");
    expect(proxyApi.setProxyTakeoverForApp).toHaveBeenCalledTimes(1);
  });
});
