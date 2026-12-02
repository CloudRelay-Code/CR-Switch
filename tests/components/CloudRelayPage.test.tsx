import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { createInstance } from "i18next";
import { I18nextProvider } from "react-i18next";
import { describe, expect, it, vi } from "vitest";
import { CloudRelayPage } from "@/components/cloudrelay/CloudRelayPage";
import { APP_DISPLAY_NAME } from "@/components/shell/AppGlyph";
import zh from "@/i18n/locales/zh.json";
import type { CloudRelayKey, CloudRelayStatus } from "@/lib/api/cloudrelay";
import type { AppId } from "@/lib/api/types";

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

function fixtureKey(
  name: string,
  platform: CloudRelayKey["platform"],
  clients: CloudRelayKey["clients"],
  overrides: Partial<CloudRelayKey> = {},
): CloudRelayKey {
  return {
    id: name,
    name,
    maskedKey: "••••",
    status: "active",
    platform,
    clients,
    ...overrides,
  };
}

function renderKeys(keys: CloudRelayKey[]) {
  return render(
    <CloudRelayPage
      status={{ ...status, keys }}
      onLogin={vi.fn()}
      onSync={vi.fn()}
      onLogout={vi.fn()}
      onCopy={vi.fn()}
      onOpenClient={vi.fn()}
      onManageKeys={vi.fn()}
    />,
  );
}

function keyRow(name: string) {
  return screen.getByText(name).closest("li")!;
}

const recommendationPairs: [AppId, string][] = [
  ["claude", "anthropic"],
  ["claude-desktop", "anthropic"],
  ["codex", "openai"],
  ["gemini", "gemini"],
  ["grokbuild", "grok"],
  ["kimi", "kimi"],
  ["dsh", "deepseek"],
  ["zcode", "zhipu"],
];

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
    fireEvent.click(screen.getByRole("button", { name: /^Codex\b/ }));
    expect(open).toHaveBeenCalledWith("codex");
    fireEvent.click(
      screen.getByRole("button", {
        name: /^Claude(?: Code)? cloudrelay\.reasons\.requiresRouting$/,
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
    expect(screen.getByRole("alert")).toHaveTextContent("wyhh233");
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

  it.each(recommendationPairs)(
    "recommends %s for a usable %s Key",
    (appId, platform) => {
      renderKeys([
        fixtureKey("Matching key", platform, [{ appId, compatible: true }]),
      ]);
      const row = keyRow("Matching key");
      expect(row).toHaveClass("border-action", "bg-action-soft");
      expect(
        within(row).getByRole("button", {
          name: `${APP_DISPLAY_NAME[appId]} cloudrelay.recommended`,
        }),
      ).toBeInTheDocument();
    },
  );

  it("highlights all eligible rows in catalog order and labels both Claude clients", () => {
    renderKeys([
      fixtureKey("Cross-platform key", "openai", [
        { appId: "claude", compatible: true },
      ]),
      fixtureKey("First Anthropic key", "anthropic", [
        { appId: "claude", compatible: true },
        { appId: "claude-desktop", compatible: true },
        { appId: "hermes", compatible: true },
      ]),
      fixtureKey("Second Anthropic key", "anthropic", [
        { appId: "claude", compatible: true },
        {
          appId: "claude-desktop",
          compatible: false,
          reason: "claudeCodeOnly",
        },
      ]),
    ]);

    const ordinary = keyRow("Cross-platform key");
    const first = keyRow("First Anthropic key");
    const second = keyRow("Second Anthropic key");
    expect(Array.from(ordinary.parentElement!.children)).toEqual([
      ordinary,
      first,
      second,
    ]);
    expect(ordinary).toHaveClass("border-border", "bg-surface");
    expect(
      within(ordinary).queryByText("cloudrelay.recommended"),
    ).not.toBeInTheDocument();
    expect(first).toHaveClass("border-action");
    expect(
      within(first).getByRole("button", {
        name: "Claude Code cloudrelay.recommended",
      }),
    ).toBeInTheDocument();
    expect(
      within(first).getByRole("button", {
        name: "Claude Desktop cloudrelay.recommended",
      }),
    ).toBeInTheDocument();
    expect(
      within(first).getByRole("button", { name: "Hermes" }),
    ).toBeInTheDocument();
    expect(second).toHaveClass("border-action");
    expect(within(second).getAllByText("cloudrelay.recommended")).toHaveLength(
      1,
    );
  });

  it("keeps inactive, expired, routing-only and unevaluated Keys out of the recommendations", () => {
    const codex = { appId: "codex", compatible: true } as const;
    const keys = [
      fixtureKey("Inactive key", "openai", [codex], { status: "inactive" }),
      fixtureKey("Expired key", "openai", [codex], {
        expiresAt: "2000-01-01T00:00:00Z",
      }),
      fixtureKey("Routing key", "anthropic", [
        { appId: "claude", compatible: false, reason: "requiresRouting" },
      ]),
      fixtureKey("Unverified key", "openai", undefined),
      fixtureKey("Composite key", "composite", [codex]),
      fixtureKey("Ungrouped key", undefined, [codex]),
    ];
    renderKeys(keys);
    expect(
      screen.queryByText("cloudrelay.recommended"),
    ).not.toBeInTheDocument();
    for (const { name } of keys) {
      expect(keyRow(name)).toHaveClass("border-border", "bg-surface");
    }
    expect(
      screen.getByRole("button", {
        name: /^Claude(?: Code)? cloudrelay\.reasons\.requiresRouting$/,
      }),
    ).toBeInTheDocument();
  });

  it("removes the recommendation when a visible Key reaches its expiration", () => {
    vi.useFakeTimers();
    try {
      const now = new Date("2026-12-01T08:00:00Z");
      vi.setSystemTime(now);
      const client = { appId: "codex", compatible: true } as const;
      renderKeys([
        fixtureKey("Expiring key", "openai", [client], {
          expiresAt: new Date(now.getTime() + 3_000).toISOString(),
        }),
        fixtureKey("Long-lived key", "openai", [client]),
      ]);
      const expiring = keyRow("Expiring key");
      expect(expiring).toHaveClass("border-action");
      act(() => {
        vi.advanceTimersByTime(3_000);
      });
      expect(expiring).toHaveClass("border-border");
      expect(
        within(expiring).queryByText("cloudrelay.recommended"),
      ).not.toBeInTheDocument();
      expect(
        within(expiring).getByText("cloudrelay.keyStatus.expired"),
      ).toBeInTheDocument();
      expect(keyRow("Long-lived key")).toHaveClass("border-action");
    } finally {
      vi.useRealTimers();
    }
  });
});
