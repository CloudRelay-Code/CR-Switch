import {
  useEffect,
  useMemo,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import {
  CircleCheck,
  CircleAlert,
  RefreshCw,
  Settings2,
  Square,
} from "lucide-react";
import { ModeTabs, MODE_TONE } from "@/components/providers/mode/ModeTabs";
import { useProviderKeys } from "@/components/cloudrelay/providerKeys";
import type { CardPresentation } from "@/components/providers/presentation";
import { badgeVariants } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { HoverTip } from "@/components/ui/hover-tip";
import { useCursorAgentText } from "@/i18n/cursorAgent";
import { useCursorConnectText } from "@/i18n/cursorConnect";
import { useCursorGatewayText } from "@/i18n/cursorGateway";
import { useCursorUsageText } from "@/i18n/cursorUsage";
import {
  validDraft,
  type AgentProfile,
  type AgentRecord,
  type AgentStatus,
} from "@/lib/api/cursorAgent";
import type { Provider } from "@/types";
import type { AppMode } from "@/types/proxy";
import { cn } from "@/lib/utils";
import { resultFormatter } from "./CursorAgentJournal";
import {
  cursorGroups,
  savedGroups,
  profileMode,
  groupProfile,
  sameModels,
  type GroupPick,
  type CursorGroup,
} from "./cursorGroups";
import type { Channel, useAgentSession } from "./useCursorAgent";

type Client = NonNullable<AgentStatus["clients"]>[number];
const preference = "cursor.agent.client";

export function preferredClient(
  clients: Client[] | undefined,
  selected: string,
) {
  if (!clients?.length) return;
  const manual = clients.find((c) => c.id === selected);
  if (manual) return manual;
  // Only IDs returned by the native installation check are eligible.
  const byVersion = new Intl.Collator("en", { numeric: true });
  return [...clients].sort(
    (a, b) =>
      Number(b.name.startsWith("Cursor")) -
        Number(a.name.startsWith("Cursor")) ||
      byVersion.compare(b.name, a.name),
  )[0];
}

export function clientPreference(next?: string) {
  try {
    if (next) localStorage.setItem(preference, next);
    return localStorage.getItem(preference) ?? "";
  } catch {
    return "";
  }
}

export interface CursorListProps {
  searchSlot: HTMLElement | null;
  cursorCard: (provider: Provider) => CardPresentation;
}

export interface CursorHome {
  expanded: boolean;
  toggle: () => void;
  onSync?: () => Promise<void>;
  loading?: boolean;
  scrollRef?: RefObject<HTMLDivElement>;
  statusSlot?: HTMLElement | null;
  renderList?: (props: CursorListProps) => ReactNode;
}

export function CursorQuickConnect({
  home,
  providers,
  options,
  saved,
  client,
  session,
  last: recorded,
  journalFailed,
  busy,
  loaded,
  canApply,
  hasDraft,
  onApply,
  onQuick,
  problems,
  children,
}: {
  home: CursorHome;
  providers: Record<string, Provider>;
  options: Map<string, Channel>;
  saved: AgentProfile;
  client?: Client;
  session: ReturnType<typeof useAgentSession>;
  last?: AgentRecord;
  journalFailed: boolean;
  busy: boolean;
  loaded: boolean;
  canApply: boolean;
  hasDraft: boolean;
  onApply: (profile: AgentProfile) => Promise<void>;
  onQuick: (pick: GroupPick) => Promise<void>;
  problems: ReactNode;
  children: ReactNode;
}) {
  const { t } = useTranslation();
  const relay = useProviderKeys();
  const ui = useCursorConnectText();
  const agent = useCursorAgentText();
  const common = useCursorGatewayText();
  const { text: usage, locale } = useCursorUsageText();
  const { active, value: status, action } = session;
  const [searchSlot, setSearchSlot] = useState<HTMLDivElement | null>(null);
  const [tab, setTab] = useState<AppMode>();
  const [closing, setClosing] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [syncFailed, setSyncFailed] = useState(false);
  const [drafts, setDrafts] = useState<
    Partial<
      Record<
        AppMode,
        {
          revision: number;
          groups: CursorGroup[];
        }
      >
    >
  >({});
  const mode = profileMode(saved);
  const view = tab ?? mode;
  const groups = useMemo(
    () => cursorGroups(providers, options),
    [providers, options],
  );
  const quick = saved.quick;
  const previous = quick && groups.get(quick.providerId);
  const current =
    previous && previous.groupId === quick?.groupId ? previous : undefined;
  const applied = Object.keys(quick?.modelIds ?? {});
  const attempt = recorded?.attempts.at(-1);
  // A previous group's in-flight completion must not light up this row.
  const differentGroup = !!(
    attempt &&
    quick?.modelIds &&
    applied.length &&
    !Object.values(quick.modelIds).includes(attempt.channelId)
  );
  const last = differentGroup ? undefined : recorded;
  const changed =
    !!current?.groupId &&
    applied.length > 0 &&
    !sameModels(current.models, applied);
  const draft = drafts[view];
  const editing = draft?.revision === saved.revision;
  const selected = editing ? draft.groups : savedGroups(saved, groups, view);
  const staleSelection = selected.some((item) => {
    const now = groups.get(item.providerId);
    return (
      !now ||
      now.groupId !== item.groupId ||
      !sameModels(now.models, item.models)
    );
  });
  const proposed =
    view === "direct" ? undefined : groupProfile(saved, selected, view);
  const canStop = active || session.failed || !!action;
  const waitingForExit = status?.phase === "waitingForExit";
  const starting = action === "start" || status?.phase === "starting";
  const failed =
    session.failed ||
    status?.phase === "failed" ||
    session.problem === "selection" ||
    session.problem === "history";
  const awaitingMenu =
    status?.phase === "waiting" && !status.catalogRequested && !session.problem;
  const [delayed, setDelayed] = useState(false);
  useEffect(() => {
    setDelayed(false);
    if (!awaitingMenu) return;
    const timeout = window.setTimeout(() => setDelayed(true), 30000);
    return () => window.clearTimeout(timeout);
  }, [awaitingMenu, saved.revision]);
  const phases = {
    starting: agent.starting,
    waitingForExit: agent.waitingForExit,
    waiting: ui.waiting,
    stopped: t("mode.noProvider"),
    connected: differentGroup ? ui.waiting : ui.started,
    failed: agent.failed,
  };
  const label = failed
    ? agent.failed
    : status
      ? phases[status.phase]
      : common.loading;
  const actual = last?.attempts.at(-1);
  const succeeded =
    last?.result === "succeeded" && actual?.result === "succeeded";
  const confirmed =
    status?.phase === "connected" &&
    succeeded &&
    !session.problem &&
    !journalFailed &&
    !session.failed;
  const attention =
    failed ||
    (active && (journalFailed || !!session.problem || (!!last && !succeeded)));
  const dot = attention
    ? "bg-danger"
    : starting || status?.phase === "waiting" || waitingForExit
      ? "bg-action motion-safe:animate-pulse"
      : active
        ? MODE_TONE[mode].dot
        : "bg-fg-3";
  const disabled = !canApply || syncing;
  const reason = hasDraft
    ? ui.pending
    : busy || !loaded || syncing
      ? common.loading
      : session.failed
        ? agent.statusError
        : !active && !client
          ? agent.noClient
          : agent.error;

  function cursorCard(provider: Provider): CardPresentation {
    const group = groups.get(provider.id);
    const same = !!group && group === current;
    const models =
      same && !changed && applied.length ? applied : (group?.models ?? []);
    const chips: CardPresentation["chips"] = models.length
      ? [
          {
            key: "models",
            label: ui.count.replace("{n}", String(models.length)),
            tone: "outline",
            title: models.join("\n"),
          },
        ]
      : group
        ? [
            {
              key: "discover",
              label: t("mode.names.direct"),
              tone: "outline",
              title: ui.discover,
            },
          ]
        : [];
    const base = { chips, dim: loaded && !group };
    if (view === "direct") {
      if (active && same && !changed && session.problem !== "binding") {
        return {
          ...base,
          tone: "direct",
          status: confirmed
            ? { dot: "direct", label: t("providerCard.status.inUse") }
            : { dot: "muted", label: ui.selected },
          buttons: [],
        };
      }
      return {
        ...base,
        buttons: [
          {
            key: "switch",
            label: active ? ui.switch : ui.connect,
            disabledReason: disabled
              ? reason
              : !group
                ? agent.emptyGroup
                : undefined,
            onClick: () => {
              if (!group || disabled) return;
              setClosing(false);
              void onQuick({
                providerId: group.providerId,
                groupId: group.groupId,
              });
            },
          },
        ],
      };
    }
    const index = selected.findIndex((item) => item.providerId === provider.id);
    const included = index >= 0;
    const route = view === "route";
    const add = route ? "addToQueue" : "add";
    const remove = route ? "removeFromQueue" : "remove";
    return {
      ...base,
      tone: included ? view : undefined,
      status: included ? { label: String(index + 1), dot: view } : undefined,
      buttons: [
        {
          key: included
            ? route
              ? "queueRemove"
              : "remove"
            : route
              ? "queueAdd"
              : "add",
          label: t(`providerCard.action.${included ? remove : add}`),
          disabledReason:
            busy || !loaded || syncing || hasDraft
              ? reason
              : included || group?.models.length
                ? undefined
                : group
                  ? ui.discover
                  : agent.emptyGroup,
          onClick: () => {
            if (busy || !loaded || syncing || hasDraft) return;
            const next = [...selected];
            if (included) next.splice(index, 1);
            else if (group?.models.length) next.push(group);
            else return;
            setDrafts({
              ...drafts,
              [view]: { revision: saved.revision, groups: next },
            });
          },
        },
      ],
    };
  }

  async function sync() {
    if (!home.onSync || syncing) return;
    setSyncing(true);
    setSyncFailed(false);
    try {
      await home.onSync();
    } catch {
      setSyncFailed(true);
    } finally {
      setSyncing(false);
    }
  }
  const groupName =
    active &&
    current &&
    (providers[current.providerId].meta?.cloudrelay?.groupName ||
      providers[current.providerId].name);
  const badge = (
    <span
      role="status"
      title={client?.name}
      className={cn(
        badgeVariants({ variant: "outline" }),
        "max-w-full gap-1 border-border bg-surface px-2.5 py-1 text-body font-normal",
      )}
    >
      <span
        aria-hidden
        className={cn("me-1 size-1.5 shrink-0 rounded-full", dot)}
      />
      <span className="shrink-0 text-fg-2">{t(`mode.names.${mode}`)}</span>
      <span aria-hidden className="text-fg-3">
        ·
      </span>
      <span className="min-w-0 truncate font-medium text-fg-1">{label}</span>
    </span>
  );
  return (
    <>
      {home.statusSlot && createPortal(badge, home.statusSlot)}
      <ModeTabs
        modes={["direct", "route", "stack"]}
        active={mode}
        view={view}
        onView={setTab}
        help={ui}
        searchSlotRef={setSearchSlot}
        actions={
          <div className="flex shrink-0 items-center gap-1">
            {!home.statusSlot && badge}
            {canStop && (
              <Button
                variant="neutral"
                size="compact"
                disabled={action === "stop"}
                onClick={() => {
                  setClosing(!waitingForExit && !starting);
                  void session.run();
                }}
              >
                <Square size={13} />
                {waitingForExit || starting ? common.cancel : ui.stop}
              </Button>
            )}
            {relay?.status.phase === "signedOut" && (
              <Button
                variant="neutral"
                size="compact"
                onClick={() => relay.open()}
              >
                {t("cloudrelay.signInTitle")}
              </Button>
            )}
            {home.onSync && (
              <HoverTip content={ui.sync}>
                <Button
                  variant="quiet"
                  size="icon-compact"
                  aria-label={ui.sync}
                  onClick={sync}
                  disabled={busy || syncing}
                >
                  <RefreshCw
                    size={15}
                    className={syncing ? "motion-safe:animate-spin" : ""}
                  />
                </Button>
              </HoverTip>
            )}
            <HoverTip content={ui.advanced}>
              <Button
                variant="quiet"
                size="icon-compact"
                aria-label={ui.advanced}
                aria-expanded={home.expanded}
                aria-controls="cursor-advanced"
                className="aria-expanded:bg-subtle"
                onClick={() => {
                  home.toggle();
                  if (!home.expanded)
                    home.scrollRef?.current?.scrollTo({ top: 0 });
                }}
              >
                <Settings2 size={16} strokeWidth={1.75} />
              </Button>
            </HoverTip>
          </div>
        }
      />
      <div
        ref={home.scrollRef}
        id="main-content"
        className="min-h-0 flex-1 overflow-y-auto scroll-stable overflow-x-hidden px-6 pb-12 pt-3 text-body text-fg-1"
      >
        <div className="mb-3 space-y-2 text-caption text-fg-2 empty:hidden">
          {problems}
          {syncFailed && (
            <p role="alert" className="text-danger-text">
              {ui.syncFailed}
            </p>
          )}
          {loaded && ((quick && !current) || staleSelection) && (
            <p role="alert" className="text-danger-text">
              {ui.missing}
            </p>
          )}
          {loaded && !groups.size && <p>{ui.empty}</p>}
          {hasDraft && !home.expanded && <p>{ui.pending}</p>}
          {waitingForExit && <p role="status">{ui.quitHint}</p>}
          {awaitingMenu && delayed && (
            <p role="status" className="text-warning-text">
              {ui.noCatalog}
            </p>
          )}
          {closing && !active && !action && <p>{ui.reopen}</p>}
          {active && journalFailed && (
            <p role="alert" className="text-danger-text">
              {agent.journalError}
            </p>
          )}
          {active && !waitingForExit && (groupName || last) && (
            <div
              aria-live="polite"
              className="flex flex-wrap items-center gap-2"
            >
              {groupName && (
                <span className="max-w-xs truncate font-medium text-fg-1">
                  {groupName}
                </span>
              )}
              {groupName && !session.problem && status?.phase === "waiting" && (
                <span>
                  {status.catalogRequested && <>{ui.catalog} · </>}
                  {ui.picker}
                </span>
              )}
              {last && !journalFailed && (
                <>
                  {succeeded ? (
                    <CircleCheck size={15} className="text-success-text" />
                  ) : (
                    <CircleAlert size={15} className="text-danger-text" />
                  )}
                  <span>
                    {ui.last} ·{" "}
                    {resultFormatter(usage, agent)(
                      last.result,
                      last.errorCode ?? actual?.errorCode ?? null,
                    )}
                  </span>
                  {actual && (
                    <span className="break-words">
                      {actual.channelLabel ?? usage.unknown} ·{" "}
                      {actual.model ?? usage.unknown} · {actual.durationMs} ms
                    </span>
                  )}
                  <time className="ms-auto tabular-nums">
                    {new Date(last.atMs).toLocaleTimeString(locale)}
                  </time>
                </>
              )}
            </div>
          )}
          {view !== "direct" && proposed && (
            <div className="flex flex-wrap items-center gap-3 rounded-control border border-border bg-surface px-3 py-2">
              <div className="min-w-48 flex-1">
                <p>{ui[view]}</p>
                {!!saved.rows.length && <p>{ui.replace}</p>}
                {!!selected.length && !validDraft(proposed) && (
                  <p role="alert" className="text-danger-text">
                    {agent.invalid}
                  </p>
                )}
              </div>
              <span className="tabular-nums">
                {ui.count.replace("{n}", String(proposed.rows.length))}
              </span>
              {editing && (
                <Button
                  variant="quiet"
                  size="compact"
                  disabled={busy}
                  onClick={() => setDrafts({ ...drafts, [view]: undefined })}
                >
                  {common.cancel}
                </Button>
              )}
              <Button
                variant={view}
                size="compact"
                disabled={disabled || staleSelection || !validDraft(proposed)}
                onClick={() => {
                  setClosing(false);
                  void onApply(proposed);
                }}
              >
                {t(`mode.activate.${view}`)}
              </Button>
            </div>
          )}
        </div>
        {children}
        {home.renderList?.({ searchSlot, cursorCard })}
      </div>
    </>
  );
}
