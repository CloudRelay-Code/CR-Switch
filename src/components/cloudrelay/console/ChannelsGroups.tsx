import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { Button } from "@/components/ui/button";
import {
  type ConsoleProps,
  useConsoleQuery,
  useCopy,
} from "@/lib/api/relayConsole";
import { cn } from "@/lib/utils";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";

export interface RelayGroup {
  id: number;
  name: string;
  platform: string;
  description?: string | null;
  status?: string;
  claude_code_only?: boolean;
  fallback_group_id?: number | null;
  allow_messages_dispatch?: boolean;
  subscription_type?: string;
  rate_multiplier: number;
  peak_rate_enabled?: boolean;
  peak_start?: string;
  peak_end?: string;
  peak_rate_multiplier?: number;
}

interface Availability {
  group_id: number;
  platform: string;
  success_rate: number | null;
  ttft_p50_ms: number | null;
  bars?: string[];
}

interface Settings {
  server_utc_offset?: string;
  channel_monitor_enabled?: boolean;
  available_channels_enabled?: boolean;
}

type Rates = Record<string, number> | null;

function minutes(value?: string) {
  const parts = /^(\d{1,2}):([0-5]\d)$/.exec(value ?? "");
  return parts && Number(parts[1]) < 24
    ? Number(parts[1]) * 60 + Number(parts[2])
    : null;
}

// The billing clock is the site's, even when this computer is in another zone.
export function groupRate(
  group: RelayGroup,
  rates: Rates | undefined,
  offset: string | undefined,
  now: number,
) {
  const user = rates?.[group.id];
  const base = user ?? group.rate_multiplier;
  const start = minutes(group.peak_start);
  const end = minutes(group.peak_end);
  const factor = group.peak_rate_multiplier;
  const hasPeak =
    group.peak_rate_enabled &&
    group.subscription_type !== "standard" &&
    start != null &&
    end != null &&
    start < end &&
    factor != null &&
    factor >= 0;
  const shift =
    offset && /^[+-]/.test(offset) ? minutes(offset.slice(1)) : null;
  const local =
    shift == null
      ? null
      : (Math.floor(now / 60000) +
          (offset?.startsWith("-") ? -shift : shift) +
          1440) %
        1440;
  const peak = hasPeak
    ? {
        rate: base * factor,
        window: `${group.peak_start}–${group.peak_end}${shift == null ? "" : ` UTC${offset}`}`,
        active: local != null && local >= start && local < end,
      }
    : null;
  return { user, base, peak, current: peak?.active ? peak.rate : base };
}

export const formatRate = (rate: number) =>
  Number(rate.toPrecision(10)).toString();

export function useGroupRates(status: ConsoleProps["status"]) {
  const rates = useConsoleQuery<Rates>(status, "/groups/rates");
  const settings = useConsoleQuery<Settings>(status, "/settings/public");
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = window.setTimeout(
      () => setNow(Date.now()),
      60000 - (Date.now() % 60000),
    );
    return () => window.clearTimeout(timer);
  }, [now]);
  return {
    rates,
    settings,
    rateFor: (group: RelayGroup) =>
      groupRate(group, rates.data, settings.data?.server_utc_offset, now),
  };
}

export interface GroupInfo {
  group: RelayGroup;
  rate: ReturnType<typeof groupRate>;
  health?: Availability;
}

function useGroupAvailability(status: ConsoleProps["status"]) {
  const settings = useConsoleQuery<Settings>(status, "/settings/public");
  const monitored = settings.data?.channel_monitor_enabled !== false;
  const availability = useConsoleQuery<{
    groups: Availability[];
    data_through?: string | null;
  }>(
    status,
    "/channel-monitors/group-availability",
    undefined,
    monitored && !settings.isPending,
  );
  // Composite groups can report the same ID for several vendors.
  const byPlatform = useMemo(
    () =>
      new Map<string, Availability>(
        (monitored ? availability.data?.groups : [])?.map(
          (item) => [`${item.platform}:${item.group_id}`, item] as const,
        ),
      ),
    [monitored, availability.data],
  );
  return { monitored, availability, byPlatform };
}

const MeterContext = createContext<ReturnType<
  typeof useGroupAvailability
> | null>(null);
function Monitor({
  status,
  children,
}: {
  status: ConsoleProps["status"];
  children: ReactNode;
}) {
  const snapshot = useGroupAvailability(status);
  return (
    <MeterContext.Provider value={snapshot}>
      <AvailabilityNotice />
      {children}
    </MeterContext.Provider>
  );
}

function AvailabilityNotice() {
  const snapshot = useContext(MeterContext);
  const c = useCopy();
  if (!snapshot?.monitored || !snapshot.availability.isError) return null;
  const { availability } = snapshot;
  const error: unknown = availability.error;
  const failure = error instanceof Error ? error.message : error;
  const message = availability.data
    ? c(
        "可用度更新失败，显示上次结果。",
        "Showing the last available uptime data.",
      )
    : failure === "groupAvailabilityUnavailable"
      ? c(
          "浏览器登录暂时无法查看分组可用度。",
          "Group uptime isn't available for browser sign-in on this site yet.",
        )
      : failure === "permissionDenied"
        ? c(
            "当前账号没有查看分组可用度的权限。",
            "This account can't view group uptime.",
          )
        : c("暂时无法获取分组可用度。", "Could not load group uptime.");
  return (
    <div
      role="status"
      className="flex flex-wrap items-center gap-x-2 px-2 py-1 text-caption text-fg-2"
    >
      {message}
      <button
        type="button"
        disabled={availability.isFetching}
        onClick={() => void availability.refetch()}
        className="rounded-control text-action-text hover:underline focus-visible:outline-ring disabled:opacity-60"
      >
        {availability.isFetching
          ? c("重试中…", "Retrying…")
          : c("重试", "Retry")}
      </button>
    </div>
  );
}

export function GroupMeterHeading() {
  const snapshot = useContext(MeterContext);
  const c = useCopy();
  return snapshot?.monitored ? (
    <span className="w-[72px] shrink-0 text-center">
      {c("可用度", "Uptime")}
    </span>
  ) : null;
}

export function GroupAvailabilityScope({
  status,
  children,
}: {
  status?: CloudRelayStatus;
  children: ReactNode;
}) {
  if (
    !status?.account ||
    status.phase !== "signedIn" ||
    !(status.canUseConsole || status.canChangeGroup)
  )
    return <>{children}</>;
  return (
    <Monitor status={{ ...status, account: status.account }}>
      {children}
    </Monitor>
  );
}

export function useGroupDirectory(status: ConsoleProps["status"]) {
  const groups = useConsoleQuery<RelayGroup[]>(status, "/groups/available");
  const { rates, rateFor } = useGroupRates(status);
  const { monitored, availability, byPlatform } = useGroupAvailability(status);
  const infoFor = (group: RelayGroup): GroupInfo => ({
    group,
    rate: rateFor(group),
    health: byPlatform.get(`${group.platform}:${group.id}`),
  });
  const entries = (groups.data ?? [])
    .filter((group) => group.status !== "inactive")
    .map(infoFor);
  return { groups, rates, availability, monitored, entries, infoFor };
}

export type GroupOrder = "default" | "stable" | "speed" | "price";

export function orderedGroups<T extends GroupInfo>(
  items: T[],
  order: GroupOrder,
) {
  if (order === "default") return items;
  const metric = (item: GroupInfo) => {
    if (order === "price") return item.rate.current;
    if (order === "speed") return item.health?.ttft_p50_ms ?? Infinity;
    const success = item.health?.success_rate;
    return success == null ? Infinity : -success;
  };
  return [...items].sort((a, b) => metric(a) - metric(b));
}

export function GroupSort({
  value,
  onChange,
  disabled,
}: {
  value: GroupOrder;
  onChange: (value: GroupOrder) => void;
  disabled?: boolean;
}) {
  const c = useCopy();
  const options = [
    ["default", c("默认", "Default")],
    ["stable", c("稳定", "Uptime")],
    ["speed", c("速度", "Speed")],
    ["price", c("价格", "Price")],
  ] as const;
  return (
    <div
      role="group"
      aria-label={c("分组排序", "Sort groups")}
      className="flex flex-wrap gap-1"
    >
      {options.map(([order, label]) => (
        <Button
          type="button"
          key={order}
          size="compact"
          variant="ghost"
          disabled={disabled}
          aria-pressed={value === order}
          onClick={() => onChange(order)}
          className="px-2 aria-pressed:bg-action-soft aria-pressed:text-action-text"
        >
          {label}
        </Button>
      ))}
    </div>
  );
}

export function RateDetails({
  rate,
  compact = false,
}: {
  rate: GroupInfo["rate"];
  compact?: boolean;
}) {
  const c = useCopy();
  if (compact && rate.user == null && !rate.peak) return null;
  return (
    <span className="flex flex-wrap items-baseline gap-x-3 text-caption tabular-nums text-fg-2">
      <span>
        {rate.user == null ? c("分组", "Group") : c("专属", "Personal")}{" "}
        {formatRate(rate.base)}×
      </span>
      {rate.peak && (
        <span
          className={rate.peak.active ? "font-medium text-warning-text" : ""}
        >
          {rate.peak.active ? c("当前高峰", "Peak now") : c("高峰", "Peak")}{" "}
          {formatRate(rate.peak.rate)}× · {rate.peak.window}
        </span>
      )}
    </span>
  );
}

const tones: Record<string, string> = {
  ok: "bg-emerald-500 dark:bg-emerald-400",
  healthy: "bg-emerald-500 dark:bg-emerald-400",
  minor: "bg-amber-500",
  warning: "bg-amber-500",
  major: "bg-orange-500",
  down: "bg-rose-500",
  critical: "bg-rose-500",
};

function successRate(health?: Availability) {
  return health?.success_rate == null
    ? "—"
    : `${(health.success_rate * 100).toFixed(1)}%`;
}

function HistoryBars({ health }: { health?: Availability }) {
  const bars = health?.bars?.length
    ? health.bars
    : Array<string>(24).fill("unknown");
  return (
    <span
      aria-hidden="true"
      className="flex h-2 w-full gap-px"
      data-group-history="24h"
    >
      {bars.map((state, index) => (
        <span
          key={index}
          className={cn("min-w-0 flex-1", tones[state] ?? "bg-border-strong")}
        />
      ))}
    </span>
  );
}

export function GroupMeter({
  groupId,
  platform,
  health,
}: {
  groupId?: string | null;
  platform?: string | null;
  health?: Availability;
}) {
  const snapshot = useContext(MeterContext);
  const c = useCopy();
  if (!groupId || !platform || snapshot?.monitored === false) return null;
  const observed = health ?? snapshot?.byPlatform.get(`${platform}:${groupId}`);
  const rate = successRate(observed);
  const label =
    observed?.success_rate != null
      ? c(`近 24 小时可用性 ${rate}`, `24h uptime ${rate}`)
      : snapshot?.availability.isPending
        ? c("正在加载近 24 小时可用性", "Loading 24h uptime")
        : snapshot?.availability.isError
          ? c("近 24 小时可用性加载失败", "24h uptime unavailable")
          : c(
              "近 24 小时暂无监测数据",
              "No monitoring data in the past 24 hours",
            );
  const latency = observed?.ttft_p50_ms;
  const hint =
    latency == null
      ? label
      : `${label} · ${c("首字 P50", "TTFT P50")} ${latency} ms`;
  return (
    <span
      className="inline-flex w-[72px] shrink-0 flex-col gap-1 text-caption tabular-nums text-fg-2"
      title={hint}
      role="img"
      aria-label={hint}
    >
      <span className="flex items-baseline justify-between gap-1 leading-none">
        <span>24h</span>
        <strong className="font-medium text-fg-1">{rate}</strong>
      </span>
      <HistoryBars health={observed} />
    </span>
  );
}

export function GroupHealth({ health }: { health?: Availability }) {
  const c = useCopy();
  return (
    <span className="flex flex-wrap items-center gap-x-3 gap-y-1 text-caption tabular-nums text-fg-2">
      <span className="w-24">
        <HistoryBars health={health} />
      </span>
      <span>
        {c("近 24 小时可用性", "24h uptime")} {successRate(health)}
      </span>
      <span>
        {c("首字 P50", "TTFT P50")}{" "}
        {health?.ttft_p50_ms == null ? "—" : `${health.ttft_p50_ms} ms`}
      </span>
    </span>
  );
}
