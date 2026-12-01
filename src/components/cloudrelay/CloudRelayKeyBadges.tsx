import { Calculator, KeyRound, Layers, LayoutGrid } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Badge } from "@/components/ui/badge";
import type { CloudRelayKeyMetadata } from "@/lib/api/cloudrelay";
import { cn } from "@/lib/utils";

const platforms: Record<string, string> = {
  anthropic: "Anthropic",
  antigravity: "Antigravity",
  cline: "Cline",
  command_code: "Command Code",
  composite: "Composite",
  deepseek: "DeepSeek",
  gemini: "Gemini",
  grok: "Grok",
  kimi: "Kimi",
  minimax: "MiniMax",
  openai: "OpenAI",
  opencode_go: "OpenCode Go",
  typesafe: "TypeSafe",
  zhipu: "Zhipu",
};

export function cloudRelayPlatformName(platform: string | null | undefined) {
  return platform ? (platforms[platform] ?? platform) : undefined;
}

export function CloudRelayKeyBadges({
  metadata,
}: {
  metadata: CloudRelayKeyMetadata;
}) {
  const { t } = useTranslation();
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
      icon: LayoutGrid,
      value: cloudRelayPlatformName(metadata.platform) || "—",
      color:
        "border-teal-500/25 bg-teal-500/10 text-teal-800 dark:text-teal-200",
    },
    {
      field: "rate",
      label: t("cloudrelay.badges.rate"),
      icon: Calculator,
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
      {badges.map(({ field, label, value, icon: Icon, color }) => (
        <Badge
          key={field}
          data-cloudrelay-badge={field}
          variant="outline"
          className={cn(
            "min-w-0 max-w-full gap-1.5 rounded-control py-1 font-medium",
            color,
          )}
        >
          <Icon aria-hidden="true" className="size-3 shrink-0" />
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
