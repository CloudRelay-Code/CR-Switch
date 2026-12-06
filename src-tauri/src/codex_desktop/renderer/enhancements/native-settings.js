  function codexHostServicesFromModule(module) {
    const values = module && typeof module === "object" ? Object.values(module) : [];
    for (const candidate of values) {
      // 宿主服务对象本身是普通对象，成员才是 RPC stub（函数形态的 Proxy）：
      // 只认 own key，不去探 stub 上的任意属性（stub 对任何属性都会返回一个可调用对象）。
      if (!candidate || typeof candidate !== "object") continue;
      try {
        const own = (key) => Object.prototype.hasOwnProperty.call(candidate, key);
        if (!own("settings") || !own("applicationState")) continue;
        const settings = candidate.settings;
        if (settings && typeof settings.write === "function" && typeof settings.readAll === "function") return candidate;
      } catch {
        // 26.908 起的 RPC stub 被检查时也可能抛错，跳过即可。
      }
    }
    return null;
  }

  async function codexHostServices() {
    const errors = [];
    for (const assetPrefix of ["app-shared-", "app-initial-"]) {
      try {
        const module = await loadNativeModule(assetPrefix);
        const host = codexHostServicesFromModule(module);
        if (host) return host;
        errors.push(`${assetPrefix}: host services unavailable`);
      } catch (error) {
        errors.push(`${assetPrefix}: ${error?.message || String(error)}`);
      }
    }
    for (const { src } of document.querySelectorAll('script[type="module"][src]')) {
      if (!/^app:\/\/-\/assets\/\d+\.[a-f\d]+\.js$/.test(src)) continue;
      const { __webpack_require__: runtime } = await import(src);
      for (const { exports } of Object.values(runtime?.c || {})) {
        if (!exports || !Object.hasOwn(exports, "appServices") || !Object.hasOwn(exports, "setAppServices")) continue;
        const services = exports.appServices;
        if (typeof services?.settings?.readAll === "function" && typeof services.settings.write === "function") return services;
      }
    }
    throw new Error(`Codex 宿主服务不可用 (${errors.join("; ")})`);
  }
