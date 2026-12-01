import { useEffect, useReducer, useState } from "react";
import {
  Copy,
  ExternalLink,
  LogIn,
  RefreshCw,
  Search,
  Star,
  UserRound,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { APP_DISPLAY_NAME } from "@/components/shell/AppGlyph";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { cloudRelayErrorKey } from "@/lib/api/cloudrelay";
import type { CloudRelayKey, CloudRelayStatus } from "@/lib/api/cloudrelay";
import type { AppId } from "@/lib/api/types";
import { cn } from "@/lib/utils";
import {
  CloudRelayKeyBadges,
  cloudRelayPlatformName,
} from "./CloudRelayKeyBadges";

const MAX_TIMEOUT_DELAY_MS = 2_147_483_647;

const recommendedPlatforms = Object.freeze<Partial<Record<AppId, string>>>({
  claude: "anthropic",
  "claude-desktop": "anthropic",
  codex: "openai",
  gemini: "gemini",
  grokbuild: "grok",
  kimi: "kimi",
  dsh: "deepseek",
  zcode: "zhipu",
});

function clientDisplayName(appId: AppId) {
  const name = APP_DISPLAY_NAME[appId];
  return typeof name === "string" ? name : appId;
}

interface CloudRelayPageProps {
  status?: CloudRelayStatus;
  statusUnavailable?: boolean;
  onRetryStatus?: () => void;
  onLogin: () => void;
  onSync: () => void;
  onLogout: () => void;
  onCopy: (id: string) => void;
  onOpenClient: (app: AppId) => void;
  onManageKeys: () => void;
}

export function CloudRelayPage({
  status,
  statusUnavailable,
  onRetryStatus,
  onLogin,
  onSync,
  onLogout,
  onCopy,
  onOpenClient,
  onManageKeys,
}: CloudRelayPageProps) {
  const { t, i18n } = useTranslation();
  const [search, setSearch] = useState("");
  const keys = status?.keys ?? [];
  const [, refreshExpiry] = useReducer((version: number) => version + 1, 0);
  const now = Date.now();
  const nextExpiry = keys.reduce((earliest, key) => {
    const expiresAt = key.expiresAt ? Date.parse(key.expiresAt) : Number.NaN;
    return expiresAt > now ? Math.min(earliest, expiresAt) : earliest;
  }, Number.POSITIVE_INFINITY);

  useEffect(() => {
    if (!Number.isFinite(nextExpiry)) return;

    let timer: number | undefined;
    const schedule = () => {
      const remaining = nextExpiry - Date.now();
      if (remaining <= 0) {
        refreshExpiry();
        return;
      }
      timer = window.setTimeout(
        schedule,
        Math.min(remaining, MAX_TIMEOUT_DELAY_MS),
      );
    };

    schedule();
    return () => window.clearTimeout(timer);
  }, [nextExpiry]);

  const query = search.trim().toLocaleLowerCase();
  const filtered = keys.filter((item) =>
    [
      item.name,
      item.groupName,
      item.platform,
      cloudRelayPlatformName(item.platform, t),
    ].some((value) => value?.toLocaleLowerCase().includes(query)),
  );
  const date = status?.synchronizedAt ? new Date(status.synchronizedAt) : null;
  const synced =
    date && !Number.isNaN(date.getTime())
      ? date.toLocaleString(i18n.resolvedLanguage || i18n.language)
      : null;
  const checking = !status || status.phase === "checking";

  return (
    <section
      aria-labelledby="cloudrelay-title"
      className="min-h-0 flex-1 overflow-y-auto scroll-stable"
    >
      <div className="mx-auto flex w-full max-w-4xl flex-col gap-5 px-5 pb-8 pt-5 sm:px-7">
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
                variant="outline"
                size="sm"
                disabled={status.syncing}
                onClick={onSync}
              >
                <RefreshCw
                  aria-hidden="true"
                  className={status.syncing ? "size-4 animate-spin" : "size-4"}
                />
                {t(status.syncing ? "cloudrelay.syncing" : "cloudrelay.sync")}
              </Button>
              <Button variant="ghost" size="sm" onClick={onLogout}>
                {t("cloudrelay.logout")}
              </Button>
            </div>
          )}
        </header>

        <div aria-live="polite" className="space-y-1 text-sm">
          {statusUnavailable ? (
            <div className="space-y-1">
              <p role="alert" className="text-danger-text">
                {t("cloudrelay.errors.generic")}
              </p>
              <Button variant="outline" size="sm" onClick={onRetryStatus}>
                {t("cloudrelay.sync")}
              </Button>
            </div>
          ) : (
            checking && (
              <p role="status" className="text-fg-2">
                {t("cloudrelay.checking")}
              </p>
            )
          )}
          {status?.error && (
            <p role="alert" className="text-danger-text">
              {t(cloudRelayErrorKey(status.error))}
            </p>
          )}
          {status?.account && !status.persistent && (
            <p className="text-fg-2">{t("cloudrelay.memoryOnly")}</p>
          )}
          {status?.account &&
            status.persistent &&
            status.sessionRestorable === false && (
              <p className="text-fg-2">{t("cloudrelay.sessionOnly")}</p>
            )}
          {synced && (
            <p className="text-fg-2">
              {t("cloudrelay.lastSync", { time: synced })}
            </p>
          )}
        </div>

        {!checking && !status?.account && (
          <div className="flex flex-col items-start gap-3 rounded-control border border-border p-4">
            <p className="text-sm text-fg-2">
              {t("cloudrelay.signInDescription")}
            </p>
            <Button onClick={onLogin}>
              <LogIn aria-hidden="true" className="size-4" />
              {t("cloudrelay.signInTitle")}
            </Button>
          </div>
        )}
        {status?.account && (
          <section
            aria-labelledby="cloudrelay-keys-title"
            className="space-y-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-3">
              <h2
                id="cloudrelay-keys-title"
                className="text-base font-semibold text-fg-1"
              >
                {t("cloudrelay.keys")}
              </h2>
              {keys.length > 0 && (
                <div className="relative w-full sm:w-64">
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
            </div>
            {keys.length === 0 && !status.syncing && (
              <div className="space-y-2 rounded-control border border-border p-4 text-sm text-fg-2">
                <p>
                  {t(synced ? "cloudrelay.noKeys" : "cloudrelay.noSyncedKeys")}
                </p>
                {synced && (
                  <Button variant="outline" size="sm" onClick={onManageKeys}>
                    <ExternalLink aria-hidden="true" className="size-3.5" />
                    {t("cloudrelay.manageKeys")}
                  </Button>
                )}
              </div>
            )}
            {keys.length > 0 && filtered.length === 0 && (
              <p className="text-sm text-fg-2">
                {t("cloudrelay.noMatchingKeys")}
              </p>
            )}
            <ul className="space-y-2.5">
              {filtered.map((key) => (
                <KeyRow
                  key={key.id}
                  item={key}
                  now={now}
                  onCopy={onCopy}
                  onOpenClient={onOpenClient}
                />
              ))}
            </ul>
          </section>
        )}
      </div>
    </section>
  );
}

function KeyRow({
  item,
  now,
  onCopy,
  onOpenClient,
}: {
  item: CloudRelayKey;
  now: number;
  onCopy: (id: string) => void;
  onOpenClient: (app: AppId) => void;
}) {
  const { t } = useTranslation();
  const expired = item.expiresAt && Date.parse(item.expiresAt) <= now;
  const state = expired
    ? "expired"
    : item.status === "active"
      ? "active"
      : "inactive";
  const clients = item.clients ?? [];
  const canOpen = (client: (typeof clients)[number]) =>
    client.compatible || client.reason === "requiresRouting";
  const available = clients.filter(canOpen);
  const unavailable = clients.filter((client) => !canOpen(client));
  const recommendedClients = new Set(
    state === "active" && item.platform
      ? available
          .filter(
            ({ appId, compatible }) =>
              compatible === true &&
              recommendedPlatforms[appId] === item.platform,
          )
          .map(({ appId }) => appId)
      : [],
  );
  return (
    <li
      className={cn(
        "space-y-2.5 rounded-control border p-3.5",
        recommendedClients.size > 0
          ? "border-action bg-action-soft"
          : "border-border bg-surface",
      )}
    >
      <div className="flex flex-wrap items-start justify-between gap-2.5">
        <div className="min-w-0 flex-1 space-y-2">
          <CloudRelayKeyBadges metadata={item} />
          <p className="flex flex-wrap items-center gap-2 text-xs text-fg-2">
            <span className="font-mono">{item.maskedKey}</span>
            <span>{t(`cloudrelay.keyStatus.${state}`)}</span>
          </p>
        </div>
        <Button variant="outline" size="sm" onClick={() => onCopy(item.id)}>
          <Copy aria-hidden="true" className="size-3.5" />
          {t("cloudrelay.copyKey")}
        </Button>
      </div>
      {available.length > 0 && (
        <div
          className="flex flex-wrap gap-1.5"
          aria-label={t("cloudrelay.compatibleClients")}
        >
          {available.map(({ appId, reason }) => (
            <Button
              key={appId}
              variant="ghost"
              size="sm"
              onClick={() => onOpenClient(appId)}
            >
              {clientDisplayName(appId)}
              {recommendedClients.has(appId) && (
                <span className="inline-flex shrink-0 items-center gap-1 text-caption font-semibold text-action-text">
                  <Star aria-hidden="true" className="size-3" />
                  {t("cloudrelay.recommended")}
                </span>
              )}
              {reason === "requiresRouting" && (
                <span className="text-xs text-fg-2">
                  {t("cloudrelay.reasons.requiresRouting")}
                </span>
              )}
            </Button>
          ))}
        </div>
      )}
      {unavailable.length > 0 && (
        <details className="text-xs text-fg-2">
          <summary className="cursor-pointer py-0.5 focus-visible:outline-ring">
            {t("cloudrelay.unavailableClients", { count: unavailable.length })}
          </summary>
          <ul className="mt-1 grid gap-1 sm:grid-cols-2">
            {unavailable.map(({ appId, reason }) => (
              <li key={appId} className="flex flex-wrap gap-x-1.5">
                <span className="font-medium">
                  {clientDisplayName(appId)}
                  <span aria-hidden="true"> ·</span>
                </span>
                <span>
                  {t(`cloudrelay.reasons.${reason || "unsupportedProtocol"}`, {
                    defaultValue: t("cloudrelay.reasons.unsupportedProtocol"),
                  })}
                </span>
              </li>
            ))}
          </ul>
        </details>
      )}
    </li>
  );
}
