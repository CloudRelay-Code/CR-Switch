import { useLayoutEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { Button } from "@/components/ui/button";
import { providersApi } from "@/lib/api/providers";
import { useSettingsQuery } from "@/lib/query/settings";
import { toast } from "@/lib/toast";

type Props = {
  token: string | null;
  onToken: (value: string | null) => void;
};

export function AgyNativeLogin({ token, onToken }: Props) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const { data: settings } = useSettingsQuery();
  const lock = useRef(false);
  const [busy, setBusy] = useState(false);
  const mode = useQuery({
    queryKey: ["providers", "agy", "login-mode"],
    queryFn: () => providersApi.getAgyLoginMode(),
    refetchOnWindowFocus: "always",
    retry: false,
  });

  // 离开后，旧请求不能重新打开确认框，也不能覆盖托盘送来的新票据。
  const currentToken = useRef<string | null | undefined>(token);
  useLayoutEffect(() => {
    currentToken.current = token;
    return () => {
      currentToken.current = undefined;
    };
  }, [token]);

  async function restore(approval: string | null) {
    if (lock.current) return;
    lock.current = true;
    setBusy(true);
    try {
      const result = await providersApi
        .restoreAgyNativeLogin(approval)
        .catch(() => null);
      const nextToken =
        approval === null &&
        result?.kind === "confirm" &&
        typeof result.token === "string" &&
        result.token.length > 0
          ? result.token
          : null;
      if (currentToken.current === approval) onToken(nextToken);
      if (nextToken !== null) return;

      if (result?.kind === "applied") {
        toast.success(t("agy.native.success"), { duration: 6500 });
      } else if (result?.kind === "stale") {
        toast.error(t("agy.native.stale"));
      } else if (result?.kind !== "unchanged") {
        toast.error(t("agy.native.failed"));
      }
      await client.invalidateQueries({ queryKey: ["providers", "agy"] });
      const refreshed = await providersApi.updateTrayMenu().catch(() => false);
      if (!refreshed && settings?.showInTray) {
        toast.info(t("agy.native.trayFailed"));
      }
    } finally {
      lock.current = false;
      setBusy(false);
    }
  }

  const canRestore = mode.data === "gateway" || mode.data === "check";
  const label = mode.isPending
    ? t("common.loading")
    : mode.data === "native"
      ? t("agy.native.active")
      : mode.data === "officialCard"
        ? t("agy.native.official")
        : canRestore
          ? t("agy.native.action")
          : null;
  return (
    <section
      data-testid="agy-native"
      aria-label={t("agy.native.title")}
      className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border bg-surface px-4 py-3"
    >
      <span className="text-body font-medium text-fg-1">
        {t("agy.native.title")}
      </span>
      {mode.isError || label === null ? (
        <>
          <span role="alert" className="text-fg-2">
            {t("agy.native.readFailed")}
          </span>
          <Button
            variant="neutral"
            size="compact"
            disabled={mode.isFetching || busy}
            onClick={() => void mode.refetch()}
          >
            {t("common.retry")}
          </Button>
        </>
      ) : (
        <Button
          variant="neutral"
          size="compact"
          disabled={!canRestore || busy || mode.isFetching || token !== null}
          onClick={() => void restore(null)}
        >
          {label}
        </Button>
      )}
      <ConfirmDialog
        isOpen={token !== null}
        pending={busy}
        title={t("agy.native.confirmTitle")}
        message={t("agy.native.confirmBody")}
        confirmText={t("agy.native.confirm")}
        cancelText={t("common.cancel")}
        onCancel={() => onToken(null)}
        onConfirm={() => {
          if (token !== null) void restore(token);
        }}
      />
    </section>
  );
}
