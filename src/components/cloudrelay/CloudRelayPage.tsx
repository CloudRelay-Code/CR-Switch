import { useId, useState, type ReactNode } from "react";
import { localConnections } from "./providerKeys";
import { AccountHub } from "./console/AccountHub";
import { QuickSignIn } from "./CloudRelayLoginDialog";
import { KeyEdit } from "./console/Keys";
import {
  credits,
  hasConsole,
  useCopy,
  type ConsoleProps,
} from "@/lib/api/relayConsole";
import {
  Copy,
  ChevronDown,
  ExternalLink,
  LogIn,
  ArrowRightLeft,
  RefreshCw,
  Search,
  Ellipsis,
  LogOut,
  ChevronRight,
  UserRound,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { authorContactHint } from "@/lib/crSwitch";
import { APP_DISPLAY_NAME } from "@/components/shell/AppGlyph";
import { Button } from "@/components/ui/button";
import { fieldClass, Input } from "@/components/ui/input";
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuLabel,
} from "@/components/ui/dropdown-menu";
import { useCloudRelayExpiry } from "@/hooks/useCloudRelayExpiry";
import { cloudRelayErrorKey } from "@/lib/api/cloudrelay";
import type { CloudRelayKey, CloudRelayStatus } from "@/lib/api/cloudrelay";
import type { AppId } from "@/lib/api/types";
import { isCloudRelayKeyRecommended } from "@/lib/cloudrelay/recommendations";
import { GroupAvailabilityScope, GroupMeter } from "./console/ChannelsGroups";
import {
  CloudRelayGroupBadge,
  cloudRelayPlatformName,
} from "./CloudRelayKeyBadges";

function clientDisplayName(appId: AppId) {
  const name = APP_DISPLAY_NAME[appId];
  return typeof name === "string" ? name : appId;
}

interface CloudRelayPageProps {
  status?: CloudRelayStatus;
  statusUnavailable?: boolean;
  onRetryStatus?: () => void;
  onLogin: () => void;
  onQuickLogin?: (generation: number, id: string) => Promise<unknown>;
  onSync: () => void;
  synchronize?: () => Promise<CloudRelayStatus>;
  onLogout: () => void;
  onCopy: (id: string) => void;
  onChangeGroup?: (id: string) => void;
  onOpenClient: (app: AppId) => void;
  initialUsageKey?: string;
  onWalletVisibilityChange?: (visible: boolean) => void;
  onManageKeys: () => void;
}

export function CloudRelayPage({
  status,
  statusUnavailable,
  onRetryStatus,
  onLogin,
  onQuickLogin,
  onSync,
  synchronize,
  onLogout,
  onCopy,
  onChangeGroup,
  onOpenClient,
  onManageKeys,
  initialUsageKey,
  onWalletVisibilityChange,
}: CloudRelayPageProps) {
  const { t, i18n } = useTranslation();
  const [search, setSearch] = useState("");
  const keys = status?.keys ?? [];
  const now = useCloudRelayExpiry(keys);

  const query = search.trim().toLocaleLowerCase();
  const filtered = keys.filter((item) =>
    [
      item.name,
      item.groupName,
      item.platform,
      cloudRelayPlatformName(item.platform, t),
      item.maskedKey,
      ...(item.clients ?? [])
        .filter(({ appId }) => isCloudRelayKeyRecommended(item, appId, now))
        .map(({ appId }) => clientDisplayName(appId)),
    ].some((value) => value?.toLocaleLowerCase().includes(query)),
  );
  const date = status?.synchronizedAt ? new Date(status.synchronizedAt) : null;
  const synced =
    date && !Number.isNaN(date.getTime())
      ? date.toLocaleString(i18n.resolvedLanguage || i18n.language)
      : null;
  const checking = !status || status.phase === "checking";
  const showConsole = hasConsole(status) && !!synchronize;
  const c = useCopy();
  const keyList = (
    props?: ConsoleProps,
    create?: ReactNode,
    costs?: Record<string, number>,
  ) => (
    <section aria-labelledby="cloudrelay-keys-title" className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2
          id="cloudrelay-keys-title"
          className="text-base font-semibold text-fg-1"
        >
          {c("我的密钥", "My keys")}
          {keys.length > 0 && (
            <span className="ms-2 text-body font-normal tabular-nums text-fg-2">
              {keys.length}
            </span>
          )}
        </h2>
        <div className="flex min-w-0 flex-1 flex-wrap items-center justify-end gap-2">
          {(keys.length > 5 || !!search) && (
            <div className="relative min-w-32 max-w-64 flex-1">
              <Search
                aria-hidden="true"
                className="pointer-events-none absolute start-2.5 top-1/2 size-4 -translate-y-1/2 text-fg-3"
              />
              <Input
                aria-label={t("cloudrelay.search")}
                placeholder={t("cloudrelay.search")}
                className="ps-8"
                type="search"
                value={search}
                onChange={(event) => setSearch(event.target.value)}
              />
            </div>
          )}
          {create}
        </div>
      </div>
      {keys.length > 0 && status?.phase === "signedIn" && (
        <p className="text-body text-fg-2">
          {c(
            "这里修改的是密钥本身，所有使用它的应用都会受影响。",
            "Changes here apply to every app using the key.",
          )}
        </p>
      )}
      {keys.length === 0 && !status?.syncing && (
        <div className="space-y-2 rounded-control border border-border p-4 text-sm text-fg-2">
          <p>{t(synced ? "cloudrelay.noKeys" : "cloudrelay.noSyncedKeys")}</p>
          {synced && !props && (
            <Button variant="outline" size="sm" onClick={onManageKeys}>
              <ExternalLink aria-hidden="true" className="size-3.5" />
              {t("cloudrelay.manageKeys")}
            </Button>
          )}
        </div>
      )}
      {keys.length > 0 && filtered.length === 0 && (
        <p className="text-sm text-fg-2">{t("cloudrelay.noMatchingKeys")}</p>
      )}
      <GroupAvailabilityScope status={keys.length ? status : undefined}>
        <ul
          className={
            filtered.length
              ? "divide-y divide-border border-y border-border"
              : "space-y-2.5"
          }
        >
          {filtered.map((key) => (
            <KeyRow
              key={key.id}
              item={key}
              consoleProps={props}
              todayCost={costs?.[key.id]}
              now={now}
              onCopy={onCopy}
              onChangeGroup={onChangeGroup}
              onOpenClient={onOpenClient}
            />
          ))}
        </ul>
      </GroupAvailabilityScope>
    </section>
  );

  const notices = (
    <div aria-live="polite" className="space-y-1 text-sm empty:hidden">
      {!statusUnavailable && checking && (
        <p role="status" className="text-fg-2">
          {t("cloudrelay.checking")}
        </p>
      )}
      {(statusUnavailable || status?.error) && (
        <div className="space-y-1">
          <div role="alert" className="space-y-1">
            {statusUnavailable && (
              <p className="text-danger-text">
                {t("cloudrelay.errors.generic")}
              </p>
            )}
            {status?.error && (
              <p className="text-danger-text">
                {t(cloudRelayErrorKey(status.error))}
              </p>
            )}
            <p className="text-fg-2">{authorContactHint(t)}</p>
          </div>
          {statusUnavailable && (
            <Button variant="outline" size="sm" onClick={onRetryStatus}>
              {t("cloudrelay.sync")}
            </Button>
          )}
        </div>
      )}
      {status?.account && !status.persistent && (
        <p className="text-fg-2">{t("cloudrelay.memoryOnly")}</p>
      )}
      {status?.account &&
        status.persistent &&
        status.sessionRestorable === false && (
          <p className="text-fg-2">{t("cloudrelay.sessionOnly")}</p>
        )}
    </div>
  );
  return (
    <section
      aria-labelledby="cloudrelay-title"
      className="min-h-0 flex-1 overflow-y-auto scroll-stable"
    >
      <div className="mx-auto flex w-full max-w-4xl flex-col gap-5 px-5 pb-8 pt-5 sm:px-7">
        {!showConsole && (
          <header className="flex flex-wrap items-start justify-between gap-3 border-b border-border pb-4">
            <div className="min-w-0">
              <h1
                id="cloudrelay-title"
                className="flex items-center gap-2 text-xl font-semibold text-fg-1"
              >
                <UserRound
                  aria-hidden="true"
                  className="size-5 shrink-0 text-fg-2"
                />
                CloudRelay
              </h1>
              {status?.account && (
                <p className="mt-1 break-all text-sm text-fg-2">
                  {status.account.email}
                </p>
              )}
            </div>
            {status?.account && (
              <div className="flex flex-wrap gap-2">
                <Button
                  title={
                    synced
                      ? t("cloudrelay.lastSync", { time: synced })
                      : undefined
                  }
                  variant="outline"
                  size="sm"
                  disabled={status.syncing}
                  onClick={onSync}
                >
                  <RefreshCw
                    aria-hidden="true"
                    className={
                      status.syncing ? "size-4 animate-spin" : "size-4"
                    }
                  />
                  {t(status.syncing ? "cloudrelay.syncing" : "cloudrelay.sync")}
                </Button>
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <Button
                      size="icon-compact"
                      variant="ghost"
                      aria-label={c("更多账户操作", "More account actions")}
                    >
                      <Ellipsis className="size-4" />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end" className="max-w-64">
                    {synced && (
                      <DropdownMenuLabel className="text-caption font-normal text-fg-2">
                        {t("cloudrelay.lastSync", { time: synced })}
                      </DropdownMenuLabel>
                    )}
                    {status.phase === "signedIn" &&
                      status.canUseConsole === false && (
                        <p className="px-2 py-1.5 text-caption text-fg-2">
                          {status.browserConsoleAvailable
                            ? c(
                                "查看余额、账单或充值，请退出后重新授权。",
                                "Sign out and authorize again for balance, billing and top-ups.",
                              )
                            : status.passwordAvailable
                              ? c(
                                  "查看余额、账单或充值，请退出后用邮箱和密码登录。",
                                  "For billing and top-ups, sign out and sign in with your email and password.",
                                )
                              : c(
                                  "当前登录仅可管理密钥。",
                                  "This sign-in only supports keys.",
                                )}
                        </p>
                      )}
                    <DropdownMenuSeparator />
                    {status.sessionRestorable && (
                      <DropdownMenuItem
                        disabled={status.syncing}
                        onSelect={onLogin}
                      >
                        <ArrowRightLeft className="size-4" />
                        {t("cloudrelay.switchAccount", "切换账号")}
                      </DropdownMenuItem>
                    )}
                    <DropdownMenuItem onSelect={onLogout}>
                      <LogOut className="size-4" />
                      {t("cloudrelay.logout")}
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </div>
            )}
          </header>
        )}

        {!showConsole && notices}
        {!checking && !status?.account && (
          <div className="flex flex-col items-start gap-3 rounded-control border border-border p-4">
            <p className="text-sm text-fg-2">
              {t("cloudrelay.signInDescription")}
            </p>
            {status.phase === "signedOut" &&
            status.rememberedAccounts?.length &&
            onQuickLogin ? (
              <QuickSignIn
                status={status}
                onSelect={onQuickLogin}
                onMore={onLogin}
              />
            ) : (
              <Button onClick={onLogin}>
                <LogIn aria-hidden="true" className="size-4" />
                {t("cloudrelay.signInTitle")}
              </Button>
            )}
          </div>
        )}
        {status?.account &&
          (showConsole ? (
            <AccountHub
              initialUsageKey={initialUsageKey}
              onWalletVisibilityChange={onWalletVisibilityChange}
              status={status}
              synchronize={synchronize}
              notices={notices}
              onSync={onSync}
              onSwitchAccount={onLogin}
              onLogout={onLogout}
              onOpenClient={onOpenClient}
            >
              {keyList}
            </AccountHub>
          ) : (
            keyList()
          ))}
      </div>
    </section>
  );
}

function KeyRow({
  item,
  consoleProps,
  todayCost,
  now,
  onCopy,
  onChangeGroup,
  onOpenClient,
}: {
  item: CloudRelayKey;
  consoleProps?: ConsoleProps;
  todayCost?: number;
  now: number;
  onCopy: (id: string) => void;
  onChangeGroup?: (id: string) => void;
  onOpenClient: (app: AppId) => void;
}) {
  const { t } = useTranslation();
  const c = useCopy();
  const [expanded, setExpanded] = useState(false);
  const detailsId = useId();
  const expired = item.expiresAt && Date.parse(item.expiresAt) <= now;
  const state =
    expired || item.status === "expired"
      ? "expired"
      : item.status === "active"
        ? "active"
        : "inactive";
  const clients = item.clients ?? [];
  const canOpen = (client: (typeof clients)[number]) =>
    client.compatible || client.reason === "requiresRouting";
  const available = clients.filter(canOpen);
  const unavailable = clients.filter((client) => !canOpen(client));
  const suggested = available.filter(({ appId }) =>
    isCloudRelayKeyRecommended(item, appId, now),
  );
  const stateText =
    item.status === "quota_exhausted"
      ? c("额度已用完", "Quota exhausted")
      : t(`cloudrelay.keyStatus.${state}`);
  const platform = cloudRelayPlatformName(item.platform, t);
  const group = item.groupName || t("cloudrelay.ungrouped");
  const [selectedApp, setSelectedApp] = useState<AppId>();
  const chosen =
    available.find((client) => client.appId === selectedApp) ??
    suggested[0] ??
    available[0];
  return (
    <li className="py-3">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <div className="flex min-w-0 flex-1 basis-60 items-center gap-2">
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2">
              <button
                type="button"
                className="flex min-w-0 items-center gap-2 text-start font-semibold text-fg-1 hover:text-action-text focus-visible:outline-ring"
                title={item.name}
                aria-controls={detailsId}
                aria-expanded={expanded}
                aria-label={c(
                  `${item.name} 的详情`,
                  `Details for ${item.name}`,
                )}
                onClick={() => setExpanded(!expanded)}
              >
                <ChevronRight
                  className={`size-4 shrink-0 text-fg-2 motion-safe:transition-transform ${expanded ? "rotate-90" : ""}`}
                  aria-hidden
                />
                <span className="truncate">{item.name}</span>
              </button>
              <span className="shrink-0 font-mono text-caption text-fg-3">
                {item.maskedKey}
              </span>
              {!!item.usedByApps?.length && (
                <span
                  className="truncate text-caption text-fg-2"
                  title={localConnections(item)}
                >
                  {item.usedByApps.length > 1
                    ? c(
                        `${item.usedByApps.length} 个应用共用`,
                        `Shared by ${item.usedByApps.length} apps`,
                      )
                    : localConnections(item)}
                </span>
              )}
              {state !== "active" && (
                <span className="shrink-0 text-caption text-warning-text">
                  {stateText}
                </span>
              )}
            </div>
            <div className="ms-6 mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-caption text-fg-2">
              {onChangeGroup ? (
                <button
                  type="button"
                  aria-label={t("cloudrelay.groupEditor.action", {
                    name: item.name,
                  })}
                  title={t("cloudrelay.groupEditor.title")}
                  className="inline-flex max-w-full items-center gap-1 hover:text-action-text"
                  onClick={() => onChangeGroup(item.id)}
                >
                  <CloudRelayGroupBadge
                    metadata={{ groupName: group, platform: item.platform }}
                  />
                  <ChevronDown className="size-3" aria-hidden />
                </button>
              ) : (
                <CloudRelayGroupBadge
                  metadata={{ groupName: group, platform: item.platform }}
                />
              )}
              {consoleProps && (
                <button
                  type="button"
                  className="tabular-nums hover:text-action-text"
                  onClick={() =>
                    consoleProps.navigate("usage", `key:${item.id}`)
                  }
                >
                  {c("今日消费", "Spent today")} {credits(todayCost, 4)}
                </button>
              )}
            </div>
          </div>
        </div>
        <div className="ms-auto flex flex-wrap items-center justify-end gap-x-4 gap-y-2">
          <GroupMeter groupId={item.groupId} platform={item.platform} />
          <div className="flex items-center gap-2">
            <Button
              variant="neutral"
              size="compact"
              onClick={() => onCopy(item.id)}
            >
              <Copy aria-hidden className="size-3.5" />
              {t("cloudrelay.copyKey")}
            </Button>
            {consoleProps && <KeyEdit {...consoleProps} item={item} />}
          </div>
        </div>
      </div>
      <div hidden={!expanded} id={detailsId}>
        {expanded && (
          <div className="mt-3 ms-6 space-y-3 text-caption text-fg-2">
            <dl className="flex flex-wrap gap-x-5 gap-y-1">
              {platform && (
                <div className="flex gap-1.5">
                  <dt>{t("cloudrelay.badges.platform")}</dt>
                  <dd className="text-fg-1">{platform}</dd>
                </div>
              )}
              {!!item.usedByApps?.length && (
                <div className="flex gap-1.5">
                  <dt>{c("本机使用", "On this device")}</dt>
                  <dd className="text-fg-1">{localConnections(item)}</dd>
                </div>
              )}
              {item.groupRateMultiplier != null && (
                <div className="flex gap-1.5">
                  <dt>{t("cloudrelay.badges.rate")}</dt>
                  <dd className="text-fg-1">{item.groupRateMultiplier}×</dd>
                </div>
              )}
              {item.expiresAt && (
                <div className="flex gap-1.5">
                  <dt>{c("到期时间", "Expires")}</dt>
                  <dd className="text-fg-1">
                    {new Date(item.expiresAt).toLocaleString()}
                  </dd>
                </div>
              )}
            </dl>
            {state === "active" && chosen && (
              <div className="flex flex-wrap items-center gap-2">
                <select
                  className={`${fieldClass} h-control max-w-60`}
                  aria-label={t("cloudrelay.compatibleClients")}
                  value={chosen.appId}
                  onChange={(event) =>
                    setSelectedApp(event.target.value as AppId)
                  }
                >
                  {available.map(({ appId }) => (
                    <option value={appId} key={appId}>
                      {clientDisplayName(appId)}
                    </option>
                  ))}
                </select>
                <Button
                  type="button"
                  variant="neutral"
                  size="compact"
                  onClick={() => onOpenClient(chosen.appId)}
                >
                  {c("打开应用配置", "Open app settings")}
                </Button>
                {chosen.reason === "requiresRouting" && (
                  <span>
                    {c(
                      "使用时需要保持 CR-Switch 运行。",
                      "Keep CR-Switch running while in use.",
                    )}
                  </span>
                )}
              </div>
            )}
            {unavailable.length > 0 && (
              <details>
                <summary className="w-fit cursor-pointer hover:text-fg-1">
                  {t("cloudrelay.unavailableClients", {
                    count: unavailable.length,
                  })}
                </summary>
                <ul className="mt-1 grid gap-1 sm:grid-cols-2">
                  {unavailable.map(({ appId, reason }) => (
                    <li key={appId}>
                      {clientDisplayName(appId)} ·{" "}
                      <span>
                        {t(
                          `cloudrelay.reasons.${reason || "unsupportedProtocol"}`,
                          {
                            defaultValue: t(
                              "cloudrelay.reasons.unsupportedProtocol",
                            ),
                          },
                        )}
                      </span>
                    </li>
                  ))}
                </ul>
              </details>
            )}
          </div>
        )}
      </div>
    </li>
  );
}
