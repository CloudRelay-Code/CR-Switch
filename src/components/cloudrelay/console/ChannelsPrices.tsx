import { useState } from "react";
import { Button } from "@/components/ui/button";
import { fieldClass, Input } from "@/components/ui/input";
import {
  type ConsoleProps,
  useConsoleQuery,
  useCopy,
} from "@/lib/api/relayConsole";
import {
  formatRate,
  RateDetails,
  type RelayGroup,
  useGroupRates,
} from "./ChannelsGroups";

type Price = number | null | undefined;
interface Prices {
  input_price?: Price;
  output_price?: Price;
  cache_read_price?: Price;
  cache_write_price?: Price;
  cache_write_1h_price?: Price;
  cache_write_12h_price?: Price;
  per_request_price?: Price;
}
interface Tier extends Prices {
  min_tokens: number;
  max_tokens: number | null;
  tier_label?: string;
  input_multiplier?: Price;
  output_multiplier?: Price;
  cache_read_multiplier?: Price;
  cache_write_multiplier?: Price;
}
interface Pricing extends Prices {
  billing_mode: "token" | "image" | "video" | "per_request";
  image_input_price?: Price;
  image_output_price?: Price;
  intervals?: Tier[] | null;
  reasoning_effort_multipliers?: Record<string, number> | null;
  time_pricing?: {
    timezone: string;
    weekdays_only?: boolean;
    periods: { start_time: string; end_time: string; multiplier: number }[];
  } | null;
}
interface Model {
  name: string;
  pricing: Pricing | null;
  pricing_by_group?: Record<string, Pricing>;
}
interface Channel {
  name: string;
  description: string;
  platforms: {
    platform: string;
    groups: RelayGroup[];
    supported_models: Model[];
  }[];
}

function dollars(price: Price, scale = 1) {
  return price == null ? "—" : `$${Number((price * scale).toPrecision(10))}`;
}

function tierPrice(absolute: Price, base: Price, multiplier: Price) {
  return absolute ?? (base == null ? null : base * (multiplier ?? 1));
}

function ModelPrice({ pricing }: { pricing?: Pricing | null }) {
  const c = useCopy();
  if (!pricing)
    return <span className="cr-muted">{c("暂无定价", "No pricing")}</span>;
  const p = pricing;
  const token = p.billing_mode === "token";
  const unit = token
    ? c("百万 Token", "1M tokens")
    : p.billing_mode === "video"
      ? c("秒", "second")
      : c("次", "request");
  const perRequest =
    p.billing_mode === "image"
      ? (p.image_output_price ?? p.per_request_price)
      : p.per_request_price;
  const schedule = p.time_pricing;
  const efforts = Object.entries(p.reasoning_effort_multipliers ?? {});
  const tokenPrices = (tier?: Tier) => {
    const write = tier?.cache_write_price;
    const fields = [
      [
        c("输入", "In"),
        tierPrice(tier?.input_price, p.input_price, tier?.input_multiplier),
      ],
      [
        c("输出", "Out"),
        tierPrice(tier?.output_price, p.output_price, tier?.output_multiplier),
      ],
      [
        c("缓存读", "Cache read"),
        tierPrice(
          tier?.cache_read_price,
          p.cache_read_price,
          tier?.cache_read_multiplier,
        ),
      ],
      [
        c("缓存写", "Cache write"),
        tierPrice(write, p.cache_write_price, tier?.cache_write_multiplier),
      ],
      [
        c("写 1h", "Write 1h"),
        tierPrice(
          tier?.cache_write_1h_price ?? write,
          p.cache_write_1h_price,
          tier?.cache_write_multiplier,
        ),
      ],
      [
        c("写 12h", "Write 12h"),
        tierPrice(
          tier?.cache_write_12h_price ??
            (p.cache_write_12h_price == null ? null : write),
          p.cache_write_12h_price,
          tier?.cache_write_multiplier,
        ),
      ],
      [c("图片输入", "Image in"), p.image_input_price],
      [c("图片输出", "Image out"), p.image_output_price],
    ] as const;
    return (
      fields
        .filter(([, price]) => price != null)
        .map(([name, price]) => `${name} ${dollars(price, 1_000_000)}`)
        .join(" · ") || "—"
    );
  };
  return (
    <div className="grid min-w-0 gap-1 whitespace-normal tabular-nums">
      <div>
        {token ? tokenPrices() : dollars(perRequest)} / {unit}
      </div>
      {p.intervals?.map((tier, i) => (
        <div key={i} className="cr-muted">
          {tier.tier_label || `(${tier.min_tokens}, ${tier.max_tokens ?? "∞"}]`}{" "}
          · {token ? tokenPrices(tier) : dollars(tier.per_request_price)} /{" "}
          {unit}
        </div>
      ))}
      {!!efforts.length && (
        <div className="cr-muted">
          {c("推理强度", "Effort")}{" "}
          {efforts
            .map(([name, rate]) => `${name} ${formatRate(rate)}×`)
            .join(" · ")}
        </div>
      )}
      {schedule && (
        <div className="cr-muted">
          {schedule.weekdays_only && c("工作日 ", "Weekdays ")}
          {schedule.timezone}{" "}
          {schedule.periods
            .map(
              (t) =>
                `${t.start_time}–${t.end_time} ${formatRate(t.multiplier)}×`,
            )
            .join(" · ")}
        </div>
      )}
    </div>
  );
}

export function ChannelPrices({ status }: Pick<ConsoleProps, "status">) {
  const c = useCopy();
  const [search, setSearch] = useState("");
  const [choice, setChoice] = useState("");
  const { rates, settings, rateFor } = useGroupRates(status);
  const enabled = settings.data?.available_channels_enabled !== false;
  const channels = useConsoleQuery<Channel[]>(
    status,
    "/channels/available",
    undefined,
    enabled && !settings.isPending,
  );
  if (!enabled)
    return (
      <p className="cr-muted">
        {c("站点未开放渠道价格。", "The price directory is disabled.")}
      </p>
    );
  if (channels.isPending)
    return (
      <p role="status" className="cr-muted">
        {c("正在加载模型价格…", "Loading model prices…")}
      </p>
    );
  if (channels.isError)
    return (
      <div className="cr-row cr-error" role="alert">
        {c("模型价格加载失败", "Could not load prices")}
        <Button
          variant="neutral"
          size="compact"
          disabled={channels.isFetching}
          onClick={() => void channels.refetch()}
        >
          {c("重试", "Retry")}
        </Button>
      </div>
    );
  const term = search.trim().toLowerCase();
  const options = (channels.data ?? []).flatMap((channel) =>
    channel.platforms.flatMap((section) => {
      const models = section.supported_models ?? [];
      const found = models.filter((model) =>
        model.name.toLowerCase().includes(term),
      );
      return section.groups.flatMap((group) => {
        const name = `${channel.name} · ${section.platform} · ${group.name}`;
        const matches = name.toLowerCase().includes(term);
        if (!matches && !found.length) return [];
        return [
          {
            id: `${channel.name}:${section.platform}:${group.id}`,
            name,
            group,
            models: matches ? models : found,
            description: channel.description,
          },
        ];
      });
    }),
  );
  const selected = options.find((entry) => entry.id === choice) ?? options[0];
  return (
    <>
      <div className="cr-row flex-wrap">
        <Input
          type="search"
          aria-label={c(
            "搜索渠道、分组或模型",
            "Search channels, groups or models",
          )}
          placeholder={c(
            "搜索渠道、分组或模型",
            "Search channels, groups or models",
          )}
          className="min-w-0 flex-[1_1_13rem]"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        {selected && (
          <select
            className={`${fieldClass} h-control min-w-0 flex-[2_1_15rem] truncate`}
            aria-label={c("渠道和分组", "Channel and group")}
            value={selected.id}
            onChange={(e) => setChoice(e.target.value)}
          >
            {options.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.name}
              </option>
            ))}
          </select>
        )}
      </div>
      {!selected ? (
        <p role="status" className="cr-muted">
          {term
            ? c("没有匹配的渠道或模型", "No matching channels or models")
            : c("暂无可用渠道", "No channels available")}
        </p>
      ) : (
        <>
          {selected.description && (
            <p className="cr-muted break-words">{selected.description}</p>
          )}
          <div className="cr-row flex-wrap">
            <RateDetails rate={rateFor(selected.group)} />
            {rates.isError && (
              <span className="cr-error">
                {c("专属倍率暂不可用", "Personal rates unavailable")}
              </span>
            )}
          </div>
          <p className="cr-muted">
            {c(
              "下表为美元基价，未乘倍率。分组高峰倍率只影响 Token 计费。",
              "Base prices in USD before multipliers. Group peak rates apply only to tokens.",
            )}
          </p>
          {!selected.models.length ? (
            <p className="cr-muted">{c("暂无模型价格", "No model prices")}</p>
          ) : (
            <div className="cr-scroll min-w-0">
              <table className="cr-table w-full">
                <thead>
                  <tr>
                    <th>{c("模型", "Model")}</th>
                    <th>{c("价格", "Price")}</th>
                  </tr>
                </thead>
                <tbody>
                  {selected.models.map((model) => (
                    <tr key={model.name}>
                      <td>
                        <div className="min-w-24 max-w-60 whitespace-normal break-all">
                          {model.name}
                        </div>
                      </td>
                      <td>
                        <ModelPrice
                          pricing={
                            model.pricing_by_group?.[selected.group.id] ??
                            model.pricing
                          }
                        />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </>
      )}
    </>
  );
}
