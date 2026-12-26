import { useState } from "react";
import {
  ArrowUpRight,
  Check,
  ChevronDown,
  CircleAlert,
  Cloud,
  CornerDownRight,
  Pin,
  LoaderCircle,
  Plus,
} from "lucide-react";
import { useCopy } from "@/lib/api/relayConsole";
import {
  LineMetrics,
  MetricToolbar,
  type PerformanceView,
} from "./LineMetrics";
import {
  rankRoutes,
  displayRate,
  displaySpeed,
  displayTtft,
} from "./performance";
import { ProviderIcon } from "../ProviderIcon";
import { APP_DISPLAY_NAME } from "../shell/AppGlyph";
import { RouteIcon } from "./RouteIcon";
import { RouteMenu } from "./RouteMenu";
import { useRouteMenu, type RouteMenuProps } from "./useRouteMenu";
import type { Group } from "./useRoutes";
import type { ConnectionsProps } from "./Connections";

type Props = RouteMenuProps &
  Pick<ConnectionsProps, "onLogin"> &
  PerformanceView;

const icons = { claude: "claude", codex: "openai", gemini: "gemini" };

function ProxyGroup(props: Props & { group: Group }) {
  const { group, routes, status, onAdvanced, performance, order } = props;
  const menus = useRouteMenu(group, props);
  const c = useCopy();
  const [collapsed, setCollapsed] = useState(false);
  const { app, current, mode, directName, lines, busy, locked } = group;
  const label = APP_DISPLAY_NAME[app];
  const ranked = rankRoutes(
    lines.map((line) => ({
      line,
      metrics: performance.lookup(app, line.id, line.key),
    })),
    order,
  );
  // Keep the pinned route in front and sort the remaining choices.
  const pinnedIndex = ranked.findIndex(({ line }) => line.id === menus.pinned);
  if (pinnedIndex > 0) ranked.unshift(...ranked.splice(pinnedIndex, 1));
  const selectedStats =
    collapsed && current
      ? ranked.find((row) => row.line === current)?.metrics
      : undefined;
  const direct = mode?.mode === "direct";
  const pending = routes.pending === app;
  const needsSetup = status?.account && !lines.some((line) => line.key);
  const selection = locked
    ? mode?.mode === "stack"
      ? c("聚合模式", "Stack mode")
      : c("需要确认", "Review required")
    : direct
      ? c("直连", "Direct")
      : (current?.title ?? c("线路不可用", "Route unavailable"));
  const missing = !direct && !current && !busy && !locked;
  const directLabel = c("直连", "Direct");
  const directDetail =
    directName || c("应用原有配置", "Original configuration");
  const icon = (
    <span aria-hidden="true" className="conn-app-icon">
      <ProviderIcon name="" icon={icons[app]} size={24} />
    </span>
  );
  if (!busy && direct && !locked && !lines.length && !needsSetup) {
    return (
      <section className="conn-group" aria-label={label}>
        <RouteMenu
          header
          label={label}
          disabled={routes.busy}
          actions={menus.emptyActions}
        >
          <h2 className="conn-group-head conn-static">
            {icon}
            <strong>{label}</strong>
            <span className="conn-selection">
              <span>{directDetail}</span>
            </span>
            <span className="conn-group-extra">{directLabel}</span>
          </h2>
        </RouteMenu>
      </section>
    );
  }

  return (
    <section
      className="conn-group"
      aria-label={label}
      aria-busy={busy || pending}
    >
      <RouteMenu
        header
        label={label}
        disabled={routes.busy || busy}
        actions={menus.headerActions(collapsed, () => setCollapsed(!collapsed))}
      >
        <h2>
          <button
            className="conn-group-head"
            aria-expanded={!collapsed}
            aria-keyshortcuts="Shift+F10"
            aria-controls={"routes-" + app}
            onClick={() => setCollapsed(!collapsed)}
          >
            {icon}
            <strong>{label}</strong>
            {!busy && (
              <span className="conn-selection" data-warning={missing || locked}>
                {missing || locked ? (
                  <CircleAlert size={14} />
                ) : (
                  <CornerDownRight size={14} />
                )}
                <span>{selection}</span>
              </span>
            )}
            <span className="conn-group-extra">
              {selectedStats && (
                <span className="conn-collapsed-metrics">
                  <span>{displaySpeed(selectedStats.tps)} TPS</span>
                  <span>{displayRate(selectedStats.availability)}</span>
                  <span>{displayTtft(selectedStats.ttft)}</span>
                </span>
              )}
              {pending || busy ? (
                <LoaderCircle className="animate-spin" size={17} />
              ) : (
                !locked && (
                  <span className="conn-count">
                    {lines.length + 1 + Number(!!needsSetup)}
                  </span>
                )
              )}
              <ChevronDown className="conn-fold" size={18} />
            </span>
          </button>
        </h2>
      </RouteMenu>
      <div id={"routes-" + app} hidden={collapsed}>
        {busy ? (
          <div className="conn-placeholder" role="status">
            {c("读取线路…", "Loading routes…")}
          </div>
        ) : locked ? (
          <button
            className="conn-link conn-group-manage"
            disabled={routes.busy}
            onClick={() => onAdvanced(undefined, app)}
          >
            {c("在高级模式中管理", "Manage in advanced mode")}
            <ArrowUpRight size={15} />
          </button>
        ) : (
          <div
            className="conn-lines"
            data-count={lines.length + 1 + Number(!!needsSetup)}
          >
            {ranked.map(({ line, metrics }) => {
              const active = current?.id === line.id;
              const metricId =
                "route-stats-" + app + "-" + encodeURIComponent(line.id);
              return (
                <RouteMenu
                  key={line.id}
                  label={label + " · " + line.title}
                  disabled={routes.busy}
                  actions={menus.lineActions(line, metrics)}
                >
                  <button
                    type="button"
                    className="conn-line"
                    aria-keyshortcuts="Shift+F10"
                    aria-pressed={active}
                    aria-label={label + " · " + line.title}
                    aria-describedby={metricId}
                    title={
                      (line.key ? "CloudRelay" : c("本地配置", "Local")) +
                      " · " +
                      line.title
                    }
                    disabled={routes.busy}
                    onClick={() =>
                      !active &&
                      void routes.apply([group], { kind: "line", line })
                    }
                  >
                    <span className="conn-line-title">
                      <RouteIcon line={line} />
                      <strong>{line.title}</strong>
                      {menus.pinned === line.id && (
                        <Pin
                          className="conn-pinned"
                          size={13}
                          aria-label={c("已置顶", "Pinned")}
                        />
                      )}
                      {!line.key && metrics.requests != null && (
                        <span className="conn-samples">
                          {metrics.requests.toLocaleString()} {c("次", "req")}
                        </span>
                      )}
                      {active && (
                        <span className="conn-tick">
                          <Check size={12} strokeWidth={3} />
                        </span>
                      )}
                    </span>
                    <LineMetrics
                      id={metricId}
                      metrics={metrics}
                      cloud={!!line.key}
                    />
                  </button>
                </RouteMenu>
              );
            })}
            {needsSetup && (
              <RouteMenu
                label={label + " · " + c("自动配置", "Auto setup")}
                disabled={routes.busy}
                actions={menus.setupActions}
              >
                <button
                  type="button"
                  className="conn-line"
                  disabled={routes.busy}
                  aria-keyshortcuts="Shift+F10"
                  aria-label={label + " · " + c("自动配置", "Auto setup")}
                  onClick={() => void routes.apply([group], { kind: "auto" })}
                >
                  <span className="conn-line-title">
                    <RouteIcon setup />
                    <strong>CloudRelay</strong>
                  </span>
                  <span className="conn-line-meta">
                    <Plus size={14} />
                    {c("自动配置", "Auto setup")}
                  </span>
                </button>
              </RouteMenu>
            )}
            <RouteMenu
              label={label + " · " + directLabel}
              disabled={routes.busy}
              actions={menus.directActions}
            >
              <button
                className="conn-line conn-direct"
                aria-keyshortcuts="Shift+F10"
                aria-pressed={direct}
                aria-label={label + " · " + directLabel}
                title={directDetail}
                disabled={routes.busy}
                onClick={() =>
                  !direct && void routes.apply([group], { kind: "direct" })
                }
              >
                <span className="conn-line-title">
                  <RouteIcon />
                  <strong>{directLabel}</strong>
                  {direct && (
                    <span className="conn-tick">
                      <Check size={12} strokeWidth={3} />
                    </span>
                  )}
                </span>
                <span className="conn-line-meta">
                  <CornerDownRight size={14} />
                  <span>{directDetail}</span>
                </span>
              </button>
            </RouteMenu>
          </div>
        )}
      </div>
    </section>
  );
}

export function ProxyGroups(props: Props) {
  const { routes, status, onLogin, onAdvanced } = props;
  const c = useCopy();
  const signedOut = !status?.account && status?.phase !== "checking";
  return (
    <>
      {signedOut && (
        <div className="conn-signin">
          <Cloud size={21} />
          <span>
            {c(
              "登录 CloudRelay，自动同步可用线路。",
              "Sign in to CloudRelay to sync available routes.",
            )}
          </span>
          <button
            className="conn-primary"
            disabled={routes.busy}
            onClick={onLogin}
          >
            {c("登录 / 注册", "Sign in / Register")}
          </button>
        </div>
      )}
      {status?.phase === "offline" && status.account && (
        <div className="conn-signin" role="status">
          <CircleAlert size={18} />
          <span>
            {c(
              "当前离线，正在显示上次同步的线路。",
              "Offline. Showing the last synced routes.",
            )}
          </span>
          <button
            className="conn-link"
            disabled={routes.busy}
            onClick={() => void routes.sync()}
          >
            {c("重新同步", "Retry sync")}
          </button>
        </div>
      )}
      {routes.groups.some(
        (group) => !group.locked && group.lines.length > 0,
      ) && <MetricToolbar {...props} />}
      <div className="conn-groups">
        {routes.groups.map((group) => (
          <ProxyGroup key={group.app} {...props} group={group} />
        ))}
        {!routes.groups.length && (
          <button className="conn-link" onClick={() => onAdvanced("apps")}>
            {c("选择要显示的应用", "Choose which apps to show")}
            <ArrowUpRight size={15} />
          </button>
        )}
      </div>
      {!!routes.groups.length && (
        <p className="conn-hint">
          {c(
            "代理仅作用于所选应用，使用时请保持 CR-Switch 运行。选择直连可恢复原有配置。",
            "Keep CR-Switch running while using a proxy. Select Direct to restore the app’s previous configuration.",
          )}
        </p>
      )}
    </>
  );
}
