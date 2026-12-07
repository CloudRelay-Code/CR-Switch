import { CursorHelpError } from "./CursorHelp";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { fieldClass } from "@/components/ui/input";
import { cursorGatewayApi } from "@/lib/api/cursorGateway";
import type { GatewayBalance } from "@/lib/api/cursorObservations";
import { gatewayProblem, type CursorGatewayText } from "@/i18n/cursorGateway";
import type { CursorUsageText } from "@/i18n/cursorUsage";
import { formatMetric } from "./CursorObservationDetails";

interface PublishedSlot {
  providerId: string;
  model: string;
  slotId: string;
}
export function CursorGatewayBalance({
  gatewayId,
  locale,
  text,
  common,
}: {
  gatewayId: string;
  locale: string;
  text: CursorUsageText;
  common: CursorGatewayText;
}) {
  const [open, setOpen] = useState(false),
    [slots, setSlots] = useState<PublishedSlot[]>([]),
    [index, setIndex] = useState(0);
  const [balance, setBalance] = useState<GatewayBalance>(),
    [error, setError] = useState(""),
    [busy, setBusy] = useState(false);
  const token = useRef(0);
  useEffect(
    () => () => {
      token.current++;
    },
    [],
  );
  async function toggle() {
    setError("");
    setBalance(undefined);
    const current = ++token.current;
    if (open) {
      setOpen(false);
      setBusy(false);
      return;
    }
    setOpen(true);
    setBusy(true);
    setSlots([]);
    setIndex(0);
    try {
      const config = await cursorGatewayApi.config(gatewayId);
      if (token.current === current)
        setSlots(
          config.routes
            .filter((r) => r.enabled)
            .flatMap((r) =>
              r.slots.map((slot) => ({
                providerId: r.providerId ?? r.id,
                model: r.model,
                slotId: slot.id,
              })),
            ),
        );
    } catch (e) {
      if (token.current === current) setError(gatewayProblem(e, common));
    } finally {
      if (token.current === current) setBusy(false);
    }
  }
  async function check() {
    const slot = slots[index];
    if (!slot || busy) return;
    const current = ++token.current;
    setBalance(undefined);
    setError("");
    setBusy(true);
    try {
      const reply = await cursorGatewayApi.balance(
        gatewayId,
        slot.providerId,
        slot.model,
        slot.slotId,
      );
      if (current === token.current) setBalance(reply);
    } catch (e) {
      if (current === token.current) setError(gatewayProblem(e, common));
    } finally {
      if (current === token.current) setBusy(false);
    }
  }
  const money = (n?: number) =>
    n == null
      ? text.unknown
      : formatMetric(n, locale, text.unknown) +
        (balance?.currency ? " " + balance.currency : "");
  return (
    <section className="border-t border-border pt-3">
      <Button variant="quiet" size="sm" aria-expanded={open} onClick={toggle}>
        {text.balance}
      </Button>
      {open && (
        <div className="mt-2 space-y-2">
          {error && <CursorHelpError topic="gateway">{error}</CursorHelpError>}
          {!slots.length && !busy && !error && <p>{text.noSlot}</p>}
          {!!slots.length && (
            <div className="flex flex-wrap items-end gap-2">
              <label className="grid max-w-full gap-1">
                {text.slot}
                <select
                  className={fieldClass + " h-control"}
                  value={index}
                  onChange={(e) => {
                    token.current++;
                    setIndex(Number(e.target.value));
                    setBalance(undefined);
                    setBusy(false);
                    setError("");
                  }}
                >
                  {slots.map((s, i) => (
                    <option key={JSON.stringify(s)} value={i}>
                      {s.providerId} / {s.model} / {s.slotId}
                    </option>
                  ))}
                </select>
              </label>
              <Button variant="outline" disabled={busy} onClick={check}>
                {text.checkBalance}
              </Button>
            </div>
          )}
          {busy && <p role="status">{common.loading}</p>}
          {balance &&
            (balance.status === "available" ? (
              <>
                <dl className="flex flex-wrap gap-4">
                  {(
                    [
                      [text.remaining, balance.remaining],
                      [text.used, balance.used],
                      [text.total, balance.total],
                    ] as const
                  ).map(([name, value]) => (
                    <div key={name}>
                      <dt className="text-caption text-fg-2">{name}</dt>
                      <dd aria-label={name}>{money(value)}</dd>
                    </div>
                  ))}
                </dl>
                {balance.windows?.map((w) => (
                  <div key={w.id} className="flex flex-wrap gap-2">
                    <strong>{w.id}</strong>
                    <span>
                      {text.used}{" "}
                      {w.usedFraction == null
                        ? text.unknown
                        : (w.usedFraction * 100).toLocaleString(locale) + "%"}
                    </span>
                    <span>
                      {text.remaining}{" "}
                      {w.remainingFraction == null
                        ? text.unknown
                        : (w.remainingFraction * 100).toLocaleString(locale) +
                          "%"}
                    </span>
                    {w.resetsAt && (
                      <time dateTime={w.resetsAt}>
                        {new Date(w.resetsAt).toLocaleString(locale)}
                      </time>
                    )}
                  </div>
                ))}
                {balance.fetchedAt && (
                  <time
                    dateTime={balance.fetchedAt}
                    className="text-caption text-fg-2"
                  >
                    {new Date(balance.fetchedAt).toLocaleString(locale)}
                  </time>
                )}
              </>
            ) : (
              <p>
                {balance.status === "unsupported"
                  ? text.unsupported
                  : common.unavailable}
              </p>
            ))}
        </div>
      )}
    </section>
  );
}
