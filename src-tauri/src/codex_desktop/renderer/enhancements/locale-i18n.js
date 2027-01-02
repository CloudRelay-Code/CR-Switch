// Codex reads a language layer independently of localeOverride. Keep the
// override scoped to that layer and this document, including in offline mode.
function createLocaleLayer() {
  const id = "72216192";
  const originals = new WeakMap(), localized = new WeakMap();
  const undo = [];
  let active = true;
  function translate(config) {
    if (!config || typeof config.get !== "function" || originals.has(config)) return config;
    if (localized.has(config)) return localized.get(config);
    const values = { enable_i18n: true, locale_source: "SYSTEM" };
    const copy = {
      ...config,
      value: { ...config.value, ...values },
      get(key, ...args) {
        if (active && Object.hasOwn(values, key)) return values[key];
        return config.get(key, ...args);
      },
    };
    localized.set(config, copy);
    originals.set(copy, config);
    return copy;
  }

  const clients = new WeakSet();
  function patchClient(client) {
    if (!client || clients.has(client)) return;
    for (const name of ["getLayer", "getDynamicConfig"]) {
      const original = client[name];
      if (typeof original !== "function") continue;
      const descriptor = Object.getOwnPropertyDescriptor(client, name);
      function read(key, ...args) {
        const config = original.call(this, key, ...args);
        return active && String(key) === id ? translate(config) : config;
      }
      try {
        Object.defineProperty(client, name, { configurable: true, writable: true, value: read });
        clients.add(client);
        undo.push(() => {
          if (client[name] !== read) return;
          if (descriptor) Object.defineProperty(client, name, descriptor);
          else delete client[name];
        });
      } catch { /* A read-only SDK must not prevent native preference changes. */ }
    }
  }

  function discover() {
    const sdk = window.__STATSIG__;
    if (!sdk) return;
    for (const client of [sdk, sdk.firstInstance, sdk.instance, ...Object.values(sdk.instances || {})]) {
      try { patchClient(client); } catch { /* Optional client. */ }
    }
  }

  // A late connection can find the original offline layer memoized by the
  // language provider. Replace only its layer result, leaving the consumer's
  // dependency unchanged so React recomputes it on the next render.
  function refreshMounted() {
    let fiber;
    for (const control of document.querySelectorAll("button, [role=button], [role=main]")) {
      const key = Object.keys(control).find(k => k.startsWith("__reactFiber$"));
      if (key) { fiber = control[key]; break; }
    }
    for (let depth = 0; fiber && depth < 160; depth++, fiber = fiber.return) {
      const rows = fiber.updateQueue?.memoCache?.data;
      const layer = rows?.[0]?.[0];
      if (!Array.isArray(rows) || layer?.name !== id || typeof layer.get !== "function" ||
          typeof fiber.type !== "function" || !String(fiber.type).includes("enable_i18n")) continue;
      const replacement = active ? translate(layer) : originals.get(layer);
      if (!replacement || replacement === layer) return;
      const cached = rows.slice(1).find(row => Array.isArray(row) && row.includes(layer));
      if (!cached || Object.isFrozen(cached)) return;
      cached[cached.indexOf(layer)] = replacement;
      // Already zh-CN? There may be no settings notification. Ask only this
      // provider's message state to render again, never reload a live chat.
      for (let hook = fiber.memoizedState, i = 0; hook && i++ < 128; hook = hook.next) {
        const value = hook.memoizedState;
        if (typeof hook.queue?.dispatch !== "function" ||
            !(value === null || (value?.locale && Object.hasOwn(value, "messages")))) continue;
        hook.queue.dispatch(previous => previous ? { ...previous } : { locale: "zh-CN", messages: undefined });
        break;
      }
      return;
    }
  }

  function refresh() {
    try {
      if (active) discover();
      refreshMounted();
    } catch { /* Unknown Codex builds use normal settings subscriptions. */ }
  }
  return {
    refresh,
    dispose() {
      active = false;
      for (const restore of undo.splice(0)) {
        try { restore(); } catch { /* The host may have replaced its settings client. */ }
      }
      refresh();
    },
  };
}
