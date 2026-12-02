import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  desktopInstallation,
  desktopOperation,
  desktopStatus,
} from "../utils/desktopApps";
import { deferred } from "../components/appsPageTestHelpers";
import { emitTauriEvent } from "../msw/tauriMocks";
import { useDesktopApps } from "@/components/apps/useDesktopApps";
import type {
  DesktopAppId,
  DesktopAppStatus,
  DesktopOperation,
} from "@/lib/api/desktopApps";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const id = "chatgpt-desktop";

function emit(op: DesktopOperation) {
  act(() => emitTauriEvent("desktop-app-progress", op));
}

beforeEach(() => {
  invoke
    .mockReset()
    .mockImplementation(async (_command, args) => desktopStatus(args.id));
});

describe("useDesktopApps", () => {
  it("checks each product on entry and forces only explicit refreshes", async () => {
    const { result } = renderHook(useDesktopApps);
    await waitFor(() => expect(result.current.apps[id].checking).toBe(false));
    expect(invoke.mock.calls).toEqual([
      ["get_desktop_app_status", { id: "claude-desktop", force: false }],
      ["get_desktop_app_status", { id, force: false }],
    ]);
    await act(() => result.current.refreshAll());
    expect(invoke.mock.calls.slice(2)).toEqual([
      ["get_desktop_app_status", { id: "claude-desktop", force: true }],
      ["get_desktop_app_status", { id, force: true }],
    ]);
  });

  it("submits explicit local recovery with neither an installation ID nor a mirror version", async () => {
    const { result } = renderHook(useDesktopApps);
    await waitFor(() => expect(result.current.apps[id].checking).toBe(false));
    invoke.mockResolvedValueOnce(desktopOperation("queued", 1));
    await act(() => result.current.start(id, "recover", null, null));
    expect(invoke).toHaveBeenLastCalledWith("start_desktop_app_action", {
      id,
      action: "recover",
      installationId: null,
      expectedVersion: null,
    });
  });

  it("keeps the last local facts and newest snapshot when a scan fails or an older one returns late", async () => {
    const initial = desktopStatus(id, {
      installations: [desktopInstallation()],
      error: "mirror offline",
      remoteVersion: null,
    });
    invoke.mockImplementation(async (_command, args) =>
      args.id === id ? initial : desktopStatus(args.id),
    );
    const { result } = renderHook(useDesktopApps);
    await waitFor(() =>
      expect(result.current.apps[id].status).toEqual(initial),
    );
    const delayed = deferred<DesktopAppStatus>();
    const fresh = desktopStatus(id, {
      installations: [desktopInstallation("native", { version: "7.2.0" })],
    });
    invoke
      .mockImplementationOnce(() => delayed.promise)
      .mockResolvedValueOnce(fresh);
    let older!: Promise<void>;
    act(() => {
      older = result.current.refresh(id);
    });
    expect(result.current.apps[id].status).toEqual(initial);
    await act(() => result.current.refresh(id));
    await act(async () => {
      delayed.resolve(initial);
      await older;
    });
    expect(result.current.apps[id].status).toEqual(fresh);
    invoke.mockRejectedValueOnce(new Error("local probe failed"));
    await act(() => result.current.refresh(id));
    expect(result.current.apps[id].status).toEqual(fresh);
    expect(result.current.apps[id].checkError).toBe("local probe failed");
  });

  it("recovers a running action on remount and rejects stale command replies and events, including a previous operation", async () => {
    const queued = desktopOperation("queued", 3);
    const waiting = desktopOperation("awaitingExit", 5);
    const start = deferred<DesktopOperation>();
    let snapshot = desktopStatus(id);
    invoke.mockImplementation(
      async (command: string, args: { id: DesktopAppId }) => {
        if (command === "start_desktop_app_action") return start.promise;
        if (command === "continue_desktop_app_action") return waiting;
        return args.id === id ? snapshot : desktopStatus(args.id);
      },
    );
    const first = renderHook(useDesktopApps);
    await waitFor(() =>
      expect(first.result.current.apps[id].checking).toBe(false),
    );
    let started!: Promise<void>;
    act(() => {
      started = first.result.current.start(id, "install", null, "7.2.0");
      void first.result.current.start(id, "install", null, "7.2.0");
    });
    emit(desktopOperation("downloading", 4, { received: 1024, total: 2048 }));
    await act(async () => {
      start.resolve(queued);
      await started;
    });
    expect(first.result.current.apps[id].operation?.received).toBe(1024);
    expect(
      invoke.mock.calls.filter(([cmd]) => cmd === "start_desktop_app_action"),
    ).toEqual([
      [
        "start_desktop_app_action",
        {
          id,
          action: "install",
          installationId: null,
          expectedVersion: "7.2.0",
        },
      ],
    ]);
    first.unmount();
    snapshot = desktopStatus(id, { operation: waiting });
    const second = renderHook(useDesktopApps);
    await waitFor(() =>
      expect(second.result.current.apps[id].operation).toEqual(waiting),
    );
    emit(desktopOperation("completed", 2, { id: "older-operation" }));
    expect(second.result.current.apps[id].operation).toEqual(waiting);
    const continued = deferred<DesktopOperation>();
    invoke.mockImplementationOnce(() => continued.promise);
    let continuing!: Promise<void>;
    act(() => {
      continuing = second.result.current.continueOperation(id);
      void second.result.current.continueOperation(id);
    });
    await act(async () => {
      continued.resolve(waiting);
      await continuing;
    });
    expect(
      invoke.mock.calls.filter(
        ([cmd]) => cmd === "continue_desktop_app_action",
      ),
    ).toEqual([["continue_desktop_app_action", { operationId: waiting.id }]]);
    expect(second.result.current.apps[id].operation?.phase).toBe(
      "awaitingExit",
    );
    // The IPC acknowledges the click before the OS has checked the process again.
    await act(() => second.result.current.continueOperation(id));
    expect(
      invoke.mock.calls.filter(
        ([cmd]) => cmd === "continue_desktop_app_action",
      ),
    ).toHaveLength(1);
    emit(desktopOperation("awaitingExit", 6)); // Still open: a new wait allows another click.
    await act(() => second.result.current.continueOperation(id));
    expect(
      invoke.mock.calls.filter(
        ([cmd]) => cmd === "continue_desktop_app_action",
      ),
    ).toHaveLength(2);
    snapshot = desktopStatus(id, {
      installations: [desktopInstallation("native", { version: "7.2.0" })],
      operation: desktopOperation("completed", 8),
    });
    emit(desktopOperation("completed", 8));
    await waitFor(() =>
      expect(second.result.current.apps[id].status).toEqual(snapshot),
    );
    expect(invoke).toHaveBeenLastCalledWith("get_desktop_app_status", {
      id,
      force: false,
    });
    emit(desktopOperation("downloading", 6));
    expect(second.result.current.apps[id].operation?.phase).toBe("completed");
  });
});
