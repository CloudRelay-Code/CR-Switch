import { useCallback, useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { Loader2, Play, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  codexDesktopApi,
  type CodexDesktopConnection,
} from "@/lib/api/codexDesktop";
import { extractErrorMessage } from "@/utils/errorUtils";

export const CODEX_DESKTOP_ACTION_KEY = ["codexDesktopNativeAction"] as const;
const STATUS_INTERVAL_MS = 5000;
const statusClass = "max-w-60 break-words text-end text-caption text-fg-2";

interface LaunchProps {
  installationId: string;
  disabled: boolean;
  nativeBusy: boolean;
}

function NativeDesktopControls({
  installationId,
  disabled,
  nativeBusy,
}: LaunchProps) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const queryKey = ["codexDesktopNativeStatus", installationId];
  const status = useQuery({
    queryKey,
    queryFn: () => codexDesktopApi.getStatus(installationId),
    enabled: !nativeBusy,
    networkMode: "always",
    retry: false,
    staleTime: STATUS_INTERVAL_MS,
    refetchInterval: STATUS_INTERVAL_MS,
    refetchIntervalInBackground: false,
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
  });
  const action = useMutation({
    mutationKey: CODEX_DESKTOP_ACTION_KEY,
    networkMode: "always",
    mutationFn: (kind: "start" | "restart") =>
      kind === "restart"
        ? codexDesktopApi.restart(installationId)
        : codexDesktopApi.openNative(installationId),
    // A probe that started before a restart can still report the old process.
    onMutate: () => client.cancelQueries({ queryKey, exact: true }),
    onSuccess: (result) => client.setQueryData(queryKey, result),
    onError: () => client.invalidateQueries({ queryKey, exact: true }),
  });
  const observation =
    status.data?.installationId === installationId && !status.isError
      ? status.data
      : undefined;
  const running = observation?.running ?? "unknown";
  const checking = status.isFetching && running === "unknown";
  const pending = action.isPending || nativeBusy;
  const kind = running === "running" ? "restart" : "start";
  const checkOnly = running === "unknown";
  const busyLabel =
    (action.variables ?? kind) === "restart" ? "restarting" : "starting";
  const label = pending ? busyLabel : checkOnly ? "checkRunning" : kind;
  const Icon =
    pending || checking
      ? Loader2
      : kind === "restart" || checkOnly
        ? RefreshCw
        : Play;
  const statusLabel = status.isPending
    ? "checkingRunning"
    : running === "unknown"
      ? "runningUnknown"
      : running;
  const reason = extractErrorMessage(status.error) || observation?.message;
  const failure =
    action.isError && (extractErrorMessage(action.error) || t("common.error"));
  return (
    <>
      <Button
        variant="solid"
        size="compact"
        disabled={disabled || pending || checking || status.isPending}
        aria-busy={pending || checking}
        title={
          kind === "restart" ? t("appsPage.desktop.restartHint") : undefined
        }
        onClick={() => {
          if (checkOnly) void status.refetch();
          else action.mutate(kind);
        }}
      >
        <Icon
          className={`h-3.5 w-3.5${pending || checking ? " animate-spin" : ""}`}
        />
        {t(`appsPage.desktop.${label}`)}
      </Button>
      <div role="status" className={statusClass}>
        {t(`appsPage.desktop.${statusLabel}`)}
        {reason && <div>{reason}</div>}
      </div>
      {failure && failure !== reason && (
        <div role="alert" className={statusClass}>
          {failure}
        </div>
      )}
    </>
  );
}

export function CodexDesktopLaunch({
  installationId,
  disabled,
  nativeBusy,
}: LaunchProps) {
  const { t } = useTranslation();
  const [connection, setConnection] = useState<CodexDesktopConnection | null>(
    null,
  );
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const connecting = submitting || connection?.phase === "starting";
  const accept = useCallback(
    (next: CodexDesktopConnection) => {
      if (next.installationId !== installationId) return;
      setConnection((previous) =>
        !previous || next.revision >= previous.revision ? next : previous,
      );
    },
    [installationId],
  );

  const { data: snapshot, refetch } = useQuery({
    queryKey: ["codexDesktopConnection", installationId],
    queryFn: () => codexDesktopApi.getConnection(installationId),
    enabled: connecting,
    networkMode: "always",
    retry: false,
    refetchInterval: connecting ? STATUS_INTERVAL_MS : false,
    refetchIntervalInBackground: false,
  });
  useEffect(() => {
    if (snapshot) accept(snapshot);
  }, [snapshot, accept]);
  useEffect(() => {
    let live = true;
    const subscription = listen<CodexDesktopConnection>(
      "codex-desktop-connection",
      ({ payload }) => {
        if (live) accept(payload);
      },
    );
    // Snapshot after subscribing so events during setup are covered. The
    // snapshot also restores the last outcome if event registration failed.
    const refresh = () => {
      if (live) void refetch();
    };
    void subscription.then(refresh, refresh);
    return () => {
      live = false;
      void subscription.then(
        (unlisten) => unlisten(),
        () => {},
      );
    };
  }, [accept, refetch]);

  const start = async () => {
    setSubmitting(true);
    setError(null);
    try {
      accept(await codexDesktopApi.start(installationId));
    } catch (reason) {
      setError(extractErrorMessage(reason) || t("common.error"));
    } finally {
      setSubmitting(false);
    }
  };
  return (
    <div className="grid justify-items-end gap-1">
      <NativeDesktopControls
        installationId={installationId}
        nativeBusy={nativeBusy}
        disabled={disabled || connecting}
      />
      <Button
        variant="neutral"
        size="compact"
        disabled={disabled || connecting || nativeBusy}
        aria-busy={connecting}
        onClick={() => void start()}
      >
        {connecting ? (
          <Loader2 className="h-3.5 w-3.5 animate-spin" />
        ) : (
          <Play className="h-3.5 w-3.5" />
        )}
        {t("appsPage.desktop.openWithCrs")}
      </Button>
      {connection && connection.phase !== "idle" && (
        <div role="status" className={statusClass}>
          {t(`appsPage.desktop.connection.${connection.phase}`)}
          {connection.message && <div>{connection.message}</div>}
        </div>
      )}
      {error && (
        <div role="alert" className={statusClass}>
          {error}
        </div>
      )}
    </div>
  );
}
