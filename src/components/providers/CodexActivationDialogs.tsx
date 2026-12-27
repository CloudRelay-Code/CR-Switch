import { useEffect, useState } from "react";
import { settingsApi } from "@/lib/api";
import type { CodexHistoryOffer } from "@/lib/api/settings";
import { HistoryConfirmation } from "@/components/settings/CodexHistoryMigration";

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

function isDialogSlotAvailable() {
  return (
    document.visibilityState !== "hidden" &&
    !document.querySelector(
      '[role="dialog"]:not([data-state="closed"]),[role="alertdialog"]:not([data-state="closed"])',
    )
  );
}

export function waitForDialogSlot(signal: AbortSignal): Promise<boolean> {
  if (signal.aborted) return Promise.resolve(false);
  return new Promise((resolve) => {
    const finish = (ok: boolean) => {
      observer.disconnect();
      signal.removeEventListener("abort", cancel);
      document.removeEventListener("visibilitychange", check);
      resolve(ok);
    };
    const cancel = () => finish(false);
    const check = () => {
      if (isDialogSlotAvailable()) finish(true);
    };
    const observer = new MutationObserver(check);
    observer.observe(document.body, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ["data-state", "role"],
    });
    document.addEventListener("visibilitychange", check);
    signal.addEventListener("abort", cancel, { once: true });
    check();
  });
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
