import type { CloudRelayKey } from "@/lib/api/cloudrelay";
import type { AppId } from "@/lib/api/types";
import type { Provider } from "@/types";
import {
  platformFamily,
  preferredFamily,
  providerFamily,
} from "./providerFamilies";

export function isCloudRelayKeyRecommended(
  key: CloudRelayKey,
  appId: AppId,
  now: number,
  provider?: Provider,
): boolean {
  const preferred = preferredFamily(appId);
  if (!preferred || !key.platform || key.status !== "active") return false;
  if (key.expiresAt && Date.parse(key.expiresAt) <= now) return false;

  if (
    !key.clients?.some(
      (client) => client.appId === appId && client.compatible === true,
    )
  ) {
    return false;
  }
  // 列表可读取已同步卡片的真实模型。仅有 Key 时，不能把协议当作模型归属。
  const relay = provider?.meta?.cloudrelay;
  if (relay?.detached || relay?.activationDisabledReason) return false;
  const family =
    provider && relay && (relay.nativeModel || relay.platform)
      ? providerFamily(provider, appId)
      : platformFamily(key.platform);
  return family === preferred;
}
