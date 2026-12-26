import { useMemo } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { useConsoleQuery, type RelaySettings } from "@/lib/api/relayConsole";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";
import { metricLookup, type LocalMetrics, type Snapshot } from "./performance";

export const routeMetricsKey = ["usage", "route-metrics", "24h"] as const;

export function usePerformance(
  status: CloudRelayStatus | undefined,
  enabled: boolean,
) {
  const account = status?.account;
  const active =
    enabled &&
    account &&
    status.phase === "signedIn" &&
    (status.canUseConsole || status.canChangeGroup) &&
    status.keys.length
      ? { ...status, account }
      : undefined;
  const settings = useConsoleQuery<
    RelaySettings & {
      channel_monitor_enabled?: boolean;
      channel_monitor_mode?: string;
    }
  >(active, "/settings/public");
  const monitored =
    !!active &&
    !settings.isPending &&
    settings.data?.channel_monitor_enabled !== false;
  const full = monitored && !!active?.canReadGroupStatus;
  const detail = useConsoleQuery<Snapshot>(
    active,
    "/channel-monitors/group-status",
    { range: "24h" },
    full,
  );
  // V2 reports health in its compact snapshot. Desktop OAuth also has
  // a narrower grant than the account API. Never request a broader scope.
  const compact =
    monitored &&
    (!full ||
      settings.data?.channel_monitor_mode === "v2" ||
      detail.isError ||
      (detail.isSuccess &&
        (!detail.data?.groups?.length || detail.data.range !== "24h")));
  const availability = useConsoleQuery<Snapshot>(
    active,
    "/channel-monitors/group-availability",
    undefined,
    compact,
  );
  const local = useQuery({
    queryKey: routeMetricsKey,
    queryFn: () => invoke<LocalMetrics[]>("get_route_metrics"),
    enabled,
    retry: false,
    staleTime: 30_000,
    refetchInterval: 60_000,
  });

  const detailed = full && !detail.isError ? detail.data : undefined;
  const summary =
    compact && !availability.isError ? availability.data : undefined;
  const device = !local.isError ? local.data : undefined;
  const lookup = useMemo(
    () => metricLookup(detailed, summary, device),
    [detailed, summary, device],
  );
  return {
    lookup,
    through: summary?.data_through ?? detailed?.data_through,
    cloudFailed: compact && availability.isError && !detailed,
    localFailed: local.isError,
  };
}
export type PerformanceData = ReturnType<typeof usePerformance>;
