import { invoke } from "@tauri-apps/api/core";

export interface WeixinAdvanced {
  hasToken: boolean;
  weixinConnectAccountId: string;
  weixinConnectBaseUrl: string;
  weixinConnectRouteTag: string;
  weixinConnectCodexPath: string;
}
type Patch = Partial<
  Omit<WeixinAdvanced, "hasToken"> & { weixinConnectToken: string }
>;

export async function weixinAdvanced(
  settings?: Patch,
): Promise<WeixinAdvanced> {
  const action = settings ? "saveAdvanced" : "advancedState";
  const result = await invoke<{
    status: string;
    message?: string;
    advanced: WeixinAdvanced;
  }>("codex_desktop_request", {
    route: "/weixin-connect",
    payload: settings ? { action, settings } : { action },
  });
  if (result.status !== "ok")
    throw new Error(result.message || "微信连接设置不可用");
  return result.advanced;
}

export type MobilePageRequest = (
  route: string,
  payload: Record<string, unknown>,
) => Promise<unknown>;

/** The packaged child document uses its owning WebView's Tauri IPC. */
export function connectMobilePage(frame: HTMLIFrameElement) {
  const child = frame.contentWindow as
    | (Window & {
        __crsConnectMobilePage?: (request: MobilePageRequest) => void;
      })
    | null;
  const expected = new URL("./codex-mobile.html", window.location.href).href;
  const packaged = () => {
    try {
      return (
        frame.isConnected &&
        child !== null &&
        frame.contentWindow === child &&
        child.location.href === expected
      );
    } catch {
      return false;
    }
  };
  if (!packaged()) return;
  child?.__crsConnectMobilePage?.(async (route, payload) => {
    if (!packaged()) throw new Error("连接页面已关闭");
    return invoke("codex_desktop_request", {
      route: "/mobile/page",
      payload: { route, args: payload },
    });
  });
}
