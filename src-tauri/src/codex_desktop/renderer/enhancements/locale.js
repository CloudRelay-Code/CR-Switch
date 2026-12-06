async function applyLocale(enabled) {
    const locale="zh-CN", managedLocaleStorageKey="crs.forceChineseLocale.managed.v1", localeReloadStorageKey="crs.forceChineseLocale.reload.v1";
    const readManagedLocale = () => {
      try {
        const value = JSON.parse(window.localStorage.getItem(managedLocaleStorageKey) || "null");
        return value && typeof value === "object" ? value : null;
      } catch {
        return null;
      }
    };

    const writeManagedLocale = (value) => {
      try {
        if (value) {
          window.localStorage.setItem(managedLocaleStorageKey, JSON.stringify(value));
        } else {
          window.localStorage.removeItem(managedLocaleStorageKey);
        }
      } catch {
      }
    };

    // 读写走 readCodexAppSetting / writeCodexAppSetting（20-menu.js）：先找宿主服务的
    // settings.readAll / settings.write，找不到再退回 codexStateCall 的 get-setting /
    // set-setting。issue #2755：Codex 26.10 起设置改由宿主服务读写，产物里已没有
    // get-setting / set-setting / set-global-state，只走 state API 时 localeOverride
    // 永远写不进去、也不会触发刷新，界面就一直是英文。
    //
    // 两条通道都依赖 App 的 asset：模块 promise 会被缓存，asset 加载失败还会留下
    // 30 秒冷却（见 20-menu.js 的 codexAppModuleRetryCooldownMs）。注入发生在 asset
    // 就绪之前时第一次调用必然失败，所以这里必须有界重试，不能一次不成就算了。
    const localeSyncRetryDelaysMs = [500, 1500, 3000, 6000, 12000, 20000];
    const withLocaleSyncRetry = async (operation) => {
      let lastError;
      for (let attempt = 0; attempt <= localeSyncRetryDelaysMs.length; attempt += 1) {
        try {
          return await operation();
        } catch (error) {
          lastError = error;
          const delay = localeSyncRetryDelaysMs[attempt];
          if (delay === undefined) break;
          await new Promise((resolve) => window.setTimeout(resolve, delay));
        }
      }
      throw lastError;
    };
    // 未写过时宿主服务里没有这个键，按 Codex 的默认值 null 处理。
    const readLocaleOverride = () => withLocaleSyncRetry(async () => (await readCodexAppSetting("localeOverride")) ?? null);
    const writeLocaleOverride = (value) => withLocaleSyncRetry(() => writeCodexAppSetting("localeOverride", value));
    const reloadAfterLocaleChange = (value) => {
      const marker = JSON.stringify(value);
      try {
        if (window.sessionStorage.getItem(localeReloadStorageKey) === marker) return;
        window.sessionStorage.setItem(localeReloadStorageKey, marker);
        // 标记写不进去就不要刷新，否则下次加载读不到标记，会再次刷新。
        if (window.sessionStorage.getItem(localeReloadStorageKey) !== marker) return;
      } catch {
        return;
      }
      window.location.reload();
    };

    const clearLocaleReloadMarker = () => {
      try {
        window.sessionStorage.removeItem(localeReloadStorageKey);
      } catch {
      }
    };

    const syncOfficialLocaleSetting = async () => {
      const managed = readManagedLocale();
      if (!enabled && !managed) return;
      const currentValue = await readLocaleOverride();

      if (enabled) {
        if (currentValue === locale) {
          clearLocaleReloadMarker();
          return;
        }
        if (!managed) {
          writeManagedLocale({ appliedLocale: locale, previousValue: currentValue });
        }
        await writeLocaleOverride(locale);
        reloadAfterLocaleChange(locale);
        return;
      }

      if (currentValue !== managed.appliedLocale) {
        writeManagedLocale(null);
        clearLocaleReloadMarker();
        return;
      }
      const previousValue = managed.previousValue ?? null;
      await writeLocaleOverride(previousValue);
      writeManagedLocale(null);
      reloadAfterLocaleChange(previousValue);
    };

  await syncOfficialLocaleSetting();
}
