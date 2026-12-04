import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { exit } from "@tauri-apps/plugin-process";
import { Database, ExternalLink, FolderOpen, RotateCcw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { AuthorContact } from "@/components/AuthorContact";
import { Button } from "@/components/ui/button";
import { RELEASES_URL } from "@/lib/crSwitch";

export interface StartupErrorPayload {
  path?: string;
  error?: string;
  kind?: string;
  reason?: string;
  source_path?: string;
  target_path?: string;
  db_version?: number;
  supported_version?: number;
  rules_unavailable?: boolean;
}

const explanations: Record<string, string> = {
  unsupported_schema: "dbUpgrade.unsupported_schema",
  database_busy: "dbUpgrade.database_busy",
  backup_failed: "dbUpgrade.backup_failed",
  directory_conflict: "dbUpgrade.directory_conflict",
  permission_denied: "dbUpgrade.permission_denied",
  disk_full: "dbUpgrade.disk_full",
  damaged_database: "dbUpgrade.damaged_database",
};

export function DatabaseUpgrade({ payload }: { payload: StartupErrorPayload }) {
  const { t } = useTranslation();
  const [actionError, setActionError] = useState(false);
  const [restarting, setRestarting] = useState(false);
  const restartRequested = useRef(false);
  const recovery = payload.kind === "database_recovery";
  const target = recovery ? payload.target_path : undefined;
  const source =
    recovery && payload.source_path !== target
      ? payload.source_path
      : undefined;
  const extraPath =
    payload.path !== target && payload.path !== source
      ? payload.path
      : undefined;

  async function recheck() {
    if (restartRequested.current) return;
    restartRequested.current = true;
    setRestarting(true);
    setActionError(false);
    try {
      if (await invoke<boolean>("restart_app")) return;
    } catch {
      // The original window remains available for another attempt.
    }
    restartRequested.current = false;
    setRestarting(false);
    setActionError(true);
  }

  function open(
    command: string,
    args?: { side: "source" | "target" } | { url: string },
  ) {
    setActionError(false);
    const request = args ? invoke(command, args) : invoke(command);
    void request.catch(() => setActionError(true));
  }

  const paths = [
    { label: "dbUpgrade.sourceFile", path: source },
    { label: "dbUpgrade.targetFile", path: target },
    { label: "dbUpgrade.dbPath", path: extraPath },
  ];

  return (
    <div className="flex min-h-screen items-center justify-center bg-surface p-6 text-fg-1">
      <div className="w-full max-w-lg space-y-5 rounded-2xl border border-border/60 bg-surface p-7 shadow-xl">
        <div className="flex items-start gap-4">
          <div className="flex h-12 w-12 shrink-0 items-center justify-center rounded-xl bg-warning-soft text-warning-text">
            <Database className="h-6 w-6" />
          </div>
          <div className="space-y-1">
            <h1 className="text-lg font-semibold">
              {t(recovery ? "dbUpgrade.recoveryTitle" : "dbUpgrade.title")}
            </h1>
            <p className="text-sm text-fg-2">
              {t(
                recovery
                  ? (explanations[payload.reason ?? ""] ??
                      "dbUpgrade.open_failed")
                  : "dbUpgrade.description",
              )}
            </p>
            {payload.db_version != null &&
              payload.supported_version != null && (
                <p className="pt-0.5 text-xs text-fg-2 tabular-nums">
                  {t(
                    recovery ? "dbUpgrade.formatInfo" : "dbUpgrade.versionInfo",
                    {
                      db: payload.db_version,
                      supported: payload.supported_version,
                    },
                  )}
                </p>
              )}
            {payload.rules_unavailable && (
              <p className="text-xs text-fg-2">
                {t("dbUpgrade.rulesUnavailable")}
              </p>
            )}
          </div>
        </div>
        {(payload.error || paths.some(({ path }) => path)) && (
          <div className="space-y-2 rounded-lg border border-border/50 bg-subtle p-3 text-xs text-fg-2">
            {payload.error && (
              <p className="break-words font-mono">{payload.error}</p>
            )}
            {paths.map(
              ({ label, path }) =>
                path && (
                  <p key={label} className="break-all">
                    {t(label)}
                    {" · "}
                    <span>{path}</span>
                  </p>
                ),
            )}
          </div>
        )}
        <AuthorContact />
        <div className="flex flex-wrap items-center gap-2">
          {recovery && (
            <Button disabled={restarting} onClick={() => void recheck()}>
              <RotateCcw className="mr-1.5 h-4 w-4" />
              {t("dbUpgrade.recheck")}
            </Button>
          )}
          {source && (
            <Button
              variant="outline"
              className="gap-2"
              onClick={() =>
                open("open_startup_database_folder", { side: "source" })
              }
            >
              <FolderOpen className="h-4 w-4" />
              {t("dbUpgrade.openSource")}
            </Button>
          )}
          {target && (
            <Button
              variant="outline"
              className="gap-2"
              onClick={() =>
                open("open_startup_database_folder", { side: "target" })
              }
            >
              <FolderOpen className="h-4 w-4" />
              {t("dbUpgrade.openDestination")}
            </Button>
          )}
          {!recovery && (
            <Button
              variant="outline"
              className="gap-2"
              onClick={() => open("open_app_config_folder")}
            >
              <FolderOpen className="h-4 w-4" />
              {t("dbUpgrade.openConfigDir")}
            </Button>
          )}
          <Button
            variant="outline"
            className="gap-2"
            onClick={() => open("open_external", { url: RELEASES_URL })}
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
        {actionError && (
          <p role="alert" className="text-sm text-warning-text">
            {t("dbUpgrade.actionError")}
          </p>
        )}
      </div>
    </div>
  );
}
