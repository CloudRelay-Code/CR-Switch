import { CursorHelp } from "./CursorHelp";
import { Fragment, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  TOKEN_COLUMNS,
  type GatewayObservation,
  type GatewayTotals,
} from "@/lib/api/cursorObservations";
import { type CursorUsageText } from "@/i18n/cursorUsage";
import { type CursorGatewayText } from "@/i18n/cursorGateway";
import { reasonText } from "./CursorRoutingPolicy";

export function formatMetric(
  n: number | null | undefined,
  locale: string,
  unknown: string,
) {
  return typeof n === "number" && Number.isFinite(n)
    ? n.toLocaleString(locale, { maximumFractionDigits: 10 })
    : unknown;
}
function resultText(value: string, text: CursorUsageText) {
  switch (value) {
    case "succeeded":
    case "failed":
    case "interrupted":
    case "canceled":
      return text[value];
    default:
      return text.unknown;
  }
}
function failureText(code: string | undefined, text: CursorUsageText) {
  if (!code) return "";
  if (code === "upstream_auth") return text.auth;
  if (code === "upstream_quota") return text.quota;
  if (code === "upstream_rate_limit") return text.rate;
  if (code === "stream_interrupted") return text.interrupted;
  if (code === "canceled" || code === "client_write_failed")
    return text.canceled;
  if (
    [
      "model_not_found",
      "protocol_mismatch",
      "invalid_request",
      "no_eligible_slot",
    ].includes(code)
  )
    return text.invalid;
  return text.upstream;
}
function Metric({ name, value }: { name: string; value: string }) {
  return (
    <div className="min-w-0">
      <dt className="text-caption text-fg-2">{name}</dt>
      <dd aria-label={name} className="break-words font-medium tabular-nums">
        {value}
      </dd>
    </div>
  );
}
export function ObservationTotals({
  totals,
  text,
  locale,
}: {
  totals: GatewayTotals;
  text: CursorUsageText;
  locale: string;
}) {
  const format = (n: number | null | undefined) =>
    formatMetric(n, locale, text.unknown);
  const costs = Object.entries(totals.estimatedCosts ?? {}).filter(
    ([c, n]) => /^[A-Z]{3,8}$/.test(c) && Number.isFinite(n),
  );
  return (
    <section
      aria-label={text.totals}
      className="space-y-2 border-y border-border py-3"
    >
      <h3 className="font-semibold">{text.totals}</h3>
      <dl className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        <Metric name={text.requests} value={format(totals.requests)} />
        <Metric name={text.attempts} value={format(totals.attempts)} />
        <Metric name={text.withUsage} value={format(totals.withUsage)} />
        {TOKEN_COLUMNS.map((k) => (
          <Metric key={k} name={text[k]} value={format(totals[k])} />
        ))}
        <Metric
          name={text.cost}
          value={
            costs
              .map(([currency, n]) => format(n) + " " + currency)
              .join(" · ") || text.unknown
          }
        />
        <Metric name={text.priced} value={format(totals.pricedAttempts)} />
      </dl>
    </section>
  );
}

function ObservationDetail({
  row,
  text,
  common,
  locale,
}: {
  row: GatewayObservation;
  text: CursorUsageText;
  common: CursorGatewayText;
  locale: string;
}) {
  const format = (n: number | null | undefined) =>
    formatMetric(n, locale, text.unknown);
  const d = row.decision,
    message = failureText(row.errorCode, text);
  return (
    <section aria-label={row.requestId} className="space-y-3 bg-subtle p-3">
      <div>
        {row.sessionHash ? (
          <span className="break-all">
            {text.session} · {row.sessionHash}
          </span>
        ) : (
          text.noSession
        )}
        {(message || row.attempts.some((a) => a.errorCode)) && (
          <div className="flex flex-wrap items-center gap-2">
            {message && <span>{message}</span>}
            <CursorHelp topic="gateway" />
          </div>
        )}
      </div>
      <dl className="grid grid-cols-2 gap-2 sm:grid-cols-5">
        {TOKEN_COLUMNS.map((k) => (
          <Metric key={k} name={text[k]} value={format(row.usage[k])} />
        ))}
      </dl>
      <h4 className="font-semibold">
        {text.attempts} ({row.attempts.length})
      </h4>
      <ol className="divide-y divide-border">
        {row.attempts.map((a, i) => (
          <li className="space-y-1.5 py-2" key={i}>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <span className="font-semibold">{i + 1}.</span>
              <span className="break-all">{a.providerId}</span>
              <span className="font-mono">{a.slotId}</span>
              <span>{resultText(a.result, text)}</span>
              <span>HTTP {a.status || text.unknown}</span>
              {a.errorCode && <span>{failureText(a.errorCode, text)}</span>}
            </div>
            <dl className="grid grid-cols-2 gap-2 md:grid-cols-4">
              <Metric
                name={text.duration}
                value={format(a.durationMs) + " ms"}
              />
              <Metric
                name={text.ttft}
                value={
                  a.ttftMs == null ? text.unknown : format(a.ttftMs) + " ms"
                }
              />
              <Metric
                name={text.cost}
                value={
                  a.estimatedCost == null || !a.currency
                    ? text.unknown
                    : format(a.estimatedCost) + " " + a.currency
                }
              />
              {TOKEN_COLUMNS.map((k) => (
                <Metric key={k} name={text[k]} value={format(a.usage[k])} />
              ))}
            </dl>
          </li>
        ))}
      </ol>
      {d.decisionId && (
        <div className="space-y-1 border-t border-border pt-2">
          <h4 className="font-semibold">{text.decision}</h4>
          <div className="flex flex-wrap gap-2">
            <span className="font-mono">{d.decisionId}</span>
            <span>{d.strategy}</span>
            {d.selectedChannelId && (
              <span>
                {text.selected} · {d.selectedChannelId}
              </span>
            )}
          </div>
          <ul>
            {d.candidates.map((c) => (
              <li
                key={c.channelId}
                className="flex flex-wrap gap-2 text-caption"
              >
                <span>{c.channelId}</span>
                <span>{c.eligible ? common.eligible : common.excluded}</span>
                <span>{c.score}</span>
                {c.reasonCodes.map((reason) => (
                  <span key={reason}>{reasonText(reason, common)}</span>
                ))}
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}
function Table({
  rows,
  text,
  common,
  locale,
}: {
  rows: GatewayObservation[];
  text: CursorUsageText;
  common: CursorGatewayText;
  locale: string;
}) {
  const [expanded, setExpanded] = useState("");
  return (
    <div className="overflow-x-auto">
      <table className="w-full text-left text-body">
        <thead className="border-b border-border text-caption text-fg-2">
          <tr>
            {[
              text.requestId,
              text.timestamp,
              common.publishedModel,
              text.result,
              text.duration,
            ].map((c) => (
              <th scope="col" className="px-2 py-1.5 font-medium" key={c}>
                {c}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <Fragment key={row.requestId}>
              <tr className="border-b border-border align-top">
                <td className="px-2 py-1">
                  <Button
                    size="sm"
                    variant="link"
                    className="h-auto whitespace-normal break-all p-0 text-left font-mono"
                    aria-expanded={expanded === row.requestId}
                    onClick={() =>
                      setExpanded(
                        expanded === row.requestId ? "" : row.requestId,
                      )
                    }
                  >
                    {row.requestId}
                  </Button>
                </td>
                <td className="px-2 py-1.5">
                  {new Date(row.timestampUnixMs).toLocaleString(locale)}
                </td>
                <td className="break-all px-2 py-1.5">
                  {row.modelId || text.unknown}
                </td>
                <td className="px-2 py-1.5">{resultText(row.result, text)}</td>
                <td className="whitespace-nowrap px-2 py-1.5 tabular-nums">
                  {row.durationMs} ms
                </td>
              </tr>
              {expanded === row.requestId && (
                <tr>
                  <td colSpan={5}>
                    <ObservationDetail
                      row={row}
                      text={text}
                      common={common}
                      locale={locale}
                    />
                  </td>
                </tr>
              )}
            </Fragment>
          ))}
        </tbody>
      </table>
    </div>
  );
}
export function ObservationRecords({
  rows,
  grouped,
  text,
  common,
  locale,
  chooseSession,
}: {
  rows: GatewayObservation[];
  grouped: boolean;
  text: CursorUsageText;
  common: CursorGatewayText;
  locale: string;
  chooseSession: (s: string) => void;
}) {
  if (!grouped)
    return <Table rows={rows} text={text} common={common} locale={locale} />;
  const groups = new Map<string, GatewayObservation[]>();
  for (const row of rows) {
    const k = row.sessionHash ?? "";
    const g = groups.get(k);
    if (g) g.push(row);
    else groups.set(k, [row]);
  }
  return (
    <div className="space-y-3">
      {[...groups].map(([session, items]) => (
        <div key={session} className="space-y-1 border-t border-border pt-2">
          {session ? (
            <Button
              size="sm"
              variant="quiet"
              className="h-auto break-all whitespace-normal"
              aria-label={text.viewSession + " " + session}
              onClick={() => chooseSession(session)}
            >
              {text.viewSession} · {session}
            </Button>
          ) : (
            <h4 className="font-medium">{text.noSession}</h4>
          )}
          <Table rows={items} text={text} common={common} locale={locale} />
        </div>
      ))}
    </div>
  );
}
