import {
  act,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
} from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { CodexActivationDialogs } from "@/components/providers/CodexActivationDialogs";
import { useCodexActivation } from "@/hooks/useCodexActivation";

vi.mock("@/components/providers/CodexReloadDialog", () => ({
  CodexReloadDialog: ({
    done,
    visible = true,
  }: {
    done: () => void;
    visible?: boolean;
  }) => (visible ? <button onClick={done}>reload</button> : null),
}));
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

it.each(["ok", "failed", "later"])(
  "waits for the history decision (%s) before reload",
  async (outcome) => {
    let release!: () => void;
    api.migrateCodexHistoryOnce.mockImplementationOnce(
      () =>
        new Promise((resolve, reject) => {
          release = () =>
            outcome === "ok"
              ? resolve({ files: 1, rows: 2 })
              : reject(new Error("busy"));
        }),
    );
    const finish = vi.fn();
    render(<CodexActivationDialogs request={7} finish={finish} />);
    await screen.findByText("settings.historyImport.title");
    expect(screen.queryByText("reload")).toBeNull();
    if (outcome === "later") {
      fireEvent.click(screen.getByText("cloudrelay.later"));
      expect(api.migrateCodexHistoryOnce).not.toHaveBeenCalled();
    } else {
      fireEvent.click(screen.getByText("settings.historyImport.action"));
      expect(screen.queryByText("reload")).toBeNull();
      expect(screen.getByText("cloudrelay.later")).toBeDisabled();
      await act(async () => release());
    }
    fireEvent.click(await screen.findByText("reload"));
    expect(screen.queryByText("settings.historyImport.title")).toBeNull();
    expect(finish.mock.calls).toEqual([[7]]);
  },
);
it.each([
  { role: "dialog", request: 0 },
  { role: "alertdialog", request: 7 },
])(
  "waits for a blocking $role and refreshes a displayed offer on resume",
  async ({ role, request }) => {
    api.previewCodexHistory
      .mockResolvedValueOnce(offer)
      .mockResolvedValueOnce({ ...offer, ticket: "fresh" });
    const view = render(<CodexActivationDialogs request={request} />);
    await screen.findByText("settings.historyImport.action");
    expect(localStorage.getItem("crs.history.asked.a")).toBe("1");
    view.rerender(<CodexActivationDialogs request={request} visible={false} />);
    const blocker = document.createElement("div");
    blocker.setAttribute("role", role);
    document.body.appendChild(blocker);
    try {
      view.rerender(<CodexActivationDialogs request={request} />);
      await act(async () => {});
      expect(screen.queryByText("settings.historyImport.action")).toBeNull();
      expect(screen.queryByText("reload")).toBeNull();
      expect(api.previewCodexHistory).toHaveBeenCalledOnce();
    } finally {
      await act(async () => blocker.remove());
    }
    const submit = await screen.findByText("settings.historyImport.action");
    expect(screen.queryByText("reload")).toBeNull();
    fireEvent.click(submit);
    fireEvent.click(submit);
    await act(async () => {});
    expect(api.migrateCodexHistoryOnce.mock.calls).toEqual([["fresh"]]);
    expect(api.previewCodexHistory).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole("dialog")).toBeNull();
    if (request) expect(screen.getByText("reload")).toBeVisible();
    else expect(screen.queryByText("reload")).toBeNull();
  },
);

it.each([
  { reason: "no candidates", next: null },
  { reason: "not automatic", next: { ...offer, automatic: false } },
  { reason: "directory changed", next: { ...offer, directoryKey: "b" } },
])(
  "skips a resumed offer with $reason and proceeds with the latest reload",
  async ({ next }) => {
    api.previewCodexHistory
      .mockResolvedValueOnce(offer)
      .mockResolvedValueOnce(next);
    const finish = vi.fn();
    const view = render(<CodexActivationDialogs request={6} finish={finish} />);
    await screen.findByText("settings.historyImport.action");
    view.rerender(
      <CodexActivationDialogs request={6} finish={finish} visible={false} />,
    );
    view.rerender(<CodexActivationDialogs request={7} finish={finish} />);
    await act(async () => {});
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(api.previewCodexHistory).toHaveBeenCalledTimes(2);
    expect(localStorage.getItem("crs.history.asked.b")).toBeNull();
    expect(api.migrateCodexHistoryOnce).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText("reload"));
    expect(finish.mock.calls).toEqual([[7]]);
  },
);

it("keeps an ongoing import alive over window visibility changes", async () => {
  let release!: () => void;
  api.migrateCodexHistoryOnce.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        release = () => resolve({ files: 1, rows: 2 });
      }),
  );
  const view = render(<CodexActivationDialogs request={1} />);
  fireEvent.click(await screen.findByText("settings.historyImport.action"));
  view.rerender(<CodexActivationDialogs request={2} visible={false} />);
  expect(screen.queryByRole("dialog")).toBeNull();
  view.rerender(<CodexActivationDialogs request={2} />);
  expect(
    await screen.findByText("settings.historyImport.action"),
  ).toBeDisabled();
  expect(api.previewCodexHistory).toHaveBeenCalledOnce();
  expect(screen.queryByText("reload")).toBeNull();
  await act(async () => release());
  expect(await screen.findByText("reload")).toBeVisible();
  expect(api.migrateCodexHistoryOnce).toHaveBeenCalledOnce();
});
it("waits for a free slot without rechecking a submitted import", async () => {
  let release!: () => void;
  api.migrateCodexHistoryOnce.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        release = () => resolve({ files: 1, rows: 2 });
      }),
  );
  const view = render(<CodexActivationDialogs request={5} />);
  fireEvent.click(await screen.findByText("settings.historyImport.action"));
  view.rerender(<CodexActivationDialogs request={5} visible={false} />);
  const blocker = document.createElement("div");
  blocker.setAttribute("role", "alertdialog");
  document.body.appendChild(blocker);
  try {
    view.rerender(<CodexActivationDialogs request={5} />);
    await act(async () => {});
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByText("reload")).toBeNull();
  } finally {
    await act(async () => blocker.remove());
  }
  expect(
    await screen.findByText("settings.historyImport.action"),
  ).toBeDisabled();
  await act(async () => release());
  expect(await screen.findByText("reload")).toBeVisible();
  expect(api.migrateCodexHistoryOnce).toHaveBeenCalledOnce();
  expect(api.previewCodexHistory).toHaveBeenCalledOnce();
});

it("does not let stale history replace the newer desktop request", async () => {
  let late!: () => void;
  api.previewCodexHistory
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          late = () => resolve(offer);
        }),
    )
    .mockRejectedValueOnce(new Error("busy"));
  const finish = vi.fn();
  const view = render(<CodexActivationDialogs request={4} finish={finish} />);
  view.rerender(<CodexActivationDialogs request={5} finish={finish} />);
  await screen.findByText("reload");
  await act(async () => late());
  expect(screen.queryByText("settings.historyImport.title")).toBeNull();
  expect(localStorage.getItem("crs.history.asked.a")).toBeNull();
  fireEvent.click(screen.getByText("reload"));
  expect(finish.mock.calls).toEqual([[5]]);
});
it("waits for a visible window even with history disabled", async () => {
  const view = render(
    <CodexActivationDialogs
      request={2}
      visible={false}
      historyEnabled={false}
    />,
  );
  await act(async () => {});
  expect(screen.queryByText("reload")).toBeNull();
  view.rerender(<CodexActivationDialogs request={2} historyEnabled={false} />);
  expect(await screen.findByText("reload")).toBeVisible();
  expect(api.previewCodexHistory).not.toHaveBeenCalled();
});
it("only accepts a success from this channel, directory and generation", () => {
  const { result, rerender } = renderHook(
    ({ active, dir }) => useCodexActivation(active, dir),
    { initialProps: { active: true, dir: "a" } },
  );
  const old = result.current.beginCodexChange();
  const latest = result.current.beginCodexChange();
  act(() => latest(true));
  const id = result.current.request;
  expect(id).toBeGreaterThan(0);
  act(() => old(false));
  expect(result.current.request).toBe(id);
  act(() => result.current.beginCodexChange()(true));
  act(() => result.current.finish(id));
  expect(result.current.request).toBeGreaterThan(id);
  act(() => result.current.beginCodexChange()(false));
  expect(result.current.request).toBe(0);
  const changed = result.current.beginCodexChange();
  rerender({ active: true, dir: "b" });
  act(() => changed(true));
  expect(result.current.request).toBe(0);
  const left = result.current.beginCodexChange();
  rerender({ active: false, dir: "b" });
  rerender({ active: true, dir: "b" });
  act(() => left(true));
  expect(result.current.request).toBe(0);
});

it.each(["visible", "historyEnabled"])(
  "checks for a new offer once when an idle window regains %s",
  async (prop) => {
    api.previewCodexHistory.mockResolvedValueOnce(null);
    const view = render(<CodexActivationDialogs />);
    await act(async () => {});
    expect(api.previewCodexHistory).toHaveBeenCalledOnce();
    view.rerender(<CodexActivationDialogs {...{ [prop]: false }} />);
    await act(async () => {});
    expect(api.previewCodexHistory).toHaveBeenCalledOnce();
    view.rerender(<CodexActivationDialogs />);
    fireEvent.click(await screen.findByText("cloudrelay.later"));
    view.rerender(<CodexActivationDialogs />);
    await act(async () => {});
    expect(api.previewCodexHistory).toHaveBeenCalledTimes(2);
    expect(api.migrateCodexHistoryOnce).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();
  },
);

it("drops a displayed offer without writing when history is disabled", async () => {
  const view = render(<CodexActivationDialogs request={3} />);
  await screen.findByText("settings.historyImport.action");
  view.rerender(<CodexActivationDialogs request={3} historyEnabled={false} />);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(await screen.findByText("reload")).toBeVisible();
  expect(api.previewCodexHistory).toHaveBeenCalledOnce();
  expect(api.migrateCodexHistoryOnce).not.toHaveBeenCalled();
});

it("finishes a confirmed import before a newer reload even if history turns off", async () => {
  let release!: () => void;
  api.migrateCodexHistoryOnce.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        release = () => resolve({ files: 1, rows: 2 });
      }),
  );
  const finish = vi.fn();
  const view = render(<CodexActivationDialogs request={1} finish={finish} />);
  fireEvent.click(await screen.findByText("settings.historyImport.action"));
  view.rerender(
    <CodexActivationDialogs
      request={2}
      finish={finish}
      historyEnabled={false}
    />,
  );
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByText("reload")).toBeNull();
  await act(async () => release());
  fireEvent.click(await screen.findByText("reload"));
  expect(api.previewCodexHistory).toHaveBeenCalledOnce();
  expect(api.migrateCodexHistoryOnce).toHaveBeenCalledOnce();
  expect(finish.mock.calls).toEqual([[2]]);
});

it("does not recheck a consumed request until the next activation", async () => {
  api.previewCodexHistory.mockResolvedValue(null);
  const view = render(<CodexActivationDialogs request={1} />);
  await screen.findByText("reload");
  view.rerender(<CodexActivationDialogs request={0} />);
  await act(async () => {});
  expect(api.previewCodexHistory).toHaveBeenCalledOnce();
  expect(screen.queryByText("reload")).toBeNull();
  view.rerender(<CodexActivationDialogs request={2} />);
  await screen.findByText("reload");
  expect(api.previewCodexHistory).toHaveBeenCalledTimes(2);
});

it("rejects delayed starts from a previous directory or an earlier visit", () => {
  const { result, rerender } = renderHook(
    ({ active, dir }) => useCodexActivation(active, dir),
    { initialProps: { active: true, dir: "a" } },
  );
  const oldStart = result.current.beginCodexChange;
  rerender({ active: true, dir: "b" });
  act(() => oldStart()(true));
  expect(result.current.request).toBe(0);
  const staleStart = result.current.beginCodexChange;
  rerender({ active: false, dir: "b" });
  rerender({ active: true, dir: "b" });
  act(() => staleStart()(true));
  expect(result.current.request).toBe(0);
});
