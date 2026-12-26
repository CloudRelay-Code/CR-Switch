import { lazy, Suspense, useContext, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  ArrowUpRight,
  ArrowRightToLine,
  Network,
  ChartNoAxesColumn,
  ChevronRight,
  CircleAlert,
  LoaderCircle,
  RefreshCw,
  Settings,
  SlidersHorizontal,
  UserRound,
  Wifi,
  X,
} from "lucide-react";
import { WindowControlsContext } from "@/components/shell/AppPageHeader";
import { useUsageTrends } from "@/lib/query/usage";
import type { AppId } from "@/lib/api/types";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";
import {
  hasConsole,
  useConsoleQuery,
  useCopy,
  type RelaySettings,
} from "@/lib/api/relayConsole";
import { DRAG_REGION_ATTR, DRAG_REGION_STYLE } from "@/lib/platform";
import type { Provider, VisibleApps } from "@/types";
import type { Client } from "./routes";
import crsLogo from "@/assets/icons/cloudrelay-logo.png";
import { useRoutes } from "./useRoutes";
import { ProxyGroups } from "./ProxyGroups";
import { usePerformance } from "./usePerformance";
import type { MetricOrder } from "./performance";
import "./connections.css";

const Billing = lazy(() => import("./Billing"));
const Preferences = lazy(() => import("./Preferences"));

export type UsageTarget =
  | { kind: "cloud"; accountId: string; keyId: string }
  | { kind: "local"; app: Client; providerName: string };

export interface ConnectionsProps {
  onConfigure: (app: Client, provider?: Provider) => void;
  status?: CloudRelayStatus;
  visibleApps: VisibleApps;
  onLogin: () => void;
  onLogout: () => Promise<void>;
  synchronize: () => Promise<CloudRelayStatus>;
  refreshStatus: () => Promise<unknown>;
  onAdvanced: (
    page?: "apps" | "cloudrelay" | "settings" | "usage" | "sessions",
    app?: AppId,
  ) => void;
}

type Page = "proxy" | "billing" | "settings";

function Today({ open }: { open: () => void }) {
  const c = useCopy();
  const { data } = useUsageTrends({ preset: "today" });
  if (!data?.length) return null;
  const input = data.map((point) => point.totalInputTokens);
  const output = data.map((point) => point.totalOutputTokens);
  const max = Math.max(...input, ...output, 1);
  const values = (points: number[]) =>
    points
      .map((v, i) =>
        [(i * 180) / Math.max(points.length - 1, 1), 47 - (v / max) * 43].join(
          ",",
        ),
      )
      .join(" ");
  const sum = (points: number[]) =>
    new Intl.NumberFormat("en", {
      notation: "compact",
      maximumFractionDigits: 1,
    }).format(points.reduce((a, b) => a + b, 0));
  return (
    <button className="conn-activity" onClick={open}>
      <span className="conn-activity-title">
        {c("本机今日用量", "Local usage today")}
        <ChevronRight size={14} />
      </span>
      {input.length > 1 && (
        <svg viewBox="0 0 180 50" preserveAspectRatio="none" aria-hidden="true">
          <path
            d="M0 6H180 M0 26H180 M0 46H180"
            stroke="var(--hairline)"
            fill="none"
          />
          <polyline points={values(input)} stroke="var(--input-line)" />
          <polyline points={values(output)} stroke="var(--output-line)" />
        </svg>
      )}
      <span>
        <ArrowUp size={15} color="var(--input-line)" />
        {c("输入", "Input")}
        <strong>{sum(input)}</strong> Tokens
      </span>
      <span>
        <ArrowDown size={15} color="var(--output-line)" />
        {c("输出", "Output")}
        <strong>{sum(output)}</strong> Tokens
      </span>
    </button>
  );
}

export default function Connections(props: ConnectionsProps) {
  const { status, onLogin, onAdvanced } = props;
  const c = useCopy();
  const [page, setPage] = useState<Page>("proxy");
  const [wallet, setWallet] = useState(false);
  const [billingVisit, setBillingVisit] = useState(0);
  const [usageTarget, setUsageTarget] = useState<UsageTarget>();
  const controls = useContext(WindowControlsContext);
  const drag = controls ? { "data-tauri-drag-region": true } : DRAG_REGION_ATTR;
  const identity = status?.account;
  const active = hasConsole(status) ? status : undefined;
  const settings = useConsoleQuery<RelaySettings>(active, "/settings/public");
  const canPay =
    !!settings.data?.payment_enabled && !settings.data.payment_balance_disabled;
  const routes = useRoutes(props);
  const [order, setOrder] = useState<MetricOrder>("default");
  const performance = usePerformance(
    status,
    page === "proxy" && routes.groups.some((group) => group.lines.length > 0),
  );
  const refreshLabel = identity
    ? c("同步线路", "Sync routes")
    : c("刷新线路", "Refresh routes");
  const sections = [
    ["proxy", Wifi, c("代理", "Proxy")],
    ["billing", ChartNoAxesColumn, c("用量与账单", "Usage & billing")],
    ["settings", Settings, c("设置", "Settings")],
  ] as const;
  const title =
    page === "proxy"
      ? c("代理组", "Proxy groups")
      : sections.find(([id]) => id === page)?.[2];

  function navigate(next: Page, pay = false, target?: UsageTarget) {
    setUsageTarget(target);
    if (next === "billing") setBillingVisit((value) => value + 1);
    setWallet(pay);
    setPage(next);
  }
  return (
    <div className="connections">
      <aside className="conn-side">
        <div className="conn-brand" {...drag} style={DRAG_REGION_STYLE}>
          <img src={crsLogo} alt="" />
          <span>CR-Switch</span>
        </div>
        <nav aria-label={c("主导航", "Main navigation")}>
          {sections.map(([id, Icon, label]) => (
            <button
              type="button"
              key={id}
              onClick={() => navigate(id)}
              aria-label={label}
              title={label}
              aria-current={page === id ? "page" : undefined}
            >
              <Icon size={20} strokeWidth={1.85} />
              <span>{label}</span>
            </button>
          ))}
        </nav>
        <div className="conn-side-bottom">
          <Today open={() => navigate("billing")} />
          <button
            className="conn-advanced"
            disabled={routes.busy}
            onClick={() => onAdvanced()}
            aria-label={c("高级模式", "Advanced mode")}
            title={c("高级模式", "Advanced mode")}
          >
            <SlidersHorizontal size={17} />
            <span>{c("高级模式", "Advanced mode")}</span>
            <ArrowUpRight size={15} />
          </button>
          <button
            className="conn-user"
            onClick={() => (identity ? navigate("settings") : onLogin())}
            title={identity?.email}
            aria-label={
              identity?.email ?? c("登录或注册", "Sign in or register")
            }
          >
            <span className="conn-avatar">
              {identity?.email.slice(0, 1).toUpperCase() || (
                <UserRound size={17} />
              )}
            </span>
            <span>
              {identity?.email.split("@")[0] || c("未登录", "Signed out")}
            </span>
            <ChevronRight size={15} />
          </button>
        </div>
      </aside>
      <div className="conn-body">
        <header className="conn-top" {...drag} style={DRAG_REGION_STYLE}>
          <h1>{title}</h1>
          {page === "proxy" &&
            routes.groups.length > 0 &&
            (identity ||
              routes.groups.some(
                (g) => g.lines.length || g.mode?.mode === "route",
              )) && (
              <>
                {routes.pending === "all" && (
                  <LoaderCircle
                    className="animate-spin"
                    size={17}
                    role="status"
                  />
                )}
                <div
                  className="conn-modes"
                  role="group"
                  aria-label={c("批量切换", "Switch all")}
                >
                  <button
                    disabled={routes.bulkDisabled}
                    aria-pressed={routes.allRouted}
                    onClick={() => void routes.setAll(false)}
                  >
                    <Network size={15} aria-hidden="true" />
                    {c("全部代理", "Proxy all")}
                  </button>
                  <button
                    disabled={routes.bulkDisabled}
                    aria-pressed={routes.allDirect}
                    onClick={() => void routes.setAll(true)}
                  >
                    <ArrowRightToLine size={15} aria-hidden="true" />
                    {c("全部直连", "Direct all")}
                  </button>
                </div>
              </>
            )}
          {page === "proxy" && (
            <button
              className="conn-icon"
              disabled={routes.busy}
              aria-label={refreshLabel}
              title={refreshLabel}
              onClick={() => void routes.sync()}
            >
              <RefreshCw
                className={
                  routes.pending === "sync" || status?.syncing
                    ? "animate-spin"
                    : ""
                }
                size={18}
              />
            </button>
          )}
          {page === "billing" &&
            canPay &&
            !wallet &&
            usageTarget?.kind !== "local" && (
              <button
                className="conn-primary"
                onClick={() => navigate("billing", true)}
              >
                {c("充值", "Top up")}
              </button>
            )}
          {controls && <div className="conn-window">{controls}</div>}
        </header>
        <main className="conn-scroll" key={page} id="main-content">
          <div className="conn-content">
            {routes.issue && (
              <div role="alert" className="conn-alert">
                <CircleAlert size={17} />
                <span>{routes.issue}</span>
                <button
                  aria-label={c("关闭", "Dismiss")}
                  onClick={routes.dismiss}
                >
                  <X size={16} />
                </button>
              </div>
            )}
            <Suspense
              fallback={<LoaderCircle className="animate-spin" role="status" />}
            >
              {page === "proxy" && (
                <ProxyGroups
                  {...props}
                  onUsage={(target) => navigate("billing", false, target)}
                  performance={performance}
                  order={order}
                  setOrder={setOrder}
                  routes={routes}
                />
              )}
              {page === "billing" && (
                <Billing
                  key={billingVisit + "/" + (identity?.id ?? "")}
                  onReturnToRoutes={() => navigate("proxy")}
                  initialUsage={
                    usageTarget?.kind === "cloud" &&
                    usageTarget.accountId !== identity?.id
                      ? undefined
                      : usageTarget
                  }
                  status={active}
                  onLogin={onLogin}
                  signedIn={!!identity}
                  onAdvanced={onAdvanced}
                  wallet={wallet}
                  onWallet={setWallet}
                  canPay={canPay}
                />
              )}
              {page === "settings" && (
                <Preferences {...props} switching={routes.busy} />
              )}
            </Suspense>
          </div>
        </main>
      </div>
    </div>
  );
}
