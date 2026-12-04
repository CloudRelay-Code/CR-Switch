import { act, screen } from "@testing-library/react";
import ReactDOM, { type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";

const ipc = vi.hoisted(() =>
  vi.fn(async (command: string) => {
    if (command === "get_init_error") {
      return {
        kind: "database_recovery",
        reason: "database_busy",
        path: "/sample/cc-switch.db",
      };
    }
    return null;
  }),
);
const showDialog = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async (load) => ({
  ...(await load<typeof import("@tauri-apps/api/core")>()),
  invoke: ipc,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ message: showDialog }));
vi.mock("@tauri-apps/plugin-process", () => ({ exit: vi.fn() }));
vi.mock("@/App", () => ({ default: () => <div>normal app</div> }));
vi.mock("@/components/ui/sonner", () => ({ Toaster: () => null }));
vi.mock("@/lib/frontendLogger", () => ({
  installGlobalErrorHandlers: vi.fn(),
  reportFrontendError: vi.fn(),
}));

let root: Root | undefined;
afterEach(async () => {
  if (root) await act(async () => root!.unmount());
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("boots the database recovery window before settings or the normal app", async () => {
  vi.stubGlobal("matchMedia", (media: string) => ({
    media,
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    addListener: vi.fn(),
    removeListener: vi.fn(),
  }));
  document.body.innerHTML = '<div id="root"></div>';
  const createRoot = ReactDOM.createRoot.bind(ReactDOM);
  vi.spyOn(ReactDOM, "createRoot").mockImplementation(
    (...args) => (root = createRoot(...args)),
  );
  await act(async () => {
    await import("@/main");
  });
  expect(await screen.findByText("/sample/cc-switch.db")).toBeVisible();
  expect(showDialog).not.toHaveBeenCalled();
  expect(ipc.mock.calls.map(([c]) => c)).not.toContain("get_settings");
  expect(screen.queryByText("normal app")).toBeNull();
}, 15000);
