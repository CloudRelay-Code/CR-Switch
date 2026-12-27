import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  codexDesktopApi,
  type CodexDesktopStatus,
} from "@/lib/api/codexDesktop";
import { extractErrorMessage } from "@/utils/errorUtils";

export const CODEX_DESKTOP_ACTION_KEY = ["codexDesktopNativeAction"] as const;
export const desktopStatusKey = (id: string) =>
  ["codexDesktopNativeStatus", id] as const;

export function useCodexDesktopAction() {
  const client = useQueryClient();
  return useMutation({
    mutationKey: CODEX_DESKTOP_ACTION_KEY,
    networkMode: "always",
    retry: false,
    onMutate: ({ installationId }: CodexDesktopStatus) =>
      client.cancelQueries({
        queryKey: desktopStatusKey(installationId),
        exact: true,
      }),
    mutationFn: async ({
      installationId,
      running,
      instance,
    }: CodexDesktopStatus) => {
      if (running === "unknown" || (running === "running" && !instance)) {
        throw new Error("Codex desktop status changed");
      }
      return codexDesktopApi.apply(
        installationId,
        running === "running" ? instance : null,
      );
    },
    onSettled: async (_result, _error, { installationId }) => {
      const fresh = await codexDesktopApi
        .getStatus(installationId)
        .catch((error) => ({
          installationId,
          running: "unknown" as const,
          instance: null,
          message: extractErrorMessage(error),
        }));
      client.setQueryData(desktopStatusKey(installationId), fresh);
      void client.invalidateQueries({
        queryKey: ["codexDesktopConnection", installationId],
      });
    },
  });
}
