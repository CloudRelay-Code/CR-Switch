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
  useEffect(() => {
    if (offer) return;
    if (!visible || !historyEnabled) {
      // 空闲时下次显示或重新开启需再找候选。已进入桌面确认的请求不重排。
      if (!request) setChecked(null);
      else if (visible) setChecked(request);
      return;
    }
    // 消费请求后回到 0 不触发额外的预览。
    if (checked !== null && (!request || checked === request)) return;
    const controller = new AbortController();
    const { signal } = controller;
    void previewHistoryWhenReady(signal).then((next) => {
      if (signal.aborted) return;
      if (next?.automatic && !asked(next)) setOffer(next);
      setChecked(request);
    });
    return () => controller.abort();
  }, [visible, offer, checked, historyEnabled, request]);
  useEffect(() => {
    if (offer && visible && historyEnabled) markShown(offer);
  }, [offer, visible, historyEnabled]);
  if (offer)
    return (
      <HistoryConfirmation
        key={offer.ticket}
        visible={visible}
        enabled={historyEnabled}
        offer={offer}
        done={() => setOffer(null)}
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
