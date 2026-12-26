import { useCallback } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { skipToken, useQuery, type QueryClient } from "@tanstack/react-query";
import type { CloudRelayStatus } from "./cloudrelay";

export type ConsoleStatus = CloudRelayStatus & {
  account: NonNullable<CloudRelayStatus["account"]>;
};
export type ConsoleSection =
  | "keys"
  | "usage"
  | "wallet"
  | "support"
  | "channels"
  | "more";
export interface ConsoleProps {
  status: ConsoleStatus;
  initialAction?: string;
  navigate: (section: ConsoleSection, action?: string) => void;
  refresh: () => Promise<void>;
}

export function hasConsole(status?: CloudRelayStatus): status is ConsoleStatus {
  return Boolean(
    status?.account && status.phase === "signedIn" && status.canUseConsole,
  );
}

export function useCopy() {
  const { i18n } = useTranslation();
  const zh = (i18n.resolvedLanguage || i18n.language || "zh").startsWith("zh");
  return useCallback(
    (chinese: string, english: string) => (zh ? chinese : english),
    [zh],
  );
}

export const publicRequest = <T>(
  method: "GET" | "POST",
  path: string,
  data: object = {},
) => invoke<T>("cloudrelay_public_request", { method, path, data });

export const registerAccount = (data: object) =>
  invoke<void>("cloudrelay_register", { data });

export function consoleRequest<T>(
  status: ConsoleStatus,
  method: "GET" | "POST" | "PUT",
  path: string,
  data: object = {},
): Promise<T> {
  if (method === "GET" && path === "/settings/public")
    return publicRequest(method, path, data);
  return invoke<T>("cloudrelay_console_request", {
    accountId: status.account.id,
    generation: status.generation,
    method,
    path,
    data,
  });
}

export function consoleKey(status: ConsoleStatus) {
  return ["relay-console", status.account.id, status.generation] as const;
}

const profilePath = "/user/profile";
const refetchIntervals: Partial<Record<string, number>> = {
  [profilePath]: 30_000,
  "/announcements": 120_000,
  "/support/summary": 120_000,
  "/usage/dashboard/stats": 120_000,
  "/usage/dashboard/trend": 120_000,
  "/channel-monitors/group-availability": 120_000,
  "/channel-monitors/group-status": 120_000,
};

export async function refreshConsoleAccount(
  client: QueryClient,
  status: ConsoleStatus,
) {
  const key = consoleKey(status);
  await client.invalidateQueries({ queryKey: key });
  if (client.getQueryState([...key, profilePath, {}])?.status === "error") {
    throw new Error("balanceUnavailable");
  }
}

export function useConsoleQuery<T>(
  status: ConsoleStatus | undefined,
  path: string,
  data?: object,
  enabled = true,
) {
  return useQuery({
    queryKey: status
      ? [...consoleKey(status), path, data ?? {}]
      : ["relay-idle", path],
    queryFn: status
      ? () => consoleRequest<T>(status, "GET", path, data)
      : skipToken,
    enabled: enabled && !!status,
    retry: false,
    staleTime: 45_000,
    gcTime: 60_000,
    refetchInterval: refetchIntervals[path] ?? false,
    refetchOnWindowFocus: path === profilePath ? "always" : undefined,
  });
}

export interface RelayProfile {
  balance: number;
  balance_notify_enabled?: boolean;
  balance_notify_threshold_type?: string;
  balance_notify_threshold?: number | null;
  total_recharged?: number;
}
export interface RelaySettings {
  balance_low_notify_enabled?: boolean;
  balance_low_notify_threshold?: number;
  payment_enabled?: boolean;
  payment_balance_disabled?: boolean;
  affiliate_enabled?: boolean;
}
export function lowBalance(profile?: RelayProfile, settings?: RelaySettings) {
  if (
    !profile ||
    !settings?.balance_low_notify_enabled ||
    !profile.balance_notify_enabled
  )
    return false;
  const threshold =
    profile.balance_notify_threshold ?? settings.balance_low_notify_threshold;
  if (threshold == null || threshold <= 0) return false;
  const minimum =
    profile.balance_notify_threshold_type === "percentage" &&
    (profile.total_recharged ?? 0) > 0
      ? ((profile.total_recharged ?? 0) * threshold) / 100
      : threshold;
  return profile.balance < minimum;
}
export function credits(value?: number, precision = 2) {
  return typeof value === "number" && Number.isFinite(value)
    ? value.toLocaleString(undefined, {
        minimumFractionDigits: 2,
        maximumFractionDigits: precision,
      })
    : "—";
}

// Keep the sidebar and account view on the same cached responses. No network
// requests for signed-out, offline, or legacy limited-scope sessions.
export function useRelaySummary(status?: CloudRelayStatus) {
  const copy = useCopy();
  const active = hasConsole(status) ? status : undefined;
  const profileQuery = useConsoleQuery<RelayProfile>(active, profilePath);
  const profile = profileQuery.data;
  const tickets = useConsoleQuery<{ unread_tickets: number }>(
    active,
    "/support/summary",
  ).data;
  const notices = useConsoleQuery<{ read_at?: string }[]>(
    active,
    "/announcements",
  ).data;
  const settingsQuery = useConsoleQuery<RelaySettings>(
    active,
    "/settings/public",
  );
  const settings = settingsQuery.data;
  if (!active) return;
  const unread =
    (tickets?.unread_tickets ?? 0) +
    (notices?.filter((item) => !item.read_at).length ?? 0);
  return {
    balance: profileQuery.isSuccess ? profile?.balance : undefined,
    canTopUp:
      settingsQuery.isSuccess &&
      settings?.payment_enabled === true &&
      !settings.payment_balance_disabled,
    trailing: profile ? `${credits(profile.balance)}✦` : undefined,
    trailingLabel: profile
      ? copy(
          `可用积分 ${credits(profile.balance)}`,
          `Available credits ${credits(profile.balance)}`,
        )
      : undefined,
    alert: lowBalance(profile, settings)
      ? copy("余额不足", "Low balance")
      : unread > 0
        ? copy(`${unread} 条未读消息`, `${unread} unread`)
        : undefined,
  };
}
