import { useCallback, useEffect, useRef, useState } from "react";
import {
  Check,
  ChevronDown,
  Copy,
  KeyRound,
  Plus,
  RefreshCw,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { APP_DISPLAY_NAME } from "@/components/shell/AppGlyph";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { ProviderSection } from "@/components/providers/presentation";
import { useCloudRelayExpiry } from "@/hooks/useCloudRelayExpiry";
import { hasConsole, useCopy } from "@/lib/api/relayConsole";
import { isCloudRelayKeyRecommended } from "@/lib/cloudrelay/recommendations";
import { cn } from "@/lib/utils";
import { appHas } from "@/config/appSpecs";
import { CloudRelayGroupBadge } from "./CloudRelayKeyBadges";
import { GroupAvailabilityScope, GroupMeter } from "./console/ChannelsGroups";
import { KeyCreate, KeyEdit } from "./console/Keys";
import {
  localConnections,
  matchesApp,
  type ProviderKeys,
  useProviderKeys,
} from "./providerKeys";
import type { CloudRelayKey } from "@/lib/api/cloudrelay";

export function AddRelayProvider({ onClose }: { onClose: () => void }) {
  const relay = useProviderKeys();
  const c = useCopy();
  if (!relay || appHas(relay.app, "manualSetup")) return null;
  return (
    <div className="flex shrink-0 flex-wrap items-center gap-3 border-b border-border px-6 py-3">
      <KeyRound aria-hidden className="size-4 text-fg-2" />
      <span className="flex-1 text-body font-medium text-fg-1">CloudRelay</span>
      <Button
        type="button"
        variant="neutral"
        size="compact"
        onClick={() => {
          onClose();
          relay.open();
        }}
      >
        {!relay.status.account
          ? c("登录 CloudRelay", "Sign in to CloudRelay")
          : hasConsole(relay.status)
            ? c("选择或新建密钥", "Choose or create a key")
            : c("选择密钥", "Choose key")}
      </Button>
    </div>
  );
}

function KeyActions({
  relay,
  item,
}: {
  relay: ProviderKeys;
  item: CloudRelayKey;
}) {
  const { status, app } = relay;
  const c = useCopy();
  return (
    <>
      <Button
        type="button"
        variant="ghost"
        size="compact"
        disabled={
          status.syncing ||
          item.status !== "active" ||
          Boolean(item.expiresAt && !(Date.parse(item.expiresAt) > Date.now()))
        }
        onClick={() => relay.copy(item.id)}
      >
        <Copy className="size-3.5" aria-hidden />
        {c("复制", "Copy")}
      </Button>
      {hasConsole(status) && (
        <KeyEdit
          status={status}
          item={item}
          scopeApp={app}
          refresh={relay.refresh}
          navigate={relay.close}
          trigger={
            <Button
              type="button"
              variant="neutral"
              size="compact"
              disabled={status.syncing}
            >
              {c("密钥设置", "Key settings")}
            </Button>
          }
        />
      )}
    </>
  );
}

// Local model edits stay in the provider form. Secret values never enter it.
export function ProviderKeyField({ providerId }: { providerId: string }) {
  const relay = useProviderKeys();
  const { t } = useTranslation();
  const c = useCopy();
  const item = relay?.status.keys.find((key) => key.providerId === providerId);
  if (!relay || !item)
    return (
      <p className="mb-4 text-caption text-fg-2">
        {t("cloudrelay.managedConnection")}
      </p>
    );
  const others = localConnections(item, relay.app);
  return (
    <div className="mb-4 space-y-1 border-b border-border pb-3">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2 text-body">
        <span className="font-medium">CloudRelay API Key</span>
        <Button
          type="button"
          variant="neutral"
          size="compact"
          aria-haspopup="dialog"
          aria-label={c(
            `选择密钥，当前为${item.name}`,
            `Choose key, currently ${item.name}`,
          )}
          className="min-w-0 max-w-full"
          onClick={() => relay.open({ keyId: item.id })}
        >
          <span className="truncate">{item.name}</span>
          <span className="font-mono text-caption text-fg-2">
            {item.maskedKey}
          </span>
          <ChevronDown aria-hidden className="size-3.5 shrink-0" />
        </Button>
        <CloudRelayGroupBadge metadata={item} />
        <div className="ms-auto flex items-center gap-2">
          <KeyActions relay={relay} item={item} />
        </div>
      </div>
      {others && (
        <p className="text-caption text-fg-2">
          {c(`${others} 也在使用这把密钥。`, `Also used by ${others}.`)}
        </p>
      )}
    </div>
  );
}

// Reuse the actual row action, including route confirmations and additive clients.
// Never turn a remove/disable button into a key picker action.
const connectActions = new Set([
  "switch",
  "exitAndUse",
  "routeHere",
  "queueAdd",
  "add",
  "enable",
]);

export function ProviderKeyPicker({
  relay,
  sections,
}: {
  relay: ProviderKeys;
  sections: ProviderSection[];
}) {
  const { app, status, selection } = relay;
  const c = useCopy();
  const { t } = useTranslation();
  const [search, setSearch] = useState("");
  const [picked, setPicked] = useState(selection?.keyId);
  const [syncError, setSyncError] = useState(false);
  const requested = useRef(false);
  const now = useCloudRelayExpiry(status.keys);
  const rows = new Map(
    sections.flatMap((section) =>
      section.items.map((row) => [row.provider.id, row] as const),
    ),
  );
  const choices = status.keys
    .flatMap((item) => {
      const row = item.providerId ? rows.get(item.providerId) : undefined;
      const meta = row?.provider.meta?.cloudrelay;
      if (row && (!meta || meta.detached)) return [];
      if (item.id !== picked && !matchesApp(item, app, now)) return [];
      const reason = meta?.activationDisabledReason;
      const route =
        reason === "requiresRouting" ||
        row?.presentation.chips.some((chip) => chip.key === "needsRoute") ||
        item.clients?.some(
          (client) =>
            client.appId === app && client.reason === "requiresRouting",
        );
      const allowed =
        status.persistent &&
        status.phase === "signedIn" &&
        matchesApp(item, app, now) &&
        (!reason || reason === "requiresRouting");
      const action = allowed
        ? row?.presentation.buttons.find(
            (action) =>
              connectActions.has(action.key) &&
              (action.key !== "switch" ||
                !route ||
                row.presentation.chips.some(
                  (chip) => chip.key === "needsRoute",
                )),
          )
        : undefined;
      const priority = row?.presentation.tone
        ? 0
        : !action
          ? 5
          : route
            ? 4
            : isCloudRelayKeyRecommended(item, app, now)
              ? 1
              : 2;
      return [{ item, row, action, priority, reason, route }];
    })
    .sort((a, b) => a.priority - b.priority);
  const term = search.trim().toLocaleLowerCase();
  const visible = choices.filter(({ item }) =>
    [item.name, item.groupName, item.maskedKey].some((text) =>
      text?.toLocaleLowerCase().includes(term),
    ),
  );
  // A freshly created or explicitly selected key must never silently fall back to another one.
  const selected = picked
    ? visible.find(({ item }) => item.id === picked)
    : selection?.groupId
      ? visible.find(({ item }) => item.groupId === selection.groupId)
      : visible[0];
  const missing = choices.some(({ row }) => !row);
  const sync = useCallback(() => {
    requested.current = true;
    setSyncError(false);
    void relay.refresh().catch(() => setSyncError(true));
  }, [relay.refresh]);
  useEffect(() => {
    if (requested.current || status.syncing || !status.persistent) return;
    if (missing || !status.synchronizedAt || status.phase === "offline") {
      sync();
    }
  }, [
    missing,
    status.persistent,
    status.phase,
    status.syncing,
    status.synchronizedAt,
    sync,
  ]);
  const name = APP_DISPLAY_NAME[app];
  const { action, item } = selected ?? {};
  const otherApps = item && localConnections(item, app);
  const canCreate = hasConsole(status);
  function connectionHint() {
    if (status.syncing) return c("正在同步密钥…", "Syncing keys…");
    if (!status.persistent)
      return c(
        "请先解锁系统凭证存储，再同步。",
        "Unlock your credential store, then sync.",
      );
    if (syncError || status.error || status.phase === "offline")
      return c("同步失败，请重试。", "Sync failed. Try again.");
    if (!choices.length)
      return c(
        `没有可用于 ${name} 的密钥。`,
        `No keys are available for ${name}.`,
      );
    if (!visible.length) return c("没有匹配的密钥。", "No matching keys.");
    if (!selected)
      return selection?.groupId && !picked
        ? c(
            "该分组暂无可用密钥。你可以选择其他分组的密钥。",
            "No key for that group. You can choose a different group here.",
          )
        : c("请选择一把可用的密钥。", "Choose an available key.");
    if (action?.disabledReason) return action.disabledReason;
    if (selected.reason && selected.reason !== "requiresRouting")
      return t(`cloudrelay.reasons.${selected.reason}`, {
        defaultValue: t("cloudrelay.reasons.unsupportedProtocol"),
      });
    if (!selected.row || !matchesApp(selected.item, app, now))
      return c(
        "这把密钥暂时无法连接，请同步后重试。",
        "This key is unavailable. Sync and try again.",
      );
    if (!action && !selected.row.presentation.status)
      return c(
        "请在当前模式的供应商列表中完成配置。",
        "Finish setup in the provider list for this mode.",
      );
    if (selected.route && action?.key === "switch")
      return c(
        "需要开启路由，下一步由你确认。",
        "Routing is needed. Confirm in the next step.",
      );
    if (otherApps)
      return c(`${otherApps} 也在使用这把密钥。`, `Also used by ${otherApps}.`);
  }
  const hint = connectionHint();
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) relay.close();
      }}
    >
      <DialogContent
        zIndex="alert"
        className="w-[calc(100%-2rem)] max-w-[33rem]"
      >
        <DialogHeader>
          <DialogTitle>
            {c(`为 ${name} 选择密钥`, `Choose a key for ${name}`)}
          </DialogTitle>
          <DialogDescription>
            {c(
              `切换密钥只影响 ${name}，其他应用保持不变。`,
              `Switching only affects ${name}. Other apps stay unchanged.`,
            )}
          </DialogDescription>
        </DialogHeader>
        <div className="mx-6 flex flex-wrap items-center justify-between gap-2 pb-2">
          {(choices.length > 5 || search) && (
            <Input
              type="search"
              className="min-w-28 flex-1"
              aria-label={t("cloudrelay.search")}
              placeholder={t("cloudrelay.search")}
              value={search}
              onChange={(event) => setSearch(event.target.value)}
            />
          )}
          {canCreate && (
            <KeyCreate
              status={status}
              forApp={app}
              refresh={relay.refresh}
              navigate={relay.close}
              initialGroupId={selection?.groupId}
              onCreated={(id) => {
                setSearch("");
                setPicked(id);
              }}
              trigger={
                <Button
                  type="button"
                  variant={choices.length ? "neutral" : "solid"}
                  size="compact"
                  disabled={status.syncing}
                >
                  <Plus className="size-3.5" aria-hidden />
                  {c("新建专用密钥", "New dedicated key")}
                </Button>
              }
            />
          )}
          <Button
            type="button"
            size="compact"
            variant="ghost"
            disabled={status.syncing}
            onClick={sync}
          >
            <RefreshCw
              aria-hidden
              className={cn(
                "size-3.5",
                status.syncing && "motion-safe:animate-spin",
              )}
            />
            {c("同步", "Sync")}
          </Button>
        </div>
        <div className="min-h-0 overflow-y-auto px-4">
          <GroupAvailabilityScope status={status}>
            {visible.map(({ item: key, row, route }) => {
              const active = key.id === item?.id;
              return (
                <button
                  key={key.id}
                  type="button"
                  aria-pressed={active}
                  onClick={() => setPicked(key.id)}
                  className={cn(
                    "flex w-full items-center gap-3 rounded-control border-b border-border p-2 text-start outline-ring last:border-b-0 hover:bg-subtle focus-visible:outline",
                    active && "bg-direct-soft",
                  )}
                >
                  <span className="min-w-0 flex-1 space-y-1">
                    <span className="flex items-baseline gap-2">
                      <span className="truncate text-body font-medium">
                        {key.name}
                      </span>
                      <span className="font-mono text-caption text-fg-2">
                        {key.maskedKey}
                      </span>
                    </span>
                    <span className="flex items-center gap-2 text-caption text-fg-2">
                      <CloudRelayGroupBadge metadata={key} />
                      {row?.presentation.status?.label ??
                        (route && c("需路由", "Routing"))}
                    </span>
                  </span>
                  <GroupMeter groupId={key.groupId} platform={key.platform} />
                  <span className="size-4 shrink-0">
                    {active && (
                      <Check aria-hidden className="size-4 text-direct-text" />
                    )}
                  </span>
                </button>
              );
            })}
          </GroupAvailabilityScope>
        </div>
        {hint && (
          <p
            role="status"
            className="break-words px-6 pt-2 text-caption text-fg-2"
          >
            {hint}
          </p>
        )}
        <DialogFooter className="flex-wrap">
          {item && (
            <div className="me-auto flex flex-wrap items-center gap-1">
              <KeyActions relay={relay} item={item} />
              {status.canChangeGroup && (
                <Button
                  variant="ghost"
                  size="compact"
                  type="button"
                  disabled={status.syncing}
                  onClick={() => relay.changeGroup(item.id)}
                >
                  {c("换分组", "Change group")}
                  <ChevronDown aria-hidden className="size-3.5" />
                </Button>
              )}
            </div>
          )}
          <Button variant="neutral" type="button" onClick={relay.close}>
            {t("common.close")}
          </Button>
          {action && (
            <Button
              type="button"
              variant="solid"
              disabled={
                !!action.disabledReason ||
                status.syncing ||
                !!status.error ||
                syncError
              }
              onClick={() => relay.apply(action.onClick)}
            >
              {action.key === "switch"
                ? selected?.route
                  ? c("下一步", "Next")
                  : c("使用此密钥", "Use this key")
                : action.label}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
