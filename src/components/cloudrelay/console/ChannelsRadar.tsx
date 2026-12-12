import { useState } from "react";
import { Button } from "@/components/ui/button";
import { fieldClass } from "@/components/ui/input";
import {
  type ConsoleProps,
  useConsoleQuery,
  useCopy,
} from "@/lib/api/relayConsole";

interface Reading {
  date: string;
  score: number | null;
  status: string;
  passed: number;
  tasks: number;
  cost_usd: number | null;
  wall_time_human: string;
}
interface Series {
  label: string;
  model: string;
  reasoning_effort: string;
  latest?: Reading | null;
  recent_days?: Reading[] | null;
}
interface Rating {
  id: string;
  label: string;
  average: number | null;
  count: number;
}
interface Snapshot {
  updated_at: string;
  iq?: {
    primary: Series;
    comparisons?: Series[] | null;
    status: string;
    day: string;
  } | null;
  ratings?: {
    day: string;
    window_hours: number;
    models?: Rating[] | null;
    history?: { day: string; models: Rating[] }[] | null;
  } | null;
}

// The desktop removes fields named `key` from console responses, including non-secret series IDs.
function seriesName(series: Series) {
  return (
    series.label ||
    [series.model, series.reasoning_effort].filter(Boolean).join(" ")
  );
}

function ReadingStatus({ status }: { status?: string }) {
  const c = useCopy();
  if (status === "green")
    return <span className="text-success-text">{c("正常", "Normal")}</span>;
  if (status === "yellow")
    return <span className="text-warning-text">{c("波动", "Variable")}</span>;
  if (status === "red")
    return <span className="text-danger-text">{c("降智", "Degraded")}</span>;
  return <span className="cr-muted">—</span>;
}

function Benchmark({ iq }: { iq: NonNullable<Snapshot["iq"]> }) {
  const c = useCopy();
  const [selection, setSelection] = useState("");
  const models = [iq.primary, ...(iq.comparisons ?? [])].filter(
    (series) => series?.latest || series?.recent_days?.length,
  );
  const current =
    models.find((series) => seriesName(series) === selection) ?? models[0];
  if (!current) return null;
  const readings = new Map(
    (current.recent_days ?? []).map((point) => [point.date, point] as const),
  );
  if (current.latest) readings.set(current.latest.date, current.latest);
  const recent = [...readings.values()].sort((a, b) =>
    b.date.localeCompare(a.date),
  );
  return (
    <section className="cr-stack min-w-0">
      <div className="cr-row flex-wrap justify-between">
        <h3 className="font-semibold">{c("基准评测", "Benchmark")}</h3>
        <select
          aria-label={c("评测模型", "Benchmark model")}
          className={`${fieldClass} h-control min-w-0 max-w-xs truncate`}
          value={seriesName(current)}
          onChange={(e) => setSelection(e.target.value)}
        >
          {models.map((series) => (
            <option key={seriesName(series)} value={seriesName(series)}>
              {seriesName(series)}
            </option>
          ))}
        </select>
      </div>
      <div className="cr-scroll min-w-0">
        <table className="cr-table w-full tabular-nums">
          <thead>
            <tr>
              <th>{c("评测日期", "Run")}</th>
              <th>IQ</th>
              <th>{c("状态", "Status")}</th>
              <th>{c("通过题数", "Passed")}</th>
              <th>{c("费用", "Cost")}</th>
              <th>{c("耗时", "Duration")}</th>
            </tr>
          </thead>
          <tbody>
            {recent.map((point) => (
              <tr key={point.date}>
                <td>{point.date}</td>
                <td className="font-medium">
                  {point.score?.toFixed(1) ?? "—"}
                </td>
                <td>
                  <ReadingStatus
                    status={
                      point.status ||
                      (current === iq.primary && point === current.latest
                        ? iq.status
                        : undefined)
                    }
                  />
                </td>
                <td>
                  {point.tasks > 0 ? `${point.passed}/${point.tasks}` : "—"}
                </td>
                <td>
                  {point.cost_usd == null
                    ? "—"
                    : `$${point.cost_usd.toFixed(2)}`}
                </td>
                <td>{point.wall_time_human || "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

export function ModelRadar({ status }: Pick<ConsoleProps, "status">) {
  const c = useCopy();
  const { data, isPending, isError, refetch, isFetching } =
    useConsoleQuery<Snapshot>(status, "/model-radar");
  const { iq, ratings, updated_at } = data ?? {};
  const hasIQ =
    iq &&
    [iq.primary, ...(iq.comparisons ?? [])].some(
      (series) => series?.latest || series?.recent_days?.length,
    );
  const history = ratings?.history
    ?.filter((day) => day.models?.length)
    .sort((a, b) => b.day.localeCompare(a.day))[0];
  const rows = ratings?.models?.length ? ratings.models : history?.models;
  return (
    <>
      <div className="cr-row flex-wrap justify-between">
        <span className="cr-muted">
          {updated_at && !updated_at.startsWith("0001") && (
            <time dateTime={updated_at}>
              {c("更新于", "Updated")} {new Date(updated_at).toLocaleString()}
            </time>
          )}
        </span>
        <Button
          type="button"
          size="compact"
          variant="neutral"
          disabled={isFetching}
          onClick={() => void refetch()}
        >
          {isError ? c("重试", "Retry") : c("刷新雷达", "Refresh radar")}
        </Button>
      </div>
      {isPending && (
        <p role="status" className="cr-muted">
          {c("正在加载雷达…", "Loading radar…")}
        </p>
      )}
      {isError && (
        <p className="cr-error" role="alert">
          {data
            ? c(
                "刷新失败，显示上次的数据。",
                "Refresh failed. Showing previous data.",
              )
            : c("雷达加载失败。", "Radar unavailable.")}
        </p>
      )}
      {!isPending && !isError && !hasIQ && !rows?.length && (
        <p className="cr-muted" role="status">
          {c("暂无评测或评分数据", "No benchmark or community ratings yet")}
        </p>
      )}
      {hasIQ && <Benchmark iq={iq} />}
      {!!rows?.length && (
        <section className="cr-stack min-w-0">
          <div className="cr-row flex-wrap justify-between">
            <h3 className="font-semibold">
              {c("社区评分", "Community ratings")}
            </h3>
            <span className="cr-muted">
              {ratings?.models?.length && ratings.window_hours
                ? c(
                    `近 ${ratings.window_hours} 小时`,
                    `Last ${ratings.window_hours} hours`,
                  )
                : history?.day}
            </span>
          </div>
          <div className="cr-scroll min-w-0">
            <table className="cr-table w-full tabular-nums">
              <thead>
                <tr>
                  <th>{c("模型", "Model")}</th>
                  <th>{c("评分（满分 10）", "Score out of 10")}</th>
                  <th>{c("评分人数", "Ratings")}</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((row) => (
                  <tr key={row.id}>
                    <td>{row.label || row.id}</td>
                    <td>{row.average?.toFixed(1) ?? "—"}</td>
                    <td>{row.count}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}
    </>
  );
}
