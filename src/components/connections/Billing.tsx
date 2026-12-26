import { lazy, type ReactNode, Suspense, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, ArrowRight, LoaderCircle, RefreshCw } from "lucide-react";
import { useUsageSummary } from "@/lib/query/usage";
import {
  consoleKey,
  credits,
  useConsoleQuery,
  useCopy,
  type ConsoleProps,
  type ConsoleStatus,
  type RelayProfile,
} from "@/lib/api/relayConsole";
import {
  recentDays,
  chartPoints,
  type UsagePoint,
  type AccountCharges,
} from "../cloudrelay/console/UsageData";
import type { ConnectionsProps, UsageTarget } from "./Connections";
import "../cloudrelay/console/console.css";

const LocalDashboard = lazy(() =>
  import("../usage/UsagePage").then((m) => ({ default: m.UsagePage })),
);
const Wallet = lazy(() =>
  import("../cloudrelay/console/Wallet").then((m) => ({ default: m.Wallet })),
);
const CloudUsage = lazy(() =>
  import("../cloudrelay/console/Usage").then((m) => ({
    default: m.CloudUsage,
  })),
);
const Support = lazy(() =>
  import("../cloudrelay/console/Support").then((m) => ({ default: m.Support })),
);
const Referrals = lazy(() =>
  import("../cloudrelay/console/MoreAffiliate").then((m) => ({
    default: m.MoreAffiliate,
  })),
);
const Channels = lazy(() =>
  import("../cloudrelay/console/Channels").then((m) => ({
    default: m.Channels,
  })),
);

const panels = {
  wallet: Wallet,
  support: Support,
  invite: Referrals,
  channels: Channels,
  usage: CloudUsage,
};

export type BillingPage = "billing" | "wallet" | "invite" | "support";

type BillingProps = Pick<ConnectionsProps, "onLogin" | "onAdvanced"> & {
  page: BillingPage;
  status?: ConsoleStatus;
  signedIn: boolean;
  initialUsage?: UsageTarget;
  onReturnToRoutes: () => void;
  wallet: boolean;
  onWallet: (show: boolean) => void;
  canPay: boolean;
};

function WalletBalance({ status }: Pick<ConsoleProps, "status">) {
  const c = useCopy();
  const profile = useConsoleQuery<RelayProfile>(status, "/user/profile");
  const label = c("刷新余额", "Refresh balance");
  return (
    <div className="conn-section-head">
      <h2 className="flex-wrap">
        {c("可用积分", "Available credits")}
        {profile.isError ? (
          <span role="alert" className="cr-error">
            {c(
              "余额读取失败，请刷新。",
              "Could not load the balance. Refresh to retry.",
            )}
          </span>
        ) : (
          <span className="select-text tabular-nums">
            {credits(profile.data?.balance, 6)}
          </span>
        )}
      </h2>
      <button
        type="button"
        className="conn-icon"
        onClick={() => void profile.refetch()}
        disabled={profile.isFetching}
        aria-label={label}
        title={label}
      >
        <RefreshCw
          size={17}
          className={profile.isFetching ? "animate-spin" : ""}
        />
      </button>
    </div>
  );
}

function Overview({
  status,
  showDetail,
}: {
  status: ConsoleStatus;
  showDetail: () => void;
}) {
  const copy = useCopy();
  const range = {
    ...recentDays(7),
    timezone: Intl.DateTimeFormat().resolvedOptions().timeZone,
  };
  const profile = useConsoleQuery<RelayProfile>(status, "/user/profile");
  const stats = useConsoleQuery<AccountCharges>(
    status,
    "/usage/dashboard/stats",
  );
  const history = useConsoleQuery<{ trend: UsagePoint[] }>(
    status,
    "/usage/dashboard/trend",
    { ...range, granularity: "day" },
  );
  const rows = chartPoints(history.data?.trend ?? [], range);
  const peak = Math.max(0, ...rows.map((r) => r.actual_cost));
  const values = [
    [copy("可用积分", "Available credits"), profile.data?.balance],
    [copy("今日消耗", "Used today"), stats.data?.today_actual_cost],
    [
      copy("近 7 天消耗", "Last 7 days"),
      history.data
        ? rows.reduce((amount, r) => amount + r.actual_cost, 0)
        : undefined,
    ],
  ] as const;
  return (
    <>
      <div className="conn-panel conn-figures">
        {values.map(([label, value]) => (
          <div key={label}>
            <small>{label}</small>
            <strong>{credits(value)}</strong>
          </div>
        ))}
      </div>
      <section className="conn-panel conn-chart">
        <div className="conn-section-head">
          <h2>{copy("近 7 天消耗", "Daily credits")}</h2>
          <button className="conn-link" onClick={showDetail}>
            {copy("账单明细", "View details")}
            <ArrowRight size={15} />
          </button>
        </div>
        {history.isPending ? (
          <p role="status">{copy("读取中…", "Loading…")}</p>
        ) : !rows.length ? (
          <p className="conn-empty">
            {history.isError
              ? copy("读取失败", "Could not load usage")
              : copy("近 7 天暂无消费", "No usage in the past 7 days")}
          </p>
        ) : (
          <div className="conn-bars">
            {rows.map((r) => (
              <div key={r.date}>
                <small>{credits(r.actual_cost)}</small>
                <span
                  style={{
                    height: (peak ? (r.actual_cost / peak) * 130 : 0) + 2,
                  }}
                />
                <small>{r.date.slice(5).replace("-", "/")}</small>
              </div>
            ))}
          </div>
        )}
        {(profile.isError || stats.isError || history.isError) && (
          <button
            className="conn-link"
            onClick={() =>
              void Promise.all([
                profile.refetch(),
                stats.refetch(),
                history.refetch(),
              ])
            }
          >
            {copy("重新读取", "Retry")}
          </button>
        )}
      </section>
    </>
  );
}

function LocalUsage({ onAdvanced }: Pick<BillingProps, "onAdvanced">) {
  const copy = useCopy();
  const { data } = useUsageSummary({ preset: "today" });
  return (
    <div className="conn-setting">
      <strong>
        {copy("本机今日请求", "Local requests today")} ·{" "}
        {data?.totalRequests ?? "—"}
      </strong>
      <button className="conn-link" onClick={() => onAdvanced("usage")}>
        {copy("用量明细", "Usage details")}
        <ArrowRight size={16} />
      </button>
    </div>
  );
}

function AccountAccess({ page, signedIn, onLogin, onAdvanced }: BillingProps) {
  const copy = useCopy();
  return (
    <section className="conn-panel">
      {page === "billing" && <LocalUsage onAdvanced={onAdvanced} />}
      <div className="conn-setting">
        <span>
          {page !== "billing"
            ? signedIn
              ? copy(
                  "当前登录无法访问此功能，请检查网络和账户授权。",
                  "Check your connection and account permissions to use this feature.",
                )
              : copy(
                  "登录 CloudRelay 后即可使用。",
                  "Sign in to CloudRelay to continue.",
                )
            : signedIn
              ? copy(
                  "当前账户未授权读取云端账单。",
                  "This account does not have billing access.",
                )
              : copy(
                  "登录后查看云端余额、账单及充值记录。",
                  "Sign in to see your credits and billing history.",
                )}
        </span>
        <button
          className="conn-open"
          onClick={() => (signedIn ? onAdvanced("cloudrelay") : onLogin())}
        >
          {signedIn
            ? copy("管理账户", "Account")
            : copy("登录 / 注册", "Sign in / Register")}
        </button>
      </div>
    </section>
  );
}

export default function Billing(props: BillingProps) {
  const { page, status, wallet, onWallet, onAdvanced, canPay } = props;
  const copy = useCopy();
  const client = useQueryClient();
  const initial = props.initialUsage;
  const [detail, setDetail] = useState<
    "usage" | "local" | "support" | "channels" | undefined
  >(
    initial?.kind === "local"
      ? "local"
      : initial?.kind === "cloud"
        ? "usage"
        : undefined,
  );
  const [action, setAction] = useState<string | undefined>(
    initial?.kind === "cloud" ? "key:" + initial.keyId : undefined,
  );
  const back = () => {
    if (initial && !wallet && (detail === "usage" || detail === "local")) {
      props.onReturnToRoutes();
      return;
    }
    onWallet(false);
    setDetail(undefined);
    setAction(undefined);
  };
  const navigate: ConsoleProps["navigate"] = (section, target) => {
    if (section === "keys" || section === "more") {
      onAdvanced("cloudrelay");
      return;
    }
    setAction(target);
    if (page !== "billing") return;
    onWallet(section === "wallet");
    setDetail(section === "wallet" ? undefined : section);
  };
  const refresh = async () => {
    if (!status) return;
    await client.invalidateQueries({ queryKey: consoleKey(status) });
    if (
      client.getQueryState([...consoleKey(status), "/user/profile", {}])
        ?.status === "error"
    )
      throw new Error("balanceUnavailable");
  };
  // Direct sidebar destinations share the panels opened from a billing record.
  const section = page !== "billing" ? page : wallet ? "wallet" : detail;
  const Panel = section && section !== "local" ? panels[section] : undefined;
  const title = wallet
    ? copy("充值与订单", "Wallet & orders")
    : detail === "local" && initial?.kind === "local"
      ? copy("本机用量", "Local usage")
      : detail === "support"
        ? copy("工单", "Support")
        : detail === "channels"
          ? copy("渠道", "Channels")
          : detail
            ? copy("账单明细", "Billing details")
            : copy("CloudRelay 账户", "CloudRelay account");
  const header = (actions?: ReactNode) => (
    <div className="conn-section-head">
      <h2>
        {(wallet || detail) && (
          <button
            className="conn-link"
            onClick={back}
            aria-label={copy("返回", "Back")}
          >
            <ArrowLeft size={21} />
          </button>
        )}
        {title}
      </h2>
      {status && !detail && !wallet && (
        <button className="conn-open" onClick={() => onAdvanced("usage")}>
          {copy("本机用量", "Local usage")}
          <ArrowRight size={15} />
        </button>
      )}
      {actions}
    </div>
  );
  if (section === "local" && initial?.kind === "local") {
    return (
      <LocalDashboard
        initialAppType={initial.app}
        initialProviderName={initial.providerName}
        renderLocalHeader={header}
      />
    );
  }
  return (
    <>
      {page === "billing" && header()}
      {!status ? (
        <AccountAccess {...props} />
      ) : Panel ? (
        <Suspense
          fallback={<LoaderCircle role="status" className="animate-spin" />}
        >
          {page === "wallet" && <WalletBalance status={status} />}
          <Panel
            status={status}
            navigate={navigate}
            refresh={refresh}
            initialAction={action}
          />
        </Suspense>
      ) : (
        <>
          <Overview status={status} showDetail={() => navigate("usage")} />
          {canPay && (
            <button
              className="conn-link"
              onClick={() => navigate("wallet", "orders")}
            >
              {copy("充值记录", "Top-up history")}
              <ArrowRight size={14} />
            </button>
          )}
        </>
      )}
    </>
  );
}
