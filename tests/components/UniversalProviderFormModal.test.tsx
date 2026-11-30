import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { describe, expect, it, vi } from "vitest";
import { UniversalProviderFormModal } from "@/components/universal/UniversalProviderFormModal";
import { universalProvidersApi } from "@/lib/api/providers";
import type { UniversalProvider } from "@/types";
import { server } from "../msw/server";

describe("UniversalProviderFormModal", () => {
  it.each([
    ["https://apinebula.ai/VjM74M", "https://apinebula.ai"],
    [
      "https://tenant.example/portal?ref=tenant#account",
      "https://tenant.example/portal?ref=tenant#account",
    ],
  ])("edits and persists the website for %s", async (websiteUrl, shown) => {
    const editingProvider: UniversalProvider = {
      id: "test",
      name: "Test",
      providerType: "custom",
      apps: { claude: false, codex: false, gemini: false },
      models: {},
      baseUrl: "https://api.example",
      apiKey: "test-key",
      websiteUrl,
    };
    let saved: UniversalProvider | undefined;
    server.use(
      http.post(
        "http://tauri.local/upsert_universal_provider",
        async ({ request }) => {
          const body = (await request.json()) as {
            provider: UniversalProvider;
          };
          saved = body.provider;
          return HttpResponse.json(true);
        },
      ),
    );
    render(
      <UniversalProviderFormModal
        isOpen
        editingProvider={editingProvider}
        onClose={vi.fn()}
        onSave={universalProvidersApi.upsert}
      />,
    );
    const website = screen.getByLabelText("官网地址");
    expect(website).toHaveValue(shown);
    expect(saved).toBeUndefined();
    expect(editingProvider.websiteUrl).toBe(websiteUrl);
    const user = userEvent.setup();
    await user.clear(website);
    await user.type(website, websiteUrl);
    await user.click(screen.getByRole("button", { name: "添加" }));
    await waitFor(() => expect(saved?.websiteUrl).toBe(shown));
    expect(saved?.baseUrl).toBe(editingProvider.baseUrl);
  });
});
