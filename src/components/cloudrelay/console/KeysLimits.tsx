import { useState } from "react";
import { Input } from "@/components/ui/input";
import { useCopy } from "@/lib/api/relayConsole";

const periods = ["5h", "1d", "7d"] as const;
type Period = (typeof periods)[number];
type Limit = "quota" | `rate_limit_${Period}`;
export type KeyAmounts = {
  quota: number;
  quota_used: number;
} & Partial<Record<`rate_limit_${Period}` | `usage_${Period}`, number>> &
  Partial<Record<`reset_${Period}_at`, string | null>>;

// Only limits are writable. Usage counters and reset instants belong to the site.
const limits: Limit[] = [
  "quota",
  ...periods.map((period) => `rate_limit_${period}` as const),
];
export function changedLimits(data: FormData, initial?: KeyAmounts) {
  const changes: Partial<Record<Limit, number>> = {};
  for (const field of limits) {
    const raw = data.get(field);
    if (raw == null) continue;
    // Blank removes an existing cap. Unset limits are omitted on creation.
    const value = Number(raw);
    if (!Number.isFinite(value) || value < 0) return null;
    if (value !== (initial?.[field] ?? 0)) changes[field] = value;
  }
  return changes;
}

function amount(value: number | undefined) {
  return value == null
    ? "—"
    : `$${value.toLocaleString(undefined, { maximumFractionDigits: 6 })}`;
}

export function KeyLimits({ initial }: { initial?: KeyAmounts }) {
  const c = useCopy();
  const [quota, setQuota] = useState(initial?.quota ?? 0);
  const labels = {
    "5h": c("5 小时上限", "5-hour limit"),
    "1d": c("1 天上限", "1-day limit"),
    "7d": c("7 天上限", "7-day limit"),
  };
  const unlimited = c("不限额", "Unlimited");
  return (
    <>
      <div className="grid min-w-0 gap-1">
        <label className="grid min-w-0 gap-1">
          {c("额度上限（USD）", "Quota (USD)")}
          <Input
            name="quota"
            type="number"
            min={0}
            step="any"
            defaultValue={initial?.quota || ""}
            placeholder={c("留空或填 0 不限额", "Blank or 0 for unlimited")}
            onChange={(event) => setQuota(Number(event.target.value))}
          />
        </label>
        {initial && (
          <div className="flex flex-wrap justify-between gap-x-3 text-caption tabular-nums text-fg-2">
            <span>
              {c("已用", "Used")} {amount(initial.quota_used)}
            </span>
            <span>
              {quota === initial.quota
                ? c("剩余总额度", "Remaining quota")
                : c("调整后剩余", "Remaining after saving")}{" "}
              {quota === 0
                ? unlimited
                : amount(Math.max(0, quota - initial.quota_used))}
            </span>
          </div>
        )}
      </div>
      <details
        className="min-w-0 border-y border-border py-2"
        onInvalidCapture={(event) => {
          event.currentTarget.open = true;
        }}
      >
        <summary className="cursor-pointer rounded-control py-0.5 font-medium text-fg-1 hover:text-action-text focus-visible:outline focus-visible:outline-ring">
          {c("周期上限（USD）", "Spending limits (USD)")}
          <span className="ms-2 text-caption font-normal text-fg-2">
            {c("5 小时 / 1 天 / 7 天", "5 hours / 1 day / 7 days")}
          </span>
        </summary>
        <p className="mt-1 text-caption text-fg-2">
          {c("留空或填 0 不限额。", "Leave blank or enter 0 for no limit.")}
        </p>
        <div className="mt-2 grid gap-2">
          {periods.map((period) => {
            const field = `rate_limit_${period}` as const;
            const used = initial?.[`usage_${period}` as const];
            const reset = initial?.[`reset_${period}_at` as const];
            return (
              <div key={period} className="grid gap-1">
                <label className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
                  {labels[period]}
                  <Input
                    name={field}
                    type="number"
                    min={0}
                    step="any"
                    placeholder={unlimited}
                    className="min-w-0 flex-[1_1_7rem] tabular-nums sm:max-w-48"
                    defaultValue={initial?.[field] || ""}
                  />
                </label>
                {initial && (
                  <div className="flex flex-wrap justify-between gap-x-3 text-caption tabular-nums text-fg-2">
                    <span>
                      {c("已用", "Used")} {amount(used)}
                    </span>
                    {reset && Number.isFinite(Date.parse(reset)) && (
                      <time dateTime={reset}>
                        {c("恢复时间", "Resets")}{" "}
                        {new Date(reset).toLocaleString()}
                      </time>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </details>
    </>
  );
}
