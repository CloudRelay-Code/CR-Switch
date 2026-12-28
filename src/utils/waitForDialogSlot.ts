export function isDialogSlotAvailable() {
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
