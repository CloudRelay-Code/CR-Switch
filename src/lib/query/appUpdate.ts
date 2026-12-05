import { useEffect, useRef, useSyncExternalStore } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { toast } from "@/lib/toast";
import {
  getWindowVisibility,
  subscribeWindowVisibility,
} from "@/lib/windowActivity";

interface AppUpdateStatus {
  version: string | null;
  canInstall: boolean;
}

export type InstallProgress =
  | { stage: "downloading"; downloaded: number; total: number | null }
  | { stage: "installing" };

export const APP_UPDATE_KEY = ["app-update"] as const;
const status = () => invoke<AppUpdateStatus>("get_app_update_status");

export const appUpdateApi = {
  check: () => invoke<AppUpdateStatus>("check_app_update"),
  install(version: string, onProgress: (event: InstallProgress) => void) {
    return invoke<boolean>("install_app_update", {
      version,
      progress: new Channel(onProgress),
    });
  },
};

export function useAppUpdateStatus() {
  return useQuery({
    queryKey: APP_UPDATE_KEY,
    queryFn: status,
    enabled: false,
  });
}

export function useAppUpdateNotifications(openAbout: () => void) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const { data } = useAppUpdateStatus();
  const version = data?.version;
  const shown = useRef<string | null>(null);
  const visible = useSyncExternalStore(
    subscribeWindowVisibility,
    getWindowVisibility,
  );

  useEffect(() => {
    if (import.meta.env.DEV) return;
    let disposed = false;
    let received = false;
    let stop: (() => void) | undefined;
    const subscribe = async () => {
      const unlisten = await listen<AppUpdateStatus>(
        "app-update-status",
        (event) => {
          if (disposed) return;
          received = true;
          client.setQueryData(APP_UPDATE_KEY, event.payload);
        },
      );
      if (disposed) {
        unlisten();
        return;
      }
      stop = unlisten;
      // The window may have been recreated after a check while in the tray.
      const current = await status();
      if (!disposed && !received) client.setQueryData(APP_UPDATE_KEY, current);
    };
    void subscribe().catch((error) =>
      console.warn("Reading app update status failed", error),
    );
    return () => {
      disposed = true;
      stop?.();
    };
  }, [client]);

  useEffect(() => {
    if (visible === false || !version || shown.current === version) return;
    shown.current = version;
    toast.info(t("appUpdate.available", { version }), {
      id: "app-update",
      duration: 12000,
      action: { label: t("settings.sections.about"), onClick: openAbout },
    });
  }, [version, visible, openAbout, t]);
}
