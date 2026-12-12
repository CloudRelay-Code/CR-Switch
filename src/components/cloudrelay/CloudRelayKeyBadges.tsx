import type { TFunction } from "i18next";
import {
  Coins,
  KeyRound,
  Layers,
  LayoutGrid,
  ShieldCheck,
  type LucideIcon,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { ProviderIcon } from "@/components/ProviderIcon";
import { Badge } from "@/components/ui/badge";
import type { CloudRelayKeyMetadata } from "@/lib/api/cloudrelay";
import { cn } from "@/lib/utils";

interface PlatformBadgeStyle {
  name: string;
  icon: string | LucideIcon;
  color: string;
}

const platforms = new Map<string, PlatformBadgeStyle>([
  [
    "anthropic",
    {
      name: "Anthropic",
      icon: "claude",
      color:
        "border-amber-200 bg-amber-50 text-amber-800 dark:border-amber-800 dark:bg-amber-950/50 dark:text-amber-200",
    },
  ],
  [
    "antigravity",
    {
      name: "Antigravity",
      icon: "antigravity",
      color:
        "border-purple-200 bg-purple-50 text-purple-800 dark:border-purple-800 dark:bg-purple-950/50 dark:text-purple-200",
    },
  ],
  [
    "cline",
    {
      name: "Cline",
      icon: "cline",
      color:
        "border-violet-200 bg-violet-50 text-violet-800 dark:border-violet-800 dark:bg-violet-950/50 dark:text-violet-200",
    },
  ],
  [
    "command_code",
    {
      name: "Command Code",
      icon: "commandcode",
      color:
        "border-neutral-200 bg-neutral-100 text-neutral-800 dark:border-neutral-700 dark:bg-neutral-800 dark:text-neutral-200",
    },
  ],
  [
    "composite",
    {
      name: "Composite",
      icon: Layers,
      color:
        "border-cyan-200 bg-cyan-50 text-cyan-800 dark:border-cyan-800 dark:bg-cyan-950/50 dark:text-cyan-200",
    },
  ],
  [
    "deepseek",
    {
      name: "DeepSeek",
      icon: "deepseek",
      color:
        "border-teal-200 bg-teal-50 text-teal-800 dark:border-teal-800 dark:bg-teal-950/50 dark:text-teal-200",
    },
  ],
  [
    "gemini",
    {
      name: "Gemini",
      icon: "gemini",
      color:
        "border-sky-200 bg-sky-50 text-sky-800 dark:border-sky-800 dark:bg-sky-950/50 dark:text-sky-200",
    },
  ],
  [
    "grok",
    {
      name: "Grok",
      icon: "grok",
      color:
        "border-zinc-200 bg-zinc-100 text-zinc-800 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200",
    },
  ],
  [
    "kimi",
    {
      name: "Kimi",
      icon: "kimi",
      color:
        "border-pink-200 bg-pink-50 text-pink-800 dark:border-pink-800 dark:bg-pink-950/50 dark:text-pink-200",
    },
  ],
  [
    "minimax",
    {
      name: "MiniMax",
      icon: "minimax",
      color:
        "border-rose-200 bg-rose-50 text-rose-800 dark:border-rose-800 dark:bg-rose-950/50 dark:text-rose-200",
    },
  ],
  [
    "openai",
    {
      name: "OpenAI",
      icon: "openai",
      color:
        "border-green-200 bg-green-50 text-green-800 dark:border-green-800 dark:bg-green-950/50 dark:text-green-200",
    },
  ],
  [
    "opencode_go",
    {
      name: "OpenCode Go",
      icon: "opencode",
      color:
        "border-yellow-200 bg-yellow-50 text-yellow-800 dark:border-yellow-800 dark:bg-yellow-950/50 dark:text-yellow-200",
    },
  ],
  [
    "typesafe",
    {
      name: "TypeSafe",
      icon: ShieldCheck,
      color:
        "border-slate-200 bg-slate-100 text-slate-800 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200",
    },
  ],
  [
    "zhipu",
    {
      name: "Zhipu GLM",
      icon: "zhipu",
      color:
        "border-indigo-200 bg-indigo-50 text-indigo-800 dark:border-indigo-800 dark:bg-indigo-950/50 dark:text-indigo-200",
    },
  ],
]);

export function cloudRelayPlatformName(
  platform: CloudRelayKeyMetadata["platform"],
  t: TFunction,
) {
  if (!platform) return undefined;
  const name = platforms.get(platform)?.name ?? platform;
  return platform === "zhipu"
    ? t("cloudrelay.platforms.zhipu", { defaultValue: name })
    : name;
}

function BadgeIcon({
  icon: Icon,
  name,
  size = 14,
}: {
  icon: PlatformBadgeStyle["icon"];
  name: string;
  size?: number;
}) {
  return typeof Icon === "string" ? (
    <span aria-hidden="true" className="inline-flex shrink-0">
      <ProviderIcon icon={Icon} name={name} size={size} showFallback={false} />
    </span>
  ) : (
    <Icon aria-hidden="true" className="shrink-0" size={size} />
  );
}

export function CloudRelayRate({
  platform,
  rate,
}: {
  platform?: string | null;
  rate: string;
}) {
  const { t } = useTranslation();
  const style = platform ? platforms.get(platform) : undefined;
  return (
    <span
      className={cn(
        "inline-flex w-fit items-center justify-center gap-1 whitespace-nowrap rounded-full px-2 py-0.5 text-caption font-medium tabular-nums",
        style?.color ?? "bg-subtle text-fg-2",
      )}
    >
      {rate}× {t("cloudrelay.badges.multiplier", { defaultValue: "rate" })}
    </span>
  );
}

export function CloudRelayGroupBadge({
  metadata,
}: {
  metadata: CloudRelayKeyMetadata;
}) {
  const { t } = useTranslation();
  const { groupName, platform, groupRateMultiplier } = metadata;
  const group = groupName?.trim() || t("cloudrelay.ungrouped");
  const style = platform ? platforms.get(platform) : undefined;
  const platformName = cloudRelayPlatformName(platform, t);
  const rate =
    groupRateMultiplier == null ? undefined : `${groupRateMultiplier}×`;

  return (
    <span
      className={cn(
        "inline-flex min-w-0 max-w-full items-center gap-1.5 rounded-control px-2 py-0.5 text-caption font-medium",
        style?.color ?? "bg-subtle text-fg-2",
      )}
      data-cloudrelay-platform={platform || "unknown"}
      title={[group, platformName, rate].filter(Boolean).join(" · ")}
    >
      <BadgeIcon icon={style?.icon ?? Layers} name={group} />
      <span className="min-w-0 truncate">{group}</span>
      {platformName && <span className="sr-only">{platformName}</span>}
      {rate && (
        <span className="shrink-0 rounded bg-black/5 px-1.5 text-badge tabular-nums dark:bg-white/10">
          {rate}
        </span>
      )}
    </span>
  );
}

export function CloudRelayKeyBadges({
  metadata,
}: {
  metadata: CloudRelayKeyMetadata;
}) {
  const { t } = useTranslation();
  const platform = metadata.platform
    ? platforms.get(metadata.platform)
    : undefined;
  const badges = [
    {
      field: "name",
      label: t("cloudrelay.badges.name"),
      icon: KeyRound,
      value: metadata.name || "—",
      color:
        "border-blue-500/25 bg-blue-500/10 text-blue-800 dark:text-blue-200",
    },
    {
      field: "group",
      label: t("cloudrelay.badges.group"),
      icon: Layers,
      value: metadata.groupName || t("cloudrelay.ungrouped"),
      color:
        "border-violet-500/25 bg-violet-500/10 text-violet-800 dark:text-violet-200",
    },
    {
      field: "platform",
      label: t("cloudrelay.badges.platform"),
      icon: platform?.icon ?? LayoutGrid,
      value: cloudRelayPlatformName(metadata.platform, t) ?? "—",
      color: platform?.color ?? "border-border bg-subtle text-fg-2",
    },
    {
      field: "rate",
      label: t("cloudrelay.badges.rate"),
      icon: Coins,
      value:
        metadata.groupRateMultiplier == null
          ? "—"
          : `${metadata.groupRateMultiplier}×`,
      color:
        "border-amber-500/25 bg-amber-500/10 text-amber-900 dark:text-amber-200",
    },
  ];

  return (
    <div className="flex min-w-0 flex-wrap gap-1.5">
      {badges.map(({ field, label, value, icon, color }) => (
        <Badge
          key={field}
          data-cloudrelay-badge={field}
          variant="outline"
          className={cn(
            "min-w-0 max-w-full gap-1.5 rounded-control py-1 font-medium",
            color,
          )}
        >
          <BadgeIcon
            icon={icon}
            name={value}
            size={field === "platform" ? 14 : 12}
          />
          <span className="shrink-0 text-current/80">{label}</span>
          <span aria-hidden="true">·</span>
          <span className="min-w-0 truncate font-semibold" title={value}>
            {value}
          </span>
        </Badge>
      ))}
    </div>
  );
}
