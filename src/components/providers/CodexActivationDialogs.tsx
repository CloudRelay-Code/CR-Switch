import { useEffect, useState } from "react";
import { settingsApi } from "@/lib/api";
import type { CodexHistoryOffer } from "@/lib/api/settings";
import { HistoryConfirmation } from "@/components/settings/CodexHistoryMigration";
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

export function CodexActivationDialogs() {
  const [offer, setOffer] = useState<CodexHistoryOffer | null>(null);
  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    void previewHistoryWhenReady(signal).then((next) => {
      if (!signal.aborted && next?.automatic && !asked(next)) setOffer(next);
    });
    return () => controller.abort();
  }, []);
  useEffect(() => {
    if (offer) markShown(offer);
  }, [offer]);
  if (!offer) return null;
  return (
    <HistoryConfirmation
      key={offer.ticket}
      offer={offer}
      done={() => setOffer(null)}
    />
  );
}
