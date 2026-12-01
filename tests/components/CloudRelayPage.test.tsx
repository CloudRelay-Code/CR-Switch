import { fireEvent, render, screen } from "@testing-library/react";
import { createInstance } from "i18next";
import { I18nextProvider } from "react-i18next";
import { describe, expect, it, vi } from "vitest";
import { CloudRelayPage } from "@/components/cloudrelay/CloudRelayPage";
import zh from "@/i18n/locales/zh.json";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";

const status: CloudRelayStatus = {
  phase: "signedIn",
  account: { id: "7", email: "fixture@example.com" },
  passwordAvailable: true,
  browserAvailable: true,
  noticePending: false,
  generation: 1,
  persistent: true,
  syncing: false,
  keys: [
    {
      id: "5",
      name: "Team key",
      groupName: "Fast",
      platform: "openai",
      groupRateMultiplier: "0",
      maskedKey: "sk-••••",
      status: "active",
      clients: [
        { appId: "codex", compatible: true },
        { appId: "claude", compatible: false, reason: "requiresRouting" },
        { appId: "gemini", compatible: false, reason: "unsupportedProtocol" },
      ],
    },
    {
      id: "6",
      name: "Old key",
      groupName: "Retired",
      maskedKey: "sk-••••",
      status: "inactive",
    },
  ],
};

describe("CloudRelay dashboard", () => {
  it("finds a Key by group, supports explicit copy, and opens the compatible client without activating it", () => {
    const copy = vi.fn();
    const open = vi.fn();
    render(
      <CloudRelayPage
        status={status}
        onLogin={vi.fn()}
        onSync={vi.fn()}
        onLogout={vi.fn()}
        onCopy={copy}
        onOpenClient={open}
        onManageKeys={vi.fn()}
      />,
    );
    fireEvent.change(screen.getByRole("searchbox"), {
      target: { value: "Fast" },
    });
    expect(screen.getByText("Team key")).toBeInTheDocument();
    expect(screen.queryByText("Old key")).not.toBeInTheDocument();
    expect(screen.getByText("0×")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "cloudrelay.copyKey" }));
    expect(copy).toHaveBeenCalledWith("5");
    fireEvent.click(screen.getByRole("button", { name: "Codex" }));
    expect(open).toHaveBeenCalledWith("codex");
    fireEvent.click(
      screen.getByRole("button", {
        name: "Claude cloudrelay.reasons.requiresRouting",
      }),
    );
    expect(open).toHaveBeenCalledWith("claude");
    fireEvent.click(screen.getByText("cloudrelay.unavailableClients"));
    expect(
      screen.getByText("cloudrelay.reasons.unsupportedProtocol"),
    ).toBeInTheDocument();
  });

  it("keeps existing results visible on a sync error and offers retry", () => {
    const sync = vi.fn();
    render(
      <CloudRelayPage
        status={{ ...status, phase: "offline", error: "network" }}
        onLogin={vi.fn()}
        onSync={sync}
        onLogout={vi.fn()}
        onCopy={vi.fn()}
        onOpenClient={vi.fn()}
        onManageKeys={vi.fn()}
      />,
    );
    expect(screen.getByText("Team key")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent(
      "cloudrelay.errors.network",
    );
    fireEvent.click(screen.getByRole("button", { name: "cloudrelay.sync" }));
    expect(sync).toHaveBeenCalledOnce();
  });

  it("searches platform IDs and the localized platform name", async () => {
    const i18n = createInstance();
    await i18n.init({ lng: "zh", resources: { zh: { translation: zh } } });
    render(
      <I18nextProvider i18n={i18n}>
        <CloudRelayPage
          status={{
            ...status,
            keys: [
              ...status.keys,
              {
                ...status.keys[0],
                id: "7",
                name: "Coding key",
                platform: "zhipu",
              },
            ],
          }}
          onLogin={vi.fn()}
          onSync={vi.fn()}
          onLogout={vi.fn()}
          onCopy={vi.fn()}
          onOpenClient={vi.fn()}
          onManageKeys={vi.fn()}
        />
      </I18nextProvider>,
    );
    const search = screen.getByRole("searchbox");
    for (const value of ["zhipu", "智谱", "GLM"]) {
      fireEvent.change(search, { target: { value } });
      expect(screen.getByText("Coding key")).toBeInTheDocument();
      expect(screen.queryByText("Team key")).not.toBeInTheDocument();
    }
    expect(
      screen.getByText("智谱 GLM", { selector: "span" }),
    ).toBeInTheDocument();
  });
});
