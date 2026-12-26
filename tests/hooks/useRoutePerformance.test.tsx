import { renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { usePerformance } from "@/components/connections/usePerformance";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const status: CloudRelayStatus = {
  phase: "signedIn",
  account: { id: "abc", email: "user@example.invalid" },
  generation: 9,
  keys: [
    {
      id: "1",
      providerId: "relay",
      platform: "openai",
      groupId: "12",
      maskedKey: "…",
      name: "My route",
      status: "active",
    },
  ],
  persistent: true,
  browserAvailable: true,
  passwordAvailable: true,
  noticePending: false,
  syncing: false,
  canUseConsole: true,
  canReadGroupStatus: true,
};
const detailed = "/channel-monitors/group-status";
const compact = "/channel-monitors/group-availability";
const calls: string[] = [];
let settings: Record<string, unknown>;
let unavailable: boolean;
beforeEach(() => {
  settings = { channel_monitor_enabled: true, channel_monitor_mode: "v1" };
  unavailable = false;
  calls.length = 0;
  vi.mocked(invoke)
    .mockReset()
    .mockImplementation(async (command, args) => {
      const data = args as {
        path: string;
        method: string;
        accountId: string;
        generation: number;
        data: object;
      };
      if (command === "get_route_metrics")
        return [
          {
            appType: "codex",
            providerId: "relay",
            requestCount: 10,
            outputTps: 41,
            ttftP50Ms: 320,
            successRate: 0.9,
            hourlySuccess: [],
          },
        ];
      if (command === "cloudrelay_public_request") return settings;
      if (command === "cloudrelay_console_request") {
        calls.push(data.path);
        if (data.path === detailed) {
          if (unavailable) throw new Error("permissionDenied");
          return {
            range: "24h",
            groups: [
              {
                id: 12,
                platform: "openai",
                output_tps: 91,
                success_rate: 0.99,
                ttft_p50_ms: 600,
              },
            ],
          };
        }
        if (data.path === compact)
          return {
            groups: [
              {
                group_id: 12,
                platform: "openai",
                success_rate: 0.98,
                ttft_p50_ms: 500,
              },
            ],
          };
      }
      throw new Error("Unexpected request");
    });
});

function setup(overrides: Partial<CloudRelayStatus> = {}) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  return renderHook(
    () =>
      usePerformance({ ...status, ...overrides }, true).lookup(
        "codex",
        "relay",
        status.keys[0],
      ),
    { wrapper },
  );
}

it("requests just one scoped 24-hour status snapshot for a full account", async () => {
  const view = setup();
  await waitFor(() => expect(view.result.current.tps).toBe(91));
  expect(calls).toEqual([detailed]);
  expect(invoke).toHaveBeenCalledWith("cloudrelay_console_request", {
    method: "GET",
    path: detailed,
    data: { range: "24h" },
    generation: 9,
    accountId: "abc",
  });
});

it("uses the compact snapshot for desktop login and labels observed TPS", async () => {
  const view = setup({
    canUseConsole: false,
    canChangeGroup: true,
    canReadGroupStatus: false,
  });
  await waitFor(() => expect(view.result.current.availability).toBe(0.98));
  expect(view.result.current).toMatchObject({
    tps: 41,
    localTps: true,
    localRate: false,
    ttft: 500,
  });
  expect(calls).toEqual([compact]);
});

it("uses the active monitor for v2, preserving the detailed output speed", async () => {
  settings.channel_monitor_mode = "v2";
  const view = setup();
  await waitFor(() =>
    expect(view.result.current).toMatchObject({
      tps: 91,
      availability: 0.98,
      ttft: 500,
    }),
  );
  expect(calls).toEqual([detailed, compact]);
});

it("uses the compact API when the detailed snapshot is unavailable", async () => {
  unavailable = true;
  const view = setup();
  await waitFor(() =>
    expect(view.result.current).toMatchObject({
      tps: 41,
      availability: 0.98,
      ttft: 500,
    }),
  );
  expect(calls).toEqual([detailed, compact]);
});

it("uses only actual local requests if monitoring is disabled", async () => {
  settings.channel_monitor_enabled = false;
  const view = setup();
  await waitFor(() =>
    expect(view.result.current).toMatchObject({
      tps: 41,
      availability: 0.9,
      ttft: 320,
      localTtft: true,
    }),
  );
  expect(calls).toEqual([]);
});
it("never requests cloud stats offline", async () => {
  const view = setup({ phase: "offline" });
  await waitFor(() => expect(view.result.current.localTps).toBe(true));
  expect(invoke).toHaveBeenCalledTimes(1);
  expect(calls).toEqual([]);
});
