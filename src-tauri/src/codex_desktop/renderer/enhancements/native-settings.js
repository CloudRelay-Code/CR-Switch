function supportsLocaleSettings(settings) {
  return typeof settings?.write === "function" &&
    (typeof settings.read === "function" || typeof settings.readAll === "function");
}

async function codexLocaleHost() {
  // Inspect only initialized modules from the signed, local Codex main document.
  for (const { src } of document.querySelectorAll('script[type="module"][src]')) {
    if (!/^app:\/\/-\/assets\/\d+\.[a-f\d]+\.js$/.test(src)) continue;
    const { __webpack_require__: runtime } = await import(src);
    for (const { exports: owner } of Object.values(runtime?.c || {})) {
      if (!owner || !Object.hasOwn(owner, "appServices") || !Object.hasOwn(owner, "setAppServices")) continue;
      if (supportsLocaleSettings(owner.appServices?.settings)) return { services: owner.appServices, owner };
    }
  }
  for (const prefix of ["app-shared-", "app-initial-"]) {
    const module = await loadNativeModule(prefix).catch(() => null);
    for (const services of Object.values(module || {})) {
      // RPC handles may be callable proxies that return a function for any property.
      if (!services || typeof services !== "object" || !Object.hasOwn(services, "settings") ||
          !Object.hasOwn(services, "applicationState")) continue;
      if (supportsLocaleSettings(services.settings)) return { services };
    }
  }
  throw Error("Codex 语言设置服务尚未就绪");
}

async function readLocaleSetting(settings) {
  if (typeof settings.read === "function") {
    // Some older RPC stubs advertise every method, even unsupported ones.
    try {
      const current = await settings.read("localeOverride");
      if (current && Object.hasOwn(current, "effective")) return current.effective ?? null;
    } catch (error) {
      if (typeof settings.readAll !== "function") throw error;
    }
  }
  const result = await settings.readAll();
  if (!result?.values || typeof result.values !== "object") throw Error("Codex 语言设置暂不可读");
  return result.values.localeOverride ?? null;
}
