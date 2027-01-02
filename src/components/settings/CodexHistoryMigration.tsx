import { useEffect, useRef, useState } from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { settingsApi } from "@/lib/api";
import type { CodexHistoryOffer } from "@/lib/api/settings";
import { toast } from "@/lib/toast";
import { Button } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { SettingsRow } from "./SettingsLayout";

function historySummary(t: TFunction, count: number | null) {
  return count === null
    ? t("settings.historyImport.found")
    : t("settings.historyImport.total", { n: count });
}

export function HistoryConfirmation({
  visible = true,
  enabled = true,
  offer,
  onSuspend,
  done,
}: {
  visible?: boolean;
  enabled?: boolean;
  onSuspend?: (phase: "asking" | "pending") => void;
  offer: CodexHistoryOffer;
  done: () => void;
}) {
  const { t } = useTranslation();
  const once = useRef(false);
  const [pending, setPending] = useState(false);
  useEffect(() => {
    // 关闭历史功能时撤销未确认的询问，已经提交的迁入仍由原请求收尾。
    if (!enabled && !once.current) {
      once.current = true;
      done();
    } else if (!visible) {
      onSuspend?.(pending ? "pending" : "asking");
    }
  }, [enabled, visible, pending, onSuspend, done]);
  const submit = async () => {
    if (once.current) return;
    once.current = true;
    setPending(true);
    try {
      const changed = await settingsApi.migrateCodexHistoryOnce(offer.ticket);
      toast.success(t("settings.historyImport.done", changed));
    } catch {
      toast.error(t("settings.historyImport.failed"));
    } finally {
      done();
    }
  };
  if (!visible || !enabled) return null;
  const found = historySummary(t, offer.count);
  return (
    <ConfirmDialog
      isOpen
      variant="info"
      title={t("settings.historyImport.title")}
      confirmText={t("settings.historyImport.action")}
      cancelText={t("cloudrelay.later")}
      message={found + "\n\n" + t("settings.historyImport.body")}
      pending={pending}
      onConfirm={() => void submit()}
      onCancel={() => {
        if (once.current) return;
        once.current = true;
        done();
      }}
    />
  );
}

export function HistoryMigrationRow() {
  const { t } = useTranslation();
  const [offer, setOffer] = useState<CodexHistoryOffer | null>(null);
  const [failed, setFailed] = useState(false);
  const [revision, reload] = useState(0);
  const [asking, ask] = useState(false);
  const refresh = () => {
    ask(false);
    setOffer(null);
    setFailed(false);
    reload((x) => x + 1);
  };
  useEffect(() => {
    let live = true;
    void settingsApi.previewCodexHistory().then(
      (next) => {
        if (live) setOffer(next);
      },
      () => {
        if (live) setFailed(true);
      },
    );
    return () => {
      live = false;
    };
  }, [revision]);
  if (failed)
    return (
      <SettingsRow
        label={<span role="status">{t("settings.historyImport.unknown")}</span>}
        control={
          <Button variant="outline" size="compact" onClick={refresh}>
            {t("common.retry")}
          </Button>
        }
      />
    );
  if (!offer) return null;
  return (
    <>
      <SettingsRow
        label={historySummary(t, offer.count)}
        control={
          <Button size="compact" variant="outline" onClick={() => ask(true)}>
            {t("settings.historyImport.action")}
          </Button>
        }
      />
      {asking && (
        <HistoryConfirmation key={offer.ticket} offer={offer} done={refresh} />
      )}
    </>
  );
}
