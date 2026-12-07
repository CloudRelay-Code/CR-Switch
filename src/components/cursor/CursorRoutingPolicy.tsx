import { CursorHelpError } from "./CursorHelp";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { fieldClass, Input } from "@/components/ui/input";
import {
  cursorGatewayApi,
  type GatewayConfig,
  type GatewayPolicy,
  type GatewayRoutePreview,
  type GatewayStrategy,
} from "@/lib/api/cursorGateway";
import { gatewayProblem, type CursorGatewayText } from "@/i18n/cursorGateway";

const strategies: GatewayStrategy[] = [
  "manual",
  "balanced",
  "latency",
  "cost",
  "stability",
];
const weights = [
  "latencyWeight",
  "costWeight",
  "reliabilityWeight",
  "balanceWeight",
] as const;

export function CursorRoutingPolicy({
  policy,
  onChange,
  text,
}: {
  policy: GatewayPolicy;
  onChange: (p: GatewayPolicy) => void;
  text: CursorGatewayText;
}) {
  return (
    <fieldset className="space-y-3 border-t border-border pt-3">
      <legend className="pr-2 text-body font-semibold">{text.policy}</legend>
      <label className="flex items-center gap-2">
        <input
          type="checkbox"
          checked={policy.enabled}
          onChange={(e) => onChange({ ...policy, enabled: e.target.checked })}
        />
        {text.enablePolicy}
      </label>
      <div className="grid gap-3 sm:grid-cols-3">
        <label className="grid gap-1">
          {text.strategy}
          <select
            className={fieldClass + " h-control"}
            value={policy.strategy}
            onChange={(e) =>
              onChange({
                ...policy,
                strategy: e.target.value as GatewayStrategy,
              })
            }
          >
            {strategies.map((v) => (
              <option key={v} value={v}>
                {text[v]}
              </option>
            ))}
          </select>
        </label>
        <label className="grid gap-1">
          {text.attempts}
          <Input
            type="number"
            min={0}
            max={5}
            value={policy.maxFailoverAttempts}
            onChange={(e) =>
              onChange({
                ...policy,
                maxFailoverAttempts: Number(e.target.value),
              })
            }
          />
        </label>
        <label className="flex items-center gap-2 self-end pb-2">
          <input
            type="checkbox"
            checked={policy.sessionAffinity}
            onChange={(e) =>
              onChange({ ...policy, sessionAffinity: e.target.checked })
            }
          />
          {text.affinity}
        </label>
      </div>
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        {weights.map((key) => (
          <label key={key} className="grid gap-1">
            {text[key]}
            <Input
              type="number"
              min={0}
              max={100}
              value={policy[key]}
              onChange={(e) =>
                onChange({ ...policy, [key]: Number(e.target.value) })
              }
            />
          </label>
        ))}
      </div>
    </fieldset>
  );
}

export function policyValid(p: GatewayPolicy): boolean {
  return (
    strategies.includes(p.strategy) &&
    Number.isInteger(p.maxFailoverAttempts) &&
    p.maxFailoverAttempts >= 0 &&
    p.maxFailoverAttempts <= 5 &&
    weights.every((k) => Number.isInteger(p[k]) && p[k] >= 0 && p[k] <= 100)
  );
}

export function reasonText(reason: string, text: CursorGatewayText): string {
  const codes: Record<string, keyof CursorGatewayText> = {
    manual_order: "manual",
    balanced: "balanced",
    latency: "latency",
    cost: "cost",
    stability: "stability",
    unavailable: "unavailable",
    cooldown: "cooldown",
    missing_capability: "capability",
    insufficient_balance: "insufficientBalance",
  };
  return text[codes[reason]] ?? text.unavailable;
}

export function PublishedRoutePreview({
  gatewayId,
  config,
  text,
}: {
  gatewayId: string;
  config: GatewayConfig;
  text: CursorGatewayText;
}) {
  const models = [
    ...new Set(config.routes.filter((r) => r.enabled).map((r) => r.model)),
  ];
  const [chosen, setChosen] = useState("");
  const model = models.includes(chosen) ? chosen : (models[0] ?? "");
  const [preview, setPreview] = useState<GatewayRoutePreview>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const version = useRef(0);
  useEffect(
    () => () => {
      version.current++;
    },
    [],
  );
  async function inspect() {
    const current = ++version.current;
    setBusy(true);
    setError("");
    setPreview(undefined);
    try {
      const result = await cursorGatewayApi.routePreview(gatewayId, model);
      if (current === version.current) setPreview(result);
    } catch (e) {
      if (current === version.current) setError(gatewayProblem(e, text));
    } finally {
      if (current === version.current) setBusy(false);
    }
  }
  if (!model) return null;
  return (
    <section className="space-y-2 border-t border-border pt-4">
      <div className="flex flex-wrap items-end gap-2">
        <label className="grid min-w-40 gap-1">
          {text.publishedModel}
          <select
            className={fieldClass + " h-control"}
            value={model}
            onChange={(e) => {
              version.current++;
              setBusy(false);
              setPreview(undefined);
              setError("");
              setChosen(e.target.value);
            }}
          >
            {models.map((m) => (
              <option key={m}>{m}</option>
            ))}
          </select>
        </label>
        <Button variant="outline" disabled={busy} onClick={inspect}>
          {text.routePreview}
        </Button>
      </div>
      {error && <CursorHelpError topic="gateway">{error}</CursorHelpError>}
      {preview && (
        <div className="overflow-x-auto rounded-control border border-border">
          {preview.candidates?.length ? (
            <ol className="divide-y divide-border">
              {preview.candidates.map((c) => (
                <li
                  key={c.channelId}
                  className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2"
                >
                  <span className="font-mono text-caption">{c.channelId}</span>
                  <span className="tabular-nums">{c.score}</span>
                  <span>{c.eligible ? text.eligible : text.excluded}</span>
                  {c.reasonCodes?.map((r) => (
                    <span key={r} className="text-fg-2">
                      {reasonText(r, text)}
                    </span>
                  ))}
                </li>
              ))}
            </ol>
          ) : (
            <p className="p-3">{text.noCandidates}</p>
          )}
        </div>
      )}
    </section>
  );
}
