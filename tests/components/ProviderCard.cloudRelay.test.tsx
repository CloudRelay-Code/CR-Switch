import { QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { createInstance } from "i18next";
import { I18nextProvider } from "react-i18next";
import { expect, it, vi } from "vitest";
import { ProviderCard } from "@/components/providers/ProviderCard";
import zh from "@/i18n/locales/zh.json";
import { createTestQueryClient } from "../utils/testQueryClient";

it.each([
  ["direct", "protocolChanged", "bg-direct-soft"],
  ["route", "credentialChanged", "bg-route-soft"],
  ["stack", "protocolChanged", "bg-stack-soft"],
  [undefined, "credentialChanged", "hover:bg-subtle"],
] as const)(
  "shows a compact group without a per-row star while preserving the %s tone and %s notice",
  async (tone, reason, background) => {
    const i18n = createInstance();
    await i18n.init({
      lng: "zh",
      resources: { zh: { translation: { cloudrelay: zh.cloudrelay } } },
    });
    const queryClient = createTestQueryClient();
    const onSwitch = vi.fn();
    const onEdit = vi.fn();
    render(
      <I18nextProvider i18n={i18n}>
        <QueryClientProvider client={queryClient}>
          <ProviderCard
            provider={{
              id: "cloudrelay-fixture",
              name: "Fixture",
              settingsConfig: {},
              meta: {
                cloudrelay: {
                  name: "CloudRelay key",
                  groupName: "Shared Claude",
                  platform: "anthropic",
                  groupRateMultiplier: "1.2",
                  activationDisabledReason: reason,
                },
              },
            }}
            appId="claude"
            isCurrent
            presentation={{
              tone,
              chips: [],
              buttons: [
                { key: "switch", label: "Switch fixture", onClick: onSwitch },
              ],
            }}
            onEdit={onEdit}
            onDelete={vi.fn()}
            onConfigureUsage={vi.fn()}
            onOpenWebsite={vi.fn()}
          />
        </QueryClientProvider>
      </I18nextProvider>,
    );
    const card = screen
      .getByRole("heading", { name: "CloudRelay key" })
      .closest<HTMLElement>("div.group")!;
    const details = within(card);
    expect(card).toHaveClass(background);
    expect(card).not.toHaveClass("ring-2");
    expect(card.querySelector("svg.lucide-star")).toBeNull();
    expect(
      details.queryByTitle(zh.cloudrelay.recommended),
    ).not.toBeInTheDocument();
    const badge = within(
      details.getByTitle("Shared Claude · Anthropic · 1.2×"),
    );
    expect(badge.getByText("Shared Claude")).toBeVisible();
    expect(badge.getByText("1.2×")).toBeVisible();
    expect(details.getByText(zh.cloudrelay.reasons[reason])).toBeVisible();
    fireEvent.click(details.getByRole("button", { name: "Switch fixture" }));
    expect(onSwitch).toHaveBeenCalledOnce();
    fireEvent.click(
      details.getByRole("button", { name: "providerCard.action.edit" }),
    );
    expect(onEdit).toHaveBeenCalledWith(
      expect.objectContaining({ id: "cloudrelay-fixture" }),
    );
  },
);
