import { invoke } from "@tauri-apps/api/core";
import type { Provider } from "@/types";

export const cursorNativeEndpoints = {
  openai: "https://api.openai.com/v1",
  anthropic: "https://api.anthropic.com",
  gemini: "https://generativelanguage.googleapis.com/v1beta",
} as const;

export type CursorConnectionMode =
  | "openai-compatible"
  | keyof typeof cursorNativeEndpoints;

export function cursorConnectionMode(value: unknown): CursorConnectionMode {
  return value === "openai" || value === "anthropic" || value === "gemini"
    ? value
    : "openai-compatible";
}

export const cursorApi = {
  saveProvider: (provider: Provider, apiKey: string | null) =>
    invoke<void>("cursor_save_provider", { provider, apiKey }),
};
