import { QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { createInstance } from "i18next";
import { I18nextProvider } from "react-i18next";
import { expect, it, vi } from "vitest";
import { ProviderCard } from "@/components/providers/ProviderCard";
import zh from "@/i18n/locales/zh.json";
import { createTestQueryClient } from "../utils/testQueryClient";

it.each([
  ["direct", "protocolChanged", "border-direct-border", "bg-direct-soft"],
  ["route", "credentialChanged", "border-route-border", "bg-route-soft"],
  ["stack", "protocolChanged", "border-stack-border", "bg-stack-soft"],
  [undefined, "credentialChanged", "border-border", "bg-surface"],
] as const)(
  "shows a recommendation while preserving the %s tone and %s notice",
  async (tone, reason, border, background) => {
    const i18n = createInstance();
    await i18n.init({
      lng: "zh",
      resources: { zh: { translation: { cloudrelay: zh.cloudrelay } } },
    });
    const queryClient = createTestQueryClient();
    const onSwitch = vi.fn();
    const onEdit = vi.fn();
    const view = (recommended: boolean) => (
      <I18nextProvider i18n={i18n}>
        <QueryClientProvider client={queryClient}>
          <ProviderCard
            provider={{
              id: "cloudrelay-fixture",
              name: "Fixture",
              settingsConfig: {},
              meta: { cloudrelay: { activationDisabledReason: reason } },
            }}
            appId="claude"
            isCurrent
            recommended={recommended}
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
      </I18nextProvider>
    );
    const { rerender } = render(view(true));
    const card = screen
      .getByRole("heading", { name: "CloudRelay" })
      .closest<HTMLElement>("div.group")!;
    const details = within(card);
    expect(card).toHaveClass(border, background, "ring-2", "ring-action");
    expect(
      details
        .getByText(zh.cloudrelay.recommended)
        .querySelector("svg.lucide-star"),
    ).toHaveAttribute("aria-hidden", "true");
    expect(details.getByText(zh.cloudrelay.reasons[reason])).toBeVisible();
    fireEvent.click(details.getByRole("button", { name: "Switch fixture" }));
    expect(onSwitch).toHaveBeenCalledOnce();
    fireEvent.click(
      details.getByRole("button", { name: "providerCard.action.edit" }),
    );
    expect(onEdit).toHaveBeenCalledWith(
      expect.objectContaining({ id: "cloudrelay-fixture" }),
    );

    rerender(view(false));
    expect(
      details.queryByText(zh.cloudrelay.recommended),
    ).not.toBeInTheDocument();
    expect(card).not.toHaveClass("ring-2");
    expect(card).not.toHaveClass("ring-action");
    expect(card).toHaveClass(border, background);
    expect(details.getByText(zh.cloudrelay.reasons[reason])).toBeVisible();
  },
);
