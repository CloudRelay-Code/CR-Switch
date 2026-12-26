import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { describe, expect, it, vi } from "vitest";
import {
  CloudRelayStart,
  findConnection,
} from "@/components/cloudrelay/CloudRelayStart";
import type { CloudRelayKey, CloudRelayStatus } from "@/lib/api/cloudrelay";
import type { Provider } from "@/types";
import { server } from "../msw/server";
import { renderWithQueryClient } from "../utils/testQueryClient";

const key = (id: string, routed = false): CloudRelayKey => ({
  id,
  name: `Office ${id}`,
  maskedKey: "••••",
  status: "active",
  platform: routed ? "openai" : "anthropic",
  providerId: id,
  clients: [
    {
      appId: "claude",
      compatible: !routed,
      reason: routed ? "requiresRouting" : null,
    },
  ],
});
const provider = (id: string): Provider => ({
  id,
  name: `Office ${id}`,
  meta: { cloudrelay: { name: id } },
  settingsConfig: {},
});
const status: CloudRelayStatus = {
  phase: "signedIn",
  account: { id: "1", email: "demo@example.test" },
  keys: [key("1", true), key("2")],
  generation: 2,
  canUseConsole: true,
  canChangeGroup: true,
  passwordAvailable: true,
  browserAvailable: true,
  noticePending: false,
  persistent: true,
  syncing: false,
  synchronizedAt: "2026-12-10T12:00:00Z",
};
function fixture(
  next: CloudRelayStatus,
  providers: Record<string, Provider> = {},
) {
  const setup = {
    status: next,
    account: vi.fn(),
    login: vi.fn(),
    quickLogin: vi.fn().mockResolvedValue(undefined),
    synchronize: vi.fn().mockResolvedValue({ ...next, generation: 3 }),
  };
  const onUse = vi.fn(),
    onRoute = vi.fn();
  renderWithQueryClient(
    <CloudRelayStart
      app="claude"
      providers={providers}
      setup={setup}
      onUse={onUse}
      onRoute={onRoute}
    />,
  );
  return { setup, onUse, onRoute };
}
const click = async (name = "使用 CloudRelay") => {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
  });
};

describe("CloudRelay first connection", () => {
  it("offers one click for a saved account and a separate account picker", async () => {
    const { setup } = fixture({
      ...status,
      phase: "signedOut",
      account: null,
      keys: [],
      rememberedAccounts: [{ id: "21", email: "saved@example.test" }],
    });
    expect(setup.quickLogin).not.toHaveBeenCalled();
    await click("saved@example.test 一键登录");
    expect(setup.quickLogin).toHaveBeenCalledWith(2, "21");
    expect(setup.login).not.toHaveBeenCalled();
    await click("其他账号");
    expect(setup.login).toHaveBeenCalledOnce();
  });
  it("prefers a native compatible connection and only acts after a click", async () => {
    const direct = provider("2");
    const { onUse, onRoute } = fixture(status, { 1: provider("1"), 2: direct });
    expect(onUse).not.toHaveBeenCalled();
    await click();
    expect(onUse).toHaveBeenCalledWith(direct);
    expect(onRoute).not.toHaveBeenCalled();
  });
  it("opens the routing confirmation instead of attempting a direct switch", async () => {
    const routed = provider("1");
    const { onUse, onRoute } = fixture(status, { 1: routed });
    expect(screen.getByText(/保持 CR-Switch 运行/)).toBeInTheDocument();
    await click();
    expect(onRoute).toHaveBeenCalledWith(routed);
    expect(onUse).not.toHaveBeenCalled();
  });
  it("does not select detached, revoked, expired or disabled credentials", () => {
    const keys = [
      key("1"),
      key("2"),
      { ...key("3"), expiresAt: "2020-01-01" },
      { ...key("4"), status: "inactive" },
    ];
    const detached = provider("1"),
      changed = provider("2");
    detached.meta!.cloudrelay!.detached = true;
    changed.meta!.cloudrelay!.activationDisabledReason = "credentialChanged";
    expect(
      findConnection(
        { ...status, keys },
        "claude",
        { 1: detached, 2: changed, 3: provider("3"), 4: provider("4") },
        Date.now(),
      ),
    ).toBeUndefined();
  });
  it("synchronizes an existing key instead of creating another", async () => {
    const { setup, onUse } = fixture(status);
    await click("同步 CloudRelay");
    expect(setup.synchronize).toHaveBeenCalledOnce();
    expect(onUse).not.toHaveBeenCalled();
  });
  it("opens sign-in from the current app", async () => {
    const { setup } = fixture({
      ...status,
      phase: "signedOut",
      account: null,
      keys: [],
    });
    await click("登录 CloudRelay");
    expect(setup.login).toHaveBeenCalledOnce();
  });
  it("prefills the app name and native group without posting until confirmed", async () => {
    const write = vi.fn();
    server.use(
      http.post("http://tauri.local/cloudrelay_public_request", () =>
        HttpResponse.json({ channel_monitor_enabled: false }),
      ),
      http.post(
        "http://tauri.local/cloudrelay_console_request",
        async ({ request }) => {
          const { method, path, data } = (await request.json()) as {
            method: string;
            path: string;
            data: object;
          };
          if (method === "POST") {
            write(path, data);
            return HttpResponse.json({ id: 10 });
          }
          return HttpResponse.json(
            path === "/groups/available"
              ? [
                  {
                    id: 1,
                    name: "Generic",
                    platform: "openai",
                    rate_multiplier: 1,
                  },
                  {
                    id: 7,
                    name: "Native",
                    platform: "anthropic",
                    rate_multiplier: 1,
                  },
                ]
              : {},
          );
        },
      ),
    );
    const { setup, onUse } = fixture({ ...status, keys: [] });
    await click();
    await waitFor(() =>
      expect(screen.getByRole("combobox", { name: "使用线路" })).toHaveValue(
        "7",
      ),
    );
    expect(screen.getByDisplayValue("Claude Code")).toBeInTheDocument();
    expect(write).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "创建" }));
    await waitFor(() =>
      expect(write).toHaveBeenCalledWith("/keys", {
        name: "Claude Code",
        group_id: 7,
      }),
    );
    await waitFor(() => expect(setup.synchronize).toHaveBeenCalledOnce());
    expect(onUse).not.toHaveBeenCalled();
  });
});
