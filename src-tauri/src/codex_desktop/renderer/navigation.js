(() => {
  "use strict";
  window.__crsDesktopDisposeNavigation?.();
  const crsPageSelector = "#crs-desktop-panel";
  const crsSidebarNavId = "crs-sidebar-nav";
  const crsRailNavId = "crs-rail-nav";
  const crsRailSelector = "nav[data-app-navigation-rail]";
  const crsRailDestinationSelector = "[data-sidebar-destination]";
  const crsWindowZoomVar = "--codex-window-zoom";
  const selectors = {
    appHeader: '[class*="ApplicationMenuTopBar"], .app-header-tint, [data-app-shell-titlebar]',
    sidebarThread: "[data-app-action-sidebar-thread-id]",
    pluginSvgPath: 'svg path[d^="M7.94562 14.0277"]',
  };
  const crsBackendGeneration = (Number(window.__crsBackendGeneration) || 0) + 1;
  window.__crsBackendGeneration = crsBackendGeneration;
  let crsBackendStatus = { status: "checking" };
  let crsBackendCheckInFlight = false;
  let crsBackendCheckSeq = 0;
  let crsBackendFailureCount = 0;
  let announcedNativePage = false;
  const CRS_BACKEND_FAILURE_THRESHOLD = 3;

  function renderBackendStatus() {
    const status = crsBackendStatus.status;
    document.querySelectorAll(".crs-sidebar-nav-status").forEach((indicator) => {
      indicator.dataset.status = status;
      const lang = (document.documentElement.lang || navigator.language || "en").toLowerCase();
      const labels = lang.startsWith("zh")
        ? { ok: "已连接 CR-Switch", checking: "正在连接 CR-Switch", failed: "CR-Switch 连接已断开" }
        : lang.startsWith("ja")
          ? { ok: "CR-Switch に接続済み", checking: "CR-Switch に接続中", failed: "CR-Switch との接続が切れました" }
          : { ok: "CR-Switch connected", checking: "Connecting to CR-Switch", failed: "CR-Switch disconnected" };
      indicator.title = labels[status] || labels.failed;
    });
  }

  async function withBackendTimeout() {
    let timer;
    try {
      return await Promise.race([
        window.__crsDesktopRequest("/backend/status", {}),
        new Promise((resolve) => { timer = setTimeout(() => resolve({ status: "failed" }), 2000); }),
      ]);
    } catch {
      return { status: "failed" };
    } finally {
      clearTimeout(timer);
    }
  }


  async function checkBackendStatus() {
    if (crsBackendCheckInFlight) return;
    crsBackendCheckInFlight = true;
    const seq = ++crsBackendCheckSeq;
    try {
      const nextStatus = await withBackendTimeout();
      if (seq !== crsBackendCheckSeq || crsBackendGeneration !== window.__crsBackendGeneration) return;
      if (nextStatus?.status === "ok") {
        crsBackendFailureCount = 0;
        crsBackendStatus = nextStatus;
        const { version, weixinDesktopSyncRevision } = nextStatus;
        window.dispatchEvent(new CustomEvent("crs-desktop-heartbeat", { detail: { version, weixinDesktopSyncRevision } }));
        if (!announcedNativePage && !document.querySelector(crsPageSelector)) {
          announcedNativePage = true;
          const showNative = window.__crsDesktopShowNativeSurface;
          const signal = typeof showNative === "function" ? showNative() : window.__crsDesktopRequest("/panel/visibility", { visible: false });
          signal.catch(() => { announcedNativePage = false; });
        }
      } else {
        crsBackendFailureCount += 1;
        if (crsBackendFailureCount >= CRS_BACKEND_FAILURE_THRESHOLD) {
          crsBackendStatus = { status: "failed" };
        }
      }
      renderBackendStatus();
    } finally {
      crsBackendCheckInFlight = false;
    }
  }

  function scheduleBackendHeartbeat() {
    if (crsBackendGeneration !== window.__crsBackendGeneration) return;
    if (window.__crsBackendHeartbeat &&
        window.__crsBackendHeartbeatGeneration === crsBackendGeneration) return;
    if (window.__crsBackendHeartbeat) clearInterval(window.__crsBackendHeartbeat);
    window.__crsBackendHeartbeatGeneration = crsBackendGeneration;
    window.__crsBackendHeartbeat = setInterval(checkBackendStatus, 5000);
    checkBackendStatus();
  }

  function crsWindowZoom() {
    const raw = getComputedStyle(document.documentElement).getPropertyValue(crsWindowZoomVar);
    const value = Number.parseFloat(raw);
    return Number.isFinite(value) && value > 0 ? value : 1;
  }

  function setCrsSidebarNavActive(active) {
    for (const id of [crsSidebarNavId, crsRailNavId]) {
      const button = document.querySelector(`#${id} > button`);
      if (!button) continue;
      button.dataset.active = String(active);
      if (active) button.setAttribute("aria-current", "page");
      else button.removeAttribute("aria-current");
      if (active && id === crsRailNavId) button.setAttribute("data-selected", "");
      else button.removeAttribute("data-selected");
    }
    syncCrsRailNativeSelection();
  }

  function syncCrsRailNativeSelection() {
    const root = document.documentElement;
    if (!root) return;
    const open = Boolean(document.querySelector(crsPageSelector));
    if (!open) {
      root.removeAttribute("data-crs-page-open");
      root.style.removeProperty("--crs-rail-dim");
      return;
    }
    const rail = document.querySelector(crsRailSelector);
    const unselected = rail?.querySelector(`${crsRailDestinationSelector}:not([aria-current="page"])`);
    const dim = unselected ? getComputedStyle(unselected).color : "";
    if (dim) root.style.setProperty("--crs-rail-dim", dim);
    root.setAttribute("data-crs-page-open", "");
  }

  function openCrsPage() {
    window.__crsDesktopOpenPanel();
    syncCrsPageBackButton();
    setCrsSidebarNavActive(Boolean(document.querySelector(crsPageSelector)));
  }

  function closeCrsPage() {
    clearTimeout(window.__crsPageNavigationCloseTimer);
    window.__crsPageNavigationCloseTimer = null;
    window.__crsDesktopClosePanel();
    setCrsSidebarNavActive(false);
    restoreCrsPageBackButton();
  }

  function crsNativeBackButton() {
    const labels = new Set(["back", "go back", "返回", "后退"]);
    const selector = selectors.appHeader.split(",").map((header) => `${header.trim()} button`).join(", ");
    const buttons = Array.from(document.querySelectorAll(selector))
      .filter((button) => !button.closest(`${crsPageSelector}`));
    // 宿主的前进按钮复用返回箭头并水平翻转；路径识别不依赖界面语言。
    const backIcon = 'svg:not([class~="-scale-x-100"]) path[d^="M6.96231 2.96214C7.16727 2.7574"]';
    return buttons.find((button) => button.querySelector(backIcon)) || buttons.find((button) =>
      labels.has(String(button.getAttribute("aria-label") || button.title || "").trim().toLowerCase())) || null;
  }

  function restoreCrsPageBackButton() {
    const state = window.__crsPageBackButtonState;
    window.__crsPageBackButtonState = null;
    if (!state) return;
    for (const [name, value] of state.attributes) {
      if (value === null) state.button.removeAttribute(name);
      else state.button.setAttribute(name, value);
    }
  }

  function syncCrsPageBackButton() {
    if (window.__crsPageNavigationCloseTimer != null) return;
    if (!document.querySelector(crsPageSelector)) {
      restoreCrsPageBackButton();
      return;
    }
    const button = crsNativeBackButton();
    if (!button) return;
    if (window.__crsPageBackButtonState?.button !== button) {
      restoreCrsPageBackButton();
      window.__crsPageBackButtonState = {
        button,
        attributes: ["disabled", "aria-disabled", "tabindex", "data-disabled"]
          .map((name) => [name, button.getAttribute(name)]),
      };
    }
    // 覆盖页自身可返回，即使原生历史尚无上一页也必须能点击。
    button.removeAttribute("disabled");
    button.removeAttribute("aria-disabled");
    button.removeAttribute("data-disabled");
    if (button.getAttribute("tabindex") === "-1") button.removeAttribute("tabindex");
  }

  function closeCrsPageAfterNativeNavigation() {
    const page = document.querySelector(crsPageSelector);
    if (!page) return;
    clearTimeout(window.__crsPageNavigationCloseTimer);
    // 原生导航前撤销临时属性，避免延迟关闭覆盖导航提交后的返回状态。
    restoreCrsPageBackButton();
    const timer = setTimeout(() => {
      if (window.__crsPageNavigationCloseTimer !== timer) return;
      window.__crsPageNavigationCloseTimer = null;
      if (document.querySelector(crsPageSelector) === page) closeCrsPage();
    }, 0);
    window.__crsPageNavigationCloseTimer = timer;
  }

  function installCrsPageNavigationCloseHandler() {
    syncCrsPageBackButton();
    document.removeEventListener("click", window.__crsPageNavigationCloseHandler, true);
    window.removeEventListener("click", window.__crsPageNavigationCloseHandler, true);
    window.__crsPageNavigationCloseHandler = (event) => {
      const panel = window.__crsManagementPanel;
      if (panel?.allowsInput?.(event) === false) return;
      const pageOpen = Boolean(document.querySelector(crsPageSelector));
      if (!pageOpen && !panel?.isOpening?.()) return;
      const target = event.target instanceof Element ? event.target : event.target?.parentElement;
      const backButton = crsNativeBackButton();
      if (backButton && target?.closest("button") === backButton) {
        if (!pageOpen) { closeCrsPage(); return; }
        // 原生界面仍在覆盖页下方，关闭即可；继续后退会跳过进入前的界面。
        event.preventDefault();
        event.stopImmediatePropagation();
        if (panel?.canLeave?.() === false) return;
        closeCrsPage();
        return;
      }
      // 侧栏收起时原生侧栏能悬浮在页面之上（10-style.js），点里面的入口同样是去原生页面。
      const nativeSidebarItem = target?.closest("[data-sidebar-navigation-root] :is(button, a), .app-shell-left-panel nav :is(button, a), nav[data-app-navigation-rail] :is(button, a)");
      if (!target?.closest(selectors.sidebarThread) && !(nativeSidebarItem && !nativeSidebarItem.closest(`#${crsSidebarNavId}, #${crsRailNavId}`))) return;
      if (panel?.canLeave?.() === false) {
        event.preventDefault();
        event.stopImmediatePropagation();
        return;
      }
      // A delayed visibility acknowledgement must not cover a newly selected native page.
      if (!pageOpen) { closeCrsPage(); return; }
      // Let Codex's own click handler update its route before removing our page.
      closeCrsPageAfterNativeNavigation();
    };
    window.addEventListener("click", window.__crsPageNavigationCloseHandler, true);
  }

  function crsNavEntryReusable(node) {
    return node.__crsGeneration === crsBackendGeneration
      || crsBackendGeneration !== window.__crsBackendGeneration;
  }

  function findPlugins(buttons) {
    return buttons.find((button) => {
      if (button.querySelector(selectors.pluginSvgPath)) return true;
      if (/^(builtin:)?plugins$/i.test(button.getAttribute("data-sidebar-destination") || "")) return true;
      const label = (button.getAttribute("aria-label") || button.title || button.textContent || "").trim();
      return /^(插件|Plugins)$/i.test(label);
    });
  }

  function nativeRow(button, navigation) {
    let row = button;
    while (row?.parentElement && row.parentElement !== navigation) {
      const parent = row.parentElement;
      // A row can be wrapped by a native drag/tooltip trigger. Keep it inside its action group.
      if (parent.querySelectorAll("button, a").length !== 1 ||
          ![...parent.parentElement.children].some((sibling) =>
            sibling !== parent && sibling.tagName === parent.tagName && sibling.querySelector("button, a") &&
            !sibling.querySelector(selectors.sidebarThread))) break;
      row = parent;
    }
    return row;
  }

  function placeEntry(wrapper, parent, anchor) {
    if (anchor) {
      if (anchor.nextElementSibling !== wrapper) parent.insertBefore(wrapper, anchor.nextSibling);
    } else if (parent.lastElementChild !== wrapper) {
      parent.appendChild(wrapper);
    }
  }

  function isVisible(node) {
    if (node.closest("[hidden], [inert], [aria-hidden=true]")) return false;
    if (node.checkVisibility) return node.checkVisibility({ visibilityProperty: true });
    const style = getComputedStyle(node);
    return style.display !== "none" && style.visibility !== "hidden";
  }

  function visibleWideNavigation() {
    const navs = document.querySelectorAll(".app-shell-left-panel nav:not([data-app-navigation-rail])");
    const roots = document.querySelectorAll(".app-shell-left-panel [data-sidebar-navigation-root]");
    let fallback;
    for (const nav of [...navs, ...roots]) {
      if (!isVisible(nav) || nav.closest("[data-plugin-contextual-navigation]")) continue;
      const rect = nav.getBoundingClientRect();
      if (rect.width && (rect.width < 85 || rect.right <= 0)) continue;
      const buttons = [...nav.querySelectorAll("button, a")].filter((button) =>
        !button.closest(`#${crsSidebarNavId}, ${crsRailSelector}, ${selectors.sidebarThread}, [data-plugin-contextual-navigation]`) && isVisible(button));
      if (!buttons.length) continue;
      const plugin = findPlugins(buttons);
      const group = { navigation: nav, buttons, plugin };
      if (plugin) return group;
      fallback ||= group;
    }
    return fallback;
  }

  function installCrsSidebarNavigation({ navigation, buttons: navButtons, plugin: pluginButton }) {
    const insertionButton = pluginButton || navButtons.find((button) => {
      const label = (button.getAttribute("aria-label") || button.textContent || "").replace(/\s+/g, " ").trim();
      return /^(已安排|Scheduled|拉取请求|Pull requests|新对话|New chat)$/i.test(label);
    }) || navButtons[0];
    const row = nativeRow(insertionButton, navigation);
    const parent = row?.parentElement || navigation;
    let wrapper = document.getElementById(crsSidebarNavId);
    if (!wrapper || wrapper.parentElement !== parent || !crsNavEntryReusable(wrapper) || wrapper.__crsTemplate !== insertionButton) {
      wrapper?.remove();
      wrapper = document.createElement("div");
      wrapper.id = crsSidebarNavId;
      wrapper.__crsGeneration = crsBackendGeneration;
      wrapper.__crsTemplate = insertionButton;
      const button = createEntryButton(insertionButton);
      if (!button.className) button.className = "h-token-nav-row w-full flex items-center gap-2 px-3 py-2 text-sm";
      const icon = document.createElement("span");
      icon.className = "crs-sidebar-nav-icon";
      icon.append(brandImage());
      const label = document.createElement("span");
      label.className = "truncate";
      label.textContent = "CR-Switch";
      button.append(icon, label, statusDot());
      wrapper.appendChild(button);
    }
    placeEntry(wrapper, parent, pluginButton ? row : null);
  }

  function brandImage() {
    const image = document.createElement("img");
    image.className = "crs-rail-logo";
    image.src = window.__crsDesktopIcon;
    image.alt = "";
    image.draggable = false;
    return image;
  }

  function statusDot() {
    const dot = document.createElement("span");
    dot.className = "crs-sidebar-nav-status";
    dot.setAttribute("aria-hidden", "true");
    dot.dataset.status = crsBackendStatus.status;
    return dot;
  }

  function createEntryButton(template) {
    const button = template?.tagName === "BUTTON" ? template.cloneNode(false) : document.createElement("button");
    if (template && template.tagName !== "BUTTON") button.className = template.className;
    button.type = "button";
    for (const attr of ["id", "data-sidebar-destination", "data-slate-sidebar-peek-area",
      "data-slate-sidebar-peek-product-mode", "aria-expanded", "data-state", "disabled",
      "aria-disabled", "data-suppress-active-style", "data-selected", "aria-current", "title",
      "aria-describedby", "aria-controls", "tabindex", "data-testid"]) button.removeAttribute(attr);
    button.setAttribute("aria-label", "CR-Switch");
    button.addEventListener("click", (event) => {
      if (window.__crsManagementPanel?.allowsInput?.(event) === false) return;
      event.preventDefault();
      event.stopPropagation();
      openCrsPage();
    }, true);
    return button;
  }

  function crsRailTemplateButton(buttons) {
    const preferred = buttons.find((node) => node.dataset.sidebarDestination === "builtin:projects");
    if (preferred) return preferred;
    const candidates = buttons.filter((node) => node.matches(crsRailDestinationSelector));
    // 优先挑未选中的：clone 会把选中态的属性和配色一起带过来，
    // 表现为入口在没有任何页面打开时也显示成选中。
    const isSelected = (node) => node.getAttribute("aria-current") === "page" || node.hasAttribute("data-selected");
    return candidates.find((node) => !isSelected(node)) || candidates[0] || null;
  }

  const crsRailTooltipDelayMs = 150;
  const crsRailTooltipSkipDelayMs = 300;
  const crsRailTooltipSideOffset = 2;
  const crsComposerTooltipSideOffset = 6;
  let crsRailTooltipTimer = null;
  let crsRailTooltipHiddenAt = 0;
  let crsRailTooltipOwner = null;
  let crsNativeTooltipClassCache;

  /**
   * 原生提示的样式类名带构建哈希（如 _Tooltip_11i4f_2），每个版本都可能变，只能运行时找。
   * 它独有一条 `[data-side="bottom"][data-default-side-offset="true"]` 变体，用来和
   * 其它同名前缀的组件区分开。规则可能嵌在 @layer / @supports 里，要递归找。
   */
  function crsNativeTooltipClass(sheets = document.styleSheets) {
    if (crsNativeTooltipClassCache !== undefined) return crsNativeTooltipClassCache;
    const signature = /^\.(_Tooltip_[\w-]+)\[data-side="bottom"\]\[data-default-side-offset="true"\]$/;
    let found = "";
    const walk = (rules) => {
      for (const rule of rules || []) {
        if (found) return;
        const match = signature.exec(rule.selectorText || "");
        if (match) found = match[1];
        else if (rule.cssRules) walk(rule.cssRules);
      }
    };
    for (const sheet of sheets || []) {
      try {
        walk(sheet.cssRules);
      } catch {}
      if (found) break;
    }
    // 只缓存找到的结果：样式表可能晚于第一次悬停才加载完。
    if (found) crsNativeTooltipClassCache = found;
    return found;
  }

  function hideCrsRailTooltip() {
    clearTimeout(crsRailTooltipTimer);
    crsRailTooltipTimer = null;
    const node = document.getElementById("crs-rail-tooltip");
    if (node) {
      node.remove();
      crsRailTooltipHiddenAt = Date.now();
    }
    crsRailTooltipOwner?.removeAttribute("aria-describedby");
    crsRailTooltipOwner = null;
  }

  function showCrsRailTooltip(button, label, side = "right") {
    if (!button.isConnected || crsRailTooltipOwner !== button) return;
    document.getElementById("crs-rail-tooltip")?.remove();
    const nativeClass = crsNativeTooltipClass();
    const zoom = crsWindowZoom();
    const wrapper = document.createElement("div");
    wrapper.id = "crs-rail-tooltip";
    // 挂在 body 下、不在 Codex 的缩放容器里，所以自己套上界面缩放，坐标相应除回去。
    wrapper.style.cssText = `position:fixed;left:0;top:0;z-index:2147483645;pointer-events:none;zoom:${zoom};`;
    const tip = document.createElement("div");
    tip.setAttribute("role", "tooltip");
    tip.className = nativeClass || "crs-rail-tooltip-fallback";
    Object.assign(tip.dataset, { side, align: "center", state: "delayed-open", gutterSize: "md", defaultSideOffset: "true", clickable: "false" });
    tip.textContent = label;
    wrapper.appendChild(tip);
    document.body.appendChild(wrapper);
    const anchor = button.getBoundingClientRect();
    const box = tip.getBoundingClientRect();
    // 图标栏的提示在右侧，输入区按钮的提示在上方，标题栏与消息操作行的在下方（与原生对应位置的按钮一致）。
    // 上下方向的提示按窗口宽度收进来：贴着窗口右边的按钮不能把提示挤出窗外。
    const vertical = side === "top" || side === "bottom";
    const left = vertical
      ? Math.min(Math.max(4, anchor.left + (anchor.width - box.width) / 2), window.innerWidth - box.width - 4) / zoom
      : (anchor.right + crsRailTooltipSideOffset) / zoom;
    const top = side === "top"
      ? (anchor.top - box.height - crsComposerTooltipSideOffset) / zoom
      : side === "bottom"
        ? (anchor.bottom + crsComposerTooltipSideOffset) / zoom
        : (anchor.top + (anchor.height - box.height) / 2) / zoom;
    wrapper.style.transform = `translate(${Math.round(left)}px, ${Math.round(top)}px)`;
    button.setAttribute("aria-describedby", wrapper.id);
  }

  /**
   * 窗口失焦、滚动时收起提示。按钮所在的 rail 被 Codex 重建时不会再收到 pointerleave，
   * 这两个全局时机兜底。同页重复注入时先摘掉旧监听。
   */
  function installCrsRailTooltipDismiss() {
    if (window.__crsRailTooltipDismiss === hideCrsRailTooltip) return;
    window.removeEventListener("blur", window.__crsRailTooltipDismiss);
    document.removeEventListener("scroll", window.__crsRailTooltipDismiss, true);
    window.__crsRailTooltipDismiss = hideCrsRailTooltip;
    window.addEventListener("blur", hideCrsRailTooltip);
    document.addEventListener("scroll", hideCrsRailTooltip, true);
  }

  function attachCrsRailTooltip(button, label, side = "right") {
    installCrsRailTooltipDismiss();
    const open = () => {
      clearTimeout(crsRailTooltipTimer);
      crsRailTooltipOwner = button;
      const instant = Date.now() - crsRailTooltipHiddenAt < crsRailTooltipSkipDelayMs
        || !!document.getElementById("crs-rail-tooltip");
      if (instant) showCrsRailTooltip(button, label, side);
      else crsRailTooltipTimer = setTimeout(() => showCrsRailTooltip(button, label, side), crsRailTooltipDelayMs);
    };
    const close = () => {
      if (crsRailTooltipOwner !== button) return;
      button.removeAttribute("aria-describedby");
      hideCrsRailTooltip();
    };
    button.addEventListener("pointerenter", open);
    button.addEventListener("pointerleave", close);
    button.addEventListener("focus", () => {
      if (button.matches?.(":focus-visible")) open();
    });
    button.addEventListener("blur", close);
    // 按下就收起，和原生一致；点击后页面切换，提示不该留在原处。
    button.addEventListener("pointerdown", close);
  }



  function installCrsRailNavigation(rail) {
    const buttons = [...rail.querySelectorAll("button, a")]
      .filter((button) => !button.closest(`#${crsRailNavId}`) && button.closest("nav") === rail && isVisible(button));
    const pluginButton = findPlugins(buttons);
    const template = pluginButton || crsRailTemplateButton(buttons) || buttons[0];
    const row = nativeRow(template, rail);
    const host = row?.parentElement || rail;
    let wrapper = document.getElementById(crsRailNavId);
    if (!wrapper || wrapper.parentElement !== host || !crsNavEntryReusable(wrapper) || wrapper.__crsTemplate !== template) {
      wrapper?.remove();
      wrapper = document.createElement("div");
      wrapper.id = crsRailNavId;
      wrapper.dataset.crsRail = "home";
      wrapper.__crsGeneration = crsBackendGeneration;
      wrapper.__crsTemplate = template;
      const button = createEntryButton(template);
      attachCrsRailTooltip(button, "CR-Switch");
      const icon = document.createElement("span");
      icon.className = "crs-rail-icon";
      icon.setAttribute("aria-hidden", "true");
      icon.append(brandImage());
      button.append(icon, statusDot());
      wrapper.appendChild(button);
    }
    placeEntry(wrapper, host, pluginButton ? row : null);
  }

  function installCrsNavigationEntries() {
    const wide = visibleWideNavigation();
    const rail = [...document.querySelectorAll(crsRailSelector)].find(isVisible);
    if (!wide && rail) {
      document.getElementById(crsSidebarNavId)?.remove();
      installCrsRailNavigation(rail);
    } else {
      document.getElementById(crsRailNavId)?.remove();
      if (wide) installCrsSidebarNavigation(wide);
      else document.getElementById(crsSidebarNavId)?.remove();
    }
    if (crsRailTooltipOwner && !crsRailTooltipOwner.isConnected) hideCrsRailTooltip();
    syncCrsPageBackButton();
    setCrsSidebarNavActive(Boolean(document.querySelector(crsPageSelector)));
    renderBackendStatus();
    window.__crsManagementPanel?.syncLayout?.();
  }


  const style = document.createElement("style");
  style.id = "crs-navigation-style";
  style.textContent = `      #${crsSidebarNavId} .crs-sidebar-nav-icon {
        width: 20px;
        height: 20px;
        flex: 0 0 20px;
        display: inline-flex;
        align-items: center;
        justify-content: center;
      }
      #${crsSidebarNavId} .crs-sidebar-nav-icon img {
        width: 19px;
        height: 19px;
        display: block;
      }
      .crs-sidebar-nav-status {
        width: 7px;
        height: 7px;
        margin-left: auto;
        border-radius: 999px;
        background: #a1a1aa;
        opacity: .9;
      }
      .crs-sidebar-nav-status[data-status="ok"] {
        background: #34d399;
        box-shadow: 0 0 7px rgba(52,211,153,.7);
      }
      .crs-sidebar-nav-status[data-status="failed"] { background: #ef4444; }
      .crs-sidebar-nav-status[data-status="checking"] { background: #fbbf24; }
      [data-crs-rail] > button {
        position: relative;
      }
      [data-crs-rail] .crs-rail-icon {
        width: 20px;
        height: 20px;
        display: inline-flex;
        align-items: center;
        justify-content: center;
      }
      [data-crs-rail] .crs-rail-icon svg {
        width: 19px;
        height: 19px;
        display: block;
      }
      [data-crs-rail] .crs-rail-icon .crs-rail-logo {
        width: 20px;
        height: 20px;
        display: block;
        pointer-events: none;
        user-select: none;
      }
      /* 图标栏是纯图标，状态点挂在按钮右上角，不占布局。 */
      #${crsRailNavId} .crs-sidebar-nav-status {
        position: absolute;
        top: 2px;
        right: 2px;
        margin-left: 0;
        width: 6px;
        height: 6px;
      }
      html[data-crs-page-open] nav[data-app-navigation-rail] [data-sidebar-destination][aria-current="page"] {
        color: var(--crs-rail-dim, var(--crs-text-tertiary, currentColor)) !important;
      }
      html[data-crs-page-open] nav[data-app-navigation-rail] [data-sidebar-destination][aria-current="page"]::before {
        opacity: 0 !important;
      }
      html[data-crs-page-open] nav[data-app-navigation-rail] [data-sidebar-destination][aria-current="page"] * {
        color: var(--crs-rail-dim, var(--crs-text-tertiary, currentColor)) !important;
      }
      .crs-rail-tooltip-fallback {
        max-width: 320px;
        padding: 5px 12px;
        border: 1px solid rgba(255, 255, 255, 0.05);
        border-radius: 20px;
        background: rgb(45, 45, 45);
        box-shadow: rgba(15, 23, 42, 0.2) 0 8px 18px 0;
        color: #fff;
        font-size: 13px;
        font-weight: 430;
        line-height: 18px;
        letter-spacing: -0.15px;
        white-space: nowrap;
      }

      #${crsSidebarNavId} button[data-active="true"] { background: var(--color-token-list-hover-background, rgba(128,128,128,.15)); }`;
  document.head.appendChild(style);
  let frame = 0;
  const scheduleScan = () => {
    if (!frame) frame = requestAnimationFrame(() => {
      frame = 0;
      if (crsBackendGeneration === window.__crsBackendGeneration) installCrsNavigationEntries();
    });
  };
  const shellSelector = ".app-shell-left-panel, nav[data-app-navigation-rail], [data-sidebar-navigation-root], [data-app-shell-titlebar], .app-header-tint, #crs-desktop-panel";
  function shellChanged(records) {
    for (const record of records) {
      const el = record.target;
      if (el instanceof Element && !el.closest(crsPageSelector) &&
          (el.matches(shellSelector) || el.closest(".app-shell-left-panel, nav[data-app-navigation-rail]"))) return true;
      for (const node of [...record.addedNodes, ...record.removedNodes]) {
        if (node instanceof Element && (node.matches(shellSelector) || node.querySelector(shellSelector))) return true;
      }
    }
    return false;
  }
  const observer = new MutationObserver((records) => {
    if (shellChanged(records)) scheduleScan();
  });
  observer.observe(document.documentElement, {
    childList: true, subtree: true, attributes: true,
    attributeFilter: ["hidden", "inert", "aria-hidden", "class", "style", "aria-label", "data-sidebar-destination"],
  });
  window.addEventListener("resize", scheduleScan);
  installCrsPageNavigationCloseHandler();
  installCrsNavigationEntries();
  scheduleBackendHeartbeat();

  window.__crsDesktopDisposeNavigation = () => {
    observer.disconnect();
    cancelAnimationFrame(frame);
    clearInterval(window.__crsBackendHeartbeat);
    clearTimeout(window.__crsPageNavigationCloseTimer);
    window.__crsBackendHeartbeat = null;
    window.__crsPageNavigationCloseTimer = null;
    window.__crsBackendGeneration++;
    window.removeEventListener("click", window.__crsPageNavigationCloseHandler, true);
    window.removeEventListener("resize", scheduleScan);
    window.removeEventListener("blur", hideCrsRailTooltip);
    document.removeEventListener("scroll", hideCrsRailTooltip, true);
    hideCrsRailTooltip();
    if (document.querySelector(crsPageSelector)) closeCrsPage();
    restoreCrsPageBackButton();
    for (const id of [crsSidebarNavId, crsRailNavId]) document.getElementById(id)?.remove();
    style.remove();
  };
})();
