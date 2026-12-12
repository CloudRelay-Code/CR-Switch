import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Bar,
  BarChart,
  CartesianGrid,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import { Button } from "@/components/ui/button";
import { fieldClass, Input } from "@/components/ui/input";
import { TablePagination } from "@/components/usage/TablePagination";
import {
  consoleKey,
  consoleRequest,
  useConsoleQuery,
  useCopy,
  type ConsoleProps,
} from "@/lib/api/relayConsole";
import { supportText } from "./SupportPrivacy";
import {
  chartPoints,
  cloudId,
  credits,
  localDay,
  currentMonth,
  recentDays,
  type AccountCharges,
  type Charges,
  type ModelUsage,
  type UsageFilters,
  type UsagePoint,
} from "./UsageData";
import { UsageRecords } from "./UsageRecords";

type View = "requests" | "errors" | "models" | "keys";
type Status = ConsoleProps["status"];

export function CloudUsage(props: ConsoleProps) {
  return (
    <UsageWorkspace
      key={`${props.status.account.id}:${props.status.generation}:${props.initialAction ?? ""}`}
      {...props}
    />
  );
}

function UsageWorkspace({ status, navigate, initialAction }: ConsoleProps) {
  const t = useCopy();
  const [view, setView] = useState<View>(
    initialAction === "errors" ? "errors" : "requests",
  );
  const [dates, setDates] = useState(() =>
    initialAction === "month"
      ? currentMonth()
      : recentDays(initialAction === "today" ? 1 : 7),
  );
  const [keyId, setKeyId] = useState(() => {
    const id = initialAction?.match(/^key:(\d+)$/)?.[1];
    return id && status.keys.some((k) => k.id === id) ? id : "";
  });
  const [model, setModel] = useState("");
  const today = localDay(new Date());
  const valid =
    !!dates.start_date &&
    !!dates.end_date &&
    dates.start_date <= dates.end_date &&
    dates.end_date <= today;
  const key = cloudId(keyId);
  const range: UsageFilters = {
    ...dates,
    timezone: Intl.DateTimeFormat().resolvedOptions().timeZone,
    ...(key ? { api_key_id: key } : {}),
  };
  const filters = model ? { ...range, model } : range;
  // Keep all models for these dates and this key available in the selector.
  const models = useConsoleQuery<{ models: ModelUsage[] }>(
    status,
    "/usage/dashboard/models",
    range,
    valid,
  );
  const options = (models.data?.models ?? []).filter(
    (m) => m.model && supportText(m.model) === m.model,
  );
  const views: [View, string][] = [
    ["requests", t("请求明细", "Requests")],
    ["errors", t("错误诊断", "Errors")],
    ["models", t("按模型", "By model")],
    ["keys", t("按 Key", "By key")],
  ];
  function chooseKey(id: string) {
    setKeyId(id);
    setModel("");
  }
  return (
    <div className="cr-stack min-w-0">
      <section className="cr-panel cr-stack min-w-0">
        <AccountSummary status={status} onSelect={setDates} />
        <div className="flex flex-wrap items-center gap-2">
          <div
            className="cr-tabs"
            role="group"
            aria-label={t("日期范围", "Date range")}
          >
            {[1, 7, 30].map((days) => {
              const range = recentDays(days);
              return (
                <button
                  type="button"
                  key={days}
                  aria-pressed={
                    dates.start_date === range.start_date &&
                    dates.end_date === range.end_date
                  }
                  onClick={() => setDates(range)}
                >
                  {days === 1
                    ? t("今天", "Today")
                    : t(`近 ${days} 天`, `${days} days`)}
                </button>
              );
            })}
          </div>
          <div className="flex min-w-0 flex-wrap items-center gap-1.5">
            <Input
              type="date"
              className="w-auto min-w-0"
              aria-label={t("开始日期", "Start date")}
              value={dates.start_date}
              max={today}
              onChange={(e) =>
                setDates({ ...dates, start_date: e.target.value })
              }
            />
            <span className="cr-muted">{t("至", "to")}</span>
            <Input
              type="date"
              className="w-auto min-w-0"
              aria-label={t("结束日期", "End date")}
              value={dates.end_date}
              max={today}
              onChange={(e) => setDates({ ...dates, end_date: e.target.value })}
            />
          </div>
          <select
            aria-label="API Key"
            className={`${fieldClass} h-control min-w-0 flex-[1_1_9rem]`}
            value={keyId}
            onChange={(e) => chooseKey(e.target.value)}
          >
            <option value="">{t("全部 Key", "All keys")}</option>
            {status.keys
              .filter((k) => cloudId(k.id))
              .map((k) => (
                <option key={k.id} value={k.id}>
                  {supportText(k.name)} #{k.id}
                </option>
              ))}
          </select>
          <select
            aria-label={t("请求模型", "Requested model")}
            className={`${fieldClass} h-control min-w-0 flex-[1_1_10rem]`}
            value={model}
            onChange={(e) => setModel(e.target.value)}
          >
            <option value="">{t("全部模型", "All models")}</option>
            {model && !options.some((m) => m.model === model) && (
              <option value={model}>{model}</option>
            )}
            {options.map((m) => (
              <option key={m.model} value={m.model}>
                {m.model}
              </option>
            ))}
          </select>
        </div>
        {!valid ? (
          <p role="alert" className="cr-error">
            {t(
              "请选择完整日期，开始日期不能晚于结束日期，结束日期不能晚于今天。",
              "Choose a valid date range ending on or before today.",
            )}
          </p>
        ) : (
          <>
            {models.isError && (
              <Retry
                onRetry={models.refetch}
                label={t("模型统计加载失败", "Could not load model usage")}
              />
            )}
            <Trend status={status} filters={filters} />
          </>
        )}
      </section>
      <section className="cr-panel cr-stack min-w-0">
        <div
          className="cr-tabs flex-wrap"
          role="group"
          aria-label={t("账单视图", "Billing view")}
        >
          {views.map(([id, label]) => (
            <button
              key={id}
              type="button"
              aria-pressed={id === view}
              onClick={() => setView(id)}
            >
              {label}
            </button>
          ))}
        </div>
        {view === "keys" ? (
          <KeyBreakdown
            status={status}
            onSelect={(id) => {
              chooseKey(id);
              setView("requests");
            }}
          />
        ) : (
          valid &&
          (view === "models" ? (
            !models.isError &&
            (models.data ? (
              <ModelBreakdown
                rows={options}
                onSelect={(name) => {
                  setModel(name);
                  setView("requests");
                }}
              />
            ) : (
              <p className="cr-muted" role="status">
                {t("正在加载模型…", "Loading models…")}
              </p>
            ))
          ) : (
            <UsageRecords
              key={JSON.stringify([filters, view])}
              status={status}
              navigate={navigate}
              filters={filters}
              errors={view === "errors"}
              selectModel={setModel}
            />
          ))
        )}
      </section>
    </div>
  );
}

function Retry({ label, onRetry }: { label: string; onRetry: () => void }) {
  const t = useCopy();
  return (
    <div role="alert" className="cr-row cr-error">
      {label}
      <Button size="sm" variant="outline" onClick={() => onRetry()}>
        {t("重试", "Retry")}
      </Button>
    </div>
  );
}

function AccountSummary({
  status,
  onSelect,
}: {
  status: Status;
  onSelect: (range: ReturnType<typeof currentMonth>) => void;
}) {
  const t = useCopy();
  const { data, isError, refetch } = useConsoleQuery<AccountCharges>(
    status,
    "/usage/dashboard/stats",
  );
  const month = useConsoleQuery<{ trend: UsagePoint[] }>(
    status,
    "/usage/dashboard/trend",
    {
      ...currentMonth(),
      timezone: Intl.DateTimeFormat().resolvedOptions().timeZone,
      granularity: "day",
    },
  );
  const monthlyCost = month.data?.trend?.reduce(
    (total, point) => total + point.actual_cost,
    0,
  );
  return (
    <header className="cr-row flex-wrap justify-between">
      <h2 className="font-semibold">{t("账户消费", "Account spending")}</h2>
      {isError ? (
        <Retry
          label={t("账户统计加载失败", "Account totals unavailable")}
          onRetry={refetch}
        />
      ) : (
        data && (
          <div className="cr-muted flex flex-wrap gap-x-3 tabular-nums">
            <button
              className="hover:text-action-text"
              onClick={() => onSelect(recentDays(1))}
            >
              {t("今日消费", "Spent today")} {credits(data.today_actual_cost)}
            </button>
            <button
              className="hover:text-action-text"
              onClick={() => onSelect(currentMonth())}
            >
              {t("本月消费", "Spent this month")} {credits(monthlyCost)}
            </button>
            <span>
              {data.consumption_history_since &&
              data.recorded_actual_cost != null
                ? t(
                    `自 ${data.consumption_history_since} 起`,
                    `Since ${data.consumption_history_since}`,
                  )
                : t("已记录消费", "Recorded charges")}{" "}
              {credits(data.recorded_actual_cost ?? data.total_actual_cost)}
            </span>
          </div>
        )
      )}
    </header>
  );
}

function Trend({ status, filters }: { status: Status; filters: UsageFilters }) {
  const t = useCopy();
  const hourly = filters.start_date === filters.end_date;
  const trend = useConsoleQuery<{ trend: UsagePoint[] }>(
    status,
    "/usage/dashboard/trend",
    { ...filters, granularity: hourly ? "hour" : "day" },
  );
  if (trend.isError)
    return (
      <Retry
        label={t("消费趋势加载失败", "Could not load spending trend")}
        onRetry={trend.refetch}
      />
    );
  if (!trend.data)
    return (
      <p role="status" className="cr-muted">
        {t("正在加载消费趋势…", "Loading spending trend…")}
      </p>
    );
  const points = trend.data.trend ?? [];
  if (!points.length)
    return (
      <p className="cr-muted">
        {t("所选范围没有用量记录。", "No usage in this range.")}
      </p>
    );
  // The stats endpoint is account-wide. Only the trend covers the whole
  // selection, including requests beyond the current page.
  const total = points.reduce(
    (sum, p) => ({
      actual: sum.actual + p.actual_cost,
      requests: sum.requests + p.requests,
      tokens: sum.tokens + p.total_tokens,
    }),
    { actual: 0, requests: 0, tokens: 0 },
  );
  const tick = { fill: "var(--text-2)", fontSize: 11 };
  return (
    <figure className="min-w-0 tabular-nums">
      <figcaption className="mb-2 flex flex-wrap items-baseline gap-x-4 gap-y-1">
        <span>
          {t("所选范围实扣", "Selected charges")}{" "}
          <strong className="text-base">{credits(total.actual)}</strong>
        </span>
        <span className="cr-muted">
          {t(
            `${total.requests.toLocaleString()} 次请求`,
            `${total.requests.toLocaleString()} requests`,
          )}{" "}
          · {total.tokens.toLocaleString()} Tokens
        </span>
        <span className="cr-muted ml-auto">
          {hourly
            ? t("每小时消费", "Hourly charges")
            : t("每日消费", "Daily charges")}
        </span>
      </figcaption>
      <ResponsiveContainer width="100%" height={138}>
        <BarChart
          data={chartPoints(points, filters)}
          margin={{ top: 5, right: 8, bottom: 0, left: 0 }}
        >
          <CartesianGrid vertical={false} stroke="var(--chart-grid)" />
          <XAxis
            dataKey="date"
            axisLine={false}
            tickLine={false}
            tick={tick}
            minTickGap={12}
            tickFormatter={(value: string) => value.slice(hourly ? 11 : 5)}
          />
          <YAxis
            width={55}
            axisLine={false}
            tickLine={false}
            tick={tick}
            tickCount={4}
          />
          <Tooltip
            cursor={{ fill: "var(--bg-subtle)" }}
            isAnimationActive={false}
            itemStyle={{ color: "var(--text-1)" }}
            contentStyle={{
              background: "var(--bg-card)",
              borderColor: "var(--chart-grid)",
              borderRadius: 6,
            }}
            formatter={(value) => credits(Number(value))}
          />
          <Bar
            name={t("实际扣费", "Actual charge")}
            dataKey="actual_cost"
            maxBarSize={42}
            fill="var(--chart-usage)"
            radius={[3, 3, 0, 0]}
            isAnimationActive={false}
          />
        </BarChart>
      </ResponsiveContainer>
    </figure>
  );
}

function ModelBreakdown({
  rows,
  onSelect,
}: {
  rows: ModelUsage[];
  onSelect: (model: string) => void;
}) {
  const t = useCopy();
  if (!rows.length)
    return (
      <p className="cr-muted">{t("暂无模型用量。", "No usage by model.")}</p>
    );
  return (
    <div className="cr-scroll">
      <table className="cr-table tabular-nums">
        <caption className="cr-muted pb-2 text-left">
          {t(
            "按所选日期和 Key 汇总，点击模型查看明细。",
            "All models for these dates and key. Select a model to see requests.",
          )}
        </caption>
        <thead>
          <tr>
            <th>{t("请求模型", "Requested model")}</th>
            <th>{t("请求数", "Requests")}</th>
            <th>Tokens</th>
            <th>{t("实际扣费", "Actual charge")}</th>
          </tr>
        </thead>
        <tbody>
          {[...rows]
            .sort((a, b) => b.actual_cost - a.actual_cost)
            .map((m) => (
              <tr key={m.model}>
                <td>
                  <Button
                    variant="link"
                    size="sm"
                    className="px-0"
                    onClick={() => onSelect(m.model)}
                  >
                    {m.model}
                  </Button>
                </td>
                <td>{m.requests.toLocaleString()}</td>
                <td>{m.total_tokens.toLocaleString()}</td>
                <td className="font-medium">{credits(m.actual_cost)}</td>
              </tr>
            ))}
        </tbody>
      </table>
    </div>
  );
}

// This POST reads today's and rolling 30-day charges only. Page the local
// key list so every request stays below the service's 100-ID limit.
function KeyBreakdown({
  status,
  onSelect,
}: {
  status: Status;
  onSelect: (id: string) => void;
}) {
  const t = useCopy();
  const [page, setPage] = useState(0);
  const keys = status.keys.filter((k) => cloudId(k.id));
  const visible = keys.slice(page * 20, page * 20 + 20);
  const ids = visible.map((k) => Number(k.id));
  const path = "/usage/dashboard/api-keys-usage";
  const query = useQuery({
    queryKey: [...consoleKey(status), path, ids],
    queryFn: () =>
      consoleRequest<{ stats: Record<string, Charges> }>(status, "POST", path, {
        api_key_ids: ids,
      }),
    enabled: !!ids.length,
    retry: false,
    gcTime: 0,
  });
  if (!keys.length)
    return (
      <p className="cr-muted">
        {t("暂无可查看的 Key。", "No keys available.")}
      </p>
    );
  if (query.isError)
    return (
      <Retry
        label={t("Key 消费加载失败", "Could not load charges by key")}
        onRetry={query.refetch}
      />
    );
  if (!query.data)
    return (
      <p className="cr-muted" role="status">
        {t("正在加载 Key 消费…", "Loading key charges…")}
      </p>
    );
  return (
    <>
      <div className="cr-scroll">
        <table className="cr-table tabular-nums">
          <caption className="cr-muted pb-2 text-left">
            {t(
              "此表固定显示全部 Key 的今日和近 30 天实扣。点击 Key 查看所选日期的明细。",
              "Fixed periods for all keys. Select a key to see requests for your dates.",
            )}
          </caption>
          <thead>
            <tr>
              <th>API Key</th>
              <th>{t("今日", "Today")}</th>
              <th>{t("近 30 天", "Last 30 days")}</th>
            </tr>
          </thead>
          <tbody>
            {visible.map((k) => (
              <tr key={k.id}>
                <td>
                  <Button
                    variant="link"
                    size="sm"
                    className="px-0"
                    onClick={() => onSelect(k.id)}
                  >
                    {supportText(k.name)} #{k.id}
                  </Button>
                </td>
                <td>{credits(query.data.stats[k.id]?.today_actual_cost)}</td>
                <td>{credits(query.data.stats[k.id]?.total_actual_cost)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <TablePagination
        page={page}
        total={keys.length}
        totalPages={Math.ceil(keys.length / 20)}
        onPageChange={setPage}
      />
    </>
  );
}
