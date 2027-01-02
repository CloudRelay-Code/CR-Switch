import { lazy, type ReactNode, Suspense, useContext, useEffect, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  ArrowUpRight,
  ArrowRightToLine,
  BookOpen,
  Network,
  ChartNoAxesColumn,
  ChevronRight,
  CircleAlert,
  ExternalLink,
  Headset,
  LoaderCircle,
  RefreshCw,
  Settings,
  Smartphone,
  SlidersHorizontal,
  UserRound,
  UserRoundPlus,
  Wallet,
  Wifi,
  X,
} from "lucide-react";
import { WindowControlsContext } from "@/components/shell/AppPageHeader";
import { useUsageTrends } from "@/lib/query/usage";
import type { AppId } from "@/lib/api/types";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";
import { settingsApi } from "@/lib/api/settings";
import { USER_GUIDE_URL } from "@/lib/crSwitch";
import {
  credits,
  hasConsole,
  useConsoleQuery,
  useCopy,
  type RelayProfile,
  type RelaySettings,
} from "@/lib/api/relayConsole";
import { toast } from "@/lib/toast";
import { DRAG_REGION_ATTR, DRAG_REGION_STYLE } from "@/lib/platform";
import type { Provider, VisibleApps } from "@/types";
import type { Client } from "./routes";
import crsLogo from "@/assets/icons/cloudrelay-logo.png";
import { useRoutes } from "./useRoutes";
import { ProxyGroups } from "./ProxyGroups";
import { usePerformance } from "./usePerformance";
import type { MetricOrder } from "./performance";
import type { BillingPage } from "./Billing";
import "./connections.css";

const Billing = lazy(() => import("./Billing"));
const Documentation = lazy(() => import("./Documentation"));
const PhoneControl = lazy(() => import("./PhoneControl"));
const Preferences = lazy(() => import("./Preferences"));

export type UsageTarget =
  | { kind: "cloud"; accountId: string; keyId: string }
  | { kind: "local"; app: Client; providerName: string };

export interface ConnectionsProps {
  databaseNotice?: ReactNode;
  onWalletVisibilityChange?: (visible: boolean) => void;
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

type Page = "proxy" | BillingPage | "phone" | "settings" | "docs";

function HelpLinks({
  page,
  navigate,
}: {
  page: Page;
  navigate: (page: "docs" | "support") => void;
}) {
  const c = useCopy();
  const docs = c("文档", "Docs");
  const support = c("客服", "Support");
  return (
    <div className="conn-help">
      <button
        type="button"
        onClick={() => navigate("docs")}
        aria-label={docs}
        aria-current={page === "docs" ? "page" : undefined}
        title={docs}
      >
        <BookOpen size={18} strokeWidth={1.8} aria-hidden="true" />
        <span>{docs}</span>
      </button>
      <button
        type="button"
        onClick={() => navigate("support")}
        aria-label={support}
        aria-current={page === "support" ? "page" : undefined}
        title={c("客服工单", "Support tickets")}
      >
        <Headset size={18} strokeWidth={1.8} aria-hidden="true" />
        <span>{support}</span>
      </button>
    </div>
  );
}

function OpenWebGuide() {
  const c = useCopy();
  const label = c("在浏览器打开", "Open in browser");
  async function open() {
    try {
      await settingsApi.openExternal(USER_GUIDE_URL);
    } catch {
      toast.error(
        c(
          "无法打开在线文档，请重试。",
          "Could not open the online guide. Try again.",
        ),
      );
    }
  }
  return (
    <button
      type="button"
      className="conn-link conn-web-guide"
      onClick={open}
      aria-label={label}
      title={label}
    >
      <ExternalLink size={16} aria-hidden="true" />
      <span>{label}</span>
    </button>
  );
}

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
  const { status, onLogin, onAdvanced, onWalletVisibilityChange } = props;
  const c = useCopy();
  const [page, setPage] = useState<Page>("proxy");
  const [wallet, setWallet] = useState(false);
  const viewingWallet = page === "wallet" || (page === "billing" && wallet);
  useEffect(() => {
    if (!viewingWallet || !onWalletVisibilityChange) return;
    onWalletVisibilityChange(true);
    return () => onWalletVisibilityChange(false);
  }, [viewingWallet, onWalletVisibilityChange]);
  const [billingVisit, setBillingVisit] = useState(0);
  const [usageTarget, setUsageTarget] = useState<UsageTarget>();
  const controls = useContext(WindowControlsContext);
  const drag = controls ? { "data-tauri-drag-region": true } : DRAG_REGION_ATTR;
  const identity = status?.account;
  const active = hasConsole(status) ? status : undefined;
  const settings = useConsoleQuery<RelaySettings>(active, "/settings/public");
  const profile = useConsoleQuery<RelayProfile>(active, "/user/profile");
  const balance = !active
    ? undefined
    : profile.isError || !Number.isFinite(profile.data?.balance)
      ? "—"
      : `${credits(profile.data?.balance, 6)} ✦`;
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
    [
      "billing",
      ChartNoAxesColumn,
      c("用量与账单", "Usage & billing"),
      c("用量", "Usage"),
    ],
    ["wallet", Wallet, c("钱包余额", "Wallet balance"), c("钱包", "Wallet")],
    [
      "invite",
      UserRoundPlus,
      c("邀请好友", "Invite friends"),
      c("邀请", "Invite"),
    ],
    ["phone", Smartphone, c("手机控制", "Phone control"), c("手机", "Phone")],
    ["settings", Settings, c("设置", "Settings")],
  ] as const;
  const title = {
    proxy: c("代理组", "Proxy groups"),
    docs: c("文档", "Docs"),
    support: c("客服", "Support"),
  };

  function navigate(next: Page, pay = false, target?: UsageTarget) {
    setUsageTarget(target);
    if (next === "billing") setBillingVisit((value) => value + 1);
    setWallet(pay);
    setPage(next);
    if (
      !identity &&
      (next === "invite" || next === "wallet" || next === "support")
    ) {
      onLogin();
    }
  }
  const helpLinks = <HelpLinks page={page} navigate={navigate} />;
  return (
    <div className="connections">
      <aside className="conn-side">
        <div className="conn-brand" {...drag} style={DRAG_REGION_STYLE}>
          <img src={crsLogo} alt="" />
          <span>CR-Switch</span>
        </div>
        <nav aria-label={c("主导航", "Main navigation")}>
          {sections.map(([id, Icon, label, shortLabel]) => (
            <button
              type="button"
              key={id}
              onClick={() => navigate(id)}
              aria-label={label}
              aria-describedby={
                id === "wallet" && balance ? "conn-balance" : undefined
              }
              title={
                id === "wallet" && balance ? `${label} · ${balance}` : label
              }
              aria-current={page === id ? "page" : undefined}
            >
              <Icon size={20} strokeWidth={1.85} aria-hidden="true" />
              <span className="conn-nav-label">
                {label}
                {id === "wallet" && balance && (
                  <small id="conn-balance">{balance}</small>
                )}
              </span>
              <span className="conn-nav-short">{shortLabel ?? label}</span>
            </button>
          ))}
        </nav>
        <div className="conn-side-bottom">
          <Today open={() => navigate("billing")} />
          {helpLinks}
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
      <div className="conn-body" id="content-area">
        <header className="conn-top" {...drag} style={DRAG_REGION_STYLE}>
          <h1>
            {page === "proxy" || page === "docs" || page === "support"
              ? title[page]
              : sections.find(([id]) => id === page)?.[2]}
          </h1>
          {page === "docs" && <OpenWebGuide />}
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
        {props.databaseNotice}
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
              {page === "docs" && <Documentation />}
              {page === "phone" && (
                <PhoneControl
                  key={
                    status?.sessionRevision ?? status?.account?.id ?? "guest"
                  }
                  status={status}
                  onLogin={onLogin}
                  accountPlaceholder={
                    (!status || status.phase === "checking") && (
                      <span role="status">
                        {c("正在恢复账户…", "Restoring account…")}
                      </span>
                    )
                  }
                />
              )}
              {page !== "proxy" &&
                page !== "phone" &&
                page !== "settings" &&
                page !== "docs" && (
                  <Billing
                    key={billingVisit + "/" + (identity?.id ?? "")}
                    page={page}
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
                <>
                  <Preferences {...props} switching={routes.busy} />
                  <div className="conn-mobile-help">{helpLinks}</div>
                </>
              )}
            </Suspense>
          </div>
        </main>
      </div>
    </div>
  );
}
