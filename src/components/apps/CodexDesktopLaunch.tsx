import { useCallback, useEffect, useId, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  desktopStatusKey,
  useCodexDesktopAction,
} from "@/hooks/useCodexDesktopAction";
import { listen } from "@tauri-apps/api/event";
import { Loader2, Play, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  codexDesktopApi,
  type CodexDesktopConnection,
  type CodexDesktopStatus,
} from "@/lib/api/codexDesktop";
import { extractErrorMessage } from "@/utils/errorUtils";

export { CODEX_DESKTOP_ACTION_KEY } from "@/hooks/useCodexDesktopAction";
const STATUS_INTERVAL_MS = 5000;
const statusClass = "max-w-60 break-words text-end text-caption text-fg-2";

interface LaunchProps {
  installationId: string;
  disabled: boolean;
  nativeAction?: CodexDesktopStatus;
}

export function CodexDesktopLaunch({
  installationId,
  disabled,
  nativeAction,
}: LaunchProps) {
  const { t } = useTranslation();
  const restartHintId = useId();
  const queryKey = desktopStatusKey(installationId);
  const status = useQuery({
    queryKey,
    queryFn: () => codexDesktopApi.getStatus(installationId),
    enabled: !nativeAction,
    networkMode: "always",
    retry: false,
    staleTime: STATUS_INTERVAL_MS,
    refetchInterval: STATUS_INTERVAL_MS,
    refetchIntervalInBackground: false,
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
  });
  const action = useCodexDesktopAction();
  const observation =
    status.data?.installationId === installationId && !status.isError
      ? status.data
      : undefined;
  const running =
    observation?.running === "running" && !observation.instance
      ? "unknown"
      : (observation?.running ?? "unknown");
  const checking = status.isFetching && running === "unknown";
  const pending = action.isPending || !!nativeAction;
  const kind = running === "running" ? "restart" : "start";
  const checkOnly = running === "unknown";
  const busyLabel =
    (nativeAction ?? action.variables)?.running === "running"
      ? "restarting"
      : "starting";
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
  const [connection, setConnection] = useState<CodexDesktopConnection | null>(
    null,
  );
  const connecting = connection?.phase === "starting";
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

  return (
    <div className="grid justify-items-end gap-1">
      <Button
        variant="solid"
        size="compact"
        disabled={
          disabled || pending || checking || status.isPending || connecting
        }
        aria-busy={pending || checking}
        aria-describedby={kind === "restart" ? restartHintId : undefined}
        onClick={() => {
          if (checkOnly) void status.refetch();
          else if (observation)
            action.mutate(observation, { onSuccess: accept });
        }}
      >
        <Icon
          className={`h-3.5 w-3.5${pending || checking ? " animate-spin" : ""}`}
        />
        {t(`appsPage.desktop.${label}`)}
      </Button>
      {kind === "restart" && (
        <div id={restartHintId} className={statusClass}>
          {t("appsPage.desktop.restartHint")}
        </div>
      )}
      <div role="status" className={statusClass}>
        {t(`appsPage.desktop.${statusLabel}`)}
        {reason && <div>{reason}</div>}
      </div>
      {failure && failure !== reason && (
        <div role="alert" className={statusClass}>
          {failure}
        </div>
      )}
      {connection &&
        connection.phase !== "idle" &&
        !(
          connection.message &&
          (connection.message === reason || connection.message === failure)
        ) && (
          <div role="status" className={statusClass}>
            {t(`appsPage.desktop.connection.${connection.phase}`)}
            {connection.message && <div>{connection.message}</div>}
          </div>
        )}
    </div>
  );
}
