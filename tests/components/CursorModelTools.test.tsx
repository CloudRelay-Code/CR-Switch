import i18next from "i18next";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { Provider } from "@/types";
import { CursorModelTools } from "@/components/cursor/CursorModelTools";
import { cursorToolsApi } from "@/lib/api/cursorTools";

vi.mock("@/lib/api/cursorTools", () => ({
  cursorToolsApi: {
    state: vi.fn(),
    catalog: vi.fn(),
    probe: vi.fn(),
    cancel: vi.fn(),
    setEnabled: vi.fn(),
    setAutoDisable: vi.fn(),
    saveModel: vi.fn(),
  },
}));
const providers: Record<string, Provider> = {
  card: {
    id: "card",
    name: "Fixture provider",
    settingsConfig: { model: "a" },
  },
};
const models = ["a", "b"].map((id) => ({
  id,
  configuredWindow: 0,
  effectiveWindow: 0,
  source: "unknown" as const,
  manualDisabled: false,
  autoDisabled: false,
  stale: false,
}));
const initial = { version: "v1", autoDisable: false, models };
const result = (id: string, ok: boolean) => ({
  id,
  ok,
  status: ok ? 200 : 403,
  testedAt: "2026-12-07T00:00:00Z",
  version: "v1",
  totalDurationMS: 50,
});
const api = vi.mocked(cursorToolsApi);
beforeEach(async () => {
  await i18next.changeLanguage("en");
  vi.resetAllMocks();
  api.state.mockResolvedValue(initial);
  api.catalog.mockResolvedValue(initial);
  api.cancel.mockResolvedValue(undefined);
});
it("sends selected models in one batch and ignores a failure that arrives after refresh", async () => {
  let resolve!: (value: typeof initial) => void;
  api.probe.mockImplementation(
    () =>
      new Promise((done) => {
        resolve = done;
      }),
  );
  render(<CursorModelTools providers={providers} />);
  await screen.findByRole("row", { name: /\ba\b/ });
  for (const id of ["a", "b"])
    fireEvent.click(
      within(
        screen.getByRole("row", { name: new RegExp("\\b" + id + "\\b") }),
      ).getByRole("checkbox"),
    );
  fireEvent.click(screen.getByRole("button", { name: "Test selected" }));
  await waitFor(() =>
    expect(api.probe).toHaveBeenCalledWith("card", "v1", expect.any(String), [
      "a",
      "b",
    ]),
  );
  fireEvent.click(screen.getByRole("button", { name: "Refresh catalog" }));
  await waitFor(() => expect(api.cancel).toHaveBeenCalled());
  await act(async () =>
    resolve({
      ...initial,
      models: models.map((m) => ({
        ...m,
        autoDisabled: true,
        last: result(m.id, false),
      })),
    }),
  );
  expect(screen.queryByText("Automatically disabled")).toBeNull();
  expect(
    screen.getByRole("checkbox", {
      name: "Disable models after a failed test",
    }),
  ).not.toBeChecked();
});
it("allows retesting an automatically disabled model and explicitly enabling it", async () => {
  api.state.mockResolvedValue({
    ...initial,
    autoDisable: true,
    models: [{ ...models[0], autoDisabled: true, last: result("a", false) }],
  });
  api.probe.mockResolvedValue({
    ...initial,
    autoDisable: true,
    models: [{ ...models[0], last: result("a", true) }],
  });
  api.setEnabled.mockResolvedValue(initial);
  render(<CursorModelTools providers={providers} />);
  const row = await screen.findByRole("row", {
    name: /Automatically disabled/,
  });
  fireEvent.click(within(row).getByRole("button", { name: "Enable" }));
  await waitFor(() =>
    expect(api.setEnabled).toHaveBeenCalledWith("card", "v1", "a", true),
  );
  fireEvent.click(
    within(screen.getByRole("row", { name: /\ba\b/ })).getByRole("button", {
      name: "Test",
    }),
  );
  await screen.findByText("Provider test passed");
});

it("enables the policy from its default and shows a failure then a successful retest", async () => {
  const enabled = { ...initial, autoDisable: true };
  api.setAutoDisable.mockResolvedValue(enabled);
  api.probe
    .mockResolvedValueOnce({
      ...enabled,
      models: [{ ...models[0], autoDisabled: true, last: result("a", false) }],
    })
    .mockResolvedValueOnce({
      ...enabled,
      models: [{ ...models[0], last: result("a", true) }],
    });
  render(<CursorModelTools providers={providers} />);
  const policy = await screen.findByRole("checkbox", {
    name: "Disable models after a failed test",
  });
  expect(policy).not.toBeChecked();
  fireEvent.click(policy);
  await waitFor(() =>
    expect(api.setAutoDisable).toHaveBeenCalledWith("card", true),
  );
  expect(policy).toBeChecked();
  const row = screen.getByRole("row", { name: /\ba\b/ });
  fireEvent.click(within(row).getByRole("button", { name: "Test" }));
  expect(await screen.findByText("Automatically disabled")).toBeVisible();
  fireEvent.click(within(row).getByRole("button", { name: "Test" }));
  expect(await screen.findByText("Provider test passed")).toBeVisible();
  expect(screen.queryByText("Automatically disabled")).toBeNull();
});

it("shows configured context, input-only limits and ambiguous catalog aliases", async () => {
  const known = {
    ...models[0],
    configuredWindow: 32000,
    effectiveWindow: 32000,
    knownWindow: 64000,
    maxInputTokens: 64000,
    maxOutputTokens: 8192,
    source: "provider",
    saved: true,
  };
  api.state.mockResolvedValue({ ...initial, models: [known] });
  api.catalog.mockResolvedValue({
    ...initial,
    models: [known, { ...models[1], source: "ambiguous", saved: false }],
  });
  render(<CursorModelTools providers={providers} />);
  let row = await screen.findByRole("row", { name: /\ba\b/ });
  expect(within(row).getByText("Effective · 32,000")).toBeVisible();
  expect(within(row).getByText("Input limit · 64,000")).toBeVisible();
  expect(within(row).queryByText(/Reported total/)).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Refresh catalog" }));
  row = await screen.findByRole("row", { name: /Ambiguous alias/ });
  expect(within(row).getByText("Effective · Unknown")).toBeVisible();
});

it("sends a new model and smaller configured window to the selected card only", async () => {
  api.saveModel.mockResolvedValue({ ...initial, version: "v2" });
  render(<CursorModelTools providers={providers} />);
  const id = await screen.findByRole("textbox", { name: "Model ID" });
  fireEvent.change(id, { target: { value: "namespace/m" } });
  fireEvent.change(
    screen.getByRole("spinbutton", { name: "Configured window (tokens)" }),
    { target: { value: "32000" } },
  );
  fireEvent.click(screen.getByRole("button", { name: "Save model" }));
  await waitFor(() =>
    expect(api.saveModel).toHaveBeenCalledWith(
      "card",
      "v1",
      "namespace/m",
      32000,
    ),
  );
});

it("cancels a catalog lookup and discards its late result", async () => {
  let old!: (state: typeof initial) => void;
  api.catalog.mockImplementation(
    () =>
      new Promise((resolve) => {
        old = resolve;
      }),
  );
  render(<CursorModelTools providers={providers} />);
  await screen.findByRole("row", { name: /\ba\b/ });
  fireEvent.click(screen.getByRole("button", { name: "Refresh catalog" }));
  await waitFor(() => expect(api.catalog).toHaveBeenCalledTimes(1));
  const batch = api.catalog.mock.calls[0][3];
  fireEvent.click(screen.getByRole("button", { name: "Cancel refresh" }));
  await waitFor(() => expect(api.cancel).toHaveBeenCalledWith("card", batch));
  await act(async () =>
    old({ ...initial, models: [{ ...models[0], id: "late-model" }] }),
  );
  expect(screen.queryByText("late-model")).toBeNull();
  expect(screen.getByText("a")).toBeVisible();
});
