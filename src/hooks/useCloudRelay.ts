import { useCallback, useEffect, useRef } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { cloudRelayApi, type CloudRelayStatus } from "@/lib/api/cloudrelay";
import type { ProvidersQueryData } from "@/lib/query/queries";
import { APP_IDS } from "@/config/appSpecs";

const statusKey = ["cloudrelay", "status"] as const;
const providersKey = ["providers"] as const;
const recoveryDelays = [3_000, 15_000, 60_000];

interface StatusRead {
  order: number;
  status: CloudRelayStatus;
}

interface StatusCommand {
  order: number;
  generation?: number;
}

function sameDirectory(a: CloudRelayStatus, b: CloudRelayStatus) {
  return a.generation === b.generation && a.account?.id === b.account?.id;
}

function preserveSyncFailure(
  next: CloudRelayStatus,
  previous?: CloudRelayStatus,
) {
  if (
    previous?.error === "syncFailed" &&
    !next.error &&
    sameDirectory(next, previous)
  ) {
    return { ...next, error: previous.error };
  }
  return next;
}

function withRecentCompatibility(
  status: CloudRelayStatus,
  read: StatusRead | undefined,
  after: number,
) {
  if (!read || read.order <= after || !sameDirectory(status, read.status)) {
    return status;
  }
  const keysById = new Map(read.status.keys.map((key) => [key.id, key]));
  return {
    ...status,
    keys: status.keys.map((key) => {
      const latest = keysById.get(key.id);
      return latest
        ? { ...key, clients: latest.clients, usedByApps: latest.usedByApps }
        : key;
    }),
  };
}

export function useCloudRelay() {
  const queryClient = useQueryClient();
  const processed = useRef<{ generation: number; accountId?: string }>();
  const order = useRef(0);
  const lastStartedRead = useRef(0);
  const lastRead = useRef<StatusRead>();
  const lastCommand = useRef<StatusCommand>();
  const firstReadSettled = useRef<Promise<void>>();
  const refreshOrder = useRef(0);

  const latestStatus = useCallback(() => {
    const cached = queryClient.getQueryData<CloudRelayStatus>(statusKey);
    const read = lastRead.current?.status;
    // A read may complete just before cancellation prevents its cache write.
    return read && (!cached || read.generation > cached.generation)
      ? read
      : cached;
  }, [queryClient]);
  const beginCommand = (): StatusCommand => ({
    order: ++order.current,
    generation: latestStatus()?.generation,
  });

  const readStatus = useCallback(
    async (context: { signal: AbortSignal }) => {
      const initial = firstReadSettled.current;
      // Let the first invocation finish restoring the account and its models,
      // including when StrictMode briefly unsubscribes the initial observer.
      const signal = initial ? context.signal : undefined;
      if (initial) await initial;
      if (signal?.aborted) throw new DOMException("Aborted", "AbortError");
      const readOrder = ++order.current;
      lastStartedRead.current = readOrder;
      const pending = cloudRelayApi.status();
      firstReadSettled.current ??= pending.then(
        () => {},
        () => {},
      );
      const next = await pending;
      if (signal?.aborted) throw new DOMException("Aborted", "AbortError");
      const previous = latestStatus();
      if (previous && next.generation < previous.generation) return previous;
      const selected = preserveSyncFailure(next, previous);
      lastRead.current = { order: readOrder, status: selected };
      return selected;
    },
    [latestStatus],
  );

  const {
    data: status,
    error: statusError,
    refetch,
  } = useQuery({
    queryKey: statusKey,
    queryFn: readStatus,
    retry: false,
    refetchOnWindowFocus: true,
  });

  const afterStatusReads = useCallback(
    async <T>(update: () => T) => {
      await firstReadSettled.current;
      let started: number;
      do {
        started = lastStartedRead.current;
        await queryClient.cancelQueries({ queryKey: statusKey });
      } while (started !== lastStartedRead.current);
      // Compare and write synchronously after cancellation has settled.
      return update();
    },
    [queryClient],
  );

  const refreshStatus = useCallback(() => {
    const refresh = ++refreshOrder.current;
    return afterStatusReads(() => {
      if (refresh !== refreshOrder.current) return;
      const previous = latestStatus();
      if (previous) {
        const command = lastCommand.current;
        const after =
          command?.generation === previous.generation ? command.order : 0;
        queryClient.setQueryData(
          statusKey,
          withRecentCompatibility(previous, lastRead.current, after),
        );
      }
      return refetch();
    });
  }, [afterStatusReads, latestStatus, queryClient, refetch]);

  const clearPreviousAccount = useCallback(async () => {
    queryClient.removeQueries({ queryKey: ["relay-console"] });
    await queryClient.cancelQueries({ queryKey: providersKey });
    for (const appId of APP_IDS) {
      queryClient.setQueryData<ProvidersQueryData>(
        [...providersKey, appId],
        (data) => {
          if (!data) return data;
          return {
            ...data,
            providers: Object.fromEntries(
              Object.entries(data.providers).filter(
                ([, provider]) => !provider.meta?.cloudrelay,
              ),
            ),
          };
        },
      );
    }
  }, [queryClient]);

  const refreshProviders = useCallback(
    async (next: CloudRelayStatus, reconciled = false) => {
      if (next.phase === "checking") return;
      const previous = processed.current;
      const accountId = next.account?.id;
      if (
        previous &&
        (next.generation < previous.generation ||
          (!reconciled &&
            next.generation === previous.generation &&
            accountId === previous.accountId))
      )
        return;
      processed.current = { generation: next.generation, accountId };
      if (previous?.accountId && previous.accountId !== accountId) {
        await clearPreviousAccount();
      }
      await queryClient.invalidateQueries({ queryKey: providersKey });
    },
    [clearPreviousAccount, queryClient],
  );
  const publish = useCallback(
    async (
      next: CloudRelayStatus,
      started: StatusCommand,
      reconciled: boolean,
    ) => {
      const published = await afterStatusReads(() => {
        const previous = latestStatus();
        const command = lastCommand.current;
        if (
          previous &&
          (next.generation < previous.generation ||
            (next.generation === previous.generation &&
              command?.generation === next.generation &&
              command.order > started.order))
        ) {
          return;
        }

        // A read can see the new directory before reconcile has projected it.
        // In that case the command has the completed model compatibility.
        if (reconciled && next.generation !== started.generation) {
          lastRead.current = undefined;
        }
        const withClients = withRecentCompatibility(
          next,
          lastRead.current,
          started.order,
        );
        const status = reconciled
          ? withClients
          : preserveSyncFailure(withClients, previous);
        queryClient.setQueryData(statusKey, status);
        lastCommand.current = {
          order: started.order,
          generation: status.generation,
        };
        return status;
      });
      if (published) await refreshProviders(published, reconciled);
      void refreshStatus().catch(() => {});
    },
    [
      afterStatusReads,
      latestStatus,
      queryClient,
      refreshProviders,
      refreshStatus,
    ],
  );
  useEffect(() => {
    if (status) void refreshProviders(status);
  }, [refreshProviders, status]);

  const sync = useMutation({
    mutationFn: (_command: StatusCommand) => cloudRelayApi.sync(),
    onSuccess: (next, command) => publish(next, command, true),
  });

  // A failed initial restore is cached by the native service. Reading status
  // again cannot resume it. Retry only a known network failure, never an
  // uncertain token rotation or a grant that the user has signed out of.
  const recovery = useRef({ revision: -1, attempt: 0 });
  const recover = sync.mutate;
  useEffect(() => {
    if (
      status?.phase !== "offline" ||
      status.error !== "network" ||
      !status.sessionRestorable
    ) {
      recovery.current.attempt = 0;
      return;
    }
    const revision = status.sessionRevision ?? status.generation;
    if (revision !== recovery.current.revision) {
      recovery.current = { revision, attempt: 0 };
    }
    if (sync.isPending || status.syncing) return;
    let started = false;
    const retry = () => {
      const current = latestStatus();
      if (
        started ||
        !navigator.onLine ||
        current?.phase !== "offline" ||
        current.error !== "network" ||
        !current.sessionRestorable ||
        (current.sessionRevision ?? current.generation) !== revision
      )
        return;
      started = true;
      recovery.current.attempt += 1;
      recover({ order: ++order.current, generation: current.generation });
    };
    const delay = recoveryDelays[recovery.current.attempt];
    const timer =
      delay === undefined ? undefined : window.setTimeout(retry, delay);
    window.addEventListener("online", retry);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("online", retry);
    };
  }, [latestStatus, recover, status, sync.isPending, sync.submittedAt]);

  useEffect(() => {
    let disposed = false;
    const unlisten = listen("cloudrelay-status-changed", () => {
      if (disposed) return;
      void refreshStatus().catch(() => {});
      // Browser login emits after projection, even if a read already observed
      // the same catalog generation while the rows were still being built.
      void queryClient
        .invalidateQueries({ queryKey: providersKey })
        .catch(() => {});
    });
    // Capture any update that happened before registration completed.
    void unlisten
      .then(() => {
        if (!disposed) return refreshStatus();
      })
      .catch(() => {});
    return () => {
      disposed = true;
      void unlisten.then((stop) => stop()).catch(() => {});
    };
  }, [queryClient, refreshStatus]);

  const run = async (
    command: () => Promise<CloudRelayStatus>,
    reconciles: (next: CloudRelayStatus) => boolean = () => false,
  ) => {
    const started = beginCommand();
    const next = await command();
    await publish(next, started, reconciles(next));
  };

  return {
    status: status && sync.isPending ? { ...status, syncing: true } : status,
    statusError,
    refreshStatus,
    acknowledge: async () => {
      await cloudRelayApi.acknowledgeStartupPrompt();
      await afterStatusReads(() => {
        const read = lastRead.current;
        if (read) {
          lastRead.current = {
            ...read,
            status: { ...read.status, noticePending: false },
          };
        }
        const previous = latestStatus();
        if (previous) {
          queryClient.setQueryData(statusKey, {
            ...previous,
            noticePending: false,
          });
        }
      });
    },
    loginPassword: (email: string, password: string) =>
      run(
        () => cloudRelayApi.password(email, password),
        (next) => Boolean(next.account),
      ),
    verifyTotp: (code: string) =>
      run(
        () => cloudRelayApi.verifyTotp(code),
        () => true,
      ),
    loginBrowser: async () => {
      try {
        await run(cloudRelayApi.browser);
      } catch (error) {
        void refreshStatus().catch(() => {});
        throw error;
      }
    },
    cancelLogin: () => run(cloudRelayApi.cancel),
    switchAccount: async (generation: number, accountId: string | null) => {
      const started = beginCommand();
      const next = await cloudRelayApi.switchAccount(generation, accountId);
      await publish(next, started, true);
      if (accountId && next.phase === "signedOut" && next.error)
        throw next.error;
    },
    forgetAccount: async (generation: number, accountId: string) => {
      try {
        await run(() => cloudRelayApi.forgetAccount(generation, accountId));
      } catch (error) {
        // Remote revocation can fail after the device has forgotten the grant.
        void refreshStatus().catch(() => {});
        throw error;
      }
    },
    synchronize: () => sync.mutateAsync(beginCommand()),
    changeKeyGroup: async (
      generation: number,
      keyId: string,
      groupId: string,
    ) => {
      const started = beginCommand();
      try {
        const next = await cloudRelayApi.changeKeyGroup(
          generation,
          keyId,
          groupId,
        );
        await publish(next.status, started, true);
        return next.synchronized;
      } catch (error) {
        void refreshStatus().catch(() => {});
        throw error;
      }
    },
    logout: () => run(cloudRelayApi.logout, () => true),
    copy: cloudRelayApi.copy,
  };
}
