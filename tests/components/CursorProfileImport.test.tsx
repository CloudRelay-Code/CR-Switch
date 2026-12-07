import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CursorProfileImport } from "@/components/cursor/CursorProfileImport";

const api = vi.hoisted(() => ({
  preview: vi.fn(),
  save: vi.fn(),
  list: vi.fn(),
}));
vi.mock("@/lib/api/cursorProfiles", () => ({ cursorProfilesApi: api }));
const effects = vi.hoisted(() => ({
  ipc: vi.fn(),
  network: vi.fn(),
  launch: vi.fn(),
  probe: vi.fn(),
  publish: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: effects.ipc }));
vi.mock("@/lib/api/cursorGateway", () => ({
  cursorGatewayApi: { prepare: effects.publish, publish: effects.publish },
}));
vi.mock("@/lib/api/cursorTools", () => ({
  cursorToolsApi: { test: effects.probe },
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (_key: string, fallback: string) => fallback }),
}));

const model = {
  adapterId: "a",
  modelId: "model-a",
  displayName: "old",
  groupName: "lab",
  bindingState: "missing",
  fields: { modelID: "model-a" },
};
const candidate = {
  providerId: "p",
  slotId: "primary",
  name: "same name",
  source: "manual",
  status: "referencePresent",
  modelWindows: {},
  available: true,
  version: "v1",
  fields: {},
  explicitFields: [],
};
const preview = {
  profile: { id: "old", name: "Offline profile" },
  models: [model, { ...model, adapterId: "b", modelId: "model-b" }],
  candidates: [candidate, { ...candidate, providerId: "q" }],
  skippedDomains: ["appearance"],
};

async function openFile() {
  const file = new File(['{"file":true}'], "profile.json", {
    type: "application/json",
  });
  Object.defineProperty(file, "text", { value: async () => '{"file":true}' });
  fireEvent.change(screen.getByLabelText("Choose legacy JSON"), {
    target: { files: [file] },
  });
  await screen.findByText("Offline profile");
}
describe("CursorProfileImport", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.stubGlobal("fetch", effects.network);
    vi.spyOn(window, "open").mockImplementation(effects.launch);
    api.preview.mockResolvedValue(preview);
    api.save.mockResolvedValue({
      id: "draft-id",
      name: "Offline profile",
      selections: [],
    });
  });
  afterEach(() => {
    expect(effects.ipc).not.toHaveBeenCalled();
    expect(effects.network).not.toHaveBeenCalled();
    expect(effects.launch).not.toHaveBeenCalled();
    expect(effects.probe).not.toHaveBeenCalled();
    expect(effects.publish).not.toHaveBeenCalled();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  it("requires an explicit slot, and saves just the checked source model", async () => {
    render(<CursorProfileImport providers={{}} />);
    await openFile();
    expect(api.save).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Save draft" })).toBeDisabled();
    fireEvent.click(screen.getByRole("checkbox", { name: "Select model-a" }));
    const binding = screen.getByLabelText("Binding for model-a");
    expect(binding).toHaveValue("");
    expect(screen.getByRole("option", { name: /p\/primary/ })).toBeDefined();
    expect(screen.getByRole("option", { name: /q\/primary/ })).toBeEnabled();
    fireEvent.change(binding, { target: { value: "0" } });
    fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
    await waitFor(() => expect(api.save).toHaveBeenCalledOnce());
    expect(api.save.mock.calls[0][1]).toEqual([
      {
        adapterId: "a",
        providerId: "p",
        slotId: "primary",
        version: "v1",
        keepLocal: false,
      },
    ]);
  });
  it("canceling a preview makes no save request", async () => {
    render(<CursorProfileImport providers={{}} />);
    await openFile();
    fireEvent.click(screen.getByRole("button", { name: "Cancel import" }));
    expect(api.save).not.toHaveBeenCalled();
    expect(screen.queryByText("Offline profile")).toBeNull();
  });
  it("confirms the card's endpoint, shows model-specific edits and refreshes a stale binding", async () => {
    api.preview.mockResolvedValue({
      ...preview,
      models: [
        {
          ...model,
          fields: {
            modelID: "model-a",
            baseURL: "https://legacy.example.invalid",
            contextWindowTokens: 12000,
          },
        },
      ],
      candidates: [
        {
          ...candidate,
          fields: {
            modelID: "other",
            baseURL: "https://local.example.invalid",
          },
          modelWindows: { "model-a": 8192 },
        },
      ],
    });
    api.save.mockRejectedValueOnce(new Error("cursorProfileBindingStale"));
    render(<CursorProfileImport providers={{}} />);
    await openFile();
    fireEvent.click(screen.getByRole("checkbox", { name: "Select model-a" }));
    fireEvent.change(screen.getByLabelText("Binding for model-a"), {
      target: { value: "0" },
    });
    expect(screen.getByRole("button", { name: "Save draft" })).toBeDisabled();
    fireEvent.click(screen.getByText("Field comparison"));
    expect(screen.getByText("8192")).toBeVisible();
    expect(screen.getByText("Local edit retained")).toBeVisible();
    expect(screen.getAllByText("Conflict")).toHaveLength(2);
    fireEvent.click(
      screen.getByRole("checkbox", {
        name: "Keep this card’s address and protocol",
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
    await screen.findByRole("alert");
    expect(screen.getByRole("alert")).toHaveTextContent("The binding changed");
    fireEvent.click(screen.getByRole("button", { name: "Refresh preview" }));
    await screen.findByText("Offline profile");
    expect(api.preview).toHaveBeenCalledTimes(2);
    expect(
      screen.getByRole("checkbox", { name: "Select model-a" }),
    ).not.toBeChecked();
  });
  it("saves explicitly selected routing without binding duplicate or missing models", async () => {
    api.preview.mockResolvedValue({
      ...preview,
      models: [
        { ...model, bindingState: "ambiguous" },
        { ...model, modelId: "invalid", bindingState: "invalid" },
      ],
      candidates: [],
      routing: { mode: "local", policy: { strategy: "manual" } },
    });
    render(<CursorProfileImport providers={{}} />);
    await openFile();
    expect(
      screen.getByRole("checkbox", { name: "Select model-a" }),
    ).toBeDisabled();
    expect(
      screen.getByRole("checkbox", { name: "Select invalid" }),
    ).toBeDisabled();
    fireEvent.click(
      screen.getByRole("checkbox", { name: "Include routing settings" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
    await waitFor(() =>
      expect(api.save).toHaveBeenCalledWith('{"file":true}', [], true),
    );
  });
  it("keeps an oversized file out of IPC", async () => {
    render(<CursorProfileImport providers={{}} />);
    const file = new File(["x".repeat((1 << 20) + 1)], "oversized.json");
    fireEvent.change(screen.getByLabelText("Choose legacy JSON"), {
      target: { files: [file] },
    });
    expect(await screen.findByRole("alert")).toHaveTextContent("1 MiB");
    expect(api.preview).not.toHaveBeenCalled();
    expect(api.save).not.toHaveBeenCalled();
  });
});
