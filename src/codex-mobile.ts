import "../src-tauri/src/codex_desktop/renderer/panel.css";
import "../src-tauri/src/codex_desktop/renderer/panel.js";
import "../src-tauri/src/codex_desktop/renderer/weixin.js";
import "../src-tauri/src/codex_desktop/renderer/remote.js";
import type { MobilePageRequest } from "./lib/api/mobileControl";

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
