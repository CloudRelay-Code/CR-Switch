import type { AppId } from "@/lib/api/types";
import type { SwitchResult } from "@/lib/api/providers";
import type { Provider } from "@/types";
import { isOAuthProviderType } from "@/config/constants";
import { extractCodexExperimentalBearerToken } from "@/utils/codexConfigUtils";
import { resolveCodexOfficialIdentity } from "@/utils/providerCapabilities";

export type BeginCodexChange = () => (prompt: boolean) => void;

export function needsCodexDesktop(
  app: AppId,
  provider: Provider | undefined,
  result?: SwitchResult,
) {
  if (app !== "codex" || !provider) return false;
  const route = result?.route;
  if (
    route &&
    (route.kind === "remembered" || route.clientConfigChanged !== true)
  )
    return false;
  if (
    isOAuthProviderType(provider.meta?.providerType) ||
    provider.meta?.authBinding?.source === "managed_account"
  )
    return false;
  const identity = resolveCodexOfficialIdentity(app, provider);
  if (identity === "managed_account" || identity === "native_login")
    return false;
  if (identity === "api_key" || provider.meta?.cloudrelay) return true;
  const { auth, config } = provider.settingsConfig;
  return (
    (typeof auth?.OPENAI_API_KEY === "string" &&
      auth.OPENAI_API_KEY.trim().length > 0) ||
    (typeof config === "string" &&
      Boolean(extractCodexExperimentalBearerToken(config)?.trim()))
  );
}
