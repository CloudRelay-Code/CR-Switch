import { act, screen, waitFor } from "@testing-library/react";
import ReactDOM, { type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";

const listeners = vi.hoisted(() =>
  vi.fn(async (_event: string, _callback: unknown) => () => {}),
);
const info = vi.hoisted(() => vi.fn());
const ipc = vi.hoisted(() =>
  vi.fn(async (command: string) => {
    switch (command) {
      case "get_settings":
        return { language: "en" };
      case "get_app_update_status":
        return { canInstall: true, version: "9.9.9" };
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
vi.mock("@/lib/toast", () => ({ toast: { info } }));
vi.mock("@/App", async () => {
  const { useAppUpdateNotifications } = await import("@/lib/query/appUpdate");
  return {
    default: function App() {
      useAppUpdateNotifications(() => {});
      return <div>CR-Switch startup</div>;
    },
  };
});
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
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("boots and shows the version found by the native background check", async () => {
  vi.stubGlobal("matchMedia", (media: string) => ({
    media,
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    addListener: vi.fn(),
    removeListener: vi.fn(),
  }));
  vi.stubEnv("DEV", false);
  const actualCreateRoot = ReactDOM.createRoot.bind(ReactDOM);
  vi.spyOn(ReactDOM, "createRoot").mockImplementation((...args) => {
    root = actualCreateRoot(...args);
    return root;
  });
  document.body.innerHTML = '<div id="root"></div>';
  await act(async () => {
    await import("@/main");
  });
  expect(await screen.findByText("CR-Switch startup")).toBeVisible();
  await waitFor(() =>
    expect(info).toHaveBeenCalledWith(
      expect.any(String),
      expect.objectContaining({ id: "app-update" }),
    ),
  );
  const commands = ipc.mock.calls.map(([cmd]) => cmd);
  expect(commands).toContain("get_settings");
  expect(commands).toContain("get_app_update_status");
  expect(commands).not.toContain("install_app_update");
  expect(listeners.mock.calls.map(([event]) => event)).toContain(
    "app-update-status",
  );
}, 15000);
