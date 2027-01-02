import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { CodexReloadDialog } from "@/components/providers/CodexReloadDialog";
const mocks = vi.hoisted(() => ({
  local: vi.fn(),
  status: vi.fn(),
  apply: vi.fn(),
  error: vi.fn(),
  warning: vi.fn(),
}));
vi.mock("@/lib/api/desktopApps", () => ({
  desktopAppsApi: { getStatus: mocks.local },
}));
vi.mock("@/lib/api/codexDesktop", () => ({
  codexDesktopApi: { getStatus: mocks.status, apply: mocks.apply },
}));
vi.mock("@/lib/toast", () => ({
  toast: { error: mocks.error, warning: mocks.warning },
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (s: string) => s }),
}));
const installed = {
  supported: true,
  localError: null,
  operation: null,
  recoveryPending: false,
  installations: [{ id: "desktop" }],
};
const running = {
  installationId: "desktop",
  running: "running",
  instance: "first",
  message: null,
};
const show = () => {
  const done = vi.fn(),
    openApps = vi.fn();
  const client = new QueryClient();
  const dialog = (visible: boolean) => (
    <QueryClientProvider client={client}>
      <CodexReloadDialog done={done} openApps={openApps} visible={visible} />
    </QueryClientProvider>
  );
  const view = render(dialog(true));
  const setVisible = (visible: boolean) => view.rerender(dialog(visible));
  return { ...view, done, openApps, setVisible };
};
beforeEach(() => {
  vi.resetAllMocks();
  mocks.local.mockResolvedValue(installed);
  mocks.status.mockResolvedValue(running);
  mocks.apply.mockResolvedValue({ phase: "connected" });
});
it.each([true, false])(
  "asks before the only desktop action, running=%s",
  async (active) => {
    if (!active)
      mocks.status.mockResolvedValue({
        ...running,
        running: "notRunning",
        instance: null,
      });
    const { done } = show();
    const button = await screen.findByText(
      active ? "appsPage.desktop.restart" : "appsPage.desktop.start",
    );
    expect(
      screen.queryByText(
        active ? "appsPage.desktop.start" : "appsPage.desktop.restart",
      ),
    ).toBeNull();
    expect(
      screen.getByRole("dialog").textContent?.includes("restartHint"),
    ).toBe(active);
    expect(mocks.local.mock.calls).toEqual([["chatgpt-desktop", false, true]]);
    expect(mocks.apply).not.toHaveBeenCalled();
    fireEvent.click(button);
    fireEvent.click(button);
    await waitFor(() => expect(done).toHaveBeenCalledTimes(1));
    expect(mocks.apply.mock.calls).toEqual([
      ["desktop", active ? "first" : null],
    ]);
    expect(mocks.status).toHaveBeenCalledTimes(2);
  },
);
it.each(["later", "escape"])("allows %s without launching", async (choice) => {
  const { done } = show();
  const cancel = await screen.findByText("cloudrelay.later");
  if (choice === "later") fireEvent.click(cancel);
  else fireEvent.keyDown(document, { key: "Escape", code: "Escape" });
  await waitFor(() => expect(done).toHaveBeenCalledOnce());
  expect(mocks.apply).not.toHaveBeenCalled();
});
it.each([
  { supported: false },
  { localError: "manifest" },
  { recoveryPending: true },
  { operation: { phase: "installing" } },
  { installations: [] },
  { installations: [{ id: "a" }, { id: "b" }] },
])("never guesses an installation for %o", async (overrides) => {
  mocks.local.mockResolvedValueOnce({ ...installed, ...overrides });
  const { done, openApps } = show();
  fireEvent.click(await screen.findByText("appsPage.desktop.reload.apps"));
  expect(openApps).toHaveBeenCalledOnce();
  expect(done).toHaveBeenCalledOnce();
  expect(mocks.status).not.toHaveBeenCalled();
  expect(mocks.apply).not.toHaveBeenCalled();
});
it.each([
  { running: "unknown" },
  { instance: null },
  { running: "notRunning" },
  { installationId: "changed" },
])("refuses ambiguous observations %o", async (change) => {
  mocks.status.mockResolvedValueOnce({ ...running, ...change });
  show();
  expect(await screen.findByText("appsPage.desktop.reload.apps")).toBeVisible();
  expect(mocks.apply).not.toHaveBeenCalled();
});
it("reports a failed desktop action without retrying", async () => {
  mocks.apply.mockRejectedValueOnce(new Error("changed"));
  const { done } = show();
  fireEvent.click(await screen.findByText("appsPage.desktop.restart"));
  await waitFor(() => expect(done).toHaveBeenCalledOnce());
  expect(mocks.error).toHaveBeenCalledWith(
    "appsPage.desktop.reload.failed",
    expect.objectContaining({ description: "changed" }),
  );
  expect(mocks.apply).toHaveBeenCalledOnce();
});
it("reports the visible window on handshake failure", async () => {
  mocks.apply.mockResolvedValueOnce({
    phase: "needsRestart",
    message: "timeout",
  });
  const { done } = show();
  fireEvent.click(await screen.findByText("appsPage.desktop.restart"));
  await waitFor(() => expect(done).toHaveBeenCalledOnce());
  expect(mocks.warning).toHaveBeenCalledWith(
    "appsPage.desktop.connection.needsRestart",
    expect.objectContaining({ description: "timeout" }),
  );
  expect(mocks.apply).toHaveBeenCalledOnce();
});
it("waits for an existing dialog before probing the installation", async () => {
  const other = document.createElement("div");
  other.setAttribute("role", "alertdialog");
  document.body.appendChild(other);
  try {
    show();
    await act(async () => {});
    expect(mocks.local).not.toHaveBeenCalled();
    expect(screen.queryByText("appsPage.desktop.restart")).toBeNull();
  } finally {
    await act(async () => other.remove());
  }
  expect(await screen.findByText("appsPage.desktop.restart")).toBeVisible();
});
it.each(["hidden", "alertdialog"])(
  "discards the old instance when %s interrupts discovery",
  async (blocker) => {
    const visibility = vi.spyOn(document, "visibilityState", "get");
    const dialog = document.createElement("div");
    dialog.setAttribute("role", "alertdialog");
    mocks.status
      .mockImplementationOnce(async () => {
        if (blocker === "hidden") visibility.mockReturnValue("hidden");
        else document.body.appendChild(dialog);
        return running;
      })
      .mockResolvedValueOnce({
        ...running,
        running: "notRunning",
        instance: null,
      });
    const { done } = show();
    try {
      await act(async () => {});
      expect(mocks.status).toHaveBeenCalledOnce();
      expect(screen.queryByRole("dialog")).toBeNull();
    } finally {
      await act(async () => {
        visibility.mockRestore();
        dialog.remove();
        document.dispatchEvent(new Event("visibilitychange"));
      });
    }
    expect(mocks.local).toHaveBeenCalledTimes(2);
    expect(screen.queryByText("appsPage.desktop.restart")).toBeNull();
    expect(mocks.apply).not.toHaveBeenCalled();
    fireEvent.click(await screen.findByText("appsPage.desktop.start"));
    await waitFor(() => expect(done).toHaveBeenCalledOnce());
    expect(mocks.apply.mock.calls).toEqual([["desktop", null]]);
  },
);
it("does not query the instance after a cancelled installation lookup", async () => {
  let resolve!: (value: typeof installed) => void;
  mocks.local.mockImplementationOnce(() => new Promise((r) => (resolve = r)));
  const { unmount, done } = show();
  await waitFor(() => expect(mocks.local).toHaveBeenCalledOnce());
  unmount();
  await act(async () => resolve(installed));
  expect(mocks.status).not.toHaveBeenCalled();
  expect(done).not.toHaveBeenCalled();
});

it("refreshes unconfirmed status after hiding and preserves a pending action", async () => {
  const { setVisible, done } = show();
  await screen.findByText("appsPage.desktop.restart");
  setVisible(false);
  expect(screen.queryByRole("dialog")).toBeNull();
  mocks.status.mockResolvedValueOnce({
    ...running,
    running: "notRunning",
    instance: null,
  });
  let release!: () => void;
  mocks.apply.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        release = () => resolve({ phase: "idle" });
      }),
  );
  setVisible(true);
  fireEvent.click(await screen.findByText("appsPage.desktop.start"));
  await waitFor(() => expect(mocks.apply).toHaveBeenCalledOnce());
  setVisible(false);
  expect(screen.queryByRole("dialog")).toBeNull();
  setVisible(true);
  expect(await screen.findByText("appsPage.desktop.start")).toBeDisabled();
  expect(mocks.local).toHaveBeenCalledTimes(2);
  expect(done).not.toHaveBeenCalled();
  await act(async () => release());
  await waitFor(() => expect(done).toHaveBeenCalledOnce());
  expect(mocks.apply.mock.calls).toEqual([["desktop", null]]);
});
