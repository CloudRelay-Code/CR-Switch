import { act, screen, waitFor } from "@testing-library/react";
import ReactDOM, { type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";

const ipc = vi.hoisted(() =>
  vi.fn(async (command: string): Promise<unknown> => {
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
const exitApp = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async (load) => ({
  ...(await load<typeof import("@tauri-apps/api/core")>()),
  invoke: ipc,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ message: showDialog }));
vi.mock("@tauri-apps/plugin-process", () => ({ exit: exitApp }));
vi.mock("@/App", () => ({
  default: ({ databaseWarning }: { databaseWarning?: { path: string } }) => (
    <div>
      normal app
      {databaseWarning && <span>{databaseWarning.path}</span>}
    </div>
  ),
}));
vi.mock("@/components/ui/sonner", () => ({ Toaster: () => null }));
vi.mock("@/lib/frontendLogger", () => ({
  installGlobalErrorHandlers: vi.fn(),
  reportFrontendError: vi.fn(),
}));

let root: Root | undefined;
afterEach(async () => {
  if (root) await act(async () => root!.unmount());
  root = undefined;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

async function renderStartup() {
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
}

it("boots the database recovery window before settings or the normal app", async () => {
  await renderStartup();
  expect(await screen.findByText("/sample/cc-switch.db")).toBeVisible();
  expect(showDialog).not.toHaveBeenCalled();
  expect(ipc.mock.calls.map(([c]) => c)).not.toContain("get_settings");
  expect(screen.queryByText("normal app")).toBeNull();
}, 15000);

it("renders the main app with an incompatible database warning", async () => {
  vi.resetModules();
  ipc.mockImplementation(async (command) => {
    if (command === "get_init_error") {
      return {
        kind: "database_warning",
        reason: "unsupported_schema",
        path: "/sample/old/cc-switch.db",
      };
    }
    return command === "get_settings" ? { language: "en" } : null;
  });
  await renderStartup();
  expect(await screen.findByText("normal app")).toBeVisible();
  expect(screen.getByText("/sample/old/cc-switch.db")).toBeVisible();
  expect(showDialog).not.toHaveBeenCalled();
  expect(exitApp).not.toHaveBeenCalled();
  expect(ipc.mock.calls.map(([command]) => command)).toContain("get_settings");
}, 15000);

it("keeps the existing config.json error dialog and exits before app initialization", async () => {
  vi.resetModules();
  ipc.mockImplementation(async (command) =>
    command === "get_init_error"
      ? { kind: null, path: "/sample/config.json", error: "Invalid JSON" }
      : null,
  );
  await import("@/main");
  await waitFor(() =>
    expect(showDialog).toHaveBeenCalledWith(
      expect.stringContaining("/sample/config.json"),
      expect.objectContaining({ kind: "error" }),
    ),
  );
  expect(exitApp).toHaveBeenCalledWith(1);
  expect(ipc.mock.calls.map(([command]) => command)).not.toContain(
    "get_settings",
  );
  expect(screen.queryByText("normal app")).toBeNull();
}, 15000);
