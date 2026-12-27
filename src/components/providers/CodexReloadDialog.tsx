import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useIsMutating } from "@tanstack/react-query";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { isDesktopActionActive } from "@/components/apps/useDesktopApps";
import {
  useCodexDesktopAction,
  CODEX_DESKTOP_ACTION_KEY,
} from "@/hooks/useCodexDesktopAction";
import {
  codexDesktopApi,
  type CodexDesktopStatus,
} from "@/lib/api/codexDesktop";
import { desktopAppsApi } from "@/lib/api/desktopApps";
import { toast } from "@/lib/toast";
import { extractErrorMessage } from "@/utils/errorUtils";
import {
  isDialogSlotAvailable,
  waitForDialogSlot,
} from "@/utils/waitForDialogSlot";

type Target =
  | { status: CodexDesktopStatus }
  | { reason: string; detail?: string | null };

async function probe(signal: AbortSignal): Promise<Target | null> {
  try {
    const local = await desktopAppsApi.getStatus(
      "chatgpt-desktop",
      false,
      true,
    );
    if (local.localError)
      return {
        reason: "appsPage.desktop.localUnknown",
        detail: local.localError,
      };
    if (!local.supported) return { reason: "appsPage.desktopUnsupported" };
    if (local.recoveryPending)
      return { reason: "appsPage.desktop.recoveryRequired" };
    if (isDesktopActionActive(local.operation))
      return { reason: "appsPage.desktop.reload.busy" };
    if (!local.installations.length) return { reason: "common.notInstalled" };
    if (local.installations.length !== 1)
      return { reason: "appsPage.desktop.selectInstallation" };
    if (signal.aborted || !isDialogSlotAvailable()) return null;
    const id = local.installations[0].id;
    const status = await codexDesktopApi.getStatus(id);
    if (
      status.installationId !== id ||
      !(
        (status.running === "running" && status.instance) ||
        (status.running === "notRunning" && status.instance === null)
      )
    )
      return {
        reason: "appsPage.desktop.runningUnknown",
        detail: status.message,
      };
    return { status };
  } catch (error) {
    return {
      reason: "appsPage.desktop.runningUnknown",
      detail: extractErrorMessage(error),
    };
  }
}

export function CodexReloadDialog({
  visible = true,
  done,
  openApps,
}: {
  visible?: boolean;
  done: () => void;
  openApps: () => void;
}) {
  const { t } = useTranslation();
  const [target, setTarget] = useState<Target | null>(null);
  const [pending, setPending] = useState(false);
  const once = useRef(false);
  const action = useCodexDesktopAction();
  const busy = useIsMutating({ mutationKey: CODEX_DESKTOP_ACTION_KEY }) > 0;
  useEffect(() => {
    if (once.current) return;
    if (!visible || busy) {
      setTarget(null);
      return;
    }
    const controller = new AbortController();
    const { signal } = controller;
    void (async () => {
      while (!signal.aborted) {
        if (!isDialogSlotAvailable()) {
          await waitForDialogSlot(signal);
          continue;
        }
        const next = await probe(signal);
        // 等待期间实例可能已退出或重启，恢复可见后重新探测。
        if (next && !signal.aborted && isDialogSlotAvailable()) {
          setTarget(next);
          return;
        }
      }
    })();
    return () => controller.abort();
  }, [busy, visible]);
  if (!visible || !target || (busy && !pending)) return null;
  const submit = async () => {
    if (once.current || busy) return;
    once.current = true;
    if ("reason" in target) {
      done();
      openApps();
      return;
    }
    setPending(true);
    try {
      const result = await action.mutateAsync(target.status);
      if (result.phase === "needsRestart") {
        toast.warning(t("appsPage.desktop.connection.needsRestart"), {
          description: result.message ?? undefined,
          closeButton: true,
        });
      } else if (result.phase !== "idle" && result.phase !== "connected") {
        toast.error(t("appsPage.desktop.reload.failed"), {
          description: result.message ?? undefined,
          closeButton: true,
        });
      }
    } catch (error) {
      toast.error(t("appsPage.desktop.reload.failed"), {
        description: extractErrorMessage(error) || undefined,
        closeButton: true,
      });
    } finally {
      done();
    }
  };
  const restart = "status" in target && target.status.running === "running";
  return (
    <ConfirmDialog
      isOpen
      variant="info"
      pending={pending}
      title={t("appsPage.desktop.reload.title")}
      confirmText={
        "reason" in target
          ? t("appsPage.desktop.reload.apps")
          : t(restart ? "appsPage.desktop.restart" : "appsPage.desktop.start")
      }
      cancelText={t("cloudrelay.later")}
      message={
        "reason" in target
          ? [t(target.reason), target.detail].filter(Boolean).join("\n\n")
          : restart
            ? t("appsPage.desktop.reload.restart") +
              "\n\n" +
              t("appsPage.desktop.restartHint")
            : t("appsPage.desktop.reload.start")
      }
      onConfirm={() => void submit()}
      onCancel={() => {
        if (!once.current) {
          once.current = true;
          done();
        }
      }}
    />
  );
}
