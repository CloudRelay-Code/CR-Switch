import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { fieldClass, Input } from "@/components/ui/input";
import { cursorGatewayApi, type CursorGateway } from "@/lib/api/cursorGateway";
import {
  appendPage,
  newObservationRows,
  nextPageCursor,
  type GatewayFilter,
  type GatewayObservation,
  type GatewayTotals,
} from "@/lib/api/cursorObservations";
import {
  gatewayProblem,
  useCursorGatewayText,
  type CursorGatewayText,
} from "@/i18n/cursorGateway";
import { useCursorUsageText, type CursorUsageText } from "@/i18n/cursorUsage";
import { CursorGatewayBalance } from "./CursorGatewayBalance";
import {
  ObservationRecords,
  ObservationTotals,
} from "./CursorObservationDetails";

interface Filters {
  model: string;
  provider: string;
  session: string;
  from: string;
  before: string;
}
const EMPTY: Filters = {
  model: "",
  provider: "",
  session: "",
  from: "",
  before: "",
};
function checkedFilter(fields: Filters): GatewayFilter | undefined {
  const out: GatewayFilter = {};
  for (const k of ["model", "provider", "session"] as const)
    if (fields[k].trim()) out[k] = fields[k].trim();
  for (const k of ["from", "before"] as const)
    if (fields[k]) {
      const value = new Date(fields[k]).getTime();
      if (!Number.isFinite(value) || value < 0) return undefined;
      out[k] = String(value);
    }
  if (out.from && out.before && Number(out.from) >= Number(out.before))
    return undefined;
  return out;
}
function GatewayUsage({
  gateway,
  text,
  common,
  locale,
}: {
  gateway: CursorGateway;
  text: CursorUsageText;
  common: CursorGatewayText;
  locale: string;
}) {
  const [fields, setFields] = useState<Filters>(EMPTY);
  const [filter, setFilter] = useState<GatewayFilter>({});
  const [snapshot, setSnapshot] = useState<GatewayFilter>();
  const [rows, setRows] = useState<GatewayObservation[]>([]);
  const [cursor, setCursor] = useState<number>();
  const [totals, setTotals] = useState<GatewayTotals>();
  const [grouped, setGrouped] = useState(false);
  const [loading, setLoading] = useState(false),
    [paging, setPaging] = useState(false),
    [exporting, setExporting] = useState(false),
    [saving, setSaving] = useState(false);
  const [error, setError] = useState(""),
    [path, setPath] = useState("");
  const generation = useRef(0),
    exportGeneration = useRef(0),
    exportLock = useRef(false),
    pageLock = useRef(false);
  function invalidate() {
    ++generation.current;
    ++exportGeneration.current;
    exportLock.current = false;
    pageLock.current = false;
    setRows([]);
    setTotals(undefined);
    setSnapshot(undefined);
    setCursor(undefined);
    setPaging(false);
    setExporting(false);
    setSaving(false);
    setError("");
    setPath("");
  }
  useEffect(() => {
    invalidate();
    const current = generation.current;
    // A shared upper time bound keeps summary, later pages and export on one observation window.
    const constraint = {
      ...filter,
      before: String(
        Math.min(Number(filter.before ?? Infinity), Date.now() + 1),
      ),
    };
    setLoading(true);
    Promise.all([
      cursorGatewayApi.requests(gateway.id, { ...constraint, limit: "50" }),
      cursorGatewayApi.usage(gateway.id, constraint),
    ])
      .then(([page, summary]) => {
        if (generation.current !== current) return;
        const next = nextPageCursor(undefined, page.nextCursor);
        setRows(appendPage([], page.rows));
        setCursor(next);
        setTotals(summary);
        setSnapshot(constraint);
      })
      .catch((e) => {
        if (generation.current === current) setError(gatewayProblem(e, common));
      })
      .finally(() => {
        if (generation.current === current) setLoading(false);
      });
    return () => {
      ++generation.current;
      ++exportGeneration.current;
    };
  }, [gateway.id, filter, common]);
  function apply(values: Filters) {
    const parsed = checkedFilter(values);
    if (!parsed) {
      setError(text.invalidRange);
      return;
    }
    invalidate();
    setFields(values);
    setFilter(parsed);
    setLoading(true);
  }
  async function loadNext() {
    if (
      cursor === undefined ||
      !snapshot ||
      pageLock.current ||
      exportLock.current
    )
      return;
    const current = generation.current;
    pageLock.current = true;
    setPaging(true);
    setError("");
    try {
      const page = await cursorGatewayApi.requests(gateway.id, {
        ...snapshot,
        cursor: String(cursor),
        limit: "50",
      });
      if (generation.current !== current) return;
      const next = nextPageCursor(cursor, page.nextCursor);
      setRows((prev) => appendPage(prev, page.rows));
      setCursor(next);
    } catch (e) {
      if (generation.current === current) setError(gatewayProblem(e, common));
    } finally {
      if (generation.current === current) {
        pageLock.current = false;
        setPaging(false);
      }
    }
  }
  function cancelExport() {
    ++exportGeneration.current;
    exportLock.current = false;
    setExporting(false);
    setSaving(false);
  }
  async function exportRows() {
    if (!snapshot || !rows.length || exportLock.current || pageLock.current)
      return;
    const current = ++exportGeneration.current;
    exportLock.current = true;
    setExporting(true);
    setError("");
    setPath("");
    try {
      const all = [...rows];
      const seen = new Set(rows.map((row) => row.requestId));
      let next = cursor;
      while (next !== undefined) {
        const page = await cursorGatewayApi.requests(gateway.id, {
          ...snapshot,
          cursor: String(next),
          limit: "200",
        });
        if (exportGeneration.current !== current) return;
        const cursorAfter = nextPageCursor(next, page.nextCursor);
        const additions = newObservationRows(page.rows, seen);
        if (cursorAfter !== undefined && !additions.length)
          throw new Error("cursorGatewayInvalidResponse");
        all.push(...additions);
        next = cursorAfter;
      }
      if (exportGeneration.current !== current) return;
      setSaving(true);
      const saved = await cursorGatewayApi.saveExport(all);
      if (saved && exportGeneration.current === current) setPath(saved);
    } catch (e) {
      if (exportGeneration.current === current)
        setError(gatewayProblem(e, common));
    } finally {
      if (exportGeneration.current === current) {
        exportLock.current = false;
        setExporting(false);
        setSaving(false);
      }
    }
  }
  const hasFilter = Object.keys(filter).length > 0;
  return (
    <section aria-label={gateway.name} className="space-y-4">
      <div className="break-all font-mono text-caption text-fg-2">
        {gateway.address}
      </div>
      <form
        className="space-y-2"
        onSubmit={(e) => {
          e.preventDefault();
          apply(fields);
        }}
      >
        <div className="grid gap-2 sm:grid-cols-3">
          {(["model", "provider", "session", "from", "before"] as const).map(
            (k) => (
              <label key={k} className="grid min-w-0 gap-1">
                {text[k]}
                <Input
                  type={
                    k === "from" || k === "before" ? "datetime-local" : "text"
                  }
                  maxLength={512}
                  value={fields[k]}
                  onChange={(e) =>
                    setFields((prev) => ({ ...prev, [k]: e.target.value }))
                  }
                />
              </label>
            ),
          )}
        </div>
        <div className="flex flex-wrap gap-2">
          <Button type="submit" variant="outline">
            {text.apply}
          </Button>
          {(hasFilter || Object.values(fields).some(Boolean)) && (
            <Button type="button" variant="quiet" onClick={() => apply(EMPTY)}>
              {text.reset}
            </Button>
          )}
        </div>
      </form>
      {error && (
        <p role="alert" className="text-danger">
          {error}
        </p>
      )}
      {loading && <p role="status">{common.loading}</p>}
      {totals && (
        <ObservationTotals totals={totals} text={text} locale={locale} />
      )}
      {snapshot &&
        (rows.length ? (
          <section aria-label={text.list} className="space-y-2">
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="grow font-semibold">{text.list}</h3>
              <Button
                size="sm"
                variant="quiet"
                onClick={() => setGrouped((v) => !v)}
              >
                {grouped ? text.byRequest : text.group}
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={exporting || paging}
                onClick={exportRows}
              >
                {text.export}
              </Button>
              {exporting && !saving && (
                <Button size="sm" variant="quiet" onClick={cancelExport}>
                  {text.exportCancel}
                </Button>
              )}
            </div>
            <ObservationRecords
              rows={rows}
              grouped={grouped}
              text={text}
              common={common}
              locale={locale}
              chooseSession={(session) => apply({ ...fields, session })}
            />
            {cursor !== undefined && (
              <Button
                variant="outline"
                disabled={paging || exporting}
                onClick={loadNext}
              >
                {text.loadMore}
              </Button>
            )}
            {path && (
              <p role="status" className="break-all">
                {text.savedExport} · <span>{path}</span>
              </p>
            )}
          </section>
        ) : (
          <p>{hasFilter ? text.noMatch : text.empty}</p>
        ))}
      <CursorGatewayBalance
        gatewayId={gateway.id}
        locale={locale}
        text={text}
        common={common}
      />
    </section>
  );
}
export function CursorUsageSource() {
  const { text, locale } = useCursorUsageText(),
    common = useCursorGatewayText();
  const [gateways, setGateways] = useState<CursorGateway[]>([]),
    [id, setId] = useState(""),
    [error, setError] = useState("");
  const [reload, setReload] = useState(0);
  useEffect(() => {
    let active = true;
    const refresh = () => setReload((v) => v + 1);
    window.addEventListener("cursor-gateways-changed", refresh);
    cursorGatewayApi
      .list()
      .then((v) => {
        if (active) {
          setGateways(v);
          setId((old) => (v.some((g) => g.id === old) ? old : ""));
          setError("");
        }
      })
      .catch((e) => {
        if (active) setError(gatewayProblem(e, common));
      });
    return () => {
      active = false;
      window.removeEventListener("cursor-gateways-changed", refresh);
    };
  }, [reload, common]);
  const gateway = gateways.find((g) => g.id === id);
  return (
    <div className="space-y-4 rounded-panel border border-border bg-surface p-4 text-body text-fg-1">
      <label className="grid max-w-md gap-1">
        {text.origin}
        <select
          className={fieldClass + " h-control"}
          value={gateway?.id ?? ""}
          onChange={(e) => setId(e.target.value)}
        >
          <option value="">{text.direct}</option>
          {gateways.map((g) => (
            <option key={g.id} value={g.id}>
              {g.name}
            </option>
          ))}
        </select>
      </label>
      {error && (
        <div className="flex items-center gap-2">
          <p role="alert" className="text-danger">
            {error}
          </p>
          <Button variant="quiet" onClick={() => setReload((v) => v + 1)}>
            {common.refresh}
          </Button>
        </div>
      )}
      {gateway ? (
        <GatewayUsage
          key={gateway.id}
          gateway={gateway}
          text={text}
          common={common}
          locale={locale}
        />
      ) : (
        <p>{text.unobserved}</p>
      )}
    </div>
  );
}
