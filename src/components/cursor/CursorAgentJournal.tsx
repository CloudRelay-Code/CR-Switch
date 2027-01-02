import { useEffect, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { useCursorAgentText } from "@/i18n/cursorAgent";
import { useCursorGatewayText } from "@/i18n/cursorGateway";
import { cursorAgentApi, type AgentRecord } from "@/lib/api/cursorAgent";
import { useCursorUsageText, type CursorUsageText } from "@/i18n/cursorUsage";
import { useAgentRead } from "./useCursorAgent";

export function resultFormatter(
  usage: CursorUsageText,
  text: ReturnType<typeof useCursorAgentText>,
) {
  const reasons = new Map([
    ["upstream_auth", usage.auth],
    ["upstream_quota", usage.quota],
    ["upstream_rate_limit", usage.rate],
    ["upstream_rejected", usage.invalid],
    ["upstream_unavailable", usage.upstream],
    ["upstream_timeout", text.timeout],
    ["stream_interrupted", usage.interrupted],
    ["invalid_stream", text.stream],
    ["invalid_upstream_response", text.stream],
    ["invalid_request", usage.invalid],
    ["invalid_upstream", usage.upstream],
    ["no_eligible_slot", text.noKey],
    ["grant_denied", text.binding],
    ["client_write_failed", text.clientWrite],
    ["canceled", usage.canceled],
  ]);

  return (result: string, code: string | null) => {
    const label =
      result === "succeeded" ||
      result === "failed" ||
      result === "interrupted" ||
      result === "canceled"
        ? usage[result]
        : usage.unknown;
    if (!code) return label;

    const reason = reasons.get(code) ?? usage.unknown;
    return label === reason ? label : label + " · " + reason;
  };
}

export function useAgentJournal(
  active: boolean,
  lastRequestId: string | undefined,
  expanded: boolean,
) {
  const journal = useAgentRead(cursorAgentApi.recent);
  const { refresh } = journal;
  const [clearing, setClearing] = useState<"confirm" | "pending" | "failed">();
  const wasActive = useRef(false);
  const previousRequest = useRef(lastRequestId);

  useEffect(() => {
    // The supervisor publishes this ID after the local write. No need to read
    // the entire history every two seconds while the home card is idle.
    if (
      lastRequestId &&
      lastRequestId !== previousRequest.current &&
      clearing !== "pending"
    ) {
      void refresh();
    }
    previousRequest.current = lastRequestId;
  }, [lastRequestId, clearing, refresh]);

  useEffect(() => {
    // Include cancellations recorded by shutdown between regular polls.
    if (wasActive.current && !active) void refresh();
    wasActive.current = active;
    if (!active || clearing === "pending" || (!expanded && !journal.failed))
      return;
    const timer = window.setInterval(refresh, 2000);
    return () => window.clearInterval(timer);
  }, [active, clearing, refresh, expanded, journal.failed]);

  async function clear() {
    setClearing("pending");
    try {
      await cursorAgentApi.clear();
      journal.replace([]);
      setClearing(undefined);
    } catch {
      setClearing("failed");
    }
  }

  return { ...journal, clearing, setClearing, clear };
}

export function CursorAgentJournal({
  journal,
}: {
  journal: ReturnType<typeof useAgentJournal>;
}) {
  const text = useCursorAgentText();
  const common = useCursorGatewayText();
  const { text: usage, locale } = useCursorUsageText();
  const resultText = useMemo(() => resultFormatter(usage, text), [usage, text]);
  const [limit, setLimit] = useState(10);
  const { refresh, value, clearing, setClearing, clear } = journal;
  const groups = useMemo(() => {
    const turns = new Map<string, AgentRecord[]>();
    for (const record of [...(value ?? [])].sort((a, b) => b.atMs - a.atMs)) {
      const calls = turns.get(record.turn) ?? [];
      calls.unshift(record);
      turns.set(record.turn, calls);
    }
    return Array.from(turns);
  }, [value]);

  return (
    <section
      aria-label={text.journal}
      className="space-y-2 border-t border-border pt-3"
    >
      <div className="flex flex-wrap items-center gap-2">
        <h4 className="grow font-semibold">
          {text.journal} {value?.length ? "(" + value.length + ")" : ""}
        </h4>
        {clearing === "confirm" ? (
          <>
            <Button variant="destructive" size="sm" onClick={clear}>
              {text.confirm}
            </Button>
            <Button
              variant="quiet"
              size="sm"
              onClick={() => setClearing(undefined)}
            >
              {common.cancel}
            </Button>
          </>
        ) : (
          <Button
            size="sm"
            variant="quiet"
            disabled={
              (!value?.length && !journal.failed) || clearing === "pending"
            }
            onClick={() => setClearing("confirm")}
          >
            {text.clear}
          </Button>
        )}
      </div>
      {journal.failed && (
        <div className="flex flex-wrap items-center gap-2">
          <p role="alert" className="text-danger">
            {text.journalError}
          </p>
          <Button variant="quiet" size="sm" onClick={refresh}>
            {common.refresh}
          </Button>
        </div>
      )}
      {clearing === "failed" && (
        <p role="alert" className="text-danger">
          {text.clearError}
        </p>
      )}
      {!journal.failed && !value?.length && (
        <p className="text-fg-2">{value ? text.empty : common.loading}</p>
      )}
      {groups.length > 0 && (
        <div className="max-h-80 space-y-2 overflow-y-auto">
          {groups.slice(0, limit).map(([turn, calls]) => (
            <section
              aria-label={turn}
              key={turn}
              className="space-y-2 break-words rounded-control bg-subtle p-3 text-caption"
            >
              <h5 className="font-semibold">
                {text.turn} · <span className="font-mono">{turn}</span>
              </h5>
              {calls.map((r) => (
                <div
                  role="group"
                  aria-label={r.requestId}
                  key={r.requestId}
                  className="space-y-1 border-t border-border pt-2"
                >
                  <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1 text-fg-2">
                    <span>
                      {usage.requestId}{" "}
                      <span className="font-mono">{r.requestId}</span>
                    </span>
                    <time>{new Date(r.atMs).toLocaleString(locale)}</time>
                    <strong>{resultText(r.result, r.errorCode)}</strong>
                  </div>
                  <ol className="divide-y divide-border">
                    {r.attempts.map((a, i) => (
                      <li
                        className="flex flex-wrap gap-x-3 gap-y-1 py-1 tabular-nums"
                        key={i}
                      >
                        <span className="font-medium">
                          {i + 1}. {a.channelLabel ?? usage.unknown} /{" "}
                          {a.model ?? usage.unknown} /{" "}
                          {a.slotLabel ?? usage.unknown}
                        </span>
                        <span>{resultText(a.result, a.errorCode)}</span>
                        <span>{a.durationMs} ms</span>
                        <span>
                          {usage.inputTokens} {a.inputTokens ?? usage.unknown}
                        </span>
                        <span>
                          {usage.outputTokens} {a.outputTokens ?? usage.unknown}
                        </span>
                      </li>
                    ))}
                  </ol>
                </div>
              ))}
            </section>
          ))}
          {groups.length > limit && (
            <Button
              variant="quiet"
              size="sm"
              onClick={() => setLimit((n) => n + 10)}
            >
              {usage.loadMore}
            </Button>
          )}
        </div>
      )}
    </section>
  );
}
