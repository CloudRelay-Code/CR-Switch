import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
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
  it("allows direct sign-in without reopening the login dialog", async () => {
    const onLogin = vi.fn();
    const onQuickLogin = vi.fn().mockResolvedValue(undefined);
    render(
      <CloudRelayPage
        status={{
          ...status,
          phase: "signedOut",
          account: null,
          keys: [],
          rememberedAccounts: [{ id: "3", email: "quick@example.test" }],
        }}
        onLogin={onLogin}
        onQuickLogin={onQuickLogin}
        onSync={vi.fn()}
        onLogout={vi.fn()}
        onCopy={vi.fn()}
        onOpenClient={vi.fn()}
        onManageKeys={vi.fn()}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "quick@example.test 一键登录" }),
    );
    await waitFor(() =>
      expect(onQuickLogin).toHaveBeenCalledWith(status.generation, "3"),
    );
    expect(onLogin).not.toHaveBeenCalled();
  });

  it("finds a Key by group, supports explicit copy, and opens the compatible client without activating it", () => {
    const copy = vi.fn();
    const open = vi.fn();
    render(
      <CloudRelayPage
        status={{
          ...status,
          keys: [
            ...status.keys,
            ...Array.from({ length: 4 }, (_, index) =>
              fixtureKey(`other-${index}`, "openai", []),
            ),
          ],
        }}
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
    expect(screen.queryByText("0×")).not.toBeInTheDocument();
    expect(screen.queryByRole("combobox")).not.toBeInTheDocument();
    fireEvent.click(screen.getByText("Team key"));
    expect(screen.getByText("0×")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "cloudrelay.copyKey" }));
    expect(copy).toHaveBeenCalledWith("5");
    const select = screen.getByRole("combobox");
    expect(select).toHaveValue("codex");
    fireEvent.click(screen.getByRole("button", { name: "打开应用配置" }));
    expect(open).toHaveBeenCalledWith("codex");
    fireEvent.change(select, { target: { value: "claude" } });
    expect(open).toHaveBeenCalledTimes(1);
    expect(screen.getByText(/保持 CR-Switch 运行/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "打开应用配置" }));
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
              ...Array.from({ length: 3 }, (_, index) =>
                fixtureKey(`other-${index}`, "openai", []),
              ),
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
    fireEvent.click(screen.getByText("Coding key"));
    expect(
      screen.getByText("智谱 GLM", { selector: "dd" }),
    ).toBeInTheDocument();
  });

  it.each(recommendationPairs)(
    "shows the vendor icon for %s on a %s group without recommendation copy",
    (appId, platform) => {
      renderKeys([
        fixtureKey("Matching key", platform, [{ appId, compatible: true }]),
      ]);
      const row = keyRow("Matching key");
      expect(row).not.toHaveClass("bg-action-soft");
      expect(
        within(row).queryByText(`适合 ${APP_DISPLAY_NAME[appId]}`),
      ).toBeNull();
      expect(
        row.querySelector("[data-cloudrelay-platform] svg"),
      ).not.toBeNull();
      expect(row.querySelector("[data-cloudrelay-platform]")).toHaveAttribute(
        "data-cloudrelay-platform",
        platform,
      );
      expect(within(row).queryByRole("combobox")).not.toBeInTheDocument();
    },
  );

  it("keeps the key list free of client labels and discloses clients only on demand", () => {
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
    expect(within(ordinary).queryByText(/^适合/)).not.toBeInTheDocument();
    expect(within(first).queryByText(/^适合/)).toBeNull();
    expect(within(second).queryByText(/^适合/)).toBeNull();
    expect(screen.queryByText("Hermes")).not.toBeInTheDocument();
    fireEvent.click(within(first).getByText("First Anthropic key"));
    expect(
      within(first).getByRole("option", { name: "Hermes" }),
    ).toBeInTheDocument();
    fireEvent.click(within(first).getByText("First Anthropic key"));
    expect(screen.queryByRole("combobox")).not.toBeInTheDocument();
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
    expect(screen.queryByText(/^适合/)).not.toBeInTheDocument();
    expect(screen.queryByRole("combobox")).not.toBeInTheDocument();
    fireEvent.click(screen.getByText("Routing key"));
    expect(screen.getByText(/保持 CR-Switch 运行/)).toBeInTheDocument();
  });

  it("removes the open-client action when a visible key expires", () => {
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
      fireEvent.click(within(expiring).getByText("Expiring key"));
      expect(within(expiring).getByRole("combobox")).toHaveValue("codex");
      act(() => {
        vi.advanceTimersByTime(3_000);
      });
      expect(within(expiring).queryByRole("combobox")).not.toBeInTheDocument();
      expect(
        within(expiring).getByText("cloudrelay.keyStatus.expired"),
      ).toBeInTheDocument();
      fireEvent.click(screen.getByText("Long-lived key"));
      expect(
        within(keyRow("Long-lived key")).getByRole("combobox"),
      ).toHaveValue("codex");
    } finally {
      vi.useRealTimers();
    }
  });
});
