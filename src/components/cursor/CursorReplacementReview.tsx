import type { Provider } from "@/types";
import { Button } from "@/components/ui/button";
import type {
  GatewayPolicy,
  GatewayReplacement,
  GatewayRoute,
} from "@/lib/api/cursorGateway";
import type { CursorGatewayText } from "@/i18n/cursorGateway";
import { cardSlots } from "./cursorGatewayOptions";

function routeKey(r: GatewayRoute) {
  return JSON.stringify([r.providerId ?? r.id, r.model]);
}
function publicFields(r: GatewayRoute) {
  return [
    r.upstreamModel,
    r.baseUrl,
    r.protocol,
    r.enabled,
    ...r.slots.map((s) => s.id),
  ];
}
function RouteDetails({
  route,
  providers,
  text,
}: {
  route: GatewayRoute;
  providers: Record<string, Provider>;
  text: CursorGatewayText;
}) {
  const id = route.providerId ?? route.id,
    card = providers[id];
  const slots = card ? cardSlots(card, text.primary) : [];
  return (
    <div className="min-w-0 space-y-1">
      <div className="break-all">
        {card?.name ?? id} ·{" "}
        <span className="font-mono">{route.upstreamModel}</span>
      </div>
      <div className="break-all text-caption text-fg-2">
        {route.protocol} · {route.baseUrl}
        {!route.enabled && " · " + text.excluded}
      </div>
      <div className="flex flex-wrap gap-2">
        {route.slots.map((s) => (
          <span
            key={s.id}
            className="rounded border border-border bg-surface px-1.5 text-caption"
          >
            {slots.find((v) => v.id === s.id)?.label ??
              (s.id === "primary" ? text.primary : s.id)}
          </span>
        ))}
      </div>
    </div>
  );
}
function PolicyDetails({
  policy,
  text,
}: {
  policy: GatewayPolicy;
  text: CursorGatewayText;
}) {
  return (
    <div className="text-caption text-fg-2">
      <div>
        {policy.enabled ? text.enablePolicy : text.manual} ·{" "}
        {text[policy.strategy]} · {text.attempts} {policy.maxFailoverAttempts} ·{" "}
        {text.affinity} {policy.sessionAffinity ? "✓" : "–"}
      </div>
      <div>
        {(
          [
            "latencyWeight",
            "costWeight",
            "reliabilityWeight",
            "balanceWeight",
          ] as const
        )
          .map((k) => text[k] + " " + policy[k])
          .join(" · ")}
      </div>
      {(
        [
          ["dailyBudgetMicrosUsd", policy.dailyBudgetMicrosUsd],
          ["sessionBudgetMicrosUsd", policy.sessionBudgetMicrosUsd],
          ["minimumBalanceMicrosUsd", policy.minimumBalanceMicrosUsd],
          ["maximumThinkingEffort", policy.maximumThinkingEffort],
        ] as const
      )
        .filter(([, v]) => v !== undefined)
        .map(([k, v]) => (
          <div key={k}>
            {k} {v}
          </div>
        ))}
      {policy.capabilityRules?.map((rule) => (
        <div key={rule.capability}>
          {rule.capability} {rule.required ? "✓" : "–"}{" "}
          {rule.preferredChannelIds?.join(", ")}
        </div>
      ))}
    </div>
  );
}
export function CursorReplacementReview({
  plan,
  previousPolicy,
  providers,
  text,
  busy,
  confirm,
  cancel,
}: {
  plan: GatewayReplacement;
  previousPolicy: GatewayPolicy;
  providers: Record<string, Provider>;
  text: CursorGatewayText;
  busy: boolean;
  confirm: () => void;
  cancel: () => void;
}) {
  const previous = new Map(plan.previousRoutes.map((r) => [routeKey(r), r]));
  const after = new Map(plan.routes.map((r) => [routeKey(r), r]));
  const keys = [...new Set([...after.keys(), ...previous.keys()])];
  return (
    <section
      aria-label={text.replacement}
      className="space-y-3 rounded-panel border border-border-strong bg-subtle p-4"
    >
      <div>
        <h4 className="font-semibold">{text.replacement}</h4>
        <div className="break-all font-mono">{plan.address}</div>
        <div className="text-caption text-fg-2">
          {text.revision} {plan.expectedRevision}
        </div>
      </div>
      <ul className="divide-y divide-border">
        {keys.map((k) => {
          const was = previous.get(k),
            next = after.get(k);
          const equal =
            was &&
            next &&
            JSON.stringify(publicFields(was)) ===
              JSON.stringify(publicFields(next));
          const action = !was
            ? text.add
            : !next
              ? text.remove
              : equal
                ? text.keep
                : text.update;
          return (
            <li key={k} className="space-y-1.5 py-2">
              <div className="flex items-baseline gap-2">
                <strong>{next?.model ?? was?.model}</strong>
                <span className="text-caption text-fg-2">{action}</span>
              </div>
              <div className="grid gap-3 sm:grid-cols-2">
                {was && !equal && (
                  <div>
                    <div className="text-caption text-fg-2">{text.before}</div>
                    <RouteDetails
                      route={was}
                      providers={providers}
                      text={text}
                    />
                  </div>
                )}
                {next && (
                  <div>
                    <div className="text-caption text-fg-2">{text.after}</div>
                    <RouteDetails
                      route={next}
                      providers={providers}
                      text={text}
                    />
                  </div>
                )}
              </div>
            </li>
          );
        })}
      </ul>
      <div className="border-t border-border pt-2">
        <strong>{text.policy}</strong>
        <div className="grid gap-3 sm:grid-cols-2">
          {JSON.stringify(previousPolicy) !== JSON.stringify(plan.policy) && (
            <div>
              <div>{text.before}</div>
              <PolicyDetails policy={previousPolicy} text={text} />
            </div>
          )}
          <div>
            <div>{text.after}</div>
            <PolicyDetails policy={plan.policy} text={text} />
          </div>
        </div>
      </div>
      <div className="flex flex-wrap gap-2">
        <Button disabled={busy} onClick={confirm}>
          {text.publish}
        </Button>
        <Button variant="outline" disabled={busy} onClick={cancel}>
          {text.cancelPreview}
        </Button>
      </div>
    </section>
  );
}
