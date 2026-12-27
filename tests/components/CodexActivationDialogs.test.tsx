import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { CodexActivationDialogs } from "@/components/providers/CodexActivationDialogs";

const api = vi.hoisted(() => ({
  previewCodexHistory: vi.fn(),
  migrateCodexHistoryOnce: vi.fn(),
}));
vi.mock("@/lib/api", () => ({ settingsApi: api }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (s: string) => s }),
}));
const offer = { directoryKey: "a", ticket: "one", count: 2, automatic: true };
beforeEach(() => {
  localStorage.clear();
  api.previewCodexHistory.mockReset().mockResolvedValue(offer);
  api.migrateCodexHistoryOnce
    .mockReset()
    .mockResolvedValue({ files: 1, rows: 2 });
});
it("asks once per directory and treats Later as no write", async () => {
  const first = render(<CodexActivationDialogs />);
  fireEvent.click(await screen.findByText("cloudrelay.later"));
  first.unmount();
  const next = render(<CodexActivationDialogs />);
  await act(async () => {});
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(api.migrateCodexHistoryOnce).not.toHaveBeenCalled();
  next.unmount();
  api.previewCodexHistory.mockResolvedValue({
    ...offer,
    directoryKey: "b",
    ticket: "two",
  });
  render(<CodexActivationDialogs />);
  fireEvent.click(await screen.findByText("settings.historyImport.action"));
  await waitFor(() =>
    expect(api.migrateCodexHistoryOnce.mock.calls).toEqual([["two"]]),
  );
});
it("does not consume the offer behind a mode dialog", async () => {
  const blocking = document.createElement("div");
  blocking.setAttribute("role", "dialog");
  blocking.dataset.state = "open";
  document.body.appendChild(blocking);
  try {
    render(<CodexActivationDialogs />);
    await act(async () => {});
    expect(api.previewCodexHistory).not.toHaveBeenCalled();
    expect(screen.queryByText("settings.historyImport.title")).toBeNull();
    expect(localStorage.getItem("crs.history.asked.a")).toBeNull();
  } finally {
    await act(async () => blocking.remove());
  }
  expect(await screen.findByText("settings.historyImport.title")).toBeVisible();
});
it.each(["hidden", "alertdialog"])(
  "only submits a fresh ticket when %s interrupts a preview",
  async (blocker) => {
    const visibility = vi.spyOn(document, "visibilityState", "get");
    const dialog = document.createElement("div");
    dialog.setAttribute("role", "alertdialog");
    api.previewCodexHistory
      .mockImplementationOnce(async () => {
        if (blocker === "hidden") visibility.mockReturnValue("hidden");
        else document.body.appendChild(dialog);
        return { ...offer, ticket: "stale" };
      })
      .mockResolvedValueOnce({ ...offer, ticket: "fresh" });
    try {
      render(<CodexActivationDialogs />);
      await act(async () => {});
      expect(api.previewCodexHistory).toHaveBeenCalledOnce();
      expect(screen.queryByText("settings.historyImport.title")).toBeNull();
      expect(localStorage.getItem("crs.history.asked.a")).toBeNull();
    } finally {
      await act(async () => {
        visibility.mockRestore();
        dialog.remove();
        document.dispatchEvent(new Event("visibilitychange"));
      });
    }
    fireEvent.click(await screen.findByText("settings.historyImport.action"));
    await waitFor(() =>
      expect(api.migrateCodexHistoryOnce.mock.calls).toEqual([["fresh"]]),
    );
  },
);
it("does not mark empty, unavailable or previously decided history", async () => {
  api.previewCodexHistory
    .mockResolvedValueOnce(null)
    .mockRejectedValueOnce(new Error("busy"))
    .mockResolvedValueOnce({ ...offer, automatic: false });
  for (let i = 0; i < 3; i++) {
    const view = render(<CodexActivationDialogs />);
    await act(async () => {});
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(localStorage.getItem("crs.history.asked.a")).toBeNull();
    view.unmount();
  }
});
