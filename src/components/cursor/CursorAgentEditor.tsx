import { ArrowDown, ArrowUp } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useCursorAgentText } from "@/i18n/cursorAgent";
import { useCursorGatewayText } from "@/i18n/cursorGateway";
import { fieldClass, Input } from "@/components/ui/input";
import {
  agentStrategies,
  validDraft,
  type AgentProfile,
  type AgentRow,
} from "@/lib/api/cursorAgent";
import { channelKey, type Channel } from "./useCursorAgent";
import type { Provider } from "@/types";

function primaryFirst(a: string, b: string) {
  return Number(b === "primary") - Number(a === "primary");
}

export function selectedChannels(
  profile: AgentProfile,
  options: Map<string, Channel>,
  providers: Record<string, Provider>,
) {
  return profile.rows.map((row, index) => {
    const key = channelKey(row.providerId, row.model);
    const channel = options.get(key);
    // Rust tries the primary first, then backups in the approved order.
    // Card metadata may have been re-ordered since the authorization.
    const byId = new Map(channel?.slots.map((slot) => [slot.id, slot]));
    const slots = [...row.slotIds]
      .sort(primaryFirst)
      .flatMap((id) => byId.get(id) ?? []);
    return {
      row,
      key,
      channel,
      slots,
      label:
        channel?.label ??
        (providers[row.providerId]?.name ?? "#" + (index + 1)) +
          " / " +
          row.model,
      unavailable: !channel || slots.length !== row.slotIds.length,
    };
  });
}

export function CursorAgentEditor({
  profile,
  saved,
  selected,
  options,
  change,
}: {
  profile: AgentProfile;
  saved: AgentProfile;
  selected: ReturnType<typeof selectedChannels>;
  options: Map<string, Channel>;
  change: (profile: AgentProfile) => void;
}) {
  const text = useCursorAgentText();
  const common = useCursorGatewayText();
  if (!options.size && !selected.length)
    return <p className="text-fg-2">{common.noModels}</p>;
  const { rows, control, strategy, retries } = profile;
  const chosen = new Set(selected.map((s) => s.key));
  const auto = selected.filter((s) => s.row.auto);
  const controlled = selected.filter((s) => s.row.id && !s.unavailable);
  const invalidControl =
    control !== "native" &&
    control !== "auto" &&
    !controlled.some((s) => s.row.id === control);
  const invalidRetries =
    !Number.isInteger(retries) || retries < 0 || retries > 5;
  const candidates = auto.flatMap((s) =>
    s.slots.map((slot) => s.label + " / " + slot.label),
  );
  const max = Math.min(retries + 1, candidates.length);
  let issue: string | undefined;
  if (invalidControl) issue = text.invalidControl;
  else if (invalidRetries) issue = text.invalidRetries;
  else if (selected.some((s) => s.unavailable)) issue = text.unavailable;
  else if (rows.some((r) => !r.slotIds.length)) issue = text.selectSlot;
  else if (
    rows.length &&
    (control !== "auto" || auto.length) &&
    !validDraft(profile)
  )
    issue = text.invalid;

  function add({ providerId, model }: Channel) {
    const previous = saved.rows.find(
      (r) => r.providerId === providerId && r.model === model,
    );
    change({
      ...profile,
      rows: [
        ...rows,
        { id: previous?.id ?? "", providerId, model, slotIds: [], auto: false },
      ],
    });
  }

  function patch(index: number, changes: Partial<AgentRow>) {
    change({
      ...profile,
      rows: rows.map((row, i) => (i === index ? { ...row, ...changes } : row)),
    });
  }
  function move(i: number, step: number) {
    const next = [...rows];
    const j = i + step;
    if (j < 0 || j >= rows.length) return;
    [next[i], next[j]] = [next[j], next[i]];
    change({ ...profile, rows: next });
  }

  const heading = (
    label: string,
    channel: Channel | undefined,
    toggle: () => void,
    checked: boolean,
  ) => (
    <label className="flex min-w-0 grow cursor-pointer flex-wrap items-center gap-x-3 gap-y-1">
      <span className="flex min-w-0 items-center gap-2">
        <input
          type="checkbox"
          aria-label={label}
          checked={checked}
          onChange={toggle}
        />
        <span className="break-all font-medium">{label}</span>
      </span>
      <span className="break-all text-caption text-fg-2">
        {channel?.target ?? common.unavailable}
      </span>
    </label>
  );

  return (
    <>
      <fieldset className="min-w-0 space-y-2">
        <legend className="font-semibold">{common.localCards}</legend>
        <div className="max-h-72 divide-y divide-border overflow-y-auto">
          {selected.map(({ row, key, label, channel, unavailable }, i) => (
            <div key={key} className="space-y-1.5 py-2">
              <div className="flex flex-wrap items-center gap-2">
                {heading(
                  label,
                  channel,
                  () =>
                    change({
                      ...profile,
                      rows: rows.filter((_, j) => i !== j),
                    }),
                  true,
                )}
                <div className="flex items-center">
                  {unavailable && (
                    <span className="text-caption text-danger">
                      {common.unavailable}
                    </span>
                  )}
                  <Button
                    variant="quiet"
                    size="icon-compact"
                    aria-label={text.up + " " + label}
                    title={text.up}
                    disabled={i === 0}
                    onClick={() => move(i, -1)}
                  >
                    <ArrowUp aria-hidden="true" size={15} />
                  </Button>
                  <Button
                    variant="quiet"
                    size="icon-compact"
                    aria-label={text.down + " " + label}
                    title={text.down}
                    disabled={i === rows.length - 1}
                    onClick={() => move(i, 1)}
                  >
                    <ArrowDown aria-hidden="true" size={15} />
                  </Button>
                </div>
              </div>
              {channel && (
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2 pl-5">
                  {channel.slots.map((slot) => (
                    <label
                      key={slot.id}
                      className="flex min-w-0 items-center gap-1.5"
                    >
                      <input
                        type="checkbox"
                        aria-label={label + " / " + slot.label}
                        checked={row.slotIds.includes(slot.id)}
                        onChange={(e) => {
                          const ids = new Set(row.slotIds);
                          if (e.target.checked) ids.add(slot.id);
                          else ids.delete(slot.id);
                          patch(i, { slotIds: [...ids].sort(primaryFirst) });
                        }}
                        disabled={unavailable}
                      />
                      <span className="break-all">{slot.label}</span>
                    </label>
                  ))}
                  <label className="flex items-center gap-1.5 border-l border-border pl-4 text-action-text">
                    <input
                      type="checkbox"
                      aria-label={label + " / " + text.include}
                      checked={row.auto}
                      disabled={unavailable}
                      onChange={(e) => patch(i, { auto: e.target.checked })}
                    />
                    {text.include}
                  </label>
                </div>
              )}
            </div>
          ))}
          {Array.from(options.values())
            .filter((c) => !chosen.has(c.key))
            .map((channel) => (
              <div key={channel.key} className="py-2">
                {heading(channel.label, channel, () => add(channel), false)}
              </div>
            ))}
        </div>
      </fieldset>
      <div className="grid min-w-0 gap-3 sm:grid-cols-3">
        <label className="grid min-w-0 gap-1">
          {text.control}
          <select
            className={fieldClass + " h-control min-w-0"}
            aria-label={text.control}
            value={control}
            onChange={(e) => change({ ...profile, control: e.target.value })}
          >
            <option value="native">{text.native}</option>
            <option value="auto" disabled={!auto.length}>
              {text.auto}
            </option>
            {invalidControl && (
              <option disabled value={control}>
                {common.unavailable}
              </option>
            )}
            {controlled.map((s) => (
              <option key={s.key} value={s.row.id}>
                {s.label}
              </option>
            ))}
          </select>
        </label>
        <label className="grid min-w-0 gap-1">
          {common.strategy}
          <select
            className={fieldClass + " h-control min-w-0"}
            aria-label={common.strategy}
            value={strategy}
            onChange={(e) =>
              change({
                ...profile,
                strategy: e.target.value as AgentProfile["strategy"],
              })
            }
          >
            {agentStrategies.map((s) => (
              <option key={s} value={s}>
                {common[s]}
              </option>
            ))}
          </select>
        </label>
        <label className="grid min-w-0 gap-1">
          {common.attempts}
          <Input
            type="number"
            min={0}
            max={5}
            step={1}
            value={Number.isNaN(retries) ? "" : retries}
            aria-invalid={invalidRetries}
            onChange={(e) =>
              change({ ...profile, retries: e.target.valueAsNumber })
            }
          />
        </label>
      </div>
      <div className="space-y-1 text-caption text-fg-2">
        <p>{text.fallback}</p>
        {!auto.length && (
          <p
            role={control === "auto" ? "alert" : undefined}
            className={control === "auto" ? "text-danger" : undefined}
          >
            {text.noAuto}
          </p>
        )}
      </div>
      {issue && (
        <p role="alert" className="text-danger">
          {issue}
        </p>
      )}
      {!!candidates.length && !issue && (
        <section
          aria-label={text.order}
          className="space-y-1 rounded-control bg-subtle p-3 text-caption"
        >
          <div className="flex flex-wrap gap-x-3 gap-y-1">
            <strong>{text.order}</strong>
            <span
              className={
                candidates.length > max
                  ? "font-medium text-warning-text"
                  : "text-fg-2"
              }
            >
              {text.limit
                .replace("{max}", String(max))
                .replace("{count}", String(candidates.length))}
            </span>
          </div>
          <p className="break-words">
            {strategy === "manual"
              ? candidates.slice(0, max).join(" → ")
              : text.ranked}
          </p>
        </section>
      )}
    </>
  );
}
