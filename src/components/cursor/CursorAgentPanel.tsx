import { useEffect, useRef, useState, type ReactNode } from "react";
import { Play, Square } from "lucide-react";
import { Button } from "@/components/ui/button";
import { fieldClass } from "@/components/ui/input";
import {
  cursorAgentApi,
  validDraft,
  type AgentProfile,
} from "@/lib/api/cursorAgent";
import {
  agentProblem,
  useCursorAgentText,
  type AgentMessage,
} from "@/i18n/cursorAgent";
import { useCursorGatewayText } from "@/i18n/cursorGateway";
import { useCursorUsageText } from "@/i18n/cursorUsage";
import type { Provider } from "@/types";
import { CursorAgentJournal, useAgentJournal } from "./CursorAgentJournal";
import {
  CursorQuickConnect,
  clientPreference,
  preferredClient,
  type CursorHome,
} from "./CursorQuickConnect";
import { CursorAgentEditor, selectedChannels } from "./CursorAgentEditor";
import {
  useAgentChannels,
  useAgentRead,
  useAgentSession,
} from "./useCursorAgent";

const emptyProfile: AgentProfile = {
  revision: 0,
  strategy: "manual",
  retries: 5,
  control: "native",
  rows: [],
};

export function CursorAgentPanel({
  providers,
  home,
  children,
}: {
  providers: Record<string, Provider>;
  home?: CursorHome;
  children?: ReactNode;
}) {
  const text = useCursorAgentText();
  const common = useCursorGatewayText();
  const { text: usage } = useCursorUsageText();
  const stored = useAgentRead(cursorAgentApi.load);
  const session = useAgentSession();
  const cards = useAgentChannels(providers, common.primary);
  const [draft, setDraft] = useState<AgentProfile>();
  const [client, setClient] = useState(() => (home ? clientPreference() : ""));
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<AgentMessage>();
  const saved = stored.value ?? emptyProfile;
  const profile = draft ?? saved;
  const selected = selectedChannels(profile, cards.options, providers);
  const { value: status, active, action } = session;
  const journal = useAgentJournal(
    active,
    status?.lastRequestId,
    home?.expanded ?? true,
  );
  const clients = status?.clients;
  const target = home
    ? preferredClient(clients, client)
    : clients?.length === 1
      ? clients[0]
      : clients?.find((c) => c.id === client);
  const loaded = stored.value !== undefined && !cards.loading && !stored.failed;
  const problems = new Set<AgentMessage>();
  if (stored.failed) problems.add("loadError");
  if (cards.incomplete) problems.add("cardError");
  if (session.failed) problems.add("statusError");
  if (clients?.length === 0) problems.add("noClient");
  if (saveError) problems.add(saveError);
  if (session.problem) problems.add(session.problem);
  const stale = problems.has("revision");
  const valid =
    loaded &&
    !stale &&
    !cards.incomplete &&
    validDraft(profile) &&
    selected.every((s) => !s.unavailable);
  const busy =
    saving ||
    !!action ||
    status?.phase === "waitingForExit" ||
    status?.phase === "starting";
  const canSave =
    valid && !busy && (draft || saved.quick || problems.has("binding"));
  const canApply =
    loaded &&
    !home?.loading &&
    !busy &&
    !draft &&
    !stale &&
    !session.failed &&
    !cards.incomplete &&
    !!status &&
    (active || !!target);
  const canStart =
    valid &&
    !busy &&
    !draft &&
    !saved.quick &&
    saved.revision > 0 &&
    !problems.has("binding") &&
    !session.failed &&
    (status?.phase === "stopped" || status?.phase === "failed") &&
    (!clients || target);
  const protocol =
    status?.protocol === "inference"
      ? "InferenceService"
      : status?.protocol === "classic"
        ? "AgentService"
        : undefined;

  function edit(next: AgentProfile) {
    setDraft(next);
    setSaveError(undefined);
    session.clearError();
  }

  function retry() {
    if (stored.failed || stale) {
      setDraft(undefined);
      stored.replace(undefined);
      void stored.refresh();
    }
    cards.reload();
    session.clearError(stale);
    setSaveError(undefined);
    void session.refresh();
  }

  async function save() {
    if (!canSave) return;
    setSaving(true);
    setSaveError(undefined);
    try {
      stored.replace(
        await cursorAgentApi.save({ ...profile, quick: undefined }),
      );
      setDraft(undefined);
      session.clearError();
      void session.refresh();
    } catch (e) {
      setSaveError(agentProblem(e, "saveError"));
    } finally {
      setSaving(false);
    }
  }

  async function apply(nextProfile: AgentProfile) {
    if (!canApply) return;
    setSaving(true);
    setSaveError(undefined);
    session.clearError();
    try {
      const next = await cursorAgentApi.save({
        ...nextProfile,
        revision: saved.revision,
      });
      if (!mounted.current) return;
      stored.replace(next);
      if (active) void session.refresh();
      else await session.run({ revision: next.revision, client: target?.id });
    } catch (e) {
      setSaveError(agentProblem(e, "saveError"));
    } finally {
      setSaving(false);
    }
  }

  const diagnostics =
    problems.size > 0 ? (
      <div className="flex flex-wrap items-center gap-2">
        {Array.from(problems, (problem) => (
          <p role="alert" className="text-danger-text" key={problem}>
            {text[problem]}
          </p>
        ))}
        <Button variant="quiet" size="sm" disabled={busy} onClick={retry}>
          {common.refresh}
        </Button>
      </div>
    ) : null;

  const advanced = (
    <div
      id="cursor-advanced"
      hidden={home && !home.expanded}
      className="space-y-4 mb-3"
    >
      {(!home || home.expanded) && (
        <section
          aria-label={text.title}
          className="min-w-0 space-y-3 rounded-panel border border-border bg-surface p-4 text-body text-fg-1"
        >
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="font-semibold">{text.title}</h3>
            <p
              role="status"
              className="flex flex-wrap items-center gap-2 rounded-full bg-subtle px-2.5 py-1 text-caption"
            >
              <span
                className={
                  status?.phase === "connected"
                    ? "text-success-text"
                    : "text-fg-2"
                }
              >
                {session.failed
                  ? usage.unknown
                  : status
                    ? text[status.phase]
                    : common.loading}
              </span>
              {protocol && !session.failed && (
                <span className="font-mono">{protocol}</span>
              )}
            </p>
            {clients?.length === 1 && (
              <span className="text-caption text-fg-2">{clients[0].name}</span>
            )}
            <div className="grow" />
            <Button
              variant="outline"
              size="sm"
              disabled={
                action === "stop" ||
                (status?.phase === "stopped" && !session.failed)
              }
              onClick={() => session.run()}
            >
              <Square aria-hidden="true" size={13} />
              {text.stop}
            </Button>
          </div>
          {status?.phase === "connected" && !session.failed && (
            <p className="text-caption text-fg-2">{text.verify}</p>
          )}
          <p className="text-fg-2">{text.scope}</p>
          {!loaded && !stored.failed && (
            <p className="text-fg-2">{common.loading}</p>
          )}
          {loaded && (
            <fieldset
              disabled={busy || cards.incomplete || stale}
              className="min-w-0 space-y-3"
            >
              <CursorAgentEditor
                profile={profile}
                saved={saved}
                selected={selected}
                options={cards.options}
                change={edit}
              />
            </fieldset>
          )}
          {clients && clients.length > 1 && (
            <label className="grid max-w-md gap-1">
              {text.client}
              <select
                className={fieldClass + " h-control min-w-0"}
                aria-label={text.client}
                value={target?.id ?? ""}
                disabled={active || busy || stale}
                onChange={(e) => {
                  setClient(e.target.value);
                  if (home) clientPreference(e.target.value);
                  session.clearError();
                }}
              >
                {!home && <option value="">{text.choose}</option>}
                {clients.map((c) => (
                  <option value={c.id} key={c.id}>
                    {c.name}
                    {clients.some(
                      (other) => other.id !== c.id && other.name === c.name,
                    ) && " · " + c.id}
                  </option>
                ))}
              </select>
            </label>
          )}
          <p className="text-caption text-fg-2">{text.reopen}</p>
          {!home && diagnostics}
          <div className="flex flex-wrap items-center gap-2">
            <Button variant="outline" disabled={!canSave} onClick={save}>
              {text.save}
            </Button>
            {draft && (
              <Button
                variant="quiet"
                disabled={busy}
                onClick={() => {
                  setDraft(undefined);
                  setSaveError(undefined);
                }}
              >
                {common.cancel}
              </Button>
            )}
            <Button
              disabled={!canStart}
              onClick={() =>
                session.run({ revision: saved.revision, client: target?.id })
              }
            >
              <Play aria-hidden="true" size={14} />
              {text.start}
            </Button>
            {draft && (
              <span className="text-caption text-fg-2">{text.unsaved}</span>
            )}
            {!!saved.revision && !draft && !saved.quick && (
              <span className="text-caption text-fg-2">
                {common.saved} · {common.revision} {saved.revision}
              </span>
            )}
          </div>
          <CursorAgentJournal journal={journal} />
        </section>
      )}
      {children}
    </div>
  );
  if (!home) return advanced;
  return (
    <CursorQuickConnect
      home={home}
      providers={providers}
      options={cards.options}
      saved={saved}
      client={target}
      session={session}
      last={journal.value?.find(
        (row) => row.requestId === status?.lastRequestId,
      )}
      journalFailed={journal.failed}
      busy={busy}
      loaded={loaded && !home.loading}
      canApply={canApply}
      hasDraft={!!draft}
      onApply={apply}
      onQuick={(quick) => apply({ ...emptyProfile, quick })}
      problems={diagnostics}
    >
      {advanced}
    </CursorQuickConnect>
  );
}
