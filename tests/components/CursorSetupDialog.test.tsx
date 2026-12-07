import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CursorSetupDialog } from "@/components/cursor/CursorSetupDialog";
import { copyText } from "@/lib/clipboard";
import type { Provider } from "@/types";
import { server } from "../msw/server";

vi.mock("@/lib/clipboard", () => ({ copyText: vi.fn() }));
const card: Provider = {
  id: "saved",
  name: "Saved provider",
  settingsConfig: {
    connectionMode: "openai-compatible",
    baseUrl: "https://relay.example/v1",
    model: "fixture-chat",
    credentialRef: "owned-ref",
  },
};

function open(provider = card) {
  const writeManual = vi.fn();
  const writeCloudRelay = vi.fn();
  const switchOrApply = vi.fn();
  server.use(
    http.post(
      "http://tauri.local/cursor_copy_provider_key",
      async ({ request }) => {
        writeManual(await request.json());
        return HttpResponse.json(null);
      },
    ),
    http.post("http://tauri.local/cloudrelay_copy_key", async ({ request }) => {
      writeCloudRelay(await request.json());
      return HttpResponse.json(null);
    }),
    ...[
      "switch_provider",
      "add_provider_to_live_config",
      "cursor_save_provider",
    ].map((command) =>
      http.post(`http://tauri.local/${command}`, () => {
        switchOrApply(command);
        return HttpResponse.json(null);
      }),
    ),
  );
  render(<CursorSetupDialog provider={provider} onClose={vi.fn()} />);
  return { writeManual, writeCloudRelay, switchOrApply };
}

function managedStatus(
  providerId: string,
  overrides: Record<string, unknown> = {},
) {
  server.use(
    http.post("http://tauri.local/cloudrelay_get_status", () =>
      HttpResponse.json({
        generation: 17,
        phase: "signedIn",
        account: { id: "account" },
        keys: [
          {
            id: "key-2",
            providerId,
            status: "active",
            clients: [{ appId: "cursor", compatible: true }],
            ...overrides,
          },
        ],
      }),
    ),
  );
}

describe("Cursor BYOK setup", () => {
  beforeEach(() => {
    vi.mocked(copyText).mockReset().mockResolvedValue(undefined);
  });

  it("copies the exact endpoint and model independently, and resolves the manual key in the OS credential store", async () => {
    const { writeManual, switchOrApply } = open();
    let finish!: () => void;
    vi.mocked(copyText).mockReturnValueOnce(
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
    );
    expect(screen.getByText("cursor.setup.reachability")).toBeVisible();
    expect(screen.getByText("cursor.directObservation")).toBeVisible();
    fireEvent.click(
      screen.getByRole("button", { name: "cursor.setup.copyUrl" }),
    );
    expect(copyText).toHaveBeenCalledWith(card.settingsConfig.baseUrl);
    expect(screen.queryByText("cursor.setup.copied")).toBeNull();
    finish();
    expect(await screen.findByText("cursor.setup.copied")).toBeVisible();
    fireEvent.click(
      screen.getByRole("button", { name: "cursor.setup.copyModel" }),
    );
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "cursor.setup.copyKey" }),
      ).toBeEnabled(),
    );
    fireEvent.click(
      screen.getByRole("button", { name: "cursor.setup.copyKey" }),
    );
    await waitFor(() =>
      expect(writeManual).toHaveBeenCalledWith({ providerId: card.id }),
    );
    expect(copyText).toHaveBeenCalledWith("fixture-chat");
    expect(screen.getByText("cursor.directObservation")).toBeVisible();
    expect(switchOrApply).not.toHaveBeenCalled();
  });

  it("uses the current CloudRelay account generation for the exact card", async () => {
    managedStatus(card.id);
    const { writeCloudRelay, writeManual } = open({
      ...card,
      meta: { cloudrelay: { name: "Managed" } },
    });
    fireEvent.click(
      screen.getByRole("button", { name: "cursor.setup.copyKey" }),
    );
    await waitFor(() =>
      expect(writeCloudRelay).toHaveBeenCalledWith({
        generation: 17,
        keyId: "key-2",
        cursorProviderId: card.id,
      }),
    );
    expect(writeManual).not.toHaveBeenCalled();
    expect(copyText).not.toHaveBeenCalled();
  });

  it.each([
    ["a different account card", "another-card", {}],
    ["an expired key", card.id, { expiresAt: "2020-01-01T00:00:00Z" }],
    [
      "an incompatible model catalog",
      card.id,
      { clients: [{ appId: "cursor", compatible: false }] },
    ],
  ])("rejects a managed copy for %s", async (_label, providerId, overrides) => {
    managedStatus(providerId as string, overrides as Record<string, unknown>);
    const { writeCloudRelay } = open({
      ...card,
      meta: { cloudrelay: { name: "Managed" } },
    });
    fireEvent.click(
      screen.getByRole("button", { name: "cursor.setup.copyKey" }),
    );
    expect(
      await screen.findByText("cursor.setup.managedKeyUnavailable"),
    ).toBeVisible();
    expect(writeCloudRelay).not.toHaveBeenCalled();
  });

  it("handles clipboard failures without exposing error details or reporting a successful copy", async () => {
    vi.mocked(copyText).mockRejectedValue(new Error("sensitive-upstream-text"));
    open();
    fireEvent.click(
      screen.getByRole("button", { name: "cursor.setup.copyModel" }),
    );
    expect(await screen.findByText("cursor.setup.copyFailed")).toBeVisible();
    expect(screen.queryByText("cursor.setup.copied")).toBeNull();
    expect(screen.queryByText(/sensitive-upstream/)).toBeNull();
  });

  it("keeps an unbound native card usable as a draft", () => {
    const { writeManual } = open({
      ...card,
      settingsConfig: {
        connectionMode: "anthropic",
        baseUrl: "https://api.anthropic.com",
        model: "claude-test",
      },
    });
    expect(
      screen.getByRole("button", { name: "cursor.setup.copyKey" }),
    ).toBeDisabled();
    expect(screen.getByText("cursor.setup.keyMissing")).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "cursor.setup.copyUrl" }),
    ).toBeNull();
    expect(writeManual).not.toHaveBeenCalled();
  });

  it("guides Responses-only cards to the personal gateway without offering their upstream credentials as Cursor Chat credentials", () => {
    const { writeManual } = open({
      ...card,
      settingsConfig: { ...card.settingsConfig, upstreamProtocol: "responses" },
    });
    expect(screen.getByText("cursor.setup.responsesGateway")).toBeVisible();
    expect(screen.getByText("cursor.setup.gatewayObservation")).toBeVisible();
    expect(screen.queryByText("cursor.directObservation")).toBeNull();
    expect(
      screen.queryByRole("button", { name: "cursor.setup.copyUrl" }),
    ).toBeNull();
    expect(
      screen.queryByRole("button", { name: "cursor.setup.copyKey" }),
    ).toBeNull();
    expect(writeManual).not.toHaveBeenCalled();
    expect(
      screen.getByRole("button", { name: "cursor.setup.copyModel" }),
    ).toBeEnabled();
  });
});
