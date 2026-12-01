import i18n from "@/i18n";
import { toast } from "@/lib/toast";
import { usageApi } from "@/lib/api/usage";
import { queryClient } from "@/lib/query";
import { MODELS_DEV_SYNC_CONFIG_QUERY_KEY } from "@/lib/modelsDevAutoSync";
import { extractErrorMessage } from "@/utils/errorUtils";

// Pricing sync is optional and must report at most one failure per launch.
let shownThisLaunch = false;
const MAX_DETAIL_LENGTH = 300;

/** 连接层失败（reqwest 的原文）：原文又长又只有 URL，换成一句话，原文仍在日志里 */
const NETWORK_FAILURE =
  /error sending request|connect|tunnel|dns error|timed out|timeout/i;

function detailOf(error: unknown): string {
  const text = (extractErrorMessage(error) || String(error)).trim();
  if (NETWORK_FAILURE.test(text)) {
    return i18n.t("backgroundTask.networkError");
  }
  return text.length > MAX_DETAIL_LENGTH
    ? `${text.slice(0, MAX_DETAIL_LENGTH)}…`
    : text;
}

async function disableModelsDevAutoSync() {
  try {
    const state = await usageApi.getModelsDevSyncConfig();
    await usageApi.saveModelsDevSyncConfig({
      ...state.config,
      autoSyncEnabled: false,
    });
    await queryClient.invalidateQueries({
      queryKey: MODELS_DEV_SYNC_CONFIG_QUERY_KEY,
    });
    toast.success(i18n.t("backgroundTask.modelsDevSyncDisabled"), {
      duration: 6000,
    });
  } catch (error) {
    toast.error(
      i18n.t("backgroundTask.disableFailed", { error: detailOf(error) }),
    );
  }
}

export function notifyModelsDevSyncFailed(error: unknown) {
  if (shownThisLaunch) return;
  shownThisLaunch = true;
  const detail = detailOf(error);

  toast.warning(i18n.t("backgroundTask.modelsDevSyncFailed.title"), {
    duration: 20000,
    closeButton: true,
    description: i18n.t("backgroundTask.modelsDevSyncFailed.description", {
      detail,
    }),
    action: {
      label: i18n.t("backgroundTask.disableModelsDevSync"),
      onClick: () => void disableModelsDevAutoSync(),
    },
  });
}
