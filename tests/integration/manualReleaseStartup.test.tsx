import { act, screen } from "@testing-library/react";
import ReactDOM, { type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";

const listeners = vi.hoisted(() =>
  vi.fn(async (_event: string, _callback: unknown) => () => {}),
);
const ipc = vi.hoisted(() =>
  vi.fn(async (command: string) => {
    switch (command) {
      case "get_settings":
        return { language: "en", autoUpdateEnabled: true };
      case "get_auto_update_status":
        return { supported: true, enabled: true, ready: { version: "9.9.9" } };
      default:
        return null;
    }
  }),
);
vi.mock("@tauri-apps/api/core", async (orig) => ({
  ...(await orig<typeof import("@tauri-apps/api/core")>()),
  invoke: ipc,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: listeners }));
vi.mock("@/App", () => ({ default: () => <div>CR-Switch startup</div> }));
vi.mock("@/components/ui/sonner", () => ({ Toaster: () => null }));
vi.mock("@/lib/modelsDevAutoSync", () => ({
  MODELS_DEV_SYNC_CONFIG_QUERY_KEY: ["models-dev-sync"],
  syncModelsDevPricingOnStartup: vi.fn(async () => ({ skipped: true })),
}));
vi.mock("@/lib/frontendLogger", () => ({
  installGlobalErrorHandlers: vi.fn(),
  reportFrontendError: vi.fn(),
}));

let root: Root | undefined;
afterEach(async () => {
  if (root) await act(async () => root!.unmount());
  root = undefined;
  vi.useRealTimers();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("boots with a legacy enabled setting without querying or subscribing to app updates", async () => {
  vi.stubGlobal("matchMedia", (media: string) => ({
    media,
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    addListener: vi.fn(),
    removeListener: vi.fn(),
  }));
  vi.stubEnv("DEV", false);
  vi.useFakeTimers();
  const actualCreateRoot = ReactDOM.createRoot.bind(ReactDOM);
  vi.spyOn(ReactDOM, "createRoot").mockImplementation((...args) => {
    root = actualCreateRoot(...args);
    return root;
  });
  document.body.innerHTML = '<div id="root"></div>';
  await act(async () => {
    await import("@/main");
  });
  await act(async () => {
    await vi.advanceTimersByTimeAsync(6 * 60 * 60 * 1000 + 1000);
  });
  expect(screen.getByText("CR-Switch startup")).toBeVisible();
  const commands = ipc.mock.calls.map(([cmd]) => cmd);
  expect(commands).toContain("get_settings");
  expect(commands.filter((name) => /update|open_external/.test(name))).toEqual(
    [],
  );
  expect(listeners.mock.calls.map(([event]) => event)).not.toContain(
    "app-update-ready",
  );
});
