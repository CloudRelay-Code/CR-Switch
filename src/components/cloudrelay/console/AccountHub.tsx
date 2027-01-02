import { lazy, Suspense, useEffect, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import {
  ArrowLeft,
  ArrowRight,
  ArrowRightLeft,
  Ellipsis,
  UserRound,
  RefreshCw,
  LogOut,
  MessagesSquare,
  Network,
  Gift,
  ReceiptText,
  UsersRound,
  History,
  Bell,
  Loader2,
} from "lucide-react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Button } from "@/components/ui/button";
import { APP_DISPLAY_NAME } from "@/components/shell/AppGlyph";
import { useProviderActions } from "@/hooks/useProviderActions";
import { useProvidersQuery } from "@/lib/query/queries";
import { appHas } from "@/config/appSpecs";
import type { AppId } from "@/lib/api/types";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";
import {
  consoleKey,
  consoleRequest,
  credits,
  lowBalance,
  refreshConsoleAccount,
  useConsoleQuery,
  useCopy,
  type ConsoleProps,
  type ConsoleStatus,
  type ConsoleSection,
  type RelayProfile,
  type RelaySettings,
} from "@/lib/api/relayConsole";
import { KeyCreate } from "./Keys";
import "./console.css";

const Channels = lazy(() =>
  import("./Channels").then((m) => ({ default: m.Channels })),
);
const Wallet = lazy(() =>
  import("./Wallet").then((m) => ({ default: m.Wallet })),
);
const CloudUsage = lazy(() =>
  import("./Usage").then((m) => ({ default: m.CloudUsage })),
);
const Support = lazy(() =>
  import("./Support").then((m) => ({ default: m.Support })),
);
const More = lazy(() => import("./More").then((m) => ({ default: m.More })));

interface HubProps {
  status: ConsoleStatus;
  initialUsageKey?: string;
  onWalletVisibilityChange?: (visible: boolean) => void;
  onSync: () => void;
  onSwitchAccount: () => void;
  onLogout: () => void;
  notices: ReactNode;
  synchronize: () => Promise<CloudRelayStatus>;
  onOpenClient: (app: AppId) => void;
  children: (
    props: ConsoleProps,
    action: ReactNode,
    costs: Record<string, number>,
  ) => ReactNode;
}

type Charges = { stats: Record<string, { today_actual_cost: number }> };

// The site accepts up to 100 keys per request. Avoid querying every key separately.
export async function todayByKey(status: ConsoleStatus) {
  const ids = status.keys
    .map((k) => Number(k.id))
    .filter((id) => Number.isSafeInteger(id) && id > 0);
  const costs: Record<string, number> = {};
  for (let i = 0; i < ids.length; i += 100) {
    const result = await consoleRequest<Charges>(
      status,
      "POST",
      "/usage/dashboard/api-keys-usage",
      { api_key_ids: ids.slice(i, i + 100) },
    );
    for (const [id, row] of Object.entries(result.stats))
      costs[id] = row.today_actual_cost;
  }
  return costs;
}

function CreatedKey({
  status,
  selection,
  onOpenClient,
  dismiss,
}: Pick<HubProps, "status" | "onOpenClient"> & {
  selection: { id: string; app: AppId };
  dismiss: () => void;
}) {
  const c = useCopy();
  const { app, id } = selection;
  const item = status.keys.find((key) => key.id === id);
  const providers = useProvidersQuery(app);
  const { switchProvider } = useProviderActions(app);
  const [pending, setPending] = useState(false);
  const provider = item?.providerId
    ? providers.data?.providers[item.providerId]
    : undefined;
  const client = item?.clients?.find((candidate) => candidate.appId === app);
  const direct = Boolean(
    client?.compatible &&
      !appHas(app, "manualSetup") &&
      !appHas(app, "additive") &&
      !provider?.meta?.cloudrelay?.activationDisabledReason &&
      !provider?.meta?.cloudrelay?.detached &&
      provider?.meta?.cloudrelay,
  );
  const active =
    item?.providerId && item.providerId === providers.data?.currentProviderId;
  const title = APP_DISPLAY_NAME[app] ?? app;
  return (
    <div
      className="cr-row rounded-control border border-border bg-surface p-3"
      role="status"
    >
      <span className="min-w-0 flex-1 break-words">
        {item?.name} ·{" "}
        {active
          ? c(`已在 ${title} 启用`, `Active in ${title}`)
          : c("Key 已创建", "Key created")}
      </span>
      {!active &&
        (direct && provider ? (
          <Button
            size="sm"
            disabled={pending}
            onClick={async () => {
              setPending(true);
              try {
                await switchProvider(provider);
              } finally {
                setPending(false);
              }
            }}
          >
            {c(`在 ${title} 启用`, `Activate in ${title}`)}
          </Button>
        ) : (
          <Button size="sm" onClick={() => onOpenClient(app)}>
            {c(`配置 ${title}`, `Set up ${title}`)}
            <ArrowRight className="size-3.5" />
          </Button>
        ))}
      <Button variant="ghost" size="sm" onClick={dismiss}>
        {c("收起", "Dismiss")}
      </Button>
    </div>
  );
}

export function AccountHub({
  status,
  synchronize,
  onOpenClient,
  children,
  initialUsageKey,
  onWalletVisibilityChange,
  onSync,
  onSwitchAccount,
  onLogout,
  notices,
}: HubProps) {
  const c = useCopy();
  const { t } = useTranslation();
  const client = useQueryClient();
  const [{ section, action }, setPage] = useState<{
    section: ConsoleSection;
    action?: string;
  }>(
    initialUsageKey && status.keys.some((key) => key.id === initialUsageKey)
      ? { section: "usage", action: `key:${initialUsageKey}` }
      : { section: "keys" },
  );
  const [created, setCreated] = useState<{ id: string; app: AppId }>();
  const navigate: ConsoleProps["navigate"] = (section, action) =>
    setPage({ section, action });
  useEffect(() => {
    if (section !== "wallet" || !onWalletVisibilityChange) return;
    onWalletVisibilityChange(true);
    return () => onWalletVisibilityChange(false);
  }, [section, onWalletVisibilityChange]);
  const profile = useConsoleQuery<RelayProfile>(status, "/user/profile");
  const settings = useConsoleQuery<RelaySettings>(status, "/settings/public");
  const tickets = useConsoleQuery<{ unread_tickets: number }>(
    status,
    "/support/summary",
  );
  const announcements = useConsoleQuery<
    { id: number; title: string; read_at?: string }[]
  >(status, "/announcements");
  const unread = announcements.data?.filter((a) => !a.read_at) ?? [];
  const charges = useQuery({
    queryKey: [...consoleKey(status), "key-costs"],
    queryFn: () => todayByKey(status),
    enabled: section === "keys" && status.keys.length > 0,
    retry: false,
    staleTime: 60_000,
    gcTime: 60_000,
    refetchInterval: 120_000,
  });
  const refresh = () => refreshConsoleAccount(client, status);
  const refreshKeys = async () => {
    const next = await synchronize();
    if (
      next.error ||
      next.account?.id !== status.account.id ||
      next.generation === status.generation
    )
      throw new Error("syncFailed");
  };
  const props: ConsoleProps = {
    status,
    navigate,
    refresh,
    initialAction: action,
  };
  const keyProps: ConsoleProps = { ...props, refresh: refreshKeys };
  const titles: Record<ConsoleSection, string> = {
    keys: "CloudRelay",
    channels: c("渠道与模型", "Channels & models"),
    usage: c("云端账单", "Cloud usage"),
    wallet: c("钱包与订单", "Wallet & orders"),
    support: c("我的工单", "Support"),
    more: c("账户与消息", "Account & messages"),
  };
  const canPay =
    settings.data?.payment_enabled && !settings.data.payment_balance_disabled;
  const home = section === "keys";
  const ticketCount = tickets.data?.unread_tickets ?? 0;
  const warning = lowBalance(profile.data, settings.data);
  return (
    <div className="cr-stack">
      <header className="flex flex-wrap items-center justify-between gap-3 border-b border-border pb-4">
        <div className="flex min-w-0 items-center gap-2">
          {!home && (
            <Button
              size="icon"
              variant="ghost"
              aria-label={c("返回 CloudRelay", "Back to CloudRelay")}
              onClick={() => navigate("keys")}
            >
              <ArrowLeft className="size-4" />
            </Button>
          )}
          <div className="min-w-0">
            <h1
              id="cloudrelay-title"
              className="flex items-center gap-2 text-xl font-semibold"
            >
              {home && <UserRound className="size-5 text-fg-2" aria-hidden />}
              {titles[section]}
            </h1>
            {home && (
              <p className="mt-1 truncate text-body text-fg-2">
                {status.account.email}
              </p>
            )}
          </div>
        </div>
        <div className="cr-row">
          {home && (
            <>
              <span className={warning ? "text-warning-text" : "text-fg-2"}>
                {c("余额", "Balance")}{" "}
                <strong className="tabular-nums text-fg-1">
                  {credits(profile.data?.balance)}
                </strong>{" "}
                {c("积分", "credits")}
              </span>
              {canPay && (
                <Button
                  size="compact"
                  variant="neutral"
                  onClick={() => navigate("wallet", "pay")}
                >
                  {c("充值", "Top up")}
                </Button>
              )}
              <Button
                size="compact"
                variant="ghost"
                onClick={() => navigate("usage")}
              >
                {c("账单", "Usage")}
              </Button>
            </>
          )}
          <Button
            variant="ghost"
            size="icon-compact"
            className="relative"
            title={unread[0]?.title || c("消息公告", "Announcements")}
            aria-label={c(
              `消息公告，${unread.length} 条未读`,
              `Announcements, ${unread.length} unread`,
            )}
            onClick={() => navigate("more", "announcements")}
          >
            <Bell className="size-4" />
            {!!unread.length && (
              <span className="absolute end-1 top-1 size-1.5 rounded-full bg-action" />
            )}
          </Button>
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button
                variant="ghost"
                size="icon-compact"
                aria-label={c("更多账户操作", "More account actions")}
                className="relative"
              >
                <Ellipsis className="size-4" />
                {!!ticketCount && (
                  <span className="absolute end-1 top-1 size-1.5 rounded-full bg-action" />
                )}
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="min-w-44">
              <DropdownMenuItem onSelect={() => navigate("channels")}>
                <Network className="size-4" />
                {titles.channels}
              </DropdownMenuItem>
              <DropdownMenuItem onSelect={() => navigate("usage")}>
                <ReceiptText className="size-4" />
                {titles.usage}
              </DropdownMenuItem>
              <DropdownMenuItem onSelect={() => navigate("wallet", "redeem")}>
                <Gift className="size-4" />
                {c("兑换码", "Redeem code")}
              </DropdownMenuItem>
              {settings.data?.payment_enabled && (
                <DropdownMenuItem onSelect={() => navigate("wallet", "orders")}>
                  <History className="size-4" />
                  {c("充值订单", "Orders")}
                </DropdownMenuItem>
              )}
              <DropdownMenuSeparator />
              <DropdownMenuItem onSelect={() => navigate("support")}>
                <MessagesSquare className="size-4" />
                {titles.support}
                {ticketCount > 0 && ` (${ticketCount})`}
              </DropdownMenuItem>
              {settings.data?.affiliate_enabled && (
                <DropdownMenuItem
                  onSelect={() => navigate("more", "affiliate")}
                >
                  <UsersRound className="size-4" />
                  {c("邀请返利", "Referrals")}
                </DropdownMenuItem>
              )}
              <DropdownMenuItem onSelect={() => navigate("more", "profile")}>
                <UserRound className="size-4" />
                {c("账户信息", "Account details")}
              </DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem disabled={status.syncing} onSelect={onSync}>
                <RefreshCw className="size-4" />
                {c("同步密钥", "Sync keys")}
              </DropdownMenuItem>
              {status.sessionRestorable && (
                <DropdownMenuItem
                  disabled={status.syncing}
                  onSelect={onSwitchAccount}
                >
                  <ArrowRightLeft className="size-4" />
                  {t("cloudrelay.switchAccount", "切换账号")}
                </DropdownMenuItem>
              )}
              <DropdownMenuItem onSelect={onLogout}>
                <LogOut className="size-4" />
                {c("退出账号", "Sign out")}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </header>
      {notices}
      {home && warning && (
        <p role="status" className="text-warning-text">
          {c(
            "余额较低，请及时补充积分。",
            "Your balance is low. Add credits to continue.",
          )}
        </p>
      )}
      {home && profile.isError && (
        <div className="cr-row cr-muted" role="status">
          {c("余额未能更新。", "Could not refresh your balance.")}
          <Button
            variant="neutral"
            size="sm"
            onClick={() => void profile.refetch()}
          >
            {c("重试", "Retry")}
          </Button>
        </div>
      )}
      <Suspense
        fallback={
          <div role="status" className="cr-row cr-muted">
            <Loader2 className="size-4 motion-safe:animate-spin" />
            {c("加载中…", "Loading…")}
          </div>
        }
      >
        {section === "keys" && (
          <>
            {created && (
              <CreatedKey
                selection={created}
                status={status}
                onOpenClient={onOpenClient}
                dismiss={() => setCreated(undefined)}
              />
            )}
            {children(
              keyProps,
              <KeyCreate
                {...keyProps}
                onCreated={(id, app) => setCreated({ id, app })}
              />,
              charges.data ?? {},
            )}
          </>
        )}
        {section === "channels" && <Channels {...props} />}
        {section === "usage" && <CloudUsage {...props} />}
        {section === "wallet" && <Wallet {...props} />}
        {section === "support" && <Support {...props} />}
        {section === "more" && <More {...props} />}
      </Suspense>
    </div>
  );
}
