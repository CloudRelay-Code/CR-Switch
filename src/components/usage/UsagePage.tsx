import { useSettings } from "@/hooks/useSettings";
import { type ReactNode, useEffect, useState } from "react";
import { CursorUsageSource } from "@/components/cursor/CursorUsageSource";
import { fieldClass } from "@/components/ui/input";
import { useCursorUsageText } from "@/i18n/cursorUsage";
import { useAutoExchangeRates } from "@/hooks/useAutoExchangeRates";
import type { SettingsFormState } from "@/hooks/useSettings";
import type { AppTypeFilter } from "@/types/usage";
import { UsageDashboard } from "./UsageDashboard";

interface UsagePageProps {
  initialSource?: "local" | "cursor";
  /** 从应用页「查看此应用的用量」进入时带上的应用筛选 */
  initialAppType?: AppTypeFilter;
  initialProviderName?: string;
  renderLocalHeader?: (actions: ReactNode) => ReactNode;
  /** 打开设置 → 本地路由（「记录请求用量」开关在那里） */
  onOpenRoutingSettings?: () => void;
}

/** 侧栏「用量统计」全局页（v7 S6）：不开路由也有数据（读会话日志）。 */
export function UsagePage({
  initialSource = "local",
  initialAppType,
  initialProviderName,
  renderLocalHeader,
  onOpenRoutingSettings,
}: UsagePageProps = {}) {
  const { settings, autoSaveSettings } = useSettings();
  const [source, setSource] = useState(initialSource);
  const { text } = useCursorUsageText();
  useEffect(() => setSource(initialSource), [initialSource]);

  const save = async (updates: Partial<SettingsFormState>) => {
    try {
      return (await autoSaveSettings(updates)) != null;
    } catch {
      // useSettings 已提示保存失败；将结果传回面板，回滚乐观更新的刷新间隔。
      return false;
    }
  };

  // 自动模式的汇率：进用量页时过期就取一次，取到后写回设置
  useAutoExchangeRates(
    settings?.usageDisplay,
    (usageDisplay) => save({ usageDisplay }),
    settings != null,
  );

  return (
    <div className="space-y-3">
      {!renderLocalHeader && (
        <label className="flex flex-wrap items-center gap-2 text-body">
          {text.source}
          <select
            className={fieldClass + " h-control w-auto"}
            value={source}
            onChange={(e) =>
              setSource(e.target.value === "cursor" ? "cursor" : "local")
            }
          >
            <option value="local">{text.local}</option>
            <option value="cursor">{text.cursor}</option>
          </select>
        </label>
      )}
      {!renderLocalHeader && source === "cursor" ? (
        <CursorUsageSource />
      ) : (
        <UsageDashboard
          refreshIntervalMs={settings?.usageDashboardRefreshIntervalMs}
          onRefreshIntervalChange={(usageDashboardRefreshIntervalMs) =>
            save({ usageDashboardRefreshIntervalMs })
          }
          sessionAutoSyncEnabled={settings?.sessionAutoSyncEnabled ?? true}
          settingsReady={settings != null}
          onSessionAutoSyncEnabledChange={(sessionAutoSyncEnabled) =>
            save({ sessionAutoSyncEnabled })
          }
          initialAppType={initialAppType}
          initialProviderName={initialProviderName}
          renderLocalHeader={renderLocalHeader}
          onOpenRoutingSettings={onOpenRoutingSettings}
          usageDisplay={settings?.usageDisplay}
          onUsageDisplayChange={(usageDisplay) => save({ usageDisplay })}
        />
      )}
    </div>
  );
}
