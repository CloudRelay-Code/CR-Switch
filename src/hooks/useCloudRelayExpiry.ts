import { useEffect, useReducer } from "react";
import type { CloudRelayKey } from "@/lib/api/cloudrelay";

const MAX_TIMEOUT_DELAY_MS = 2_147_483_647;

export function useCloudRelayExpiry(keys: readonly CloudRelayKey[]): number {
  const [, refreshExpiry] = useReducer((version: number) => version + 1, 0);
  const now = Date.now();
  const nextExpiry = keys.reduce((earliest, key) => {
    const expiresAt = key.expiresAt ? Date.parse(key.expiresAt) : Number.NaN;
    return expiresAt > now ? Math.min(earliest, expiresAt) : earliest;
  }, Number.POSITIVE_INFINITY);

  useEffect(() => {
    if (!Number.isFinite(nextExpiry)) return;

    let timer: number | undefined;
    const schedule = () => {
      const remaining = nextExpiry - Date.now();
      if (remaining <= 0) {
        refreshExpiry();
        return;
      }
      timer = window.setTimeout(
        schedule,
        Math.min(remaining, MAX_TIMEOUT_DELAY_MS),
      );
    };

    schedule();
    return () => window.clearTimeout(timer);
  }, [nextExpiry]);

  return now;
}
