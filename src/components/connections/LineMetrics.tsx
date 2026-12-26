import { ArrowDownWideNarrow, ChevronDown, History } from "lucide-react";
import { HelpTip } from "@/components/ui/help-tip";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useCopy } from "@/lib/api/relayConsole";
import {
  displayRate,
  displaySpeed,
  displayTtft,
  type Metrics,
  type MetricOrder,
} from "./performance";
import type { PerformanceData } from "./usePerformance";

export interface PerformanceView {
  performance: PerformanceData;
  order: MetricOrder;
  setOrder: (order: MetricOrder) => void;
}

export function MetricToolbar({
  performance,
  order,
  setOrder,
}: PerformanceView) {
  const c = useCopy();
  const choices = {
    default: c("默认排序", "Default order"),
    tps: c("TPS 最高", "Highest TPS"),
    availability: c("可用率最高", "Highest availability"),
    ttft: c("首字最快", "Fastest first token"),
  };
  const through = performance.through && Date.parse(performance.through);
  const time =
    through && Number.isFinite(through)
      ? new Date(through).toLocaleString(undefined, {
          month: "numeric",
          day: "numeric",
          hour: "2-digit",
          minute: "2-digit",
        })
      : undefined;
  return (
    <div className="conn-performance-bar">
      <History size={15} />
      <span>{c("近 24 小时", "Last 24 hours")}</span>
      <HelpTip title={c("线路指标", "Route metrics")} side="bottom">
        <span className="block">
          {c(
            "TPS 是每秒输出的 Token 数，含首字等待，按输出量加权。",
            "TPS is output tokens per second, including the initial wait and weighted by output volume.",
          )}
        </span>
        <span className="mt-1 block">
          {c(
            "可用率按请求成功比例计算。首字 P50 是等待第一个 Token 的中位时间。",
            "Availability is the share of successful requests. TTFT P50 is the median wait for the first token.",
          )}
        </span>
        <span className="mt-1 block">
          {c(
            "每格代表一小时，从左到右由早到晚。灰色表示缺少样本。本机数据仅来自经过代理的请求。",
            "Each block is one hour, oldest first. Gray means insufficient data. Local figures use proxied traffic only.",
          )}
        </span>
        {time && (
          <span className="mt-1 block">
            {c("云端统计至 ", "Cloud data through ")}
            {time}
          </span>
        )}
      </HelpTip>
      {(performance.cloudFailed || performance.localFailed) && (
        <span role="status" className="conn-metric-error">
          {performance.cloudFailed && performance.localFailed
            ? c("统计暂不可用", "Metrics unavailable")
            : performance.cloudFailed
              ? c("云端统计暂不可用", "Cloud data unavailable")
              : c("本机统计暂不可用", "Local data unavailable")}
        </span>
      )}
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button
            className="conn-sort"
            aria-label={c("线路排序", "Sort routes") + " · " + choices[order]}
          >
            <ArrowDownWideNarrow size={15} />
            {choices[order]}
            <ChevronDown size={14} />
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuRadioGroup
            value={order}
            onValueChange={(value) => setOrder(value as MetricOrder)}
          >
            {(Object.keys(choices) as MetricOrder[]).map((id) => (
              <DropdownMenuRadioItem key={id} value={id}>
                {choices[id]}
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}

export function LineMetrics({
  metrics: m,
  cloud,
  id,
}: {
  metrics: Metrics;
  cloud: boolean;
  id?: string;
}) {
  const c = useCopy();
  const source = c("本机", "Local");
  const latency = displayTtft(m.ttft);
  const success = displayRate(m.availability);
  const speed = displaySpeed(m.tps);
  const samples =
    m.requests != null
      ? c("本机 " + m.requests + " 次请求", m.requests + " local requests")
      : "";
  const title = (local: boolean, label: string) =>
    (local ? samples : cloud ? "CloudRelay" : source) + " · " + label;
  const barLabels = {
    good: c("正常", "Healthy"),
    minor: c("部分异常", "Degraded"),
    major: c("严重异常", "Major disruption"),
    down: c("不可用", "Unavailable"),
    unknown: c("无数据", "No data"),
  };
  const hasHistory = m.hours.some((state) => state !== "unknown");
  function interval(i: number) {
    if (m.start == null || !Number.isFinite(m.start))
      return c("第 " + (i + 1) + " 小时", "Hour " + (i + 1));
    const label = (n: number) => {
      const time = new Date(m.start! + n * 3_600_000);
      return (
        String(time.getHours()).padStart(2, "0") +
        ":" +
        String(time.getMinutes()).padStart(2, "0")
      );
    };
    return label(i) + "–" + label(i + 1);
  }
  return (
    <span className="conn-metrics" id={id}>
      <span
        className="conn-metric"
        title={title(
          m.localTps,
          c("每秒输出 Token 数", "Output tokens per second"),
        )}
      >
        <span>
          {cloud && m.localTps
            ? c("本机 TPS", "Local TPS")
            : c("输出 TPS", "Output TPS")}
        </span>
        <strong data-value={m.tps != null ? "speed" : undefined}>
          {speed}
        </strong>
      </span>
      <span
        className="conn-metric"
        title={title(m.localRate, c("请求成功率", "Request success rate"))}
      >
        <span>
          {!cloud
            ? c("成功率", "Success")
            : m.localRate
              ? c("本机成功率", "Local rate")
              : c("可用率", "Availability")}
        </span>
        <strong
          data-value={
            m.availability == null
              ? undefined
              : m.availability >= 0.99
                ? "good"
                : m.availability >= 0.95
                  ? "minor"
                  : "down"
          }
        >
          {success}
        </strong>
      </span>
      <span
        className="conn-metric"
        title={title(
          m.localTtft,
          c("首字响应时间中位数", "Median time to first token"),
        )}
      >
        <span>
          {cloud && m.localTtft
            ? c("本机首字", "Local TTFT")
            : c("首字 P50", "TTFT P50")}
        </span>
        <strong data-value={m.ttft != null ? "ttft" : undefined}>
          {latency}
        </strong>
      </span>
      {hasHistory && (
        <span className="conn-history" aria-hidden="true">
          {m.hours.map((state, i) => (
            <span
              data-health={state}
              key={i}
              title={
                (m.localHistory ? source : "CloudRelay") +
                " · " +
                interval(i) +
                " · " +
                barLabels[state]
              }
            />
          ))}
        </span>
      )}
    </span>
  );
}
