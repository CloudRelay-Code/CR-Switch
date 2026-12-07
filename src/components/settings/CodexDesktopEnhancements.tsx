import { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { renderEnhancements } from "../../../src-tauri/src/codex_desktop/renderer/enhancements/page";

export function CodexDesktopEnhancements() {
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!host.current) return;
    const panel = renderEnhancements(
      host.current,
      (payload) =>
        invoke("codex_desktop_request", { route: "/enhancements", payload }),
      { deviceSettings: false },
    );
    const unlisten = listen(
      "codex-desktop-enhancements-changed",
      () => void panel.refresh(),
    ).catch(() => undefined);
    return () => {
      panel.dispose();
      void unlisten.then((dispose) => dispose?.());
    };
  }, []);
  return <div ref={host} />;
}
