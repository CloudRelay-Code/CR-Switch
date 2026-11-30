import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ProviderCard } from "@/components/providers/ProviderCard";
import type { Provider } from "@/types";
import { createTestQueryClient } from "../utils/testQueryClient";

function renderWebsite(fields: Partial<Provider>) {
  const openWebsite = vi.fn();
  render(
    <QueryClientProvider client={createTestQueryClient()}>
      <ProviderCard
        provider={{ id: "local", name: "Local", settingsConfig: {}, ...fields }}
        appId="claude"
        isCurrent={false}
        presentation={{ chips: [], buttons: [] }}
        onEdit={vi.fn()}
        onDelete={vi.fn()}
        onConfigureUsage={vi.fn()}
        onOpenWebsite={openWebsite}
        onDuplicate={vi.fn()}
      />
    </QueryClientProvider>,
  );
  return openWebsite;
}

describe("provider website on existing cards", () => {
  it.each([
    ["https://apinebula.ai/VjM74M", "https://apinebula.ai"],
    [
      "https://gateway.example/console?ref=tenant&mode=admin#keys",
      "https://gateway.example/console?ref=tenant&mode=admin#keys",
    ],
    [
      "https://www.packyapi.ai/register?ref=dev#org",
      "https://www.packyapi.ai/register?ref=dev#org",
    ],
  ])(
    "shows and opens the same destination for %s",
    async (saved, destination) => {
      const openWebsite = renderWebsite({ websiteUrl: saved });
      const button = screen.getByRole("button", { name: destination });
      expect(button).toHaveAttribute("title", destination);
      await userEvent.click(button);
      expect(openWebsite).toHaveBeenCalledWith(destination);
    },
  );

  it("leaves a user note visible and unclickable", () => {
    const note = "https://apinebula.ai/VjM74M";
    renderWebsite({ notes: note, websiteUrl: "https://example.com" });
    expect(screen.getByRole("button", { name: note })).toBeDisabled();
  });

  it("preserves the endpoint shown when there is no website", () => {
    const endpoint = "https://tenant.example/api?scope=dev";
    renderWebsite({
      settingsConfig: { env: { ANTHROPIC_BASE_URL: endpoint } },
    });
    expect(screen.getByRole("button", { name: endpoint })).toHaveAttribute(
      "title",
      endpoint,
    );
  });
});
