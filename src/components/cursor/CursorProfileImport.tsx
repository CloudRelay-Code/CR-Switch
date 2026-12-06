import { CursorHelpError } from "./CursorHelp";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Provider } from "@/types";
import { cursorProfilesText } from "@/i18n/cursorProfiles";
import {
  cursorProfilesApi,
  type ProfileBinding,
  type ProfileCandidate,
  type ProfileModel,
  type ProfilePreview,
} from "@/lib/api/cursorProfiles";
import { Button } from "@/components/ui/button";

type Choice = { checked: boolean; candidate: string; keepLocal: boolean };
const emptyChoice: Choice = { checked: false, candidate: "", keepLocal: false };
type Labels = ReturnType<typeof cursorProfilesText>;
function errorMessage(error: unknown, t: Labels) {
  const code = error instanceof Error ? error.message : String(error);
  const messages: Record<string, string> = {
    profile_too_large: t.oversized,
    profile_database_archive: t.database,
    profile_account_archive: t.account,
    profile_contains_credentials: t.credentials,
    profile_unsupported_version: t.version,
    profile_invalid_envelope: t.envelope,
    profile_unsafe_endpoint: t.endpoint,
    profile_invalid_policy: t.policy,
    cursorProfileBindingStale: t.stale,
    cursorProfileBindingConflict: t.keepLocal,
    cursorProfileAmbiguous: t.duplicate,
    cursorProfileNothingSelected: t.nothing,
  };
  return messages[code] ?? t.readError;
}
function conflicts(
  model: ProfileModel,
  candidate: ProfileCandidate | undefined,
) {
  return (
    candidate != null &&
    ["baseURL", "type", "openAIEndpoint"].some((field) => {
      const local = String(candidate.fields[field] ?? "").replace(/\/+$/, ""),
        incoming = String(model.fields[field] ?? "").replace(/\/+$/, "");
      return !!incoming && !!local && local !== incoming;
    })
  );
}
function printable(value: unknown): string {
  return value == null
    ? "—"
    : typeof value === "string"
      ? value
      : JSON.stringify(value);
}

function candidateStatus(option: ProfileCandidate, t: Labels) {
  switch (option.status) {
    case "verified":
      return t.directory;
    case "referencePresent":
      return t.reference;
    case "offline":
      return t.offline;
    default:
      return t.unavailable;
  }
}
function fieldComparison(
  model: ProfileModel,
  key: string,
  value: unknown,
  candidate: ProfileCandidate | undefined,
  choice: Choice,
  t: Labels,
) {
  const window =
    key === "contextWindowTokens"
      ? candidate?.modelWindows?.[model.modelId]
      : undefined;
  const local = window ?? candidate?.fields[key];
  const explicit = window != null || !!candidate?.explicitFields.includes(key);
  const owner = key === "baseURL" || key === "type" || key === "openAIEndpoint";
  let result: string = t.added;
  if (!choice.checked) result = t.fieldSkipped;
  else if (local != null && printable(local) === printable(value))
    result = t.same;
  else if (explicit || (owner && choice.keepLocal)) result = t.kept;
  else if (local != null) result = t.conflict;
  return { local, result };
}

export function CursorProfileImport({
  providers,
}: {
  providers: Record<string, Provider>;
}) {
  const { i18n } = useTranslation();
  const t = cursorProfilesText(i18n?.language ?? "en");
  const [preview, setPreview] = useState<ProfilePreview | null>(null);
  const [content, setContent] = useState("");
  const [choices, setChoices] = useState<Record<number, Choice>>({});
  const [includeRouting, setRouting] = useState(false);
  const [error, setError] = useState("");
  const [saved, setSaved] = useState("");
  const [busy, setBusy] = useState(false);
  const revision = useRef(0);
  const fileInput = useRef<HTMLInputElement>(null);
  useEffect(
    () => () => {
      revision.current++;
    },
    [],
  );
  function reset() {
    revision.current++;
    setBusy(false);
    setPreview(null);
    setContent("");
    setChoices({});
    setRouting(false);
    setError("");
    setSaved("");
    if (fileInput.current) fileInput.current.value = "";
  }
  async function load(read: () => Promise<string>) {
    const version = ++revision.current;
    setBusy(true);
    setError("");
    setSaved("");
    setPreview(null);
    setChoices({});
    setRouting(false);
    setContent("");
    try {
      const data = await read();
      if (revision.current !== version) return;
      const value = await cursorProfilesApi.preview(data);
      if (revision.current !== version) return;
      setPreview(value);
      setContent(data);
    } catch (e) {
      if (revision.current === version) setError(errorMessage(e, t));
    } finally {
      if (revision.current === version) setBusy(false);
    }
  }
  function change(index: number, update: Partial<Choice>) {
    setChoices((old) => ({
      ...old,
      [index]: { ...(old[index] ?? emptyChoice), ...update },
    }));
  }
  const bindings: ProfileBinding[] = [];
  let valid = true;
  preview?.models.forEach((m, index) => {
    const c = choices[index];
    if (!c?.checked) return;
    const option =
      c.candidate !== "" ? preview.candidates[Number(c.candidate)] : undefined;
    if (
      m.bindingState !== "missing" ||
      !option?.available ||
      (conflicts(m, option) && !c.keepLocal)
    ) {
      valid = false;
      return;
    }
    bindings.push({
      adapterId: m.adapterId,
      providerId: option.providerId,
      slotId: option.slotId,
      version: option.version,
      keepLocal: c.keepLocal,
    });
  });
  async function save() {
    if (!preview || !valid || busy || (!bindings.length && !includeRouting))
      return;
    const version = revision.current;
    setBusy(true);
    setError("");
    try {
      const draft = await cursorProfilesApi.save(
        content,
        bindings,
        includeRouting,
      );
      if (revision.current !== version) return;
      reset();
      setSaved(draft.name);
    } catch (e) {
      if (revision.current !== version) return;
      setError(errorMessage(e, t));
      setBusy(false);
    }
  }
  return (
    <section
      aria-label={t.title}
      className="space-y-3 rounded-lg border border-panel-border p-4"
    >
      <h3 className="font-medium">{t.title}</h3>
      <label className="flex flex-wrap items-center gap-3 text-sm">
        {t.choose}
        <input
          ref={fileInput}
          type="file"
          accept=".json,application/json"
          aria-label={t.choose}
          disabled={busy}
          onChange={(event) => {
            const file = event.target.files?.[0];
            if (!file) return;
            void load(async () => {
              if (file.size > 1 << 20) throw new Error("profile_too_large");
              return file.text();
            });
          }}
        />
      </label>
      {error && (
        <CursorHelpError topic="models" className="text-sm text-destructive">
          {error}
        </CursorHelpError>
      )}
      {busy && (
        <p role="status" className="text-sm text-fg-2">
          {t.working}
        </p>
      )}
      {saved && (
        <p role="status" className="text-sm">
          {t.saved} · {saved}
        </p>
      )}
      {preview && (
        <>
          <h4 className="font-medium">{preview.profile.name}</h4>
          {preview.skippedDomains.length > 0 && (
            <p className="text-sm text-fg-2">
              {t.skipped} · {preview.skippedDomains.join(", ")}
            </p>
          )}
          <div className="space-y-2">
            {preview.models.map((model, index) => {
              const c = choices[index] ?? emptyChoice;
              const option =
                c.candidate !== ""
                  ? preview.candidates[Number(c.candidate)]
                  : undefined;
              return (
                <fieldset
                  key={index}
                  disabled={busy}
                  className="space-y-2 rounded-md border p-3"
                >
                  <label className="flex items-center gap-2 font-medium">
                    <input
                      type="checkbox"
                      aria-label={`${t.select} ${model.modelId}`}
                      checked={c.checked}
                      disabled={model.bindingState !== "missing"}
                      onChange={(e) =>
                        change(index, { checked: e.target.checked })
                      }
                    />
                    {model.groupName ? `${model.groupName}/` : ""}
                    {model.modelId}
                  </label>
                  {model.bindingState !== "missing" && (
                    <p className="text-sm">
                      {model.bindingState === "ambiguous"
                        ? t.duplicate
                        : t.invalidModel}
                    </p>
                  )}
                  {c.checked && (
                    <label className="block text-sm">
                      {t.bind} {model.modelId}
                      <select
                        aria-label={`${t.bind} ${model.modelId}`}
                        value={c.candidate}
                        onChange={(e) =>
                          change(index, {
                            candidate: e.target.value,
                            keepLocal: false,
                          })
                        }
                        className="mt-1 block w-full rounded-md border bg-transparent p-2"
                      >
                        <option value="">{t.pick}</option>
                        {preview.candidates.map((o, i) => (
                          <option
                            key={`${i}/${o.slotId}`}
                            value={String(i)}
                            disabled={!o.available}
                          >
                            {o.name ||
                              providers[o.providerId]?.name ||
                              o.providerId}{" "}
                            · {o.source === "manual" ? t.manual : "CloudRelay"}{" "}
                            · {o.providerId}/{o.slotId} ·{" "}
                            {candidateStatus(o, t)}
                          </option>
                        ))}
                      </select>
                    </label>
                  )}
                  {c.checked && conflicts(model, option) && (
                    <label className="flex gap-2 text-sm">
                      <input
                        type="checkbox"
                        checked={c.keepLocal}
                        onChange={(e) =>
                          change(index, { keepLocal: e.target.checked })
                        }
                      />
                      {t.keepLocal}
                    </label>
                  )}
                  <details>
                    <summary className="cursor-pointer text-sm">
                      {t.details}
                    </summary>
                    <div className="overflow-x-auto">
                      <table className="mt-2 w-full text-left text-sm">
                        <thead>
                          <tr>
                            {[t.field, t.imported, t.local, t.result].map(
                              (v) => (
                                <th key={v} className="p-1">
                                  {v}
                                </th>
                              ),
                            )}
                          </tr>
                        </thead>
                        <tbody>
                          {Object.entries(model.fields).map(([key, value]) => {
                            const comparison = fieldComparison(
                              model,
                              key,
                              value,
                              option,
                              c,
                              t,
                            );
                            return (
                              <tr key={key}>
                                <td className="p-1">{key}</td>
                                <td className="break-all p-1">
                                  {printable(value)}
                                </td>
                                <td className="break-all p-1">
                                  {printable(comparison.local)}
                                </td>
                                <td className="p-1">{comparison.result}</td>
                              </tr>
                            );
                          })}
                        </tbody>
                      </table>
                    </div>
                  </details>
                </fieldset>
              );
            })}
          </div>
          {preview.routing && (
            <div className="space-y-1">
              <label className="flex gap-2 text-sm">
                <input
                  type="checkbox"
                  disabled={busy}
                  checked={includeRouting}
                  onChange={(e) => setRouting(e.target.checked)}
                />
                {t.route}
              </label>
              <details>
                <summary className="cursor-pointer text-sm">
                  {t.details}
                </summary>
                <pre className="overflow-x-auto rounded-md border p-2 text-xs">
                  {JSON.stringify(preview.routing, null, 2)}
                </pre>
              </details>
            </div>
          )}
          <div className="flex flex-wrap gap-2">
            <Button
              disabled={busy || !valid || (!bindings.length && !includeRouting)}
              onClick={() => void save()}
            >
              {t.save}
            </Button>
            {error && (
              <Button
                variant="outline"
                disabled={busy}
                onClick={() => void load(async () => content)}
              >
                {t.refresh}
              </Button>
            )}
            <Button variant="ghost" disabled={busy} onClick={reset}>
              {t.cancel}
            </Button>
          </div>
        </>
      )}
    </section>
  );
}
