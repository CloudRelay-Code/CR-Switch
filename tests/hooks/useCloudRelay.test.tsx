import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { StrictMode, type ReactNode } from "react";
import { beforeEach, expect, it, vi } from "vitest";
import { useCloudRelay } from "@/hooks/useCloudRelay";
import { cloudRelayApi, type CloudRelayStatus } from "@/lib/api/cloudrelay";
import { emitTauriEvent } from "../msw/tauriMocks";

vi.mock("@/lib/api/cloudrelay", () => ({
  cloudRelayApi: {
    status: vi.fn(),
    sync: vi.fn(),
    password: vi.fn(),
    verifyTotp: vi.fn(),
    browser: vi.fn(),
    cancel: vi.fn(),
    switchAccount: vi.fn(),
    forgetAccount: vi.fn(),
    logout: vi.fn(),
    acknowledgeStartupPrompt: vi.fn(),
  },
}));

const statusKey = ["cloudrelay", "status"];
const statusApi = vi.mocked(cloudRelayApi.status);

function fixture(
  compatible = false,
  overrides: Partial<CloudRelayStatus> = {},
): CloudRelayStatus {
  return {
    phase: "signedIn",
    account: { id: "1", email: "fixture@example.invalid" },
    keys: [
      {
        id: "1",
        providerId: "cr-fixture",
        name: "Fixture",
        maskedKey: "••••",
        status: "active",
        platform: "openai",
        clients: [{ appId: "codex", compatible }],
      },
    ],
    generation: 7,
    syncing: false,
    persistent: true,
    noticePending: false,
    browserAvailable: true,
    passwordAvailable: true,
    ...overrides,
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

function renderCloudRelay() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <StrictMode>
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    </StrictMode>
  );
  return {
    ...renderHook(useCloudRelay, { wrapper }),
    client,
    cached: () => client.getQueryData<CloudRelayStatus>(statusKey),
  };
}

async function ready(initial = fixture()) {
  statusApi.mockResolvedValue(initial);
  const view = renderCloudRelay();
  await waitFor(() => {
    expect(view.result.current.status).toEqual(initial);
    expect(view.client.isFetching({ queryKey: statusKey })).toBe(0);
  });
  return view;
}

beforeEach(() => {
  for (const api of Object.values(cloudRelayApi)) vi.mocked(api).mockReset();
  vi.mocked(cloudRelayApi.acknowledgeStartupPrompt).mockResolvedValue(
    undefined,
  );
});

it("resumes the saved session once when the network returns without requesting browser sign-in", async () => {
  const offline = fixture(false, {
    phase: "offline",
    error: "network",
    sessionRestorable: true,
    sessionRevision: 4,
  });
  const { result } = await ready(offline);
  const next = fixture(true, { generation: 8 });
  const recovery = deferred<CloudRelayStatus>();
  vi.mocked(cloudRelayApi.sync).mockReturnValueOnce(recovery.promise);
  act(() => {
    window.dispatchEvent(new Event("online"));
    window.dispatchEvent(new Event("online"));
  });
  await waitFor(() => expect(cloudRelayApi.sync).toHaveBeenCalledTimes(1));
  statusApi.mockResolvedValue(next);
  await act(async () => recovery.resolve(next));
  await waitFor(() => expect(result.current.status).toEqual(next));
  act(() => window.dispatchEvent(new Event("online")));
  expect(cloudRelayApi.sync).toHaveBeenCalledTimes(1);
  expect(cloudRelayApi.browser).not.toHaveBeenCalled();
});

it("backs off after transient startup failures and stops polling after three retries", async () => {
  const { client, unmount } = await ready();
  const offline = fixture(false, {
    phase: "offline",
    error: "network",
    sessionRestorable: true,
  });
  statusApi.mockResolvedValue(offline);
  vi.mocked(cloudRelayApi.sync).mockResolvedValue(offline);
  vi.useFakeTimers();
  const advance = (ms: number) =>
    act(async () => {
      await vi.advanceTimersByTimeAsync(ms);
    });
  try {
    client.setQueryData(statusKey, offline);
    await advance(0);
    for (const [index, delay] of [3000, 15000, 60000].entries()) {
      await advance(delay - 1);
      expect(cloudRelayApi.sync).toHaveBeenCalledTimes(index);
      await advance(1);
      // React Query schedules its observer notifications on the next tick.
      await advance(1);
      expect(cloudRelayApi.sync).toHaveBeenCalledTimes(index + 1);
    }
    await advance(180000);
    expect(cloudRelayApi.sync).toHaveBeenCalledTimes(3);
    expect(cloudRelayApi.browser).not.toHaveBeenCalled();
  } finally {
    unmount();
    vi.useRealTimers();
  }
});

it.each([
  "rateLimited",
  "credentialStoreUnavailable",
  "sessionExpired",
  "refreshUncertain",
])("never retries a %s error as a connection failure", async (error) => {
  await ready(
    fixture(false, { phase: "offline", error, sessionRestorable: true }),
  );
  await act(async () => {
    window.dispatchEvent(new Event("online"));
  });
  expect(cloudRelayApi.sync).not.toHaveBeenCalled();
  expect(cloudRelayApi.browser).not.toHaveBeenCalled();
});

it("removes the previous account's cached billing data when a remembered account is selected", async () => {
  const { result, client } = await ready();
  client.setQueryData(["relay-console", "1", "balance"], { balance: 4 });
  const next = fixture(false, {
    account: { id: "2", email: "second@example.invalid" },
    generation: 8,
  });
  statusApi.mockResolvedValue(next);
  vi.mocked(cloudRelayApi.switchAccount).mockResolvedValueOnce(next);
  await act(async () => {
    await result.current.switchAccount(7, "2");
  });
  expect(cloudRelayApi.switchAccount).toHaveBeenCalledWith(7, "2");
  expect(
    client.getQueryData(["relay-console", "1", "balance"]),
  ).toBeUndefined();
  await waitFor(() => expect(result.current.status?.account?.id).toBe("2"));
  expect(cloudRelayApi.browser).not.toHaveBeenCalled();
});

it("keeps the last directory and indicates progress during manual synchronization", async () => {
  const status: CloudRelayStatus = {
    phase: "signedIn",
    account: { id: "1", email: "test@example.test" },
    keys: [{ id: "1", name: "Existing", maskedKey: "****", status: "active" }],
    generation: 1,
    syncing: false,
    persistent: true,
    noticePending: false,
    browserAvailable: true,
    passwordAvailable: true,
  };
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const invalidate = vi.spyOn(client, "invalidateQueries");
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  vi.mocked(cloudRelayApi.status).mockResolvedValue(status);
  let finish!: (status: CloudRelayStatus) => void;
  vi.mocked(cloudRelayApi.sync).mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const { result } = renderHook(useCloudRelay, { wrapper });
  await waitFor(() => expect(result.current.status).toEqual(status));
  await waitFor(() =>
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ["providers"] }),
  );
  act(() => {
    void result.current.synchronize();
  });
  await waitFor(() => expect(result.current.status?.syncing).toBe(true));
  expect(result.current.status?.keys).toEqual(status.keys);

  await act(async () => {
    finish({ ...status, generation: 2, keys: [] });
  });
  await waitFor(() =>
    expect(result.current.status).toMatchObject({
      generation: 2,
      keys: [],
      syncing: false,
    }),
  );
});

it("refreshes after the first restore completes instead of reusing its compatibility", async () => {
  const first = deferred<CloudRelayStatus>();
  const refreshed = fixture(true);
  statusApi.mockReturnValueOnce(first.promise).mockResolvedValue(refreshed);
  const { result, cached } = renderCloudRelay();
  await waitFor(() => expect(statusApi).toHaveBeenCalledTimes(1));

  let refresh!: Promise<unknown>;
  await act(async () => {
    refresh = result.current.refreshStatus();
  });
  expect(statusApi).toHaveBeenCalledTimes(1);
  await act(async () => {
    first.resolve(fixture());
    await refresh;
  });
  await waitFor(() => expect(result.current.status).toEqual(refreshed));
  expect(cached()).toEqual(refreshed);
});

it("retains the first restore error when the following status read fails", async () => {
  const first = deferred<CloudRelayStatus>();
  const restored = fixture(true, { error: "syncFailed" });
  statusApi
    .mockReturnValueOnce(first.promise)
    .mockRejectedValue(new Error("status unavailable"));
  const { result, cached, client } = renderCloudRelay();
  await waitFor(() => expect(statusApi).toHaveBeenCalledTimes(1));

  let refresh!: Promise<unknown>;
  act(() => {
    refresh = result.current.refreshStatus();
  });
  await act(async () => {
    first.resolve(restored);
    await refresh;
  });
  expect(client.getQueryState(statusKey)?.status).toBe("error");
  expect(cached()).toEqual(restored);
});

it("refreshes in webviews without AbortSignal.throwIfAborted", async () => {
  const abortSignal = AbortSignal.prototype;
  const method = Object.getOwnPropertyDescriptor(abortSignal, "throwIfAborted");
  Reflect.deleteProperty(abortSignal, "throwIfAborted");
  try {
    const { cached, result } = await ready();
    statusApi.mockResolvedValue(fixture(true));
    await act(async () => {
      await result.current.refreshStatus();
    });
    expect(cached()).toEqual(fixture(true));
  } finally {
    if (method) Object.defineProperty(abortSignal, "throwIfAborted", method);
  }
});

it("ignores an old browser-event read after a newer mode refresh", async () => {
  const { result, cached } = await ready();
  const old = deferred<CloudRelayStatus>();
  const started = deferred<void>();
  statusApi.mockImplementationOnce(() => {
    started.resolve();
    return old.promise;
  });
  act(() => emitTauriEvent("cloudrelay-status-changed", null));
  await started.promise;

  statusApi.mockResolvedValue(fixture(true));
  await act(async () => {
    await result.current.refreshStatus();
  });
  expect(cached()).toEqual(fixture(true));
  await act(async () => {
    old.resolve(fixture());
  });
  expect(cached()).toEqual(fixture(true));
});

it("refreshes provider rows when browser login finishes projecting an already observed generation", async () => {
  const { cached, client } = await ready();
  const invalidateProviders = vi.spyOn(client, "invalidateQueries");
  const projected = fixture(true);
  statusApi.mockResolvedValue(projected);

  await act(async () => emitTauriEvent("cloudrelay-status-changed", null));

  await waitFor(() => expect(cached()).toEqual(projected));
  expect(invalidateProviders).toHaveBeenCalledWith({ queryKey: ["providers"] });
});

type CloudRelay = ReturnType<typeof useCloudRelay>;

it.each([
  ["sync", (relay: CloudRelay) => relay.synchronize()],
  ["verifyTotp", (relay: CloudRelay) => relay.verifyTotp("fixture-code")],
  ["browser", (relay: CloudRelay) => relay.loginBrowser()],
  ["cancel", (relay: CloudRelay) => relay.cancelLogin()],
  ["logout", (relay: CloudRelay) => relay.logout()],
  [
    "password",
    (relay: CloudRelay) =>
      relay.loginPassword("fixture@example.invalid", "fixture-password"),
  ],
] as const)(
  "keeps newer compatibility when %s returns an older result and the re-read fails",
  async (apiMethod, run) => {
    const { result, cached } = await ready();
    const older = deferred<CloudRelayStatus>();
    const api = vi.mocked(cloudRelayApi[apiMethod]);
    api.mockReturnValueOnce(older.promise);
    let command!: Promise<unknown>;
    act(() => {
      command = run(result.current);
    });
    await waitFor(() => expect(api).toHaveBeenCalledTimes(1));

    statusApi.mockResolvedValue(fixture(true));
    await act(async () => {
      await result.current.refreshStatus();
    });
    expect(cached()).toEqual(fixture(true));

    statusApi.mockRejectedValue(new Error("status unavailable"));
    await act(async () => {
      older.resolve(fixture());
      await command;
    });
    expect(cached()).toEqual(fixture(true));
  },
);

it("does not merge compatibility from a read that began before the command", async () => {
  const { result, cached } = await ready(fixture(true));
  const old = deferred<CloudRelayStatus>();
  const started = deferred<void>();
  statusApi
    .mockImplementationOnce(() => {
      started.resolve();
      return old.promise;
    })
    .mockRejectedValue(new Error("status unavailable"));
  let refresh!: Promise<unknown>;
  act(() => {
    refresh = result.current.refreshStatus();
  });
  await started.promise;

  const synchronize = deferred<CloudRelayStatus>();
  vi.mocked(cloudRelayApi.sync).mockReturnValueOnce(synchronize.promise);
  let command!: Promise<unknown>;
  act(() => {
    command = result.current.synchronize();
  });
  await waitFor(() => expect(cloudRelayApi.sync).toHaveBeenCalledTimes(1));
  await act(async () => {
    old.resolve(fixture());
    await refresh;
  });
  expect(cached()).toEqual(fixture());
  await act(async () => {
    synchronize.resolve(fixture(true));
    await command;
  });
  expect(cached()).toEqual(fixture(true));
});

it("never replaces a newer generation with an older status or command result", async () => {
  const newer = fixture(true, { generation: 8 });
  const { result, cached } = await ready(newer);
  statusApi.mockResolvedValue(fixture());
  vi.mocked(cloudRelayApi.sync).mockResolvedValue(fixture());
  await act(async () => {
    await result.current.refreshStatus();
    await result.current.synchronize();
  });
  expect(cached()).toEqual(newer);
});

it("uses the reconciled directory after a status read sees the new generation before projection", async () => {
  const { result, cached, client } = await ready();
  const invalidateProviders = vi.spyOn(client, "invalidateQueries");
  const sync = deferred<CloudRelayStatus>();
  vi.mocked(cloudRelayApi.sync).mockReturnValueOnce(sync.promise);
  let command!: Promise<unknown>;
  act(() => {
    command = result.current.synchronize();
  });
  await waitFor(() => expect(cloudRelayApi.sync).toHaveBeenCalledTimes(1));

  const beforeProjection = fixture(false, { generation: 8 });
  statusApi.mockResolvedValue(beforeProjection);
  await act(async () => {
    await result.current.refreshStatus();
  });
  expect(cached()).toEqual(beforeProjection);
  await waitFor(() =>
    expect(invalidateProviders).toHaveBeenCalledWith({
      queryKey: ["providers"],
    }),
  );
  invalidateProviders.mockClear();

  const reconciled = fixture(true, { generation: 8 });
  statusApi.mockRejectedValue(new Error("status unavailable"));
  await act(async () => {
    sync.resolve(reconciled);
    await command;
  });
  await waitFor(() =>
    expect(client.getQueryState(statusKey)?.status).toBe("error"),
  );
  expect(cached()).toEqual(reconciled);
  expect(invalidateProviders).toHaveBeenCalledWith({ queryKey: ["providers"] });
});

it("keeps a sync result error across state reads and clears it after successful sync", async () => {
  const { result, cached, client } = await ready();
  vi.mocked(cloudRelayApi.sync)
    .mockResolvedValueOnce(fixture(true, { error: "syncFailed" }))
    .mockResolvedValueOnce(fixture(true));
  statusApi.mockResolvedValue(fixture(true));
  await act(async () => {
    await result.current.synchronize();
    await result.current.refreshStatus();
    emitTauriEvent("cloudrelay-status-changed", null);
  });
  await waitFor(() =>
    expect(client.isFetching({ queryKey: statusKey })).toBe(0),
  );
  expect(cached()).toEqual(fixture(true, { error: "syncFailed" }));

  await act(async () => {
    await result.current.synchronize();
  });
  expect(cached()).toEqual(fixture(true));
});

it("keeps the last login command result when an earlier command completes late", async () => {
  const signedOut = fixture(false, {
    phase: "signedOut",
    account: null,
    keys: [],
  });
  const { result, cached } = await ready(signedOut);
  const browser = deferred<CloudRelayStatus>();
  vi.mocked(cloudRelayApi.browser).mockReturnValueOnce(browser.promise);
  vi.mocked(cloudRelayApi.cancel).mockResolvedValue(signedOut);
  statusApi.mockRejectedValue(new Error("status unavailable"));
  let command!: Promise<unknown>;
  act(() => {
    command = result.current.loginBrowser();
  });
  await waitFor(() => expect(cloudRelayApi.browser).toHaveBeenCalledTimes(1));
  await act(async () => {
    await result.current.cancelLogin();
    browser.resolve({ ...signedOut, phase: "browserPending" });
    await command;
  });
  expect(cached()).toEqual(signedOut);
});

it("does not revive the startup prompt from an in-flight status read after acknowledgment", async () => {
  const signedOut = fixture(false, {
    phase: "signedOut",
    account: null,
    keys: [],
    noticePending: true,
  });
  const { result, cached } = await ready(signedOut);
  const older = deferred<CloudRelayStatus>();
  const started = deferred<void>();
  statusApi.mockImplementationOnce(() => {
    started.resolve();
    return older.promise;
  });
  let refresh!: Promise<unknown>;
  act(() => {
    refresh = result.current.refreshStatus();
  });
  await started.promise;
  await act(async () => {
    await result.current.acknowledge();
    older.resolve(signedOut);
    await refresh;
  });
  expect(cached()?.noticePending).toBe(false);
});
