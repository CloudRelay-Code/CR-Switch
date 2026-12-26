import "../src-tauri/src/codex_desktop/renderer/panel.css";
import "../src-tauri/src/codex_desktop/renderer/panel.js";
import "../src-tauri/src/codex_desktop/renderer/weixin.js";
import "../src-tauri/src/codex_desktop/renderer/remote.js";
import type { MobilePageRequest } from "./lib/api/mobileControl";
import { initializeInputModality } from "./lib/inputModality";
import "./index.css";
import "./codex-mobile.css";

initializeInputModality();

const managerRoot = window.frameElement?.ownerDocument.documentElement;
if (managerRoot) {
  const root = document.documentElement;
  const syncAppearance = () => {
    root.classList.toggle("dark", managerRoot.classList.contains("dark"));
    root.classList.toggle(
      "theme-switching",
      managerRoot.classList.contains("theme-switching"),
    );
    root.dataset.density = managerRoot.dataset.density ?? "compact";
  };
  syncAppearance();
  const appearance = new MutationObserver(syncAppearance);
  appearance.observe(managerRoot, {
    attributeFilter: ["class", "data-density"],
  });
  window.addEventListener("pagehide", () => appearance.disconnect(), {
    once: true,
  });
}

type HostWindow = Window & {
  __crsConnectMobilePage(request: MobilePageRequest): void;
  __crsDesktopRequest: MobilePageRequest;
  __crsDesktopOpenPanel(page: string): Promise<void>;
  __crsDesktopClosePanel(): void;
};
const host = window as unknown as HostWindow;
host.__crsConnectMobilePage = (request) => {
  host.__crsDesktopRequest = request;
  void host.__crsDesktopOpenPanel("weixin");
};
window.addEventListener("pagehide", () => host.__crsDesktopClosePanel(), {
  once: true,
});
