import { CursorHelpError } from "./CursorHelp";
import { useEffect, useRef, useState } from "react";
import type { Provider } from "@/types";
import { Button } from "@/components/ui/button";
import { fieldClass, Input } from "@/components/ui/input";
import {
  cursorGatewayApi,
  type CursorGateway,
  type GatewayConfig,
  type GatewayPolicy,
  type GatewayReplacement,
  type GatewaySelection,
} from "@/lib/api/cursorGateway";
import { cursorToolsApi, type CursorToolsState } from "@/lib/api/cursorTools";
import {
  cursorProfilesApi,
  type CursorProfileDraft,
} from "@/lib/api/cursorProfiles";
import { gatewayProblem, type CursorGatewayText } from "@/i18n/cursorGateway";
import { gatewayOptions, type GatewayOption } from "./cursorGatewayOptions";
import {
  CursorRoutingPolicy,
  policyValid,
  PublishedRoutePreview,
} from "./CursorRoutingPolicy";
import { CursorReplacementReview } from "./CursorReplacementReview";

export function CursorGatewayEditor({
  gateway,
  providers,
  text,
}: {
  gateway: CursorGateway;
  providers: Record<string, Provider>;
  text: CursorGatewayText;
}) {
  const [reload, setReload] = useState(0);
  const [data, setData] = useState<{
    config: GatewayConfig;
    drafts: CursorProfileDraft[];
    states: Record<string, CursorToolsState>;
  }>();
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [draftId, setDraftId] = useState("");
  const [selection, setSelection] = useState<Record<string, GatewaySelection>>(
    {},
  );
  const [policy, setPolicy] = useState<GatewayPolicy>();
  const [empty, setEmpty] = useState(false);
  const [plan, setPlan] = useState<GatewayReplacement>();
  const [preparing, setPreparing] = useState(false);
  const [publishing, setPublishing] = useState(false);
  const pending = useRef(false);
  const generation = useRef(0);

  useEffect(() => {
    let active = true;
    setData(undefined);
    setError("");
    setPlan(undefined);
    setPreparing(false);
    generation.current++;
    const ids = Object.keys(providers);
    const states = Promise.allSettled(
      ids.map((id) => cursorToolsApi.state(id)),
    );
    Promise.all([
      cursorGatewayApi.config(gateway.id),
      cursorProfilesApi.list(),
      states,
    ])
      .then(([config, drafts, responses]) => {
        if (!active) return;
        const found: Record<string, CursorToolsState> = {};
        responses.forEach((result, i) => {
          if (result.status === "fulfilled") found[ids[i]] = result.value;
        });
        if (responses.some((result) => result.status === "rejected"))
          setError(text.unavailable);
        setData({ config, drafts, states: found });
        setPolicy(config.policy);
        setSelection({});
        setDraftId("");
        setEmpty(false);
      })
      .catch((e) => {
        if (active) setError(gatewayProblem(e, text));
      });
    return () => {
      active = false;
      generation.current++;
    };
  }, [gateway.id, providers, reload, text]);

  function invalidate() {
    generation.current++;
    setPlan(undefined);
    setPreparing(false);
    setError("");
    setNotice("");
  }
  function reloadData() {
    invalidate();
    setReload((n) => n + 1);
  }
  const draft = data?.drafts.find((d) => d.id === draftId);
  const options = data
    ? gatewayOptions(providers, data.states, draft, text.primary)
    : [];
  function setSource(id: string) {
    invalidate();
    setDraftId(id);
    setSelection({});
    setEmpty(false);
    const source = data?.drafts.find((d) => d.id === id);
    if (data) setPolicy({ ...data.config.policy, ...source?.policy });
  }
  function toggle(option: GatewayOption) {
    invalidate();
    setEmpty(false);
    setSelection((prev) => {
      const updated = { ...prev };
      if (updated[option.key]) delete updated[option.key];
      else
        updated[option.key] = {
          providerId: option.provider.id,
          model: option.model,
          publicModel: option.publicModel,
          slotIds: [],
        };
      return updated;
    });
  }
  function replace(key: string, value: GatewaySelection) {
    invalidate();
    setSelection((prev) => ({ ...prev, [key]: value }));
  }
  const selected = options.flatMap((o) =>
    selection[o.key] ? [selection[o.key]] : [],
  );
  const distinct = new Set(
    selected.map((s) => JSON.stringify([s.providerId, s.publicModel.trim()])),
  );
  const ready =
    !!policy &&
    policyValid(policy) &&
    distinct.size === selected.length &&
    (selected.length
      ? selected.every((s) => s.slotIds.length > 0 && s.publicModel.trim())
      : empty && !!data?.config.routes.length);
  async function prepare() {
    if (!ready || !policy || preparing || pending.current) return;
    invalidate();
    const current = generation.current;
    setPreparing(true);
    try {
      const reviewed = await cursorGatewayApi.prepare(
        gateway.id,
        selected.map((s) => ({ ...s, publicModel: s.publicModel.trim() })),
        policy,
        draftId || null,
      );
      if (generation.current !== current) return;
      if (reviewed.address !== gateway.address)
        throw new Error("cursorGatewaySelectionChanged");
      setPlan(reviewed);
    } catch (e) {
      if (generation.current === current) setError(gatewayProblem(e, text));
    } finally {
      if (generation.current === current) setPreparing(false);
    }
  }
  async function publish() {
    if (!plan || pending.current) return;
    const current = generation.current;
    pending.current = true;
    setPublishing(true);
    setError("");
    try {
      const result = await cursorGatewayApi.publish(
        gateway.id,
        plan.operationId,
      );
      if (generation.current === current) {
        setNotice(text.published + " " + result.revision);
      }
      setReload((n) => n + 1);
    } catch (e) {
      if (generation.current === current) setError(gatewayProblem(e, text));
    } finally {
      pending.current = false;
      setPublishing(false);
      if (generation.current === current) {
        setPlan(undefined);
      }
    }
  }
  return (
    <div className="space-y-4 text-body">
      {notice && (
        <p role="status" className="font-medium">
          {notice}
        </p>
      )}
      {error && (
        <div className="flex items-center gap-2">
          <CursorHelpError topic="gateway">{error}</CursorHelpError>
          <Button variant="quiet" size="sm" onClick={reloadData}>
            {text.refresh}
          </Button>
        </div>
      )}
      {!data && !error && (
        <p role="status" className="text-fg-2">
          {text.loading}
        </p>
      )}
      {data && policy && (
        <>
          <fieldset disabled={publishing} className="space-y-3">
            <label className="grid max-w-md gap-1">
              {text.source}
              <select
                className={fieldClass + " h-control"}
                value={draftId}
                onChange={(e) => setSource(e.target.value)}
              >
                <option value="">{text.localCards}</option>
                {data.drafts.map((d) => (
                  <option key={d.id} value={d.id}>
                    {d.name}
                  </option>
                ))}
              </select>
            </label>
            {options.length === 0 && (
              <p className="text-fg-2">{text.noModels}</p>
            )}
            <div className="divide-y divide-border">
              {options.map((o) => {
                const s = selection[o.key],
                  label = o.provider.name + " / " + o.model;
                return (
                  <div key={o.key} className="space-y-2 py-2">
                    <label className="flex items-center gap-2">
                      <input
                        type="checkbox"
                        aria-label={label}
                        checked={!!s}
                        onChange={() => toggle(o)}
                      />
                      <span>{o.provider.name}</span>
                      <span className="break-all font-mono text-caption">
                        {o.model}
                      </span>
                    </label>
                    {s && (
                      <div className="space-y-2 border-l-2 border-border pl-3">
                        {draft ? (
                          <div>
                            {text.publicModel}{" "}
                            <span className="font-mono">{s.publicModel}</span>
                          </div>
                        ) : (
                          <label className="grid max-w-sm gap-1">
                            {text.publicModel}
                            <Input
                              aria-label={
                                text.publicModel + " " + text.for + " " + label
                              }
                              value={s.publicModel}
                              onChange={(e) =>
                                replace(o.key, {
                                  ...s,
                                  publicModel: e.target.value,
                                })
                              }
                            />
                          </label>
                        )}
                        <div className="flex flex-wrap gap-4">
                          {o.slots.map((slot) => (
                            <label
                              className="flex items-center gap-1.5"
                              key={slot.id}
                            >
                              <input
                                aria-label={label + " / " + slot.label}
                                type="checkbox"
                                checked={s.slotIds.includes(slot.id)}
                                onChange={(e) =>
                                  replace(o.key, {
                                    ...s,
                                    slotIds: e.target.checked
                                      ? [...s.slotIds, slot.id]
                                      : s.slotIds.filter(
                                          (id) => id !== slot.id,
                                        ),
                                  })
                                }
                              />
                              {slot.label}
                            </label>
                          ))}
                        </div>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
            {!selected.length && !!data.config.routes.length && (
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={empty}
                  onChange={(e) => {
                    invalidate();
                    setEmpty(e.target.checked);
                  }}
                />
                {text.emptyReplace}
              </label>
            )}
            <CursorRoutingPolicy
              policy={policy}
              onChange={(p) => {
                invalidate();
                setPolicy(p);
              }}
              text={text}
            />
            <Button
              variant="outline"
              disabled={!ready || preparing || !!plan}
              onClick={prepare}
            >
              {text.review}
            </Button>
          </fieldset>
          {plan && (
            <CursorReplacementReview
              plan={plan}
              previousPolicy={plan.previousPolicy ?? data.config.policy}
              providers={providers}
              text={text}
              busy={publishing}
              confirm={publish}
              cancel={invalidate}
            />
          )}
          <PublishedRoutePreview
            key={data.config.revision}
            gatewayId={gateway.id}
            config={data.config}
            text={text}
          />
        </>
      )}
    </div>
  );
}
