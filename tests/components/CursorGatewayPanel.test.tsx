import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CursorGatewayPanel } from "@/components/cursor/CursorGatewayPanel";
import type { Provider } from "@/types";

const api = vi.hoisted(() => ({
  list: vi.fn(),
  connect: vi.fn(),
  disconnect: vi.fn(),
  copyChat: vi.fn(),
  config: vi.fn(),
  prepare: vi.fn(),
  publish: vi.fn(),
  routePreview: vi.fn(),
  addBackup: vi.fn(),
  removeBackup: vi.fn(),
}));
const models = vi.hoisted(() => vi.fn());
const drafts = vi.hoisted(() => vi.fn());
vi.mock("@/lib/api/cursorGateway", () => ({ cursorGatewayApi: api }));
vi.mock("@/lib/api/cursorTools", () => ({ cursorToolsApi: { state: models } }));
vi.mock("@/lib/api/cursorProfiles", () => ({
  cursorProfilesApi: { list: drafts },
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ i18n: { language: "en" } }),
}));

const card: Provider = {
  id: "p",
  name: "North card",
  settingsConfig: {
    model: "alpha",
    credentialRef: "ref-must-stay-local",
    baseUrl: "https://north.example.test/v1",
    credentialSlots: [
      { id: "backup", label: "Team spare", reference: "ref-backup-private" },
    ],
  },
};
const one = {
  id: "g1",
  name: "Personal west",
  address: "https://west.gateway.test",
  hasChatToken: true,
};
const two = {
  id: "g2",
  name: "Personal east",
  address: "https://east.gateway.test",
  hasChatToken: false,
};
const oldRoute = {
  id: "old",
  model: "retired",
  upstreamModel: "retired-01",
  protocol: "messages",
  baseUrl: "https://old.example.test",
  enabled: true,
  slots: [{ id: "old-slot" }],
};
const route = {
  id: "p",
  model: "alpha",
  upstreamModel: "alpha",
  protocol: "chat_completions",
  baseUrl: card.settingsConfig.baseUrl,
  enabled: true,
  slots: [{ id: "backup" }],
};
const policy = {
  enabled: false,
  strategy: "manual",
  sessionAffinity: false,
  maxFailoverAttempts: 0,
  latencyWeight: 25,
  costWeight: 25,
  reliabilityWeight: 25,
  balanceWeight: 25,
};
const plan = {
  operationId: "op",
  address: one.address,
  expectedRevision: 4,
  routes: [route],
  previousRoutes: [oldRoute],
  policy,
};
function deferred<T>() {
  let done!: (value: T) => void;
  const promise = new Promise<T>((resolve) => {
    done = resolve;
  });
  return { promise, done };
}
function mount() {
  return render(<CursorGatewayPanel providers={{ p: card }} />);
}
async function chooseGateway(id = one.id) {
  await screen.findByRole("option", { name: one.name });
  fireEvent.change(screen.getByRole("combobox", { name: "Target gateway" }), {
    target: { value: id },
  });
  await screen.findByRole("checkbox", { name: "North card / alpha" });
}
async function selectBackup() {
  await chooseGateway();
  fireEvent.click(screen.getByRole("checkbox", { name: "North card / alpha" }));
  fireEvent.click(
    screen.getByRole("checkbox", { name: "North card / alpha / Team spare" }),
  );
}
const preview = () =>
  fireEvent.click(screen.getByRole("button", { name: "Review replacement" }));
const confirm = () =>
  screen.getByRole("button", { name: "Publish to this gateway" });

describe("CursorGatewayPanel", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    api.list.mockResolvedValue([one, two]);
    models.mockResolvedValue({
      version: "v1",
      models: [
        { id: "alpha", saved: true },
        { id: "beta", saved: true },
        { id: "disabled", saved: true, manualDisabled: true },
        { id: "catalog-only", saved: false },
      ],
    });
    drafts.mockResolvedValue([]);
    api.config.mockResolvedValue({ revision: 4, routes: [oldRoute], policy });
    api.prepare.mockResolvedValue(plan);
    api.publish.mockResolvedValue({ revision: 5 });
  });
  it("reviews the exact target, additions, removals and selected slots; a double click publishes once", async () => {
    mount();
    expect(api.prepare).not.toHaveBeenCalled();
    await selectBackup();
    expect(
      screen.queryByRole("checkbox", { name: "North card / disabled" }),
    ).toBeNull();
    expect(
      screen.queryByRole("checkbox", { name: "North card / catalog-only" }),
    ).toBeNull();
    preview();
    const review = await screen.findByRole("region", {
      name: "Replacement preview",
    });
    expect(within(review).getByText(one.address)).toBeVisible();
    expect(within(review).getByText("Team spare")).toBeVisible();
    expect(within(review).getByText("retired")).toBeVisible();
    expect(within(review).getByText("old-slot")).toBeVisible();
    expect(api.prepare).toHaveBeenCalledWith(
      one.id,
      [
        {
          providerId: "p",
          model: "alpha",
          publicModel: "alpha",
          slotIds: ["backup"],
        },
      ],
      policy,
      null,
    );
    expect(JSON.stringify(api.prepare.mock.calls)).not.toMatch(
      /ref-must|ref-backup/,
    );
    const delayed = deferred<{ revision: number }>();
    api.publish.mockReturnValue(delayed.promise);
    const button = confirm();
    fireEvent.click(button);
    fireEvent.click(button);
    expect(api.publish).toHaveBeenCalledTimes(1);
    expect(api.publish).toHaveBeenCalledWith(one.id, "op");
    await act(async () => delayed.done({ revision: 5 }));
    expect(
      screen.queryByRole("button", { name: "Publish to this gateway" }),
    ).toBeNull();
  });
  it("drops confirmations after edits, cancellation and target changes, including in-flight previews", async () => {
    mount();
    await selectBackup();
    preview();
    await screen.findByRole("button", { name: "Publish to this gateway" });
    fireEvent.change(
      screen.getByLabelText("Public model ID for North card / alpha"),
      { target: { value: "shared" } },
    );
    expect(
      screen.queryByRole("button", { name: "Publish to this gateway" }),
    ).toBeNull();
    preview();
    await screen.findByRole("button", { name: "Cancel preview" });
    fireEvent.click(screen.getByRole("button", { name: "Cancel preview" }));
    expect(
      screen.queryByRole("button", { name: "Publish to this gateway" }),
    ).toBeNull();
    const delayed = deferred<typeof plan>();
    api.prepare.mockReturnValueOnce(delayed.promise);
    preview();
    await chooseGateway(two.id);
    await act(async () => delayed.done(plan));
    expect(
      screen.queryByRole("button", { name: "Publish to this gateway" }),
    ).toBeNull();
    expect(api.publish).not.toHaveBeenCalled();
  });
  it("limits a stored draft to its exact model, public name and bound credential slots", async () => {
    drafts.mockResolvedValue([
      {
        id: "draft",
        name: "Imported profile",
        selections: [
          {
            adapterId: "a",
            providerId: "p",
            model: "historic",
            publicModel: "public-legacy",
            slotIds: ["backup"],
            bindingVersion: "pinned",
            fields: {},
          },
        ],
      },
    ]);
    mount();
    await chooseGateway();
    fireEvent.change(
      screen.getByRole("combobox", { name: "Selection source" }),
      { target: { value: "draft" } },
    );
    expect(
      screen.queryByRole("checkbox", { name: "North card / alpha" }),
    ).toBeNull();
    fireEvent.click(
      screen.getByRole("checkbox", { name: "North card / historic" }),
    );
    expect(
      screen.queryByRole("checkbox", {
        name: "North card / historic / Primary key",
      }),
    ).toBeNull();
    expect(
      screen.queryByLabelText("Public model ID for North card / historic"),
    ).toBeNull();
    fireEvent.click(
      screen.getByRole("checkbox", {
        name: "North card / historic / Team spare",
      }),
    );
    preview();
    await waitFor(() =>
      expect(api.prepare).toHaveBeenCalledWith(
        one.id,
        [
          {
            providerId: "p",
            model: "historic",
            publicModel: "public-legacy",
            slotIds: ["backup"],
          },
        ],
        policy,
        "draft",
      ),
    );
    api.publish.mockRejectedValueOnce(
      new Error("cursorGatewaySelectionChanged"),
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Publish to this gateway" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Review the current selection again",
    );
    expect(
      screen.queryByRole("button", { name: "Publish to this gateway" }),
    ).toBeNull();
  });
  it("supports a reviewed empty replacement and shows previous slots removed from retained routes", async () => {
    const previous = { ...route, slots: [{ id: "primary" }, { id: "backup" }] };
    api.prepare
      .mockResolvedValueOnce({
        ...plan,
        previousRoutes: [previous],
        routes: [route],
      })
      .mockResolvedValueOnce({ ...plan, routes: [] });
    mount();
    await selectBackup();
    preview();
    const review = await screen.findByRole("region", {
      name: "Replacement preview",
    });
    expect(within(review).getByText("Primary key")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Cancel preview" }));
    fireEvent.click(
      screen.getByRole("checkbox", { name: "North card / alpha" }),
    );
    expect(
      screen.getByRole("button", { name: "Review replacement" }),
    ).toBeDisabled();
    fireEvent.click(
      screen.getByRole("checkbox", { name: "Remove all published routes" }),
    );
    preview();
    expect(await screen.findByText("retired")).toBeVisible();
    expect(api.prepare).toHaveBeenLastCalledWith(one.id, [], policy, null);
  });
  it("previews the published route and includes routing edits in the replacement", async () => {
    api.routePreview.mockResolvedValue({
      decisionId: "dec",
      candidates: [
        {
          channelId: "provider-slot",
          eligible: false,
          score: 0,
          reasonCodes: ["cooldown"],
        },
      ],
    });
    mount();
    await selectBackup();
    fireEvent.click(
      screen.getByRole("button", { name: "Preview published route" }),
    );
    expect(await screen.findByText("provider-slot")).toBeVisible();
    expect(await screen.findByText("Cooling down")).toBeVisible();
    expect(api.routePreview).toHaveBeenCalledWith(one.id, "retired");
    fireEvent.click(
      screen.getByRole("checkbox", { name: "Enable routing policy" }),
    );
    fireEvent.change(screen.getByLabelText("Routing strategy"), {
      target: { value: "balanced" },
    });
    fireEvent.change(screen.getByLabelText("Latency weight"), {
      target: { value: "40" },
    });
    fireEvent.click(
      screen.getByRole("checkbox", { name: "North card / beta" }),
    );
    fireEvent.click(
      screen.getByRole("checkbox", { name: "North card / beta / Primary key" }),
    );
    preview();
    await waitFor(() =>
      expect(api.prepare).toHaveBeenCalledWith(
        one.id,
        [
          {
            providerId: "p",
            model: "alpha",
            publicModel: "alpha",
            slotIds: ["backup"],
          },
          {
            providerId: "p",
            model: "beta",
            publicModel: "beta",
            slotIds: ["primary"],
          },
        ],
        { ...policy, enabled: true, strategy: "balanced", latencyWeight: 40 },
        null,
      ),
    );
  });
  it("clears tokens when the target address changes, saves a separate chat token only on request and copies it through IPC", async () => {
    mount();
    await screen.findByRole("option", { name: one.name });
    fireEvent.click(screen.getByText("Connect a gateway"));
    fireEvent.change(screen.getByLabelText("HTTPS address"), {
      target: { value: one.address },
    });
    fireEvent.change(screen.getByLabelText("Admin token"), {
      target: { value: "test-admin-west" },
    });
    fireEvent.change(screen.getByLabelText("HTTPS address"), {
      target: { value: two.address },
    });
    expect(screen.getByLabelText("Admin token")).toHaveValue("");
    expect(screen.queryByLabelText("Chat token")).toBeNull();
    fireEvent.change(screen.getByLabelText("Admin token"), {
      target: { value: "test-admin-east" },
    });
    fireEvent.click(
      screen.getByRole("checkbox", { name: "Save a separate chat token" }),
    );
    fireEvent.change(screen.getByLabelText("Chat token"), {
      target: { value: "test-chat-east" },
    });
    api.connect.mockResolvedValue({ ...two, hasChatToken: true });
    fireEvent.click(screen.getByRole("button", { name: "Connect" }));
    await waitFor(() =>
      expect(api.connect).toHaveBeenCalledWith(
        two.address,
        "",
        "test-admin-east",
        "test-chat-east",
      ),
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Copy chat token" }),
    );
    await screen.findByText("Chat token copied");
    expect(api.copyChat).toHaveBeenCalledWith(two.id);
    expect(api.publish).not.toHaveBeenCalled();
  });
  it("ties each local backup key to one manual card, clears the input, and confirms removal of only that slot", async () => {
    const managed: Provider = {
      id: "m",
      name: "Managed",
      settingsConfig: { model: "m" },
      meta: { cloudrelay: { name: "Managed" } },
    };
    render(<CursorGatewayPanel providers={{ p: card, m: managed }} />);
    await screen.findByRole("option", { name: one.name });
    fireEvent.click(screen.getByText("Backup keys"));
    const cardChooser = screen.getByRole("combobox", { name: "Provider card" });
    expect(
      within(cardChooser).queryByRole("option", { name: "Managed" }),
    ).toBeNull();
    fireEvent.change(screen.getByLabelText("Slot name"), {
      target: { value: "Lab spare" },
    });
    fireEvent.change(screen.getByLabelText("Backup API key"), {
      target: { value: "test-only-backup-value" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save backup key" }));
    await screen.findByText("Saved");
    expect(api.addBackup).toHaveBeenCalledWith(
      "p",
      "Lab spare",
      "test-only-backup-value",
    );
    expect(screen.getByLabelText("Backup API key")).toHaveValue("");
    fireEvent.click(screen.getByRole("button", { name: "Remove Team spare" }));
    expect(api.removeBackup).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Remove Team spare" }));
    await screen.findByText("Removed");
    expect(api.removeBackup).toHaveBeenCalledWith("p", "backup");
    expect(api.publish).not.toHaveBeenCalled();
  });
  it("unlocks the new editor after an in-flight publication outlives its card data", async () => {
    const delayed = deferred<{ revision: number }>();
    api.publish.mockReturnValueOnce(delayed.promise);
    const view = mount();
    await selectBackup();
    preview();
    fireEvent.click(
      await screen.findByRole("button", { name: "Publish to this gateway" }),
    );
    view.rerender(
      <CursorGatewayPanel
        providers={{ p: { ...card, name: "Updated card" } }}
      />,
    );
    await screen.findByRole("checkbox", { name: "Updated card / alpha" });
    await act(async () => delayed.done({ revision: 5 }));
    expect(
      screen.getByRole("checkbox", { name: "Updated card / alpha" }),
    ).toBeEnabled();
    expect(
      screen.queryByRole("button", { name: "Publish to this gateway" }),
    ).toBeNull();
  });
  it("invalidates approval when the binding or model availability changes elsewhere", async () => {
    const view = mount();
    await selectBackup();
    preview();
    await screen.findByRole("button", { name: "Publish to this gateway" });
    view.rerender(
      <CursorGatewayPanel
        providers={{
          p: {
            ...card,
            settingsConfig: {
              ...card.settingsConfig,
              credentialRef: "new-reference",
            },
          },
        }}
      />,
    );
    expect(
      screen.queryByRole("button", { name: "Publish to this gateway" }),
    ).toBeNull();
    await screen.findByRole("checkbox", { name: "North card / alpha" });
    fireEvent.click(
      screen.getByRole("checkbox", { name: "North card / alpha" }),
    );
    fireEvent.click(
      screen.getByRole("checkbox", {
        name: "North card / alpha / Primary key",
      }),
    );
    preview();
    await screen.findByRole("button", { name: "Publish to this gateway" });
    act(() => window.dispatchEvent(new Event("cursor-model-tools-changed")));
    expect(
      screen.queryByRole("button", { name: "Publish to this gateway" }),
    ).toBeNull();
    await screen.findByRole("checkbox", { name: "North card / alpha" });
  });
});
