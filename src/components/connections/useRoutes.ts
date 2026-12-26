import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useCloudRelayExpiry } from "@/hooks/useCloudRelayExpiry";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";
import { providersApi } from "@/lib/api/providers";
import { consoleKey, hasConsole, useCopy } from "@/lib/api/relayConsole";
import { useProvidersQuery } from "@/lib/query/queries";
import { proxyKeys, useAppMode } from "@/lib/query/proxy";
import { isOfficialAccount } from "@/utils/providerCapabilities";
import { toast } from "@/lib/toast";
import { routeMetricsKey } from "./usePerformance";
import { APP_DISPLAY_NAME } from "../shell/AppGlyph";
import type { ConnectionsProps } from "./Connections";
import {
  availableLines,
  changeRoute,
  managedElsewhere,
  preferredLine,
  type Choice,
  type Client,
} from "./routes";

function useGroup(
  app: Client,
  status: CloudRelayStatus | undefined,
  now: number,
) {
  const { data: mode, isError } = useAppMode(app);
  const providers = useProvidersQuery(app);
  const rows = providers.data?.providers ?? {};
  const lines = availableLines(app, status, rows, now).filter(
    ({ id, key }) =>
      // A fresh official account already appears under Direct. Preserve any
      // explicitly saved official route when returning from advanced mode.
      key ||
      id !== mode?.directProviderId ||
      id === mode?.routeProviderId ||
      !isOfficialAccount(app, rows[id]),
  );
  return {
    app,
    mode,
    lines,
    providerFor: (id: string) => rows[id],
    directName: mode?.directProviderId
      ? rows[mode.directProviderId]?.name
      : undefined,
    current:
      mode?.mode === "route"
        ? lines.find((line) => line.id === mode.routeProviderId)
        : undefined,
    busy: providers.isPending || (!mode && !isError),
    locked: isError || !mode || managedElsewhere(mode),
  };
}
export type Group = ReturnType<typeof useGroup>;

function explain(error: unknown, c: ReturnType<typeof useCopy>) {
  switch (error instanceof Error ? error.message : error) {
    case "configurationChanged":
      return c("线路已变化，请重新选择。", "Routes changed. Select again.");
    case "modePending":
      return c(
        "请在高级模式中确认当前配置。",
        "Check the configuration in advanced mode.",
      );
    case "noAvailableGroup":
    case "permissionDenied":
      return c(
        "账户暂无可用线路，请同步线路后重试。",
        "No routes available. Sync routes and try again.",
      );
    case "credentialStoreUnavailable":
      return c(
        "请解锁系统凭据存储后重新登录。",
        "Unlock the credential store and sign in again.",
      );
    case "rateLimited":
      return c(
        "操作过于频繁，请稍后再试。",
        "Too many requests. Try again later.",
      );
    case "sessionExpired":
    case "staleSession":
    case "refreshUncertain":
      return c(
        "账户已变化，请重新登录。",
        "Your session changed. Please sign in again.",
      );
    case "network":
    case "syncFailed":
      return c(
        "同步失败，请检查网络后重试。",
        "Sync failed. Check your connection and retry.",
      );
    default:
      return c(
        "切换失败，请刷新或在高级模式中检查线路。",
        "Switch failed. Refresh or check the route in advanced mode.",
      );
  }
}

export function useRoutes(props: ConnectionsProps) {
  const { status, onLogin, visibleApps, refreshStatus, synchronize } = props;
  const c = useCopy();
  const client = useQueryClient();
  const now = useCloudRelayExpiry(status?.keys ?? []);
  const groups = [
    useGroup("claude", status, now),
    useGroup("codex", status, now),
    useGroup("gemini", status, now),
  ].filter(({ app }) => visibleApps[app]);
  const available = groups.filter((g) => !g.locked && !g.busy);
  const accountId = status?.account?.id;
  const [pending, setPending] = useState<Client | "sync" | "all">();
  const [issue, setIssue] = useState<string>();
  const running = useRef(false);
  const current = useRef(accountId);
  current.current = accountId;
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  useEffect(() => setIssue(undefined), [accountId]);
  const isCurrent = () => mounted.current && current.current === accountId;
  const busy = !!pending || !!status?.syncing;
  const ready = !groups.some((g) => g.busy);
  const allManaged = available.length > 0 && available.length === groups.length;
  const allDirect =
    allManaged && available.every((g) => g.mode?.mode === "direct");
  const allRouted = allManaged && available.every((g) => g.current);

  async function execute(
    action: "all" | "sync" | Client,
    task: () => Promise<void>,
  ) {
    if (running.current || status?.syncing) return;
    running.current = true;
    setPending(action);
    setIssue(undefined);
    try {
      await task();
    } catch (error) {
      if (isCurrent()) setIssue(explain(error, c));
    } finally {
      await Promise.allSettled([
        refreshStatus(),
        ...groups.map(({ app }) =>
          client.invalidateQueries({ queryKey: ["providers", app] }),
        ),
        client.invalidateQueries({ queryKey: proxyKeys.status }),
        client.invalidateQueries({ queryKey: proxyKeys.takeoverStatus }),
      ]);
      running.current = false;
      if (mounted.current) setPending(undefined);
    }
  }
  async function sync() {
    await execute("sync", async () => {
      void client.invalidateQueries({ queryKey: routeMetricsKey });
      if (accountId) {
        const next = await synchronize();
        if (next.phase !== "signedIn" || next.error)
          throw new Error(next.error || "syncFailed");
        if (hasConsole(next))
          await client.invalidateQueries({ queryKey: consoleKey(next) });
      }
      if (isCurrent())
        toast.success(
          accountId
            ? c("线路已同步", "Routes synced")
            : c("线路已刷新", "Routes refreshed"),
        );
    });
  }

  async function apply(targets: Group[], choice: Choice, bulk = false) {
    if (!targets.length || busy || running.current) return;
    if (
      choice.kind === "auto" &&
      !accountId &&
      targets.some(
        (group) => !group.mode || !preferredLine(group.lines, group.mode),
      )
    ) {
      onLogin();
      return;
    }
    await execute(bulk ? "all" : targets[0].app, async () => {
      const failures: string[] = [];
      const restart: string[] = [];
      let completed = 0;
      // Provisioning can advance the session generation. Re-read it for each
      // app in turn, keep successes and report any failures individually.
      for (const group of targets) {
        if (!isCurrent()) break;
        const { app, mode } = group;
        if (group.locked || group.busy || !mode) continue;
        const preferred = preferredLine(group.lines, mode);
        const target: Choice =
          choice.kind === "auto" && preferred && (bulk || preferred.key)
            ? { kind: "line", line: preferred }
            : choice;
        try {
          const changed = await changeRoute({
            app,
            expected: mode,
            choice: target,
            accountId,
            isCurrent,
          });
          if (changed && app !== "claude") restart.push(APP_DISPLAY_NAME[app]);
          completed++;
        } catch (error) {
          failures.push(APP_DISPLAY_NAME[app] + " · " + explain(error, c));
        }
      }
      void providersApi.updateTrayMenu().catch(() => {});
      if (!isCurrent()) return;
      if (failures.length) setIssue(failures.join("\n"));
      if (completed) {
        const name = bulk
          ? c(completed + " 个应用", completed + " apps")
          : APP_DISPLAY_NAME[targets[0].app];
        const action =
          choice.kind === "direct"
            ? c("已切回直连", "Direct connection restored")
            : choice.kind === "line"
              ? choice.line.title
              : c("已开启代理", "Proxy enabled");
        toast.success(
          name + " · " + action,
          restart.length
            ? {
                description:
                  c("如果已打开，请重新打开 ", "Reopen if already running · ") +
                  restart.join(", "),
              }
            : undefined,
        );
      }
    });
  }
  function setAll(direct: boolean) {
    const targets = available.filter((g) =>
      direct ? g.mode?.mode !== "direct" : !g.current,
    );
    return apply(targets, { kind: direct ? "direct" : "auto" }, true);
  }
  return {
    groups,
    apply,
    setAll,
    sync,
    pending,
    busy,
    issue,
    dismiss: () => setIssue(undefined),
    allDirect,
    allRouted,
    bulkDisabled: busy || !ready || !available.length,
  };
}
export type RouteControls = ReturnType<typeof useRoutes>;
