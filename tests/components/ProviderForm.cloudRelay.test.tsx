import { QueryClientProvider } from "@tanstack/react-query";
import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { http, HttpResponse } from "msw";
import { ProviderForm } from "@/components/providers/forms/ProviderForm";
import type { AppId } from "@/lib/api";
import { createTestQueryClient } from "../utils/testQueryClient";
import { server } from "../msw/server";

vi.mock("@/components/JsonEditor", () => ({
  default: ({
    id,
    value,
    onChange,
  }: {
    id?: string;
    value: string;
    onChange: (value: string) => void;
  }) => (
    <textarea
      id={id}
      aria-label={id ?? "raw-config"}
      value={value}
      onChange={(event) => onChange(event.target.value)}
    />
  ),
}));

const endpoint = "https://relay.example/v1";
const model = {
  id: "custom-model",
  name: "Custom model",
  contextWindow: 65536,
  maxTokens: 8192,
  input: ["text"],
  reasoning: false,
};
const models = { "custom-model": { name: "Custom model" } };
const openCodeImportedModel = {
  name: model.name,
  limit: { context: 500000, output: 128000 },
  modalities: { input: ["text", "image"], output: ["text"] },
  attachment: true,
  tool_call: true,
  reasoning: true,
  reasoning_options: [{ type: "effort", values: ["none", "low", "high"] }],
};
const fixtures: Partial<Record<AppId, Record<string, unknown>>> = {
  cursor: {
    connectionMode: "openai-compatible",
    upstreamProtocol: "chat_completions",
    baseUrl: endpoint,
    model: model.id,
  },
  claude: { env: { ANTHROPIC_BASE_URL: endpoint, ANTHROPIC_MODEL: model.id } },
  codex: {
    auth: {},
    config: `model = "custom-model"\nmodel_provider = "custom"\n[model_providers.custom]\nname = "CloudRelay"\nbase_url = "${endpoint}"\nwire_api = "responses"\n`,
  },
  gemini: {
    env: { GOOGLE_GEMINI_BASE_URL: endpoint, GEMINI_MODEL: model.id },
    config: { model: { name: model.id } },
  },
  agy: {
    env: { GOOGLE_GEMINI_BASE_URL: endpoint, GEMINI_MODEL: model.id },
    config: { model: { name: model.id } },
    gateway: { wireProtocol: "openai", models: [model.id] },
  },
  grokbuild: {
    config: `[models]\ndefault = "custom-model"\n[model.custom-model]\nname = "Custom model"\nmodel = "custom-model"\nbase_url = "${endpoint}"\napi_backend = "responses"\ncontext_window = 65536\n`,
  },
  "claude-desktop": {
    env: { ANTHROPIC_BASE_URL: endpoint, ANTHROPIC_MODEL: model.id },
  },
  opencode: {
    npm: "@ai-sdk/openai",
    options: { baseURL: endpoint },
    models: { [model.id]: openCodeImportedModel },
  },
  mcode: { api: "openai-completions", options: { baseURL: endpoint }, models },
  dsh: { api: "openai-completions", options: { baseURL: endpoint }, models },
  openclaw: {
    name: "Relay",
    api: "openai-completions",
    baseUrl: endpoint,
    models: [model],
  },
  pi: {
    name: "Relay",
    api: "openai-completions",
    baseUrl: endpoint,
    models: [model],
  },
  omp: {
    name: "Relay",
    api: "openai-completions",
    baseUrl: endpoint,
    models: [model],
  },
  hermes: {
    name: "Relay",
    api_mode: "chat_completions",
    base_url: endpoint,
    model: model.id,
    models,
  },
  zcode: {
    name: "Relay",
    kind: "openai-compatible",
    options: { baseURL: endpoint },
    models,
  },
  kimi: {
    provider: { type: "openai", base_url: endpoint },
    models: {
      "custom-model": {
        model: model.id,
        display_name: model.name,
        max_context_size: 65536,
      },
    },
  },
  workbuddy: {
    vendor: "CloudRelay",
    url: `${endpoint}/chat/completions`,
    models: [{ id: model.id, name: model.name }],
  },
  codebuddy: {
    vendor: "CloudRelay",
    url: `${endpoint}/chat/completions`,
    name: model.name,
  },
  copilot: {
    provider: { type: "openai", baseUrl: endpoint, wireApi: "completions" },
    models: [
      {
        id: model.id,
        name: model.name,
        maxContextWindowTokens: 65536,
        maxOutputTokens: 8192,
      },
    ],
  },
};

describe("CloudRelay provider forms", () => {
  beforeEach(() => {
    Element.prototype.scrollIntoView ??= vi.fn();
    for (const command of [
      "get_hermes_live_provider_ids",
      "get_zcode_live_provider_ids",
      "get_claude_desktop_default_routes",
    ]) {
      server.use(
        http.post(`http://tauri.local/${command}`, () => HttpResponse.json([])),
      );
    }
  });
  it.each(Object.entries(fixtures))(
    "saves %s model parameters with an account-managed key",
    async (app, settingsConfig) => {
      const client = createTestQueryClient();
      const submit = vi.fn();
      const modelRequest = vi.fn();
      server.use(
        http.post(
          "http://tauri.local/cloudrelay_get_provider_models",
          async ({ request }) => {
            modelRequest(await request.json());
            return HttpResponse.json([
              { id: "catalog-model", ownedBy: "CloudRelay" },
            ]);
          },
        ),
      );
      render(
        <QueryClientProvider client={client}>
          <ProviderForm
            appId={app as AppId}
            providerId="cloudrelay-fixture"
            initialData={{
              name: "Relay",
              category: "third_party",
              settingsConfig,
              meta: { cloudrelay: { nativeModel: model.id } },
            }}
            submitLabel="Save relay"
            onSubmit={submit}
            onCancel={vi.fn()}
          />
        </QueryClientProvider>,
      );
      expect(
        screen.getByText("cloudrelay.managedConnection"),
      ).toBeInTheDocument();
      if (app === "cursor") {
        expect(screen.getByLabelText("cursor.connectionMode")).toBeDisabled();
        expect(screen.getByLabelText("cursor.upstreamProtocol")).toBeDisabled();
      }
      await waitFor(() => expect(client.isFetching()).toBe(0));
      for (const keyInput of screen.queryAllByPlaceholderText(
        "cloudrelay.managedKeyPlaceholder",
      )) {
        expect(keyInput).toBeDisabled();
      }
      const addressInputs = Array.from(
        document.querySelectorAll("input"),
      ).filter((input) => input.value.startsWith(endpoint));
      expect(addressInputs.length).toBeGreaterThan(0);
      for (const addressInput of addressInputs) {
        expect(addressInput).toHaveAttribute("readonly");
      }
      const fetchButton = screen.getAllByRole("button", {
        name: /^(providerForm.fetchModels|获取模型)$/,
      })[0];
      fireEvent.click(fetchButton);
      await waitFor(() =>
        expect(modelRequest).toHaveBeenCalledWith({
          app,
          providerId: "cloudrelay-fixture",
        }),
      );
      await waitFor(() => expect(fetchButton).toBeEnabled());
      const modelPicker = screen.queryByRole("dialog", {
        name: "providerForm.modelPicker.title",
      });
      if (modelPicker)
        fireEvent.click(
          within(modelPicker).getByRole("button", { name: "common.cancel" }),
        );
      fireEvent.change(screen.getByLabelText("provider.name"), {
        target: { value: "My relay" },
      });
      fireEvent.click(screen.getByRole("button", { name: "Save relay" }));
      await waitFor(() => expect(submit).toHaveBeenCalledOnce());
      expect(submit.mock.calls[0][0]).toEqual(
        expect.objectContaining({ name: "My relay" }),
      );
      if (app === "codebuddy") {
        expect(submit.mock.calls[0][0].nativeModelId).toBe(model.id);
      } else {
        expect(submit.mock.calls[0][0].settingsConfig).toContain(model.id);
      }
      if (app === "opencode") {
        expect(
          JSON.parse(submit.mock.calls[0][0].settingsConfig).models[model.id],
        ).toEqual(openCodeImportedModel);
      }
      expect(
        screen.queryByText("providerForm.apiKeyRequired"),
      ).not.toBeInTheDocument();
    },
  );

  it("edits CodeBuddy native model identity while retaining the CloudRelay provider identity", async () => {
    const submit = vi.fn();
    render(
      <QueryClientProvider client={createTestQueryClient()}>
        <ProviderForm
          appId="codebuddy"
          providerId="cloudrelay-fixture"
          initialData={{
            name: "Relay",
            category: "third_party",
            settingsConfig: fixtures.codebuddy,
            meta: { cloudrelay: { nativeModel: model.id } },
          }}
          submitLabel="Save relay"
          onSubmit={submit}
          onCancel={vi.fn()}
        />
      </QueryClientProvider>,
    );
    const modelInput = screen.getByLabelText("opencode.modelId");
    expect(modelInput).toBeEnabled();
    expect(modelInput).toHaveValue(model.id);
    expect(
      screen.getByRole("button", { name: "providerForm.fetchModels" }),
    ).toBeEnabled();
    fireEvent.change(modelInput, { target: { value: "" } });
    expect(screen.getByRole("button", { name: "Save relay" })).toBeDisabled();
    fireEvent.change(modelInput, { target: { value: "manual-new-model" } });
    fireEvent.click(screen.getByRole("button", { name: "Save relay" }));
    await waitFor(() => expect(submit).toHaveBeenCalledOnce());
    expect(submit.mock.calls[0][0]).toEqual(
      expect.objectContaining({
        providerKey: "cloudrelay-fixture",
        nativeModelId: "manual-new-model",
      }),
    );
  });

  it("retains advanced WorkBuddy parameters and sends raw credential edits through managed save validation", async () => {
    const submit = vi.fn();
    render(
      <QueryClientProvider client={createTestQueryClient()}>
        <ProviderForm
          appId="workbuddy"
          providerId="cloudrelay-fixture"
          initialData={{
            name: "Relay",
            category: "third_party",
            settingsConfig: fixtures.workbuddy,
            meta: { cloudrelay: { nativeModel: model.id } },
          }}
          submitLabel="Save relay"
          onSubmit={submit}
          onCancel={vi.fn()}
        />
      </QueryClientProvider>,
    );
    const settings = {
      ...fixtures.workbuddy,
      apiKey: "raw-credential-edit",
      customParameter: { timeout: 120 },
      models: [
        {
          id: "manual-model",
          maxInputTokens: 65536,
          supportsImages: false,
          supportsReasoning: true,
          customSetting: 0,
        },
      ],
    };
    fireEvent.change(
      screen.getByRole("textbox", { name: "workbuddy-settings-config" }),
      { target: { value: JSON.stringify(settings) } },
    );
    fireEvent.click(screen.getByRole("button", { name: "Save relay" }));
    await waitFor(() => expect(submit).toHaveBeenCalledOnce());
    expect(JSON.parse(submit.mock.calls[0][0].settingsConfig)).toEqual(
      expect.objectContaining(settings),
    );
  });

  it("selects a replacement WorkBuddy model on a single-model CloudRelay card", async () => {
    const submit = vi.fn();
    server.use(
      http.post("http://tauri.local/cloudrelay_get_provider_models", () =>
        HttpResponse.json([
          { id: "catalog-replacement", ownedBy: "CloudRelay" },
        ]),
      ),
    );
    render(
      <QueryClientProvider client={createTestQueryClient()}>
        <ProviderForm
          appId="workbuddy"
          providerId="cloudrelay-fixture"
          initialData={{
            name: "Relay",
            category: "third_party",
            settingsConfig: fixtures.workbuddy,
            meta: { cloudrelay: { nativeModel: model.id } },
          }}
          submitLabel="Save relay"
          onSubmit={submit}
          onCancel={vi.fn()}
        />
      </QueryClientProvider>,
    );
    expect(
      screen.queryByRole("button", { name: "opencode.addModel" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "common.delete" }),
    ).not.toBeInTheDocument();
    fireEvent.click(
      screen.getByRole("button", { name: "providerForm.fetchModels" }),
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Select model" }),
    );
    fireEvent.click(await screen.findByText("catalog-replacement"));
    await waitFor(() =>
      expect(screen.getByLabelText("opencode.modelId")).toHaveValue(
        "catalog-replacement",
      ),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save relay" }));
    await waitFor(() => expect(submit).toHaveBeenCalledOnce());
    expect(JSON.parse(submit.mock.calls[0][0].settingsConfig).models).toEqual([
      expect.objectContaining({ id: "catalog-replacement" }),
    ]);
  });
});
