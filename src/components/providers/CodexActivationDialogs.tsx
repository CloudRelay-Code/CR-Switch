import { useEffect, useState } from "react";
import { settingsApi } from "@/lib/api";
import type { CodexHistoryOffer } from "@/lib/api/settings";
import { HistoryConfirmation } from "@/components/settings/CodexHistoryMigration";
import { CodexReloadDialog } from "@/components/providers/CodexReloadDialog";
import {
  isDialogSlotAvailable,
  waitForDialogSlot,
} from "@/utils/waitForDialogSlot";

const sessionOnly = new Set<string>();
const marker = (offer: CodexHistoryOffer) =>
  "crs.history.asked." + offer.directoryKey;
function asked(offer: CodexHistoryOffer) {
  const key = marker(offer);
  try {
    return localStorage.getItem(key) === "1" || sessionOnly.has(key);
  } catch {
    return sessionOnly.has(key);
  }
}
function markShown(offer: CodexHistoryOffer) {
  const key = marker(offer);
  try {
    localStorage.setItem(key, "1");
  } catch {
    sessionOnly.add(key);
  }
}

async function previewHistoryWhenReady(signal: AbortSignal) {
  while (!signal.aborted) {
    if (!isDialogSlotAvailable()) {
      await waitForDialogSlot(signal);
      continue;
    }
    const next = await settingsApi.previewCodexHistory().catch(() => null);
    // 票据有时限。探测期间若被遮挡，等恢复可见后再获取新票据。
    if (!signal.aborted && isDialogSlotAvailable()) return next;
  }
  return null;
}

export function CodexActivationDialogs({
  request = 0,
  historyEnabled = true,
  visible = true,
  finish = () => {},
  openApps = () => {},
}: {
  request?: number;
  historyEnabled?: boolean;
  visible?: boolean;
  finish?: (id: number) => void;
  openApps?: () => void;
}) {
  const [offer, setOffer] = useState<CodexHistoryOffer | null>(null);
  const [checked, setChecked] = useState<number | null>(null);
  const [suspended, setSuspended] = useState<"asking" | "pending" | null>(null);
  useEffect(() => {
    if (offer) {
      if (!suspended || !visible || !historyEnabled) return;
    } else {
      if (!visible || !historyEnabled) {
        // 空闲时下次显示或重新开启需再找候选。已进入桌面确认的请求不重排。
        if (!request) setChecked(null);
        else if (visible) setChecked(request);
        return;
      }
      // 消费请求后回到 0 不触发额外的预览。
      if (checked !== null && (!request || checked === request)) return;
    }
    const controller = new AbortController();
    const { signal } = controller;
    if (suspended === "pending") {
      // 已提交的迁入只恢复进度显示，原操作继续持有票据。
      void waitForDialogSlot(signal).then((available) => {
        if (available && !signal.aborted) setSuspended(null);
      });
    } else {
      void previewHistoryWhenReady(signal).then((next) => {
        if (signal.aborted) return;
        // 恢复同一次询问时只接受原目录的新票据，允许已有的提示标记。
        const eligible =
          next?.automatic &&
          (offer ? next.directoryKey === offer.directoryKey : !asked(next));
        setOffer(eligible ? next : null);
        setSuspended(null);
        setChecked(request);
      });
    }
    return () => controller.abort();
  }, [visible, offer, checked, historyEnabled, request, suspended]);
  useEffect(() => {
    if (offer && visible && historyEnabled && !suspended) markShown(offer);
  }, [offer, visible, historyEnabled, suspended]);
  if (offer)
    return (
      <HistoryConfirmation
        key={offer.ticket}
        visible={visible && !suspended}
        enabled={historyEnabled}
        offer={offer}
        onSuspend={setSuspended}
        done={() => {
          setOffer(null);
          setSuspended(null);
        }}
      />
    );
  if (!request || checked !== request) return null;
  return (
    <CodexReloadDialog
      key={request}
      visible={visible}
      done={() => finish(request)}
      openApps={openApps}
    />
  );
}
