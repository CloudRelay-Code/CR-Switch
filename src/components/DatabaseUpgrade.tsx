import { invoke } from "@tauri-apps/api/core";
import { exit } from "@tauri-apps/plugin-process";
import { Database, ExternalLink, FolderOpen } from "lucide-react";
import { useTranslation } from "react-i18next";
import { AuthorContact } from "@/components/AuthorContact";
import { Button } from "@/components/ui/button";
import { RELEASES_URL } from "@/lib/crSwitch";

interface DatabaseUpgradeProps {
  payload: {
    path?: string;
    error?: string;
    kind?: string;
    db_version?: number;
    supported_version?: number;
  };
}

export function DatabaseUpgrade({ payload }: DatabaseUpgradeProps) {
  const { t } = useTranslation();
  return (
    <div className="flex min-h-screen items-center justify-center bg-surface p-6 text-fg-1">
      <div className="w-full max-w-lg space-y-5 rounded-2xl border border-border/60 bg-surface p-7 shadow-xl">
        <div className="flex items-start gap-4">
          <div className="flex h-12 w-12 shrink-0 items-center justify-center rounded-xl bg-warning-soft text-warning-text">
            <Database className="h-6 w-6" />
          </div>
          <div className="space-y-1">
            <h1 className="text-lg font-semibold">{t("dbUpgrade.title")}</h1>
            <p className="text-sm text-fg-2">{t("dbUpgrade.description")}</p>
            {payload.db_version != null &&
              payload.supported_version != null && (
                <p className="pt-0.5 text-xs text-fg-2 tabular-nums">
                  {t("dbUpgrade.versionInfo", {
                    db: payload.db_version,
                    supported: payload.supported_version,
                  })}
                </p>
              )}
          </div>
        </div>
        {(payload.error || payload.path) && (
          <div className="space-y-1 rounded-lg border border-border/50 bg-subtle p-3 text-xs text-fg-2">
            {payload.error && (
              <p className="break-words font-mono">{payload.error}</p>
            )}
            {payload.path && (
              <p className="break-all">
                {t("dbUpgrade.dbPath")}
                {" · "}
                {payload.path}
              </p>
            )}
          </div>
        )}
        <AuthorContact />
        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="outline"
            className="gap-2"
            onClick={() => void invoke("open_app_config_folder")}
          >
            <FolderOpen className="h-4 w-4" />
            {t("dbUpgrade.openConfigDir")}
          </Button>
          <Button
            variant="outline"
            className="gap-2"
            onClick={() => void invoke("open_external", { url: RELEASES_URL })}
          >
            <ExternalLink className="h-4 w-4" />
            {t("dbUpgrade.openReleases")}
          </Button>
          <Button
            variant="ghost"
            className="ml-auto"
            onClick={() => void exit(0)}
          >
            {t("dbUpgrade.quit")}
          </Button>
        </div>
      </div>
    </div>
  );
}
