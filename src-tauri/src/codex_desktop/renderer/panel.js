(() => {
  window.__crsDesktopClosePanel?.();
  window.__crsDesktopRemoveInputGuard?.();
  const pages = new Map();
  const labels = { providers: "供应商", enhancements: "增强设置", weixin: "微信连接", remote: "远程控制" };
  const sections = new Map();
  let root;
  let resizeObserver;
  let previousFocus;
  let currentPage;
  let pendingDialog;
  let generation = 0;
  let visibility = Promise.resolve();
  let requestedOpen = false;
  let acknowledged = false;

  // The Codex page and the isolated controller share DOM nodes. Only Chromium's
  // native input may open the local controller or activate one of its controls.
  // Canceling an untrusted click in capture also cancels the default checkbox
  // action, which otherwise produces a browser-generated (trusted) change.
  const inCodex = typeof window.__crsDesktopCall === "function";
  const formGestures = new WeakMap();
  const inputValues = new WeakMap();
  const types = ["click", "pointerdown", "pointerup", "keydown", "keyup", "beforeinput", "input", "change", "submit"];
  function allowsInput(event) {
    return !inCodex || event.isTrusted;
  }
  function editedByUser(element) {
    return !inCodex || inputValues.get(element) === element.value;
  }
  function captureInput(event) {
    const target = event.target;
    if (!(target instanceof Element) || !root?.contains(target)) return;
    const form = target.closest("form");
    const submitter = target.closest('button, input[type="submit"], input[type="image"]');
    const trust = allowsInput(event);
    if (event.type === "submit") {
      const gesture = form && formGestures.get(form);
      if (form) formGestures.delete(form);
      if (trust && gesture && performance.now() - gesture.at < 1500 &&
          (!event.submitter || !gesture.submitter || event.submitter === gesture.submitter)) return;
    } else if (trust) {
      if (form && ((event.type === "click" && submitter?.type === "submit") ||
          (event.type === "keydown" && event.key === "Enter"))) {
        formGestures.set(form, { at: performance.now(), submitter });
      }
      if ((event.type === "input" || event.type === "change") && "value" in target) {
        inputValues.set(target, target.value);
      }
      return;
    }
    if (form) formGestures.delete(form);
    event.preventDefault();
    event.stopImmediatePropagation();
  }
  if (inCodex) {
    for (const type of types) window.addEventListener(type, captureInput, true);
    window.__crsDesktopRemoveInputGuard = () => {
      for (const type of types) window.removeEventListener(type, captureInput, true);
    };
  }

  const mobileManager = !inCodex && document.body.hasAttribute("data-crs-mobile-settings");
  const sidebarSelector = ".app-shell-left-panel, nav[data-app-navigation-rail]";

  function signalVisibility(visible) {
    if (mobileManager) return Promise.resolve();
    visibility = visibility.catch(() => {}).then(() =>
      window.__crsDesktopRequest("/panel/visibility", { visible })
    );
    return visibility;
  }

  function escapeHtml(value) {
    return String(value)
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;")
      .replaceAll("'", "&#39;");
  }

  function positionPanel() {
    if (!root || mobileManager) return;
    const bounds = Array.from(document.querySelectorAll(sidebarSelector))
      .filter((node) => !node.closest("[hidden], [inert], [aria-hidden=true]") &&
        (!node.checkVisibility || node.checkVisibility({ visibilityProperty: true })))
      .map((node) => node.getBoundingClientRect())
      .filter((rect) => rect.width > 0 && rect.right > 0)
      .sort((a, b) => b.right - a.right)[0];
    const titlebar = Array.from(document.querySelectorAll("[data-app-shell-titlebar]"))
      .map((node) => node.getBoundingClientRect()).find((rect) => rect.height > 0);
    root.style.left = Math.max(0, bounds?.right || 0) + "px";
    root.style.top = Math.max(0, bounds?.top || 0, titlebar?.bottom || 0) + "px";
  }

  function cleanupPage() {
    pendingDialog?.close();
    const cleanup = runtime.cleanup;
    runtime.cleanup = null;
    runtime.canLeave = null;
    if (typeof cleanup === "function") cleanup();
  }

  function close() {
    ++generation;
    cleanupPage();
    resizeObserver?.disconnect();
    resizeObserver = null;
    window.removeEventListener("resize", positionPanel);
    root?.remove();
    root = null;
    currentPage = null;
    acknowledged = false;
    if (requestedOpen) {
      requestedOpen = false;
      void signalVisibility(false).catch(() => {});
    }
    if (previousFocus?.isConnected) previousFocus.focus({ preventScroll: true });
  }

  function ask({ title, message, options }) {
    if (!root) return Promise.resolve(null);
    pendingDialog?.close();
    const dialog = document.createElement("dialog");
    let choice = null;
    pendingDialog = dialog;
    const heading = document.createElement("h3");
    heading.textContent = title;
    const description = document.createElement("p");
    description.textContent = message;
    dialog.append(heading, description);
    const actions = document.createElement("div");
    actions.className = "crs-actions";
    for (const option of [{ label: "取消", value: "" }, ...options]) {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = option.label;
      button.addEventListener("click", (event) => {
        if (!allowsInput(event)) return;
        choice = option.value || null;
        dialog.close();
      });
      actions.append(button);
    }
    dialog.append(actions);
    root.append(dialog);
    return new Promise((resolve) => {
      dialog.addEventListener("close", () => {
        if (pendingDialog === dialog) pendingDialog = null;
        dialog.remove();
        resolve(choice);
      }, { once: true });
      dialog.showModal();
    });
  }

  function selectSection(group, buttons, body) {
    sections.set(currentPage, group);
    for (const button of buttons.children) {
      button.setAttribute("aria-pressed", String(button.dataset.group === group));
    }
    // 微信与远控轮询会重画分组。规则按父页面当前选择应用到新生成的节点。
    body.dataset.activeGroup = group;
  }

  function beginPage(name, sectionNav = {}) {
    cleanupPage();
    currentPage = name;
    if (!root) {
      previousFocus = document.activeElement;
      root = document.createElement("section");
      root.id = "crs-desktop-panel";
      root.setAttribute("aria-label", "CR-Switch");
      document.body.append(root);
      window.addEventListener("resize", positionPanel);
      if (typeof ResizeObserver === "function") {
        resizeObserver = new ResizeObserver(positionPanel);
        document.querySelectorAll(sidebarSelector + ", [data-app-shell-titlebar]")
          .forEach((element) => resizeObserver.observe(element));
      }
    }
    root.replaceChildren();
    root.dataset.page = name;
    positionPanel();
    const nav = document.createElement("nav");
    nav.setAttribute("aria-label", "CR-Switch");
    for (const key of mobileManager ? ["weixin", "remote"] : Object.keys(labels)) {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = labels[key];
      if (key === name) button.setAttribute("aria-current", "page");
      button.addEventListener("click", () => open(key));
      nav.append(button);
    }
    root.append(nav);
    const body = document.createElement("article");
    body.setAttribute("role", "region");
    body.setAttribute("aria-label", labels[name]);
    if (sectionNav.groups?.length) {
      const buttons = document.createElement("div");
      buttons.className = "crs-groups";
      buttons.setAttribute("role", "group");
      buttons.setAttribute("aria-label", labels[name]);
      for (const group of sectionNav.groups) {
        const button = document.createElement("button");
        button.type = "button";
        button.textContent = group.label;
        button.dataset.group = group.id;
        button.addEventListener("click", () => selectSection(group.id, buttons, body));
        buttons.append(button);
      }
      const selected = sections.get(name);
      selectSection(sectionNav.groups.some((group) => group.id === selected) ? selected : sectionNav.groups[0].id, buttons, body);
      root.append(buttons);
    }
    root.append(body);
    return body;
  }

  async function open(page = "providers") {
    if (runtime.canLeave && !runtime.canLeave()) return;
    const opening = ++generation;
    if (!acknowledged) {
      requestedOpen = true;
      try {
        await signalVisibility(true);
      } catch {
        if (opening === generation) {
          requestedOpen = false;
          const body = beginPage(page);
          body.textContent = "无法连接 CR-Switch 本地后端。";
        }
        return;
      }
      if (opening !== generation) return;
      acknowledged = true;
    }
    if (page === "enhancements") {
      const content = beginPage(page);
      runtime.cleanup = window.__crsRenderEnhancements?.(content) ?? null;
      return;
    }
    pages.get(page)?.();
  }

  const runtime = {
    register(name, show) { pages.set(name, show); },
    open, beginPage, ask, escapeHtml, allowsInput, editedByUser, syncLayout: positionPanel,
    isOpening: () => requestedOpen && !acknowledged,
    cleanup: null, canLeave: null,
    postJson(route, args = {}) { return window.__crsDesktopRequest(route, args); },
    sectionGroupHtml(id, html) {
      return '<div class="crs-settings-group" data-crs-section-group="' + escapeHtml(id) + '">' + html + '</div>';
    },
    qrImage(svg) {
      return '<img alt="配对二维码" src="data:image/svg+xml;charset=utf-8,' + escapeHtml(encodeURIComponent(svg)) + '">';
    },
    menuIcons: { chevron: "▾", check: "✓" },
  };
  window.__crsManagementPanel = runtime;
  window.__crsDesktopOpenPanel = open;
  window.__crsDesktopClosePanel = close;
  window.__crsDesktopShowNativeSurface = () => requestedOpen || root?.isConnected
    ? Promise.resolve() : signalVisibility(false);
})();
