function createChineseLocaleController() {
  const locale = "zh-CN", storageKey = "crs.forceChineseLocale.managed.v1";
  let mode, disposed = false, layer, restoreMenu, ready = false;
  let pending = Promise.resolve(), timer, cancelDelay;

  function readManaged() {
    try {
      const entry = JSON.parse(window.localStorage.getItem(storageKey) || "null");
      if (entry?.appliedLocale === locale &&
          (entry.previousValue === null || typeof entry.previousValue === "string")) return entry;
    } catch { /* Unknown or inaccessible data is not a restore point. */ }
    return null;
  }

  function clearPresentation() {
    cancelDelay?.();
    window.clearTimeout(timer);
    layer?.dispose();
    layer = undefined;
    try { restoreMenu?.(); } catch { /* A replaced host is already detached. */ }
    restoreMenu = undefined;
    ready = false;
  }

  function startPresentation(host) {
    if (!layer) {
      layer = createLocaleLayer();
      // Settings and the SDK initialize independently. Catch late mounts
      // without leaving a high-frequency poll running for the entire session.
      const delays = [50, 100, 250, 500, 1000, 2000];
      const refresh = () => {
        layer?.refresh();
        if (layer && delays.length) timer = window.setTimeout(refresh, delays.shift());
      };
      refresh();
    }
    if (!restoreMenu) {
      try { restoreMenu = installLocaleMenu(host); } catch { /* Optional native menu. */ }
    }
  }

  async function apply(requested) {
    const saved = readManaged();
    if (requested === "off" && !saved) return;
    const host = await codexLocaleHost();
    const settings = host.services.settings;
    const current = await readLocaleSetting(settings);
    if (disposed || mode !== requested) return;
    if (current !== null && typeof current !== "string") throw Error("未知的 Codex 语言设置");
    if (saved && current !== locale && current !== saved.previousValue) {
      window.localStorage.removeItem(storageKey);
    }
    if (requested === "off") {
      if (current === locale) {
        await settings.write("localeOverride", saved.previousValue);
        if (await readLocaleSetting(settings) === locale) throw Error("Codex 尚未恢复原语言");
      }
      window.localStorage.removeItem(storageKey);
      return;
    }
    // Automatic mode leaves a user's explicit choice in Codex alone.
    if (requested === "auto" && current && !/^zh(?:-CN|-Hans(?:-CN)?)?$/i.test(current)) return;
    startPresentation(host);
    if (current !== locale) {
      const marker = JSON.stringify({ appliedLocale: locale, previousValue: current });
      // Never change a preference that cannot be restored on opt-out.
      window.localStorage.setItem(storageKey, marker);
      if (window.localStorage.getItem(storageKey) !== marker) throw Error("无法保存原语言设置");
      await settings.write("localeOverride", locale);
      if (await readLocaleSetting(settings) !== locale) throw Error("Codex 尚未应用中文设置");
    }
    if (!disposed && mode === requested) ready = true;
  }

  return {
    sync(enabled, automatic) {
      const requested = enabled ? (automatic ? "auto" : "on") : "off";
      if (disposed) return;
      if (mode === requested) {
        layer?.refresh();
        return pending;
      }
      mode = requested;
      clearPresentation();
      // Serialize writes so an older enable cannot win over a later disable.
      pending = pending.then(async () => {
        for (const delay of [0, 150, 500, 1500, 3000, 6000, 12000, 20000]) {
          if (disposed || mode !== requested) return;
          if (delay) await new Promise(resolve => {
            const wait = window.setTimeout(resolve, delay);
            cancelDelay = () => { window.clearTimeout(wait); resolve(); };
          });
          cancelDelay = undefined;
          if (disposed || mode !== requested) return;
          try { await apply(requested); return; } catch { /* Wait for the local services. */ }
        }
        if (mode === requested) mode = undefined;
      });
      return pending;
    },
    get ready() { return ready; },
    dispose() { disposed = true; clearPresentation(); },
  };
}
