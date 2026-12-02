import { QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { createInstance } from "i18next";
import { I18nextProvider } from "react-i18next";
import { expect, it, vi } from "vitest";
import { ProviderCard } from "@/components/providers/ProviderCard";
import zh from "@/i18n/locales/zh.json";
import { createTestQueryClient } from "../utils/testQueryClient";

it("shows the localized CloudRelay protocol notice and keeps switching available", async () => {
  const i18n = createInstance();
  await i18n.init({
    lng: "zh",
    resources: { zh: { translation: { cloudrelay: zh.cloudrelay } } },
  });
  const onSwitch = vi.fn();
  const onEdit = vi.fn();
  render(
    <I18nextProvider i18n={i18n}>
      <QueryClientProvider client={createTestQueryClient()}>
        <ProviderCard
          provider={{
            id: "cloudrelay-fixture",
            name: "Fixture",
            settingsConfig: {},
            meta: {
              cloudrelay: { activationDisabledReason: "protocolChanged" },
            },
          }}
          appId="claude"
          isCurrent
          presentation={{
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

  const switchButton = screen.getByRole("button", { name: "Switch fixture" });
  expect.soft(switchButton).not.toHaveAttribute("aria-disabled", "true");
  fireEvent.click(switchButton);
  expect.soft(onSwitch).toHaveBeenCalledTimes(1);
  fireEvent.click(
    screen.getByRole("button", { name: "providerCard.action.edit" }),
  );
  expect(onEdit).toHaveBeenCalledWith(
    expect.objectContaining({ id: "cloudrelay-fixture" }),
  );
  expect(
    screen.queryByText("默认协议已变更。重新启用此 Key 即可应用。"),
  ).toBeInTheDocument();
});
