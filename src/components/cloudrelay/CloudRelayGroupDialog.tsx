import { type ReactNode, useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Check, ExternalLink, Loader2, Search } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { toast } from "@/lib/toast";
import {
  cloudRelayApi,
  cloudRelayErrorKey,
  type CloudRelayGroup,
  type CloudRelayKey,
  type CloudRelayStatus,
} from "@/lib/api/cloudrelay";
import { cn } from "@/lib/utils";
import { type ConsoleProps, useCopy } from "@/lib/api/relayConsole";
import {
  formatRate,
  GroupMeter,
  GroupAvailabilityScope,
  type GroupInfo,
  type GroupOrder,
  GroupSort,
  orderedGroups,
  RateDetails,
  useGroupDirectory,
} from "./console/ChannelsGroups";
import { subscribeWindowFocus } from "@/lib/windowActivity";
import {
  CloudRelayGroupBadge,
  CloudRelayRate,
  cloudRelayPlatformName,
} from "./CloudRelayKeyBadges";

interface CloudRelayGroupDialogProps {
  item: CloudRelayKey;
  consoleStatus?: ConsoleProps["status"];
  groupStatus?: CloudRelayStatus;
  accountId: string;
  generation: number;
  canChangeGroup: boolean;
  onChange: (
    generation: number,
    keyId: string,
    groupId: string,
  ) => Promise<boolean>;
  onSync: () => Promise<CloudRelayStatus>;
  onOpenWebsite: () => Promise<unknown>;
  onClose: () => void;
}

function EnhancedOptions({
  status,
  options,
  pending,
  renderOption,
}: {
  status: ConsoleProps["status"];
  options: CloudRelayGroup[];
  pending: boolean;
  renderOption: (group: CloudRelayGroup, info: GroupInfo) => ReactNode;
}) {
  const c = useCopy();
  const [order, setOrder] = useState<GroupOrder>("default");
  const { entries, infoFor, rates } = useGroupDirectory(status);
  const byId = new Map(
    entries.map((entry) => [String(entry.group.id), entry] as const),
  );
  // Keep the desktop command's per-Key allowlist even if the console is stale.
  const rows = options.map((option) => {
    const match = byId.get(option.id);
    const info =
      match?.group.platform === option.platform
        ? match
        : infoFor({
            ...option,
            id: Number(option.id),
            rate_multiplier: Number(option.rateMultiplier),
          });
    return { ...info, option };
  });

  return (
    <>
      <div className="sticky top-0 z-10 bg-surface px-2 pb-1">
        <GroupSort value={order} onChange={setOrder} disabled={pending} />
        {rates.isError && (
          <p className="text-caption text-warning-text">
            {c(
              "专属倍率加载失败，显示分组倍率。",
              "Personal rates unavailable. Showing group rates.",
            )}
          </p>
        )}
      </div>
      {orderedGroups(rows, order).map((row) => renderOption(row.option, row))}
    </>
  );
}

export function CloudRelayGroupDialog({
  item,
  consoleStatus,
  groupStatus,
  accountId,
  generation,
  canChangeGroup,
  onChange,
  onSync,
  onOpenWebsite,
  onClose,
}: CloudRelayGroupDialogProps) {
  const { t } = useTranslation();
  const c = useCopy();
  const [search, setSearch] = useState("");
  const [pending, setPending] = useState(false);
  const [savedGroup, setSavedGroup] = useState<string>();
  const [websiteOpened, setWebsiteOpened] = useState(false);
  const [error, setError] = useState<string>();
  const busy = useRef(false);
  const trigger = useRef(document.activeElement);
  const actions = useRef({ onSync, onClose });
  actions.current = { onSync, onClose };

  const groups = useQuery({
    queryKey: ["cloudrelay", "key-groups", accountId, item.id, generation],
    queryFn: () => cloudRelayApi.listKeyGroups(generation, item.id),
    enabled: canChangeGroup && !savedGroup,
    retry: false,
  });
  const keyword = search.trim().toLocaleLowerCase();
  const options = groups.data?.filter((group) =>
    [
      group.name,
      group.description,
      cloudRelayPlatformName(group.platform, t),
    ].some((value) => value?.toLocaleLowerCase().includes(keyword)),
  );

  const consoleSession =
    consoleStatus?.account.id === accountId &&
    consoleStatus.generation === generation
      ? consoleStatus
      : undefined;

  const session = groupStatus ?? consoleStatus;
  const changeBlocked =
    !canChangeGroup ||
    !!session?.syncing ||
    (!!session &&
      (session.generation !== generation || session.account?.id !== accountId));

  const change = async (group: CloudRelayGroup) => {
    if (busy.current || changeBlocked || group.id === item.groupId) return;
    busy.current = true;
    setPending(true);
    setError(undefined);
    try {
      if (await onChange(generation, item.id, group.id)) {
        toast.success(t("cloudrelay.groupEditor.changed"));
        onClose();
      } else {
        setSavedGroup(group.id);
      }
    } catch (failure) {
      setError(
        failure === "staleSession"
          ? t("cloudrelay.groupEditor.stale")
          : t(cloudRelayErrorKey(failure)),
      );
      if (failure === "staleSession") void groups.refetch();
    } finally {
      busy.current = false;
      setPending(false);
    }
  };

  useEffect(() => {
    if (!websiteOpened) return;
    const syncAfterWebsite = async () => {
      if (busy.current) return;
      busy.current = true;
      setPending(true);
      setError(undefined);
      try {
        const status = await actions.current.onSync();
        const updated = status.keys.find((key) => key.id === item.id);
        if (status.error || status.account?.id !== accountId || !updated) {
          setError(t(cloudRelayErrorKey(status.error)));
        } else if (
          updated.groupId !== item.groupId ||
          updated.groupName !== item.groupName
        ) {
          toast.success(t("cloudrelay.groupEditor.changed"));
          actions.current.onClose();
        }
      } catch (failure) {
        setError(t(cloudRelayErrorKey(failure)));
      } finally {
        busy.current = false;
        setPending(false);
      }
    };
    return subscribeWindowFocus(() => void syncAfterWebsite());
  }, [accountId, item.id, item.groupId, item.groupName, websiteOpened, t]);

  const retrySync = async () => {
    if (busy.current) return;
    busy.current = true;
    setPending(true);
    setError(undefined);
    try {
      const status = await onSync();
      if (
        !status.error &&
        status.account?.id === accountId &&
        status.keys.some(
          (key) =>
            key.id === item.id && (!savedGroup || key.groupId === savedGroup),
        )
      ) {
        toast.success(t("cloudrelay.groupEditor.synced"));
        onClose();
      } else {
        setError(t(cloudRelayErrorKey(status.error)));
      }
    } catch (failure) {
      setError(t(cloudRelayErrorKey(failure)));
    } finally {
      busy.current = false;
      setPending(false);
    }
  };

  const renderOption = (group: CloudRelayGroup, info?: GroupInfo) => {
    const selected = group.id === item.groupId;
    return (
      <button
        key={group.id}
        type="button"
        aria-pressed={selected}
        disabled={pending || changeBlocked}
        onClick={() => void change(group)}
        className={cn(
          "flex w-full items-center gap-2 rounded-control border-b border-border p-2 text-start outline-ring last:border-b-0 hover:bg-subtle focus-visible:outline disabled:opacity-60",
          selected && "bg-direct-soft",
        )}
      >
        <span className="min-w-0 flex-1">
          <CloudRelayGroupBadge
            metadata={{ groupName: group.name, platform: group.platform }}
          />
          {group.description && (
            <span
              className="mt-0.5 block truncate px-2 text-caption text-fg-2"
              title={group.description}
            >
              {group.description}
            </span>
          )}
          {info && (
            <span className="block px-2">
              <RateDetails rate={info.rate} compact />
            </span>
          )}
        </span>
        <GroupMeter
          groupId={group.id}
          platform={group.platform}
          health={info?.health}
        />
        <span className="flex w-[76px] shrink-0 justify-center">
          <CloudRelayRate
            platform={group.platform}
            rate={info ? formatRate(info.rate.current) : group.rateMultiplier}
          />
        </span>
        <span className="flex size-4 shrink-0 items-center justify-center">
          {selected && (
            <Check aria-hidden="true" className="size-4 text-direct-text" />
          )}
        </span>
      </button>
    );
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !pending) onClose();
      }}
    >
      <DialogContent
        zIndex="top"
        className={cn(
          "w-[calc(100%-2rem)]",
          canChangeGroup ? "max-w-[32rem]" : "max-w-[28rem]",
        )}
        onCloseAutoFocus={(event) => {
          if (
            trigger.current instanceof HTMLElement &&
            trigger.current.isConnected
          ) {
            event.preventDefault();
            trigger.current.focus();
          }
        }}
      >
        <DialogHeader>
          <DialogTitle>{t("cloudrelay.groupEditor.title")}</DialogTitle>
          <DialogDescription className="break-words">
            {item.name} · {item.groupName || t("cloudrelay.ungrouped")}
            {canChangeGroup && !savedGroup && (
              <span className="block text-caption">
                {c(
                  "使用这把密钥的所有应用都会一起换组。",
                  "All apps using this key will switch groups together.",
                )}
              </span>
            )}
          </DialogDescription>
        </DialogHeader>
        {savedGroup ? (
          <p role="status" className="px-6 py-3 text-body text-warning-text">
            {t("cloudrelay.groupEditor.syncFailed")}
          </p>
        ) : canChangeGroup ? (
          <>
            <div className="relative mx-6 mb-2">
              <Search
                aria-hidden="true"
                className="pointer-events-none absolute start-2.5 top-1/2 size-4 -translate-y-1/2 text-fg-3"
              />
              <Input
                aria-label={t("cloudrelay.groupEditor.search")}
                placeholder={t("cloudrelay.groupEditor.search")}
                className="ps-8"
                value={search}
                onChange={(event) => setSearch(event.target.value)}
                disabled={pending}
              />
            </div>
            <div
              className={cn(
                "min-h-0 overflow-y-auto px-4",
                consoleSession ? "max-h-[52vh]" : "max-h-72",
              )}
            >
              {groups.isPending && (
                <p role="status" className="px-2 py-4 text-caption text-fg-2">
                  {t("common.loading")}
                </p>
              )}
              {groups.isError && (
                <div className="flex items-center justify-between gap-2 px-2 py-2">
                  <p role="alert" className="text-caption text-danger-text">
                    {t(cloudRelayErrorKey(groups.error))}
                  </p>
                  <Button
                    variant="neutral"
                    size="compact"
                    disabled={groups.isFetching}
                    onClick={() => void groups.refetch()}
                  >
                    {t("common.retry")}
                  </Button>
                </div>
              )}
              {options?.length === 0 && (
                <p className="px-2 py-4 text-caption text-fg-2">
                  {t("cloudrelay.groupEditor.empty")}
                </p>
              )}
              <GroupAvailabilityScope
                status={
                  options?.length &&
                  groupStatus?.generation === generation &&
                  groupStatus.account?.id === accountId
                    ? groupStatus
                    : consoleSession
                }
              >
                {consoleSession && options ? (
                  <EnhancedOptions
                    status={consoleSession}
                    options={options}
                    pending={pending}
                    renderOption={renderOption}
                  />
                ) : (
                  options?.map((group) => renderOption(group))
                )}
              </GroupAvailabilityScope>
            </div>
          </>
        ) : (
          <div className="space-y-3 px-6 py-2">
            <p className="text-body text-fg-2">
              {t("cloudrelay.groupEditor.websiteHint")}
            </p>
            <Button
              variant="neutral"
              disabled={pending}
              onClick={() => {
                setError(undefined);
                void onOpenWebsite()
                  .then(() => setWebsiteOpened(true))
                  .catch((failure) => setError(t(cloudRelayErrorKey(failure))));
              }}
            >
              <ExternalLink aria-hidden="true" className="size-4" />
              {t("cloudrelay.groupEditor.openWebsite")}
            </Button>
          </div>
        )}
        {error && (
          <p role="alert" className="px-6 pt-2 text-caption text-danger-text">
            {error}
          </p>
        )}
        <DialogFooter>
          {pending && (
            <span
              role="status"
              className="me-auto flex items-center gap-2 text-caption text-fg-2"
            >
              <Loader2
                aria-hidden="true"
                className="size-4 motion-safe:animate-spin"
              />
              {t("cloudrelay.syncing")}
            </span>
          )}
          <Button variant="neutral" disabled={pending} onClick={onClose}>
            {t("common.close")}
          </Button>
          {(savedGroup || websiteOpened) && (
            <Button
              variant="solid"
              disabled={pending}
              onClick={() => void retrySync()}
            >
              {t("cloudrelay.sync")}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
