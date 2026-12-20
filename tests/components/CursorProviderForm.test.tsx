import { QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { describe, expect, it, vi } from "vitest";
import { AddProviderDialog } from "@/components/providers/AddProviderDialog";
import { EditProviderDialog } from "@/components/providers/EditProviderDialog";
import { useProviderActions } from "@/hooks/useProviderActions";
import type { Provider } from "@/types";
import { providersQueryOptions } from "@/lib/query/queries";
import { server } from "../msw/server";
import { createTestQueryClient } from "../utils/testQueryClient";

function mountEditor(provider?: Provider) {
  const queryClient = createTestQueryClient();
  const saved = vi.fn();
  const closed = vi.fn();
  const live = vi.fn();
  server.use(
    http.post(
      "http://tauri.local/cursor_save_provider",
      async ({ request }) => {
        saved(await request.json());
        return HttpResponse.json(null);
      },
    ),
    ...[
      "add_provider",
      "update_provider_from_editor",
      "switch_provider",
      "get_current_provider",
      "add_provider_to_live_config",
    ].map((command) =>
      http.post(`http://tauri.local/${command}`, () => {
        live(command);
        return HttpResponse.json("");
      }),
    ),
  );
  function FormHost() {
    const actions = useProviderActions("cursor");
    return provider ? (
      <EditProviderDialog
        appId="cursor"
        open
        provider={provider}
        onOpenChange={closed}
        onSubmit={({ provider: edited, originalId, editorSave }, apiKey) =>
          actions.updateProvider(edited, originalId, editorSave, apiKey)
        }
      />
    ) : (
      <AddProviderDialog
        appId="cursor"
        open
        onOpenChange={closed}
        onSubmit={actions.addProvider}
      />
    );
  }
  render(
    <QueryClientProvider client={queryClient}>
      <FormHost />
    </QueryClientProvider>,
  );
  return { saved, closed, live, queryClient };
}

describe("Cursor provider editing through the standard dialogs", () => {
  it("loads saved cards without consulting a stale current-provider pointer", async () => {
    const current = vi.fn();
    server.use(
      http.post("http://tauri.local/get_current_provider", () => {
        current();
        return HttpResponse.json("old-pointer");
      }),
    );
    const result = await createTestQueryClient().fetchQuery(
      providersQueryOptions("cursor"),
    );
    expect(result.currentProviderId).toBe("");
    expect(current).not.toHaveBeenCalled();
  });
  it("allows a whole custom group without entering a model ID", async () => {
    const { saved, closed } = mountEditor();
    fireEvent.change(await screen.findByLabelText("provider.name"), {
      target: { value: "All models" },
    });
    fireEvent.change(screen.getByLabelText("cursor.baseUrl"), {
      target: { value: "https://relay.example/v1" },
    });
    fireEvent.change(screen.getByLabelText("API Key"), {
      target: { value: "fixture-private-key" },
    });
    fireEvent.click(screen.getByRole("button", { name: "common.add" }));
    await waitFor(() => expect(closed).toHaveBeenCalledWith(false));
    expect(saved.mock.calls[0][0].provider.settingsConfig.model).toBe("");
  });
  it("saves the first card and sends the typed key outside provider data and query caches", async () => {
    const { saved, closed, live, queryClient } = mountEditor();
    fireEvent.change(await screen.findByLabelText("provider.name"), {
      target: { value: "Example Chat" },
    });
    fireEvent.change(screen.getByLabelText("cursor.baseUrl"), {
      target: { value: "https://relay.example/v1" },
    });
    fireEvent.change(screen.getByLabelText("cursor.model"), {
      target: { value: "text-model" },
    });
    fireEvent.change(screen.getByLabelText("API Key"), {
      target: { value: "fixture-private-key" },
    });
    expect(screen.queryByRole("button", { name: "common.copy" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "common.add" }));
    await waitFor(() => expect(closed).toHaveBeenCalledWith(false));
    expect(saved).toHaveBeenCalledWith({
      provider: expect.objectContaining({
        id: expect.any(String),
        name: "Example Chat",
        settingsConfig: {
          connectionMode: "openai-compatible",
          upstreamProtocol: "chat_completions",
          baseUrl: "https://relay.example/v1",
          model: "text-model",
        },
      }),
      apiKey: "fixture-private-key",
    });
    expect(JSON.stringify(saved.mock.calls[0][0].provider)).not.toContain(
      "fixture-private-key",
    );
    expect(queryClient.getMutationCache().getAll()).toHaveLength(0);
    expect(live).not.toHaveBeenCalled();
  });

  it("saves a custom Responses upstream with its model for gateway conversion", async () => {
    const { saved } = mountEditor();
    fireEvent.change(await screen.findByLabelText("provider.name"), {
      target: { value: "Responses" },
    });
    fireEvent.change(screen.getByLabelText("cursor.upstreamProtocol"), {
      target: { value: "responses" },
    });
    fireEvent.change(screen.getByLabelText("cursor.baseUrl"), {
      target: { value: "https://responses.example/v1" },
    });
    fireEvent.change(screen.getByLabelText("cursor.model"), {
      target: { value: "responses-model" },
    });
    expect(screen.getByText("cursor.setup.responsesGateway")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "common.add" }));
    await waitFor(() =>
      expect(saved).toHaveBeenCalledWith({
        provider: expect.objectContaining({
          settingsConfig: {
            connectionMode: "openai-compatible",
            upstreamProtocol: "responses",
            baseUrl: "https://responses.example/v1",
            model: "responses-model",
          },
        }),
        apiKey: null,
      }),
    );
  });

  it("preserves the card key on native model edits and never reads or writes live settings", async () => {
    const { saved, closed, live } = mountEditor({
      id: "existing",
      name: "Native",
      settingsConfig: {
        connectionMode: "anthropic",
        baseUrl: "https://api.anthropic.com",
        model: "first",
        credentialRef: "owned-ref",
      },
    });
    expect(await screen.findByLabelText("API Key")).toHaveValue("");
    expect(screen.queryByLabelText("cursor.baseUrl")).toBeNull();
    fireEvent.change(screen.getByLabelText("cursor.model"), {
      target: { value: "second" },
    });
    fireEvent.click(screen.getByRole("button", { name: "common.save" }));
    await waitFor(() => expect(closed).toHaveBeenCalledWith(false));
    expect(saved).toHaveBeenCalledWith({
      provider: expect.objectContaining({
        id: "existing",
        settingsConfig: {
          connectionMode: "anthropic",
          baseUrl: "https://api.anthropic.com",
          model: "second",
          credentialRef: "owned-ref",
        },
      }),
      apiKey: null,
    });
    expect(live).not.toHaveBeenCalled();
  });

  it("saves a card without credentials as a draft", async () => {
    const { saved } = mountEditor();
    fireEvent.change(await screen.findByLabelText("provider.name"), {
      target: { value: "Draft" },
    });
    fireEvent.change(screen.getByLabelText("cursor.connectionMode"), {
      target: { value: "openai" },
    });
    expect(screen.queryByLabelText("cursor.baseUrl")).toBeNull();
    fireEvent.change(screen.getByLabelText("cursor.model"), {
      target: { value: "native-model" },
    });
    fireEvent.click(screen.getByRole("button", { name: "common.add" }));
    await waitFor(() =>
      expect(saved).toHaveBeenCalledWith({
        provider: expect.objectContaining({
          settingsConfig: {
            connectionMode: "openai",
            baseUrl: "https://api.openai.com/v1",
            model: "native-model",
          },
        }),
        apiKey: null,
      }),
    );
  });
});
