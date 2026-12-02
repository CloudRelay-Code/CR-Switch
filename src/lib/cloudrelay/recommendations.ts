import type { CloudRelayKey } from "@/lib/api/cloudrelay";
import type { AppId } from "@/lib/api/types";

const recommendedPlatforms = new Map<AppId, string>([
  ["claude", "anthropic"],
  ["claude-desktop", "anthropic"],
  ["codex", "openai"],
  ["gemini", "gemini"],
  ["grokbuild", "grok"],
  ["kimi", "kimi"],
  ["dsh", "deepseek"],
  ["zcode", "zhipu"],
]);

export function isCloudRelayKeyRecommended(
  key: CloudRelayKey,
  appId: AppId,
  now: number,
): boolean {
  const platform = recommendedPlatforms.get(appId);
  if (!platform || key.platform !== platform || key.status !== "active") {
    return false;
  }
  if (key.expiresAt && Date.parse(key.expiresAt) <= now) return false;

  return (
    key.clients?.some(
      (client) => client.appId === appId && client.compatible === true,
    ) === true
  );
}
