import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "@/lib/toast";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import type { SettingsFormState } from "@/hooks/useSettings";
import { SettingsSwitchRow } from "@/components/settings/SettingsLayout";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { settingsApi } from "@/lib/api";
import { formatBytes } from "@/components/settings/BackupStorageSection";
import { CodexDesktopEnhancements } from "./CodexDesktopEnhancements";
import { HistoryMigrationRow } from "./CodexHistoryMigration";
import { sanitizeDir } from "@/config/directoryApps";
import { CodexQuotaProtectionSettings } from "./CodexQuotaProtectionSettings";

interface CodexAuthSettingsProps {
  settings: SettingsFormState;
  /** 返回 false（或 resolve 为 false）表示保存失败；其余返回值视为成功 */
  onChange: (
    updates: Partial<SettingsFormState>,
  ) => void | boolean | Promise<void | boolean>;
  /** 已保存的 Codex 配置目录覆盖（不是输入框里的草稿）：变了就重读会话压缩状态 */
  codexConfigDir?: string;
  /** 设置页会先乐观更新表单。等保存完成并刷新设置后再读取迁入候选。 */
  savedHistoryEnabled?: boolean;
}

export function CodexAuthSettings({
  settings,
  onChange,
  codexConfigDir,
  savedHistoryEnabled = true,
}: CodexAuthSettingsProps) {
  const { t } = useTranslation();
  const [showEnableConfirm, setShowEnableConfirm] = useState(false);
  const [showDisableConfirm, setShowDisableConfirm] = useState(false);
  const [hasUnifyBackup, setHasUnifyBackup] = useState(false);
  // 会话压缩开关以 config.toml 为准，不走设置表单的自动保存
  const [sessionCompression, setSessionCompression] = useState<
    boolean | "loading" | "error"
  >("loading");
  const [sessionCompressionSaving, setSessionCompressionSaving] =
    useState(false);
  const [sessionsBytes, setSessionsBytes] = useState<number | null>(null);

  const [compressionRevision, setCompressionRevision] = useState(0);
  useTauriEvent<string>("codex-desktop-enhancements-changed", (key) => {
    if (key === "codexSessionCompression")
      setCompressionRevision((revision) => revision + 1);
  });

  // 后端按已保存的目录读写 config.toml，同页保存新目录后要跟着重读
  useEffect(() => {
    let cancelled = false;
    setSessionCompression("loading");
    setSessionsBytes(null);
    void settingsApi
      .getCodexSessionCompression()
      .catch(() => "error" as const)
      .then((enabled) => {
        if (!cancelled) setSessionCompression(enabled);
      });
    void settingsApi
      .getCodexSessionsDiskUsage()
      .catch(() => null)
      .then((bytes) => {
        if (!cancelled) setSessionsBytes(bytes);
      });
    return () => {
      cancelled = true;
    };
  }, [codexConfigDir, compressionRevision]);

  const handleSessionCompressionChange = async (checked: boolean) => {
    setSessionCompressionSaving(true);
    try {
      setSessionCompression(
        await settingsApi.setCodexSessionCompression(checked),
      );
    } catch (error) {
      console.error("Failed to toggle codex session compression:", error);
      toast.error(t("settings.codexSessionCompressionFailed"));
    } finally {
      setSessionCompressionSaving(false);
    }
  };

  const handleUnifyHistoryChange = (checked: boolean) => {
    if (checked) {
      setShowEnableConfirm(true);
      return;
    }
    // 先探测有无迁移备份，决定关闭弹窗是否提供"恢复备份"勾选
    void settingsApi
      .hasCodexUnifyHistoryBackup()
      .catch(() => false)
      .then((hasBackup) => {
        setHasUnifyBackup(hasBackup);
        setShowDisableConfirm(true);
      });
  };

  const handleEnableConfirm = () => {
    setShowEnableConfirm(false);
    void onChange({
      unifyCodexSessionHistory: true,
    });
  };

  // 旧授权的后台补迁可能尚未写完备份。
  const showRestoreOption =
    hasUnifyBackup || (settings.unifyCodexMigrateExisting ?? false);

  const handleDisableConfirm = async (restoreBackup: boolean) => {
    setShowDisableConfirm(false);
    const saved = await onChange({
      unifyCodexSessionHistory: false,
      unifyCodexMigrateExisting: false,
    });
    // 关闭保存失败时绝不还原：否则开关仍开着（live 仍统一路由），
    // 已迁移会话却被翻回 openai 桶，历史被拆成两半。
    if (saved === false) return;
    // 不再以探测结果短路：还原命令会在迁移锁上排队，等到迁移落盘后
    // 拿到完整账本；确实无账本时由 skippedReason 提示。
    if (!restoreBackup) return;
    try {
      const result = await settingsApi.restoreCodexUnifiedHistory();
      if (result.skippedReason) {
        // unify_toggle_on：还原排队期间开关被重新开启，后端拒绝还原
        toast.info(
          result.skippedReason === "unify_toggle_on"
            ? t("settings.unifyCodexHistoryRestoreSkippedToggleOn")
            : t("settings.unifyCodexHistoryRestoreNothing"),
        );
        return;
      }
      toast.success(
        t("settings.unifyCodexHistoryRestoreCompleted", {
          files: result.restoredJsonlFiles,
          rows: result.restoredStateRows,
        }),
      );
    } catch (error) {
      console.error("Failed to restore codex unified history:", error);
      toast.error(t("settings.unifyCodexHistoryRestoreFailed"));
    }
  };

  // 设置 → 应用配置 → Codex 卡片里的认证、额度与会话设置
  // 经典子 agent 开关在 Codex 聚合页签的「聚合设置」里。
  return (
    <>
      <CodexQuotaProtectionSettings settings={settings} onChange={onChange} />
      <SettingsSwitchRow
        label={t("settings.preserveCodexOfficialAuthOnSwitch")}
        help={{
          title: t("settings.preserveCodexOfficialAuthOnSwitch"),
          body: t("settings.preserveCodexOfficialAuthOnSwitchDescription"),
        }}
        checked={settings.preserveCodexOfficialAuthOnSwitch ?? false}
        onCheckedChange={(value) =>
          onChange({ preserveCodexOfficialAuthOnSwitch: value })
        }
      />

      <SettingsSwitchRow
        label={t("settings.unifyCodexSessionHistory")}
        help={{
          title: t("settings.unifyCodexSessionHistory"),
          body: t("settings.unifyCodexSessionHistoryDescription"),
        }}
        checked={settings.unifyCodexSessionHistory ?? true}
        onCheckedChange={handleUnifyHistoryChange}
      />
      {savedHistoryEnabled &&
        (settings.unifyCodexSessionHistory ?? true) &&
        sanitizeDir(settings.codexConfigDir) ===
          sanitizeDir(codexConfigDir) && (
          <HistoryMigrationRow key={codexConfigDir ?? ""} />
        )}

      <SettingsSwitchRow
        label={t("settings.codexSessionCompression")}
        help={{
          title: t("settings.codexSessionCompression"),
          body: t("settings.codexSessionCompressionDescription"),
        }}
        description={
          sessionCompression === "error"
            ? t("settings.codexSessionCompressionFailed")
            : sessionsBytes === null
              ? undefined
              : t("settings.codexSessionCompressionUsage", {
                  size: formatBytes(sessionsBytes),
                })
        }
        checked={
          sessionCompression === "loading" || sessionCompression === true
        }
        disabled={
          typeof sessionCompression !== "boolean" || sessionCompressionSaving
        }
        onCheckedChange={(value) => void handleSessionCompressionChange(value)}
      />

      <CodexDesktopEnhancements />
      <ConfirmDialog
        isOpen={showEnableConfirm}
        title={t("confirm.unifyCodexHistory.title")}
        message={t("confirm.unifyCodexHistory.message")}
        confirmText={t("confirm.unifyCodexHistory.confirm")}
        variant="info"
        onConfirm={handleEnableConfirm}
        onCancel={() => setShowEnableConfirm(false)}
      />

      <ConfirmDialog
        isOpen={showDisableConfirm}
        title={t("confirm.unifyCodexHistoryOff.title")}
        message={t("confirm.unifyCodexHistoryOff.message")}
        checkboxLabel={
          showRestoreOption
            ? t("confirm.unifyCodexHistoryOff.restoreBackup")
            : undefined
        }
        checkboxDefaultChecked
        confirmText={t("confirm.unifyCodexHistoryOff.confirm")}
        variant="info"
        onConfirm={(restoreBackup) => void handleDisableConfirm(restoreBackup)}
        onCancel={() => setShowDisableConfirm(false)}
      />
    </>
  );
}
