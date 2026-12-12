import { ProviderCard } from "@/components/providers/ProviderCard";
import {
  GroupAvailabilityScope,
  GroupMeterHeading,
} from "@/components/cloudrelay/console/ChannelsGroups";
import ApiKeyInput from "@/components/providers/forms/ApiKeyInput";
import { CloudRelayEditorContext } from "@/components/providers/forms/hooks/useCloudRelayEditor";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { http, HttpResponse } from "msw";
import {
  ProviderKeyPicker,
  ProviderKeyField,
  AddRelayProvider,
} from "@/components/cloudrelay/ProviderKeyPicker";
import { CloudRelayGroupDialog } from "@/components/cloudrelay/CloudRelayGroupDialog";
import {
  ProviderKeysContext,
  type ProviderKeys,
} from "@/components/cloudrelay/providerKeys";
import type { CloudRelayKey } from "@/lib/api/cloudrelay";
import type { ProviderSection } from "@/components/providers/presentation";
import { renderWithQueryClient } from "../utils/testQueryClient";
import { server } from "../msw/server";

function fixture() {
  const shared: CloudRelayKey = {
    id: "1",
    providerId: "first",
    name: "日常开发",
    groupName: "标准",
    groupId: "1",
    platform: "anthropic",
    status: "active",
    maskedKey: "••••1111",
    usedByApps: ["claude", "claude-desktop"],
    clients: [{ appId: "claude-desktop", compatible: true }],
  };
  const spare: CloudRelayKey = {
    ...shared,
    name: "工作专用",
    id: "2",
    groupName: "快速",
    groupId: "2",
    providerId: "second",
    usedByApps: [],
    maskedKey: "••••2222",
  };
  const apply = vi.fn((action: () => void) => action());
  const relay: ProviderKeys = {
    app: "claude-desktop",
    selection: { keyId: shared.id },
    status: {
      account: { id: "9", email: "demo@example.test" },
      keys: [shared, spare],
      generation: 1,
      persistent: true,
      browserAvailable: true,
      passwordAvailable: true,
      noticePending: false,
      syncing: false,
      phase: "signedIn",
      synchronizedAt: "2026-12-10",
    },
    open: vi.fn(),
    apply,
    changeGroup: vi.fn(),
    copy: vi.fn(),
    close: vi.fn(),
    refresh: vi.fn().mockResolvedValue(undefined),
  };
  const use = vi.fn();
  const sections: ProviderSection[] = [
    {
      key: "all",
      items: [shared, spare].map((item, index) => ({
        provider: {
          id: item.providerId!,
          name: item.name,
          meta: { cloudrelay: { name: item.name } },
          settingsConfig: {},
        },
        presentation:
          index === 0
            ? {
                chips: [],
                buttons: [],
                status: { label: "使用中", dot: "direct" },
              }
            : {
                chips: [],
                buttons: [{ key: "switch", label: "启用", onClick: use }],
              },
      })),
    },
  ];
  return { shared, spare, relay, sections, use, apply };
}
const click = (name: string | RegExp) =>
  fireEvent.click(screen.getByRole("button", { name }));

describe("provider-scoped CloudRelay keys", () => {
  it("keeps list, add and edit scoped to one app and never exposes the secret", () => {
    const { relay } = fixture();
    const close = vi.fn();
    renderWithQueryClient(
      <ProviderKeysContext.Provider value={relay}>
        <AddRelayProvider onClose={close} />
        <CloudRelayEditorContext.Provider
          value={{ appId: relay.app, providerId: "first" }}
        >
          <ProviderKeyField providerId="first" />
          <ApiKeyInput value="" onChange={vi.fn()} />
        </CloudRelayEditorContext.Provider>
      </ProviderKeysContext.Provider>,
    );
    click("选择密钥");
    expect(close).toHaveBeenCalledOnce();
    click(/选择密钥，当前为日常开发/);
    expect(relay.open).toHaveBeenLastCalledWith({ keyId: "1" });
    expect(screen.getByText(/Claude Code 也在/)).toBeVisible();
    expect(screen.getByText("••••1111")).toBeVisible();
    expect(
      screen.queryByPlaceholderText("cloudrelay.managedKeyPlaceholder"),
    ).toBeNull();
    expect(relay.copy).not.toHaveBeenCalled();
    expect(relay.apply).not.toHaveBeenCalled();
  });
  it("selecting another key is local, requires explicit use, and never changes a cloud group", () => {
    const { relay, sections, use } = fixture();
    renderWithQueryClient(
      <ProviderKeyPicker relay={relay} sections={sections} />,
    );
    expect(screen.getByText(/Claude Code 也在/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "新建专用密钥" })).toBeNull();
    click(/工作专用/);
    expect(use).not.toHaveBeenCalled();
    click("使用此密钥");
    expect(use).toHaveBeenCalledOnce();
    expect(relay.changeGroup).not.toHaveBeenCalled();
    expect(relay.copy).not.toHaveBeenCalled();
  });
  it("never substitutes another provider when a selected key disappears", () => {
    const { relay, sections, use } = fixture();
    relay.selection = { keyId: "missing" };
    renderWithQueryClient(
      <ProviderKeyPicker relay={relay} sections={sections} />,
    );
    expect(screen.queryByRole("button", { name: "使用此密钥" })).toBeNull();
    click("common.close");
    expect(relay.close).toHaveBeenCalledOnce();
    expect(use).not.toHaveBeenCalled();
  });
  it.each(["detached", "expired", "inactive", "remove", "stale"])(
    "blocks unsafe activation (%s)",
    (reason) => {
      const { relay, sections, spare, use } = fixture();
      relay.selection = { keyId: spare.id };
      const row = sections[0].items[1];
      if (reason === "detached") row.provider.meta!.cloudrelay!.detached = true;
      if (reason === "expired") spare.expiresAt = "2020-01-01";
      if (reason === "inactive") spare.status = "inactive";
      if (reason === "remove") row.presentation.buttons[0].key = "remove";
      if (reason === "stale")
        row.provider.meta!.cloudrelay!.activationDisabledReason =
          "credentialChanged";
      renderWithQueryClient(
        <ProviderKeyPicker relay={relay} sections={sections} />,
      );
      expect(screen.queryByRole("button", { name: "使用此密钥" })).toBeNull();
      expect(use).not.toHaveBeenCalled();
    },
  );
  it("uses the existing route confirmation action", () => {
    const { relay, sections, spare, use } = fixture();
    spare.clients = [
      { appId: relay.app, compatible: false, reason: "requiresRouting" },
    ];
    relay.selection = { keyId: spare.id };
    sections[0].items[1].presentation.chips = [
      { key: "needsRoute", label: "需路由", tone: "outline" },
    ];
    renderWithQueryClient(
      <ProviderKeyPicker relay={relay} sections={sections} />,
    );
    expect(use).not.toHaveBeenCalled();
    click("下一步");
    expect(use).toHaveBeenCalledOnce();
  });
  it("changes the shared key once on selection without choosing or creating another key", async () => {
    const { relay, shared } = fixture();
    let finish!: (result: boolean) => void;
    const onChange = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          finish = resolve;
        }),
    );
    const onClose = vi.fn();
    server.use(
      http.post("http://tauri.local/cloudrelay_list_key_groups", () =>
        HttpResponse.json([
          { id: "1", name: "标准", platform: "anthropic", rateMultiplier: "1" },
          { id: "2", name: "快速", platform: "anthropic", rateMultiplier: "1" },
        ]),
      ),
    );
    const popup = (syncing: boolean) => (
      <ProviderKeysContext.Provider value={relay}>
        <CloudRelayGroupDialog
          item={shared}
          groupStatus={{ ...relay.status, syncing }}
          generation={relay.status.generation}
          accountId="9"
          canChangeGroup
          onSync={vi.fn()}
          onChange={onChange}
          onClose={onClose}
          onOpenWebsite={vi.fn()}
        />
      </ProviderKeysContext.Provider>
    );
    const view = renderWithQueryClient(popup(true));
    const row = await screen.findByRole("button", { name: /快速/ });
    expect(row).toBeDisabled();
    expect(screen.getByText(/所有应用都会一起换组/)).toBeVisible();
    view.rerender(popup(false));
    click(/标准/);
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.click(row);
    expect(onChange).toHaveBeenCalledWith(1, shared.id, "2");
    expect(row).toBeDisabled();
    fireEvent.click(row);
    expect(onChange).toHaveBeenCalledOnce();
    expect(relay.open).not.toHaveBeenCalled();
    expect(screen.queryByText("所有应用一起换组")).toBeNull();
    expect(screen.queryByText("新建专用密钥")).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
    finish(true);
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
  });
});

it("shows one outage notice and retries a single snapshot for all provider rows", async () => {
  const { relay, sections, spare } = fixture();
  relay.status.canChangeGroup = true;
  spare.groupId = "1";
  spare.platform = "openai";
  let reads = 0;
  server.use(
    http.post("http://tauri.local/cloudrelay_public_request", () =>
      HttpResponse.json({ channel_monitor_enabled: true }),
    ),
    http.post(
      "http://tauri.local/cloudrelay_console_request",
      async ({ request }) => {
        expect(await request.json()).toMatchObject({
          method: "GET",
          path: "/channel-monitors/group-availability",
        });
        if (++reads === 1)
          return HttpResponse.text("groupAvailabilityUnavailable", {
            status: 404,
          });
        return HttpResponse.json({
          groups: [
            {
              group_id: 1,
              platform: "anthropic",
              success_rate: 0.968,
              bars: Array(24).fill("ok"),
            },
            {
              group_id: 1,
              platform: "openai",
              success_rate: 0,
              bars: Array(24).fill("down"),
            },
          ],
        });
      },
    ),
  );
  const view = renderWithQueryClient(
    <ProviderKeysContext.Provider value={relay}>
      <GroupAvailabilityScope status={relay.status}>
        <GroupMeterHeading />
        {sections[0].items.map(({ provider, presentation }) => (
          <ProviderCard
            key={provider.id}
            provider={provider}
            presentation={presentation}
            appId={relay.app}
            isCurrent={false}
            onEdit={vi.fn()}
            onDelete={vi.fn()}
            onConfigureUsage={vi.fn()}
            onOpenWebsite={vi.fn()}
          />
        ))}
      </GroupAvailabilityScope>
    </ProviderKeysContext.Provider>,
  );
  expect(
    await screen.findByText("浏览器登录暂时无法查看分组可用度。"),
  ).toBeVisible();
  expect(screen.getByText("可用度")).toBeVisible();
  expect(screen.queryByText("0.0%")).toBeNull();
  expect(reads).toBe(1);
  click("重试");
  expect(await screen.findByText("96.8%")).toBeVisible();
  expect(screen.getByText("0.0%")).toBeVisible();
  expect(screen.queryByText("重试")).toBeNull();
  const bars = view.container.querySelectorAll("[data-group-history]");
  expect(bars).toHaveLength(2);
  expect(bars[0].children).toHaveLength(24);
  expect(bars[1].children[0]).toHaveClass("bg-rose-500");
  expect(reads).toBe(2);
});
