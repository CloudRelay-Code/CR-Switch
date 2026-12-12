import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { type ConsoleProps, useCopy } from "@/lib/api/relayConsole";
import { CloudRelayGroupBadge } from "../CloudRelayKeyBadges";
import {
  formatRate,
  GroupHealth,
  type GroupOrder,
  GroupSort,
  orderedGroups,
  RateDetails,
  useGroupDirectory,
} from "./ChannelsGroups";
import { ChannelPrices } from "./ChannelsPrices";
import { ModelRadar } from "./ChannelsRadar";

export function Channels(props: ConsoleProps) {
  return (
    <ChannelViews
      key={`${props.status.account.id}:${props.initialAction ?? ""}`}
      {...props}
    />
  );
}

function ChannelViews({ status, initialAction }: ConsoleProps) {
  const c = useCopy();
  const [view, setView] = useState(
    initialAction === "radar" || initialAction === "model-radar"
      ? "radar"
      : initialAction === "prices"
        ? "prices"
        : "groups",
  );
  return (
    <section className="cr-panel cr-stack min-w-0">
      <div
        role="group"
        aria-label={c("渠道", "Channels")}
        className="cr-tabs flex-wrap"
      >
        {[
          ["groups", c("分组健康", "Group health")],
          ["prices", c("模型价格", "Model prices")],
          ["radar", c("降智雷达", "Model radar")],
        ].map(([id, label]) => (
          <button
            type="button"
            key={id}
            aria-pressed={view === id}
            onClick={() => setView(id)}
          >
            {label}
          </button>
        ))}
      </div>
      {view === "groups" ? (
        <Groups status={status} />
      ) : view === "prices" ? (
        <ChannelPrices status={status} />
      ) : (
        <ModelRadar status={status} />
      )}
    </section>
  );
}

function Groups({ status }: Pick<ConsoleProps, "status">) {
  const c = useCopy();
  const [search, setSearch] = useState("");
  const [order, setOrder] = useState<GroupOrder>("default");
  const { groups, entries, availability, monitored, rates } =
    useGroupDirectory(status);
  const term = search.trim().toLowerCase();
  const visible = orderedGroups(
    entries.filter(({ group }) =>
      [group.name, group.platform, group.description].some((value) =>
        value?.toLowerCase().includes(term),
      ),
    ),
    order,
  );
  const through = monitored && availability.data?.data_through;
  return (
    <>
      <div className="cr-row flex-wrap justify-between">
        <Input
          type="search"
          aria-label={c("搜索分组", "Search groups")}
          className="min-w-0 flex-[1_1_12rem] sm:max-w-xs"
          placeholder={c("搜索分组或平台", "Search groups or platforms")}
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        <GroupSort value={order} onChange={setOrder} />
      </div>
      <div className="cr-row cr-muted flex-wrap justify-between">
        <span>
          {c(
            "价格按当前 Token 倍率从低到高排列。",
            "Price sorts by current token rate, lowest first.",
          )}
        </span>
        {through && (
          <time dateTime={through}>
            {c("数据截至", "Data through")} {new Date(through).toLocaleString()}
          </time>
        )}
      </div>
      {groups.isPending && (
        <p role="status" className="cr-muted">
          {c("正在加载分组…", "Loading groups…")}
        </p>
      )}
      {(
        [
          [groups, c("分组加载失败。", "Groups unavailable.")],
          [
            rates,
            c(
              "专属倍率加载失败，显示分组倍率。",
              "Personal rates unavailable. Showing group rates.",
            ),
          ],
          [
            monitored ? availability : null,
            c("暂时无法获取可用性。", "Uptime is temporarily unavailable."),
          ],
        ] as const
      ).map(
        ([query, message]) =>
          query?.isError && (
            <div
              className="cr-row cr-error flex-wrap"
              role="alert"
              key={message}
            >
              {message}
              <Button
                type="button"
                variant="neutral"
                size="compact"
                disabled={query.isFetching}
                onClick={() => void query.refetch()}
              >
                {c("重试", "Retry")}
              </Button>
            </div>
          ),
      )}
      {groups.isSuccess && !visible.length && (
        <p role="status" className="cr-muted">
          {term
            ? c("没有匹配的分组", "No matching groups")
            : c("暂无可用分组", "No groups available")}
        </p>
      )}
      <ul className="min-w-0 divide-y divide-border">
        {visible.map(({ group, rate, health }) => (
          <li
            key={`${group.platform}:${group.id}`}
            className="flex min-w-0 flex-wrap items-center justify-between gap-x-5 gap-y-2 py-3"
          >
            <div className="grid min-w-0 flex-[1_1_14rem] justify-items-start gap-1">
              <CloudRelayGroupBadge
                metadata={{
                  groupName: group.name,
                  platform: group.platform,
                  groupRateMultiplier: formatRate(rate.current),
                }}
              />
              <span className="cr-muted break-words">
                {[group.platform, group.description]
                  .filter(Boolean)
                  .join(" · ")}
              </span>
            </div>
            <div className="grid min-w-0 gap-1.5">
              <RateDetails rate={rate} compact />
              {monitored && <GroupHealth health={health} />}
            </div>
          </li>
        ))}
      </ul>
    </>
  );
}
