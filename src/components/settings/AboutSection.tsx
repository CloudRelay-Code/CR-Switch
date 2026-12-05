import { useEffect, useMemo, useState } from "react";
import {
  Download,
  ExternalLink,
  Github,
  Info,
  Loader2,
  RefreshCw,
  Sparkles,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { getVersion } from "@tauri-apps/api/app";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { AuthorContact } from "@/components/AuthorContact";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { settingsApi } from "@/lib/api";
import { toast } from "@/lib/toast";
import { REPOSITORY_URL, RELEASES_URL } from "@/lib/crSwitch";
import { WhatsNewDialog } from "@/components/WhatsNewDialog";
import { WHATS_NEW_ENTRIES, entriesUpTo } from "@/lib/whatsNew";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import {
  APP_UPDATE_KEY,
  appUpdateApi,
  type InstallProgress,
  useAppUpdateStatus,
} from "@/lib/query/appUpdate";
import crsLogo from "@/assets/icons/cloudrelay-logo.png";

let appVersionCache: string | null = null;

export function AboutSection({ isPortable }: { isPortable: boolean }) {
  const { t } = useTranslation();
  const [version, setVersion] = useState<string | null>(() => appVersionCache);
  const [isLoadingVersion, setIsLoadingVersion] = useState(
    () => appVersionCache === null,
  );
  const [whatsNewOpen, setWhatsNewOpen] = useState(false);
  const [selectedUpdate, setSelectedUpdate] = useState<string | null>(null);
  const [progress, setProgress] = useState<InstallProgress | null>(null);
  const client = useQueryClient();
  const { data: update } = useAppUpdateStatus();
  const checkUpdate = useMutation({
    mutationFn: appUpdateApi.check,
    onSuccess(status) {
      client.setQueryData(APP_UPDATE_KEY, status);
      if (!status.version) toast.success(t("appUpdate.upToDate"));
    },
    onError(error) {
      console.warn("Checking for app updates failed", error);
      toast.error(t("appUpdate.checkFailed"));
    },
  });
  const installUpdate = useMutation({
    mutationFn: (target: string) => appUpdateApi.install(target, setProgress),
    onSuccess(installed) {
      if (!installed) toast.info(t("appUpdate.releaseChanged"));
    },
    onError(error) {
      console.warn("Installing the app update failed", error);
      toast.error(t("appUpdate.installFailed"));
    },
    onSettled() {
      setSelectedUpdate(null);
      setProgress(null);
    },
  });
  const recentEntries = useMemo(
    () => (version ? entriesUpTo(WHATS_NEW_ENTRIES, version) : []),
    [version],
  );

  useEffect(() => {
    let active = true;
    const loadAppVersion = async () => {
      try {
        const appVersion = await getVersion();
        appVersionCache = appVersion;
        if (active) {
          setVersion(appVersion);
        }
      } catch (error) {
        console.error("[AboutSection] Failed to load app version", error);
        if (active) {
          setVersion(null);
        }
      } finally {
        if (active) {
          setIsLoadingVersion(false);
        }
      }
    };

    void loadAppVersion();
    return () => {
      active = false;
    };
  }, []);

  const openReleases = async () => {
    try {
      await settingsApi.openExternal(RELEASES_URL);
    } catch (error) {
      console.error("[AboutSection] Failed to open releases", error);
      toast.error(t("settings.openReleaseNotesFailed"));
    }
  };

  const displayVersion = version ?? t("common.unknown");
  const downloadPercent =
    progress?.stage === "downloading" && progress.total
      ? Math.min(100, Math.floor((progress.downloaded / progress.total) * 100))
      : null;
  let updateMessage = t("appUpdate.confirm");
  if (progress?.stage === "installing") {
    updateMessage = t("appUpdate.installing");
  } else if (installUpdate.isPending) {
    const downloading = t("appUpdate.downloading");
    updateMessage =
      downloadPercent === null
        ? downloading
        : downloading + " " + downloadPercent + "%";
  }

  return (
    <div className="divide-y divide-border overflow-hidden rounded-panel border border-border bg-surface">
      <div className="flex flex-wrap items-center gap-4 px-5 py-4">
        <img
          src={crsLogo}
          alt=""
          draggable={false}
          className="h-10 w-10 shrink-0 p-1"
        />
        <div className="min-w-0 flex-1">
          <div className="text-title text-fg-1">CR-Switch</div>
          <div className="flex flex-wrap items-center gap-2 text-caption text-fg-2">
            {isLoadingVersion ? (
              <Loader2 className="h-3 w-3 animate-spin" />
            ) : (
              <span className="tabular-nums">{`${t("common.version")} v${displayVersion}`}</span>
            )}
            {isPortable && (
              <Badge
                variant="secondary"
                className="gap-1 px-1.5 py-0 text-badge"
              >
                <Info className="h-3 w-3" />
                {t("settings.portableMode")}
              </Badge>
            )}
            {update?.version && (
              <Badge variant="secondary" className="px-1.5 py-0 text-badge">
                {t("appUpdate.available", { version: update.version })}
              </Badge>
            )}
          </div>
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-2 px-5 py-4">
        <Button
          type="button"
          variant="neutral"
          size="compact"
          disabled={checkUpdate.isPending || installUpdate.isPending}
          onClick={() => checkUpdate.mutate()}
        >
          {checkUpdate.isPending ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
          ) : (
            <RefreshCw className="h-3.5 w-3.5" />
          )}
          {t("appUpdate.check")}
        </Button>
        {update?.version && (
          <Button
            type="button"
            size="compact"
            disabled={checkUpdate.isPending || installUpdate.isPending}
            onClick={() => {
              if (update.canInstall) setSelectedUpdate(update.version);
              else void openReleases();
            }}
          >
            <Download className="h-3.5 w-3.5" />
            {t(update.canInstall ? "appUpdate.install" : "appUpdate.download")}
          </Button>
        )}
        <Button
          type="button"
          variant="neutral"
          size="compact"
          onClick={() => void settingsApi.openExternal(REPOSITORY_URL)}
        >
          <Github className="h-3.5 w-3.5" />
          {t("settings.github")}
        </Button>
        <Button
          type="button"
          variant="neutral"
          size="compact"
          onClick={openReleases}
        >
          <ExternalLink className="h-3.5 w-3.5" />
          {t("settings.releaseNotes")}
        </Button>
        {recentEntries.length > 0 && (
          <Button
            type="button"
            variant="neutral"
            size="compact"
            onClick={() => setWhatsNewOpen(true)}
          >
            <Sparkles className="h-3.5 w-3.5" />
            {t("whatsNew.recentTitle")}
          </Button>
        )}
      </div>

      <div className="px-5 py-4">
        <AuthorContact />
      </div>

      <ConfirmDialog
        isOpen={selectedUpdate !== null}
        variant="info"
        title={t("appUpdate.available", { version: selectedUpdate })}
        message={updateMessage}
        confirmText={t("appUpdate.install")}
        pending={installUpdate.isPending}
        onConfirm={() => {
          if (selectedUpdate) installUpdate.mutate(selectedUpdate);
        }}
        onCancel={() => setSelectedUpdate(null)}
      />
      <WhatsNewDialog
        open={whatsNewOpen}
        onClose={() => setWhatsNewOpen(false)}
        entries={recentEntries}
      />
    </div>
  );
}
