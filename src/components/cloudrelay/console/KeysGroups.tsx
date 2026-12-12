import { useState } from "react";
import { APP_DISPLAY_NAME } from "@/components/shell/AppGlyph";
import { Button } from "@/components/ui/button";
import { fieldClass } from "@/components/ui/input";
import { type ConsoleProps, useCopy } from "@/lib/api/relayConsole";
import type { AppId } from "@/lib/api/types";
import { cn } from "@/lib/utils";
import {
  formatRate,
  GroupMeter,
  type GroupInfo,
  RateDetails,
  type RelayGroup,
  useGroupDirectory,
} from "./ChannelsGroups";

// The group API only knows the platform. The desktop checks individual models
// and the client's routing mode after sync, before offering activation.
const preferred: Partial<Record<AppId, string>> = {
  codex: "openai",
  claude: "anthropic",
  "claude-desktop": "anthropic",
  gemini: "gemini",
  grokbuild: "grok",
  kimi: "kimi",
  dsh: "deepseek",
  zcode: "zhipu",
  mcode: "minimax",
  agy: "antigravity",
  opencode: "opencode_go",
};

function supportsClient(group: RelayGroup, app: AppId) {
  if (group.claude_code_only && !group.fallback_group_id && app !== "claude")
    return false;
  if (group.platform === "typesafe") return false;
  if (app === "gemini")
    return ["gemini", "antigravity", "composite"].includes(group.platform);
  if (app === "claude-desktop") {
    if (group.platform === "openai") return !!group.allow_messages_dispatch;
    return group.platform !== "gemini";
  }
  return true;
}

export function CreateGroupFields({
  status,
  forApp,
  initialGroupId,
}: Pick<ConsoleProps, "status"> & { forApp?: AppId; initialGroupId?: string }) {
  const c = useCopy();
  const [client, setClient] = useState<AppId>("codex");
  const app = forApp ?? client;
  const [choice, setChoice] = useState<string>();
  const groupId = choice ?? initialGroupId;
  const { entries, groups, rates, monitored } = useGroupDirectory(status);
  const candidates = entries.filter(({ group }) => supportsClient(group, app));
  const recommended = candidates.filter(
    ({ group }) => group.platform === preferred[app],
  );
  const others = candidates.filter(
    ({ group }) => group.platform !== preferred[app],
  );
  // Only recommend a group when neither the caller nor the user picked one.
  const selected =
    groupId !== undefined
      ? candidates.find(({ group }) => String(group.id) === groupId)
      : (recommended[0] ?? (forApp || !preferred[app] ? others[0] : undefined));
  const option = ({ group, rate }: GroupInfo) => (
    <option key={group.id} value={group.id}>
      {group.name} · {forApp ? c("计费倍率", "Rate") : group.platform}{" "}
      {formatRate(rate.current)}×
    </option>
  );
  const selectClass = cn(fieldClass, "h-control min-w-0 truncate");
  return (
    <>
      {forApp ? (
        <input type="hidden" name="app" value={forApp} />
      ) : (
        <label className="grid min-w-0 gap-1">
          {c("客户端", "Client")}
          <select
            className={selectClass}
            name="app"
            value={app}
            onChange={(event) => {
              setClient(event.target.value as AppId);
              setChoice(undefined);
            }}
          >
            {Object.entries(APP_DISPLAY_NAME).map(([id, name]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </select>
        </label>
      )}
      <div className="grid min-w-0 gap-1.5">
        <label className="grid min-w-0 gap-1">
          {forApp
            ? c("使用线路", "Connection")
            : c("可用分组", "Available group")}
          <select
            className={selectClass}
            name="group_id"
            required
            value={selected?.group.id ?? ""}
            onChange={(event) => setChoice(event.target.value)}
          >
            <option value="" disabled>
              {groups.isPending
                ? c("加载中…", "Loading…")
                : candidates.length
                  ? c("请选择分组", "Choose a group")
                  : c("暂无可用分组", "No groups available")}
            </option>
            {!!recommended.length && (
              <optgroup label={c("推荐", "Recommended")}>
                {recommended.map(option)}
              </optgroup>
            )}
            {!!others.length && (
              <optgroup label={c("其他分组", "Other groups")}>
                {others.map(option)}
              </optgroup>
            )}
          </select>
        </label>
        {groupId !== undefined && !selected && groups.isSuccess && (
          <p role="status" className="text-caption text-warning-text">
            {c(
              "指定的分组不可用，请重新选择。",
              "The selected group is unavailable. Choose another group.",
            )}
          </p>
        )}
        {groups.isError && (
          <div
            role="alert"
            className="flex items-center gap-2 text-caption text-danger-text"
          >
            {c("分组加载失败", "Could not load groups")}
            <Button
              type="button"
              size="compact"
              variant="neutral"
              onClick={() => void groups.refetch()}
            >
              {c("重试", "Retry")}
            </Button>
          </div>
        )}
        {selected && (
          <>
            {selected.group.description && (
              <span className="break-words text-caption text-fg-2">
                {selected.group.description}
              </span>
            )}
            <RateDetails rate={selected.rate} compact />
            {monitored && (
              <GroupMeter
                groupId={String(selected.group.id)}
                platform={selected.group.platform}
                health={selected.health}
              />
            )}
            {rates.isError && (
              <span className="text-caption text-warning-text">
                {c(
                  "专属倍率加载失败，显示分组倍率。",
                  "Personal rates unavailable. Showing group rates.",
                )}
              </span>
            )}
          </>
        )}
      </div>
    </>
  );
}
