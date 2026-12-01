import { useCallback, useEffect, useRef } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { cloudRelayApi, type CloudRelayStatus } from "@/lib/api/cloudrelay";
import type { ProvidersQueryData } from "@/lib/query/queries";
import { APP_IDS } from "@/config/appSpecs";

const statusKey = ["cloudrelay", "status"] as const;
const providersKey = ["providers"] as const;

export function useCloudRelay() {
  const queryClient = useQueryClient();
  const processed = useRef<{ generation: number; accountId?: string }>();
  const {
    data: status,
    error: statusError,
    refetch,
  } = useQuery({
    queryKey: statusKey,
    queryFn: cloudRelayApi.status,
    retry: false,
    refetchOnWindowFocus: true,
  });

  const clearPreviousAccount = useCallback(async () => {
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
    async (next: CloudRelayStatus) => {
      if (next.phase === "checking") return;
      const previous = processed.current;
      const accountId = next.account?.id;
      if (
        previous &&
        (next.generation < previous.generation ||
          (next.generation === previous.generation &&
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
    async (next: CloudRelayStatus) => {
      await queryClient.cancelQueries({ queryKey: statusKey });
      const previous = queryClient.getQueryData<CloudRelayStatus>(statusKey);
      if (previous && next.generation < previous.generation) return;
      queryClient.setQueryData(statusKey, next);
      await refreshProviders(next);
    },
    [queryClient, refreshProviders],
  );
  useEffect(() => {
    if (status) void refreshProviders(status);
  }, [refreshProviders, status]);

  const sync = useMutation({
    mutationFn: cloudRelayApi.sync,
    onSuccess: publish,
  });

  useEffect(() => {
    let disposed = false;
    const unlisten = listen("cloudrelay-status-changed", () => {
      if (disposed) return;
      void cloudRelayApi
        .status()
        .then((next) => {
          if (!disposed) return publish(next);
        })
        .catch(() => {});
    });
    // Capture any update that happened before registration completed.
    void unlisten
      .then(() => {
        if (!disposed)
          return queryClient.invalidateQueries(
            { queryKey: statusKey },
            { cancelRefetch: false },
          );
      })
      .catch(() => {});
    return () => {
      disposed = true;
      void unlisten.then((stop) => stop()).catch(() => {});
    };
  }, [publish, queryClient]);

  const run = async (command: () => Promise<CloudRelayStatus>) =>
    publish(await command());

  return {
    status: status && sync.isPending ? { ...status, syncing: true } : status,
    statusError,
    refreshStatus: refetch,
    acknowledge: async () => {
      await cloudRelayApi.acknowledgeStartupPrompt();
      queryClient.setQueryData<CloudRelayStatus>(
        statusKey,
        (current) => current && { ...current, noticePending: false },
      );
    },
    loginPassword: (email: string, password: string) =>
      run(() => cloudRelayApi.password(email, password)),
    verifyTotp: (code: string) => run(() => cloudRelayApi.verifyTotp(code)),
    loginBrowser: async () => {
      try {
        await run(cloudRelayApi.browser);
      } catch (error) {
        void refetch();
        throw error;
      }
    },
    cancelLogin: () => run(cloudRelayApi.cancel),
    synchronize: sync.mutateAsync,
    logout: () => run(cloudRelayApi.logout),
    copy: cloudRelayApi.copy,
  };
}
