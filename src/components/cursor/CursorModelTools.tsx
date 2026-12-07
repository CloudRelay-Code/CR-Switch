import { CursorHelp, CursorHelpError } from "./CursorHelp";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { cursorToolsText } from "@/i18n/cursorTools";
import {
  cursorToolsApi,
  type CursorToolModel,
  type CursorToolsState,
} from "@/lib/api/cursorTools";
import type { Provider } from "@/types";

type Labels = ReturnType<typeof cursorToolsText>;

function ModelContext({
  model,
  labels,
  locale,
}: {
  model: CursorToolModel;
  labels: Labels;
  locale: string;
}) {
  const src =
    model.source === "provider"
      ? labels.catalog
      : model.source === "ambiguous"
        ? labels.ambiguous
        : model.source === "family_estimate"
          ? labels.family
          : model.source === "unknown"
            ? labels.unknown
            : labels.builtin;
  const fields: Array<[string, number | undefined]> = [
    [labels.configured, model.configuredWindow],
    [labels.known, model.knownWindow],
    [labels.total, model.reportedWindow],
    [labels.input, model.maxInputTokens],
    [labels.output, model.maxOutputTokens],
  ];
  return (
    <div>
      <span>
        {labels.effective} ·{" "}
        {model.effectiveWindow
          ? model.effectiveWindow.toLocaleString(locale)
          : labels.unknown}
      </span>
      <div className="text-caption text-fg-2">{src}</div>
      {fields
        .filter(([, value]) => value)
        .map(([label, value]) => (
          <div key={label} className="text-caption text-fg-2">
            {label} · {value?.toLocaleString(locale)}
          </div>
        ))}
    </div>
  );
}

function ModelStatus({
  model,
  labels,
  locale,
  testing,
}: {
  model: CursorToolModel;
  labels: Labels;
  locale: string;
  testing: boolean;
}) {
  const { last } = model;
  const disabled = model.manualDisabled
    ? labels.manualOff
    : model.autoDisabled
      ? labels.autoOff
      : "";
  return (
    <div className="space-y-0.5">
      {disabled && <div className="font-medium text-fg-2">{disabled}</div>}
      <div>
        {testing
          ? labels.checking
          : model.stale
            ? labels.stale
            : !last
              ? labels.never
              : last.ok
                ? labels.passed
                : labels.failed}
      </div>
      {last && (
        <>
          <div className="text-caption text-fg-2">
            <time dateTime={last.testedAt}>
              {new Date(last.testedAt).toLocaleString(locale)}
            </time>
            {last.status > 0 && !last.ok && <span> · HTTP {last.status}</span>}
          </div>
          <div className="text-caption text-fg-2" title={last.version}>
            {labels.version} · {last.version.slice(0, 12)}
          </div>
          {last.firstResponseMS != null && (
            <div className="text-caption text-fg-2">
              {labels.firstResponse} · {last.firstResponseMS} ms
            </div>
          )}
          {last.metrics && (
            <div className="text-caption text-fg-2">
              {labels.firstText} · {last.metrics.firstTextTokenMS} ms
              <br />
              {labels.rate} ·{" "}
              {last.metrics.tokensPerSecond.toLocaleString(locale, {
                maximumFractionDigits: 1,
              })}{" "}
              t/s
              {last.metrics.tokensEstimated && <> ({labels.estimated})</>}
              <br />
              {labels.visible} ·{" "}
              {last.metrics.visibleTokensPerSecond.toLocaleString(locale, {
                maximumFractionDigits: 1,
              })}{" "}
              t/s ({labels.estimated})
            </div>
          )}
        </>
      )}
      {last && !last.ok && !testing && <CursorHelp topic="models" />}
    </div>
  );
}

function errorText(reason: unknown, l: Labels) {
  const msg = String(reason);
  if (/cursorHelperUnavailable/.test(msg)) return l.helper;
  if (/credential|untrusted|session|account|keychain/i.test(msg))
    return l.credentials;
  if (msg.includes("cursorProbeStale")) return l.staleAction;
  if (msg.includes("cursorCatalog")) {
    const status = msg.match(/HTTP (\d{3})/);
    return status
      ? l.catalogFailed + " (HTTP " + status[1] + ")"
      : l.catalogFailed;
  }
  return l.failedAction;
}

function ProviderModels({
  providerId,
  labels: l,
  locale,
}: {
  providerId: string;
  labels: Labels;
  locale: string;
}) {
  const [view, setView] = useState<CursorToolsState>();
  const [error, setError] = useState<unknown>();
  const [selected, setSelected] = useState(new Set<string>());
  const [busy, setBusy] = useState<"load" | "catalog" | "test" | "edit" | null>(
    "load",
  );
  const [testing, setTesting] = useState(new Set<string>());
  const [model, setModel] = useState("");
  const [window, setWindow] = useState("");
  const generation = useRef(0);
  const active = useRef<string | null>(null);

  useEffect(() => {
    let live = true;
    const serial = ++generation.current;
    setBusy("load");
    cursorToolsApi
      .state(providerId)
      .then((value) => {
        if (live && serial === generation.current) setView(value);
      })
      .catch((reason) => {
        if (live && serial === generation.current) setError(reason);
      })
      .finally(() => {
        if (live && serial === generation.current) setBusy(null);
      });
    return () => {
      live = false;
      ++generation.current;
      if (active.current)
        void cursorToolsApi.cancel(providerId, active.current).catch(() => {});
      active.current = null;
    };
  }, [providerId]);

  const interrupt = () => {
    ++generation.current;
    const batch = active.current;
    active.current = null;
    setTesting(new Set());
    if (batch) return cursorToolsApi.cancel(providerId, batch);
    return Promise.resolve();
  };

  const action = async (
    kind: "catalog" | "test" | "edit",
    doWork: (version: string) => Promise<CursorToolsState>,
    targets?: string[],
  ) => {
    if (!view) return;
    const oldVersion = view.version;
    const cancel = interrupt();
    const serial = generation.current;
    setBusy(kind);
    setError(undefined);
    try {
      await cancel;
      if (serial !== generation.current) return;
      if (targets) setTesting(new Set(targets));
      const next = await doWork(oldVersion);
      if (
        serial !== generation.current ||
        (kind === "test" && next.version !== oldVersion)
      )
        return;
      setView(next);
      setSelected(
        (prev) =>
          new Set(next.models.filter((m) => prev.has(m.id)).map((m) => m.id)),
      );
    } catch (reason) {
      if (serial === generation.current) setError(reason);
    } finally {
      if (serial === generation.current) {
        active.current = null;
        setTesting(new Set());
        setBusy(null);
      }
    }
  };
  const test = (ids: string[]) =>
    void action(
      "test",
      (version) => {
        const batch = crypto.randomUUID();
        active.current = batch;
        return cursorToolsApi.probe(providerId, version, batch, ids);
      },
      ids,
    );
  const save = async (version: string) => {
    const response = await cursorToolsApi.saveModel(
      providerId,
      version,
      model.trim(),
      Number(window) || 0,
    );
    setModel("");
    setWindow("");
    return response;
  };
  const stop = async () => {
    const cancel = interrupt();
    const serial = generation.current;
    setBusy("load");
    try {
      await cancel;
      const next = await cursorToolsApi.state(providerId);
      if (serial === generation.current) setView(next);
    } catch (reason) {
      if (serial === generation.current) setError(reason);
    } finally {
      if (serial === generation.current) setBusy(null);
    }
  };
  const refresh = () =>
    void action("catalog", (v) => {
      const batch = crypto.randomUUID();
      active.current = batch;
      return cursorToolsApi.catalog(providerId, v, true, batch);
    });
  const busyEditing = busy === "load" || busy === "edit" || busy === "catalog";
  return (
    <div className="space-y-3">
      <p className="text-caption text-fg-2">{l.hint}</p>
      {(error != null || view?.catalogNotice) && (
        <CursorHelpError topic="models" className="text-body text-danger">
          {errorText(error ?? view?.catalogNotice, l)}
        </CursorHelpError>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <Button
          size="compact"
          variant="neutral"
          disabled={!view || busyEditing}
          onClick={refresh}
        >
          <RefreshCw aria-hidden size={14} />
          {l.refresh}
        </Button>
        <Button
          size="compact"
          variant="neutral"
          disabled={!view || busyEditing || !selected.size}
          onClick={() => test([...selected])}
        >
          {l.testSelected}
        </Button>
        {(busy === "test" || busy === "catalog") && (
          <Button size="compact" variant="ghost" onClick={() => void stop()}>
            {busy === "catalog" ? l.cancelCatalog : l.cancel}
          </Button>
        )}
      </div>
      {view && (
        <>
          <label className="inline-flex items-center gap-2 text-body">
            <input
              type="checkbox"
              checked={view.autoDisable}
              disabled={busyEditing}
              onChange={(e) => {
                const enabled = e.currentTarget.checked;
                void action("edit", () =>
                  cursorToolsApi.setAutoDisable(providerId, enabled),
                );
              }}
            />
            {l.auto}
          </label>
          {view.models.length > 0 ? (
            <div className="overflow-x-auto">
              <table className="w-full border-collapse text-left text-body">
                <thead className="text-caption text-fg-2">
                  <tr>
                    {[l.model, l.context, l.status, l.actions].map((h) => (
                      <th key={h} scope="col" className="p-2 font-medium">
                        {h}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {view.models.map((m) => (
                    <tr key={m.id} className="border-t border-line align-top">
                      <td className="p-2">
                        <label className="inline-flex items-start gap-2 font-medium">
                          <input
                            type="checkbox"
                            aria-label={l.select + " " + m.id}
                            checked={selected.has(m.id)}
                            disabled={
                              !selected.has(m.id) && selected.size >= 128
                            }
                            onChange={(e) => {
                              const checked = e.target.checked;
                              setSelected((prev) => {
                                const next = new Set(prev);
                                if (checked) next.add(m.id);
                                else next.delete(m.id);
                                return next;
                              });
                            }}
                          />
                          <span className="break-all">{m.id}</span>
                        </label>
                      </td>
                      <td className="p-2">
                        <ModelContext model={m} labels={l} locale={locale} />
                      </td>
                      <td className="p-2">
                        <ModelStatus
                          model={m}
                          labels={l}
                          locale={locale}
                          testing={testing.has(m.id)}
                        />
                      </td>
                      <td className="p-2">
                        <div className="flex flex-wrap gap-1">
                          <Button
                            size="compact"
                            variant="neutral"
                            disabled={busyEditing}
                            onClick={() => test([m.id])}
                          >
                            {l.test}
                          </Button>
                          <Button
                            size="compact"
                            variant="ghost"
                            disabled={busyEditing}
                            onClick={() =>
                              void action("edit", (v) =>
                                cursorToolsApi.setEnabled(
                                  providerId,
                                  v,
                                  m.id,
                                  m.manualDisabled || m.autoDisabled,
                                ),
                              )
                            }
                          >
                            {m.manualDisabled || m.autoDisabled
                              ? l.enable
                              : l.disable}
                          </Button>
                        </div>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : (
            <p className="text-body text-fg-2">{l.empty}</p>
          )}
          <p className="text-caption text-fg-2">{l.saveHint}</p>
          <form
            className="flex flex-wrap items-end gap-2 border-t border-line pt-3"
            onSubmit={(e) => {
              e.preventDefault();
              void action("edit", save);
            }}
          >
            <label className="text-caption text-fg-2">
              {l.modelId}
              <Input
                value={model}
                maxLength={512}
                required
                onChange={(e) => setModel(e.target.value)}
              />
            </label>
            <label className="text-caption text-fg-2">
              {l.window}
              <Input
                type="number"
                min={0}
                max={1000000000}
                step={1}
                value={window}
                onChange={(e) => setWindow(e.target.value)}
              />
            </label>
            <Button
              size="compact"
              type="submit"
              variant="neutral"
              disabled={busyEditing || !model.trim()}
            >
              {l.save}
            </Button>
          </form>
        </>
      )}
    </div>
  );
}

export function CursorModelTools({
  providers,
}: {
  providers: Record<string, Provider>;
}) {
  const { i18n } = useTranslation();
  const l = cursorToolsText(i18n.language);
  const [chosen, setChosen] = useState("");
  const cards = Object.values(providers);
  const provider = providers[chosen] ?? cards[0];
  if (!provider) return null;
  // A new card config invalidates local promises, including results from an old credential.
  const identity = JSON.stringify([
    provider.id,
    provider.settingsConfig,
    provider.meta?.cloudrelay,
  ]);
  return (
    <section
      className="space-y-3 rounded-panel border border-line p-4"
      aria-label={l.title}
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h3 className="text-heading font-semibold">{l.title}</h3>
        <label className="inline-flex items-center gap-2 text-body text-fg-2">
          {l.provider}
          <select
            aria-label={l.provider}
            value={provider.id}
            onChange={(e) => setChosen(e.target.value)}
            className="rounded-control border border-line bg-surface px-2 py-1 text-fg-1"
          >
            {cards.map((p) => (
              <option value={p.id} key={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        </label>
      </div>
      <ProviderModels
        key={identity}
        providerId={provider.id}
        labels={l}
        locale={i18n.language || "en"}
      />
    </section>
  );
}
