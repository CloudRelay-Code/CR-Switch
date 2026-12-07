import { invoke } from "@tauri-apps/api/core";
import type { Provider } from "@/types";
import { cloudRelayApi } from "./cloudrelay";

export const cursorNativeEndpoints = {
  openai: "https://api.openai.com/v1",
  anthropic: "https://api.anthropic.com",
  gemini: "https://generativelanguage.googleapis.com/v1beta",
} as const;

export type CursorConnectionMode =
  | "openai-compatible"
  | keyof typeof cursorNativeEndpoints;

export type CursorUpstreamProtocol = "chat_completions" | "responses";

export function cursorUpstreamProtocol(value: unknown): CursorUpstreamProtocol {
  return value === "responses" ? "responses" : "chat_completions";
}

export function cursorConnectionMode(value: unknown): CursorConnectionMode {
  return value === "openai" || value === "anthropic" || value === "gemini"
    ? value
    : "openai-compatible";
}

export const cursorApi = {
  saveProvider: (provider: Provider, apiKey: string | null) =>
    invoke<void>("cursor_save_provider", { provider, apiKey }),
  copyProviderKey: (providerId: string) =>
    invoke<void>("cursor_copy_provider_key", { providerId }),
};

// Resolve the current account, card and catalog together at the time of the click.
// The clipboard command checks the generation again before reading the credential.
export async function copyCursorCloudRelayKey(
  providerId: string,
  signal: AbortSignal,
): Promise<boolean> {
  const status = await cloudRelayApi.status();
  const key = status.keys.find((item) => item.providerId === providerId);
  if (
    signal.aborted ||
    !status.account ||
    !key ||
    key.status !== "active" ||
    key.detached ||
    (key.expiresAt && !(Date.parse(key.expiresAt) > Date.now())) ||
    !key.clients?.some(
      (client) => client.appId === "cursor" && client.compatible,
    )
  ) {
    return false;
  }
  await cloudRelayApi.copy(status.generation, key.id, providerId);
  return true;
}
