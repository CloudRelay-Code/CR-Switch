import { CursorHelpError } from "./CursorHelp";
import { useState } from "react";
import type { Provider } from "@/types";
import { Button } from "@/components/ui/button";
import { Input, fieldClass } from "@/components/ui/input";
import { cursorGatewayApi } from "@/lib/api/cursorGateway";
import { queryClient } from "@/lib/query/queryClient";
import { gatewayProblem, type CursorGatewayText } from "@/i18n/cursorGateway";
import { cardSlots } from "./cursorGatewayOptions";

function BackupForm({
  card,
  text,
  onChange,
}: {
  card: Provider;
  text: CursorGatewayText;
  onChange: () => void;
}) {
  const [label, setLabel] = useState(""),
    [key, setKey] = useState("");
  const [remove, setRemove] = useState(""),
    [busy, setBusy] = useState(false),
    [notice, setNotice] = useState(""),
    [error, setError] = useState("");
  const slots = cardSlots(card, text.primary).filter((s) => s.id !== "primary");
  async function change(id?: string) {
    if (busy) return;
    setBusy(true);
    setError("");
    setNotice("");
    onChange();
    try {
      if (id) {
        await cursorGatewayApi.removeBackup(card.id, id);
        setRemove("");
      } else {
        const value = key;
        setKey("");
        await cursorGatewayApi.addBackup(card.id, label.trim(), value);
        setLabel("");
      }
      await queryClient.invalidateQueries({
        queryKey: ["providers", "cursor"],
      });
      setNotice(id ? text.removed : text.saved);
    } catch (e) {
      setError(gatewayProblem(e, text));
    } finally {
      setBusy(false);
    }
  }
  return (
    <fieldset disabled={busy} className="space-y-3">
      <ul className="space-y-1">
        {slots.map((s) => (
          <li className="flex flex-wrap items-center gap-2" key={s.id}>
            <span className="grow">{s.label}</span>
            {remove === s.id ? (
              <>
                <Button
                  variant="destructive"
                  size="sm"
                  onClick={() => change(s.id)}
                >
                  {text.remove} {s.label}
                </Button>
                <Button variant="quiet" size="sm" onClick={() => setRemove("")}>
                  {text.cancel}
                </Button>
              </>
            ) : (
              <Button
                variant="quiet"
                size="sm"
                aria-label={text.remove + " " + s.label}
                onClick={() => setRemove(s.id)}
              >
                {text.remove}
              </Button>
            )}
          </li>
        ))}
      </ul>
      <div className="grid items-end gap-2 sm:grid-cols-[1fr_1fr_auto]">
        <label className="grid gap-1">
          {text.slotLabel}
          <Input
            value={label}
            onChange={(e) => setLabel(e.target.value)}
            maxLength={120}
          />
        </label>
        <label className="grid gap-1">
          {text.backupKey}
          <Input
            type="password"
            autoComplete="new-password"
            value={key}
            onChange={(e) => setKey(e.target.value)}
          />
        </label>
        <Button
          variant="outline"
          disabled={!label.trim() || !key.trim()}
          onClick={() => change()}
        >
          {text.saveBackup}
        </Button>
      </div>
      {notice && <p role="status">{notice}</p>}
      {error && <CursorHelpError topic="setup">{error}</CursorHelpError>}
    </fieldset>
  );
}

export function CursorBackupKeys({
  providers,
  text,
  onChange,
}: {
  providers: Record<string, Provider>;
  text: CursorGatewayText;
  onChange: () => void;
}) {
  const manual = Object.values(providers).filter((p) => !p.meta?.cloudrelay);
  const [id, setId] = useState("");
  const card = manual.find((c) => c.id === id) ?? manual[0];
  if (!card) return null;
  return (
    <details className="border-t border-border pt-3 text-body">
      <summary className="cursor-pointer font-medium">{text.spares}</summary>
      <div className="space-y-3 pt-3">
        <label className="grid max-w-md gap-1">
          {text.card}
          <select
            className={fieldClass + " h-control"}
            value={card.id}
            onChange={(e) => setId(e.target.value)}
          >
            {manual.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        </label>
        <BackupForm key={card.id} card={card} text={text} onChange={onChange} />
      </div>
    </details>
  );
}
