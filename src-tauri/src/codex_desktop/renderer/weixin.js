(() => {
  const runtime = window.__crsManagementPanel;
  const { postJson, escapeHtml, sectionGroupHtml: crsSectionGroupHtml, qrImage } = runtime;
  const crsMenuIcons = runtime.menuIcons;
  const openCrsRemoteControlPage = () => runtime.open("remote");
  const crsWeixinStateLabels = {
    starting: "正在启动",
    running: "运行中",
    retrying: "正在重试",
    stopping: "正在停止",
    error: "异常",
    stopped: "已停止",
  };
  const crsWeixinSandboxOptions = [["read-only", "只读"], ["workspace-write", "允许修改工作目录"], ["danger-full-access", "完全访问"]];
  const crsWeixinModeOptions = [["jiajia", "加加"], ["direct", "直连"]];
  const crsWeixinPageState = {
    data: null,
    catalog: null,
    catalogError: "",
    catalogLoading: false,
    // 项目列表要起一次 Codex app-server，按需读：已选过项目时打开页面读，否则点「刷新」才读。
    projects: null,
    projectsError: "",
    projectsLoading: false,
    resetPeer: "",
    qr: null,
    qrGeneration: 0,
    busy: "",
    error: "",
    notice: "",
    copied: false,
    renderPending: false,
    pollTimer: null,
  };

  async function crsWeixinRequest(action, args = {}) {
    const result = await postJson("/weixin-connect", { action, ...args });
    if (result?.status !== "ok") throw new Error(result?.message || "微信连接操作失败");
    return result;
  }

  function crsWeixinNotice(message) {
    const state = crsWeixinPageState;
    state.notice = message;
    setTimeout(() => {
      if (state.notice !== message) return;
      state.notice = "";
      renderCrsWeixinPage();
    }, 4000);
  }

  /** 跑一个会改状态的动作：期间按钮置灰，失败时显示原因并重读一次状态。 */
  async function crsWeixinRun(action, args = {}, busy = action) {
    const state = crsWeixinPageState;
    state.busy = busy;
    state.error = "";
    renderCrsWeixinPage();
    try {
      const result = await crsWeixinRequest(action, args);
      if (result.settings) state.data = result;
      // 二维码本身就是结果，不再弹「已生成」。
      if (result.message && action !== "state" && action !== "qrStart") crsWeixinNotice(result.message);
      return result;
    } catch (error) {
      state.error = error?.message || String(error);
      try {
        state.data = await crsWeixinRequest("state");
      } catch {}
      return null;
    } finally {
      state.busy = "";
      renderCrsWeixinPage();
    }
  }

  /** 改一项设置（输入框失焦 / 回车、开关、下拉选中时）：只提交改动的那几项，后端按白名单合并。 */
  function crsWeixinSave(patch) {
    return crsWeixinRun("save", { settings: patch }, "save");
  }

  async function crsWeixinLoadCatalog() {
    const state = crsWeixinPageState;
    if (state.catalogLoading) return;
    state.catalogLoading = true;
    renderCrsWeixinPage();
    try {
      const result = await crsWeixinRequest("catalog");
      const catalog = result.catalog || {};
      if (catalog.status === "failed" || !Array.isArray(catalog.models)) throw new Error(catalog.message || "读取模型目录失败。");
      state.catalog = catalog;
      state.catalogError = "";
    } catch (error) {
      state.catalogError = error?.message || String(error);
    } finally {
      state.catalogLoading = false;
      renderCrsWeixinPage();
    }
  }

  async function crsWeixinLoadProjects() {
    const state = crsWeixinPageState;
    if (state.projectsLoading) return;
    state.projectsLoading = true;
    renderCrsWeixinPage();
    try {
      const result = await crsWeixinRequest("projects");
      if (!Array.isArray(result.projects)) throw new Error("读取项目列表失败。");
      state.projects = result.projects;
      state.projectsError = "";
    } catch (error) {
      state.projectsError = error?.message || String(error);
    } finally {
      state.projectsLoading = false;
      renderCrsWeixinPage();
    }
  }

  /** 选项目时工作目录跟着换成项目的第一个目录（与管理器一致）。 */
  function crsWeixinProjectPatch(id) {
    const state = crsWeixinPageState;
    const project = (state.projects || []).find((entry) => entry.id === id);
    const root = project?.roots?.[0]?.path;
    return root ? { weixinConnectProjectId: id, weixinConnectWorkDir: root } : { weixinConnectProjectId: id };
  }

  /** 扫码：生成二维码后一直查状态，直到确认、过期、出错或关页（qrGeneration 变了就停）。 */
  async function crsWeixinStartQr() {
    const state = crsWeixinPageState;
    const generation = ++state.qrGeneration;
    state.qr = null;
    const result = await crsWeixinRun("qrStart", {}, "qr");
    if (!result || generation !== state.qrGeneration) return;
    state.qr = result;
    renderCrsWeixinPage();
    while (generation === state.qrGeneration && ["", "wait", "scaned"].includes(state.qr?.qrStatus || "")) {
      await new Promise((resolve) => setTimeout(resolve, 1000));
      if (generation !== state.qrGeneration || !document.querySelector("[data-crs-weixin-panel]")) return;
      let next;
      try {
        next = await crsWeixinRequest("qrStatus");
      } catch (error) {
        if (generation !== state.qrGeneration) return;
        state.qr = null;
        state.error = error?.message || String(error);
        renderCrsWeixinPage();
        return;
      }
      if (generation !== state.qrGeneration) return;
      if (next.qrStatus === "confirmed") {
        state.qr = null;
        crsWeixinNotice(next.message || "微信扫码登录成功，正在启动连接。");
        try {
          state.data = await crsWeixinRequest("state");
        } catch {}
        renderCrsWeixinPage();
        return;
      }
      if (next.qrStatus === "expired") {
        state.qr = null;
        state.error = "二维码已过期，请重新扫码登录。";
        renderCrsWeixinPage();
        return;
      }
      const changed = next.qrStatus !== state.qr?.qrStatus;
      state.qr = next;
      if (changed) renderCrsWeixinPage();
    }
  }

  function crsWeixinCancelQr() {
    const state = crsWeixinPageState;
    state.qrGeneration += 1;
    state.qr = null;
    renderCrsWeixinPage();
  }

  function crsWeixinRow(title, description, control = "", extra = "") {
    return `<div class="crs-row"${extra}>
      <div><div class="crs-row-title">${title}</div>${description ? `<div class="crs-row-description">${description}</div>` : ""}</div>
      ${control ? `<div class="crs-weixin-controls">${control}</div>` : ""}
    </div>`;
  }

  function crsWeixinToggle(field, on, label, disabled = false) {
    const off = disabled || Boolean(crsWeixinPageState.busy);
    return `<button type="button" class="crs-toggle" role="switch" aria-label="${escapeHtml(label)}" aria-checked="${String(on)}" data-enabled="${String(on)}" data-pending="${String(Boolean(crsWeixinPageState.busy))}" data-crs-weixin-toggle="${field}" ${off ? "disabled" : ""}><span></span></button>`;
  }

  function crsWeixinInput(field, value, label, placeholder = "") {
    return `<input class="crs-provider-input crs-service-input crs-weixin-input" type="text" data-crs-weixin-field="${field}" value="${escapeHtml(value || "")}" placeholder="${escapeHtml(placeholder)}" aria-label="${escapeHtml(label)}" title="${escapeHtml(value || "")}" spellcheck="false" autocomplete="off">`;
  }

  /**
   * 和 Codex 原生一样的下拉：胶囊按钮 + 自绘菜单（复用 10-style 的 .crs-menu-*，与供应商页同一套）。
   * 不用原生 select：它的弹出层不跟主题。选中即保存（field 是设置键）。
   */
  function crsWeixinMenu(field, value, options, label) {
    const current = options.find(([id]) => id === value) || options[0] || ["", ""];
    const busy = Boolean(crsWeixinPageState.busy);
    return `<div class="crs-weixin-menu"><button type="button" class="crs-menu-trigger" data-crs-weixin-menu="${escapeHtml(field)}" data-value="${escapeHtml(current[0])}" data-options="${escapeHtml(JSON.stringify(options))}" data-menu-label="${escapeHtml(label)}" aria-haspopup="menu" aria-expanded="false" aria-label="${escapeHtml(label)}：${escapeHtml(current[1])}" title="${escapeHtml(current[1])}" ${busy ? "disabled" : ""}><span class="crs-weixin-menu-label">${escapeHtml(current[1])}</span>${crsMenuIcons.chevron}</button></div>`;
  }

  function crsWeixinOpenMenu(trigger) {
    crsWeixinCloseMenu();
    let options = [];
    try {
      options = JSON.parse(trigger.dataset.options || "[]");
    } catch {}
    const value = trigger.dataset.value || "";
    trigger.setAttribute("aria-expanded", "true");
    trigger.insertAdjacentHTML("afterend", `<div class="crs-menu-popover crs-weixin-menu-popover" role="menu" aria-label="${escapeHtml(trigger.dataset.menuLabel || "")}">${options
      .map(([id, text]) => `<button type="button" class="crs-menu-item" role="menuitemradio" aria-checked="${String(id === value)}" data-crs-weixin-menu-value="${escapeHtml(id)}" title="${escapeHtml(text)}"><span class="crs-menu-item-label">${escapeHtml(text)}</span>${id === value ? crsMenuIcons.check : ""}</button>`)
      .join("")}</div>`);
    window.addEventListener("pointerdown", crsWeixinMenuPointerdown, true);
    const menu = trigger.nextElementSibling;
    (menu?.querySelector('[aria-checked="true"]') || menu?.querySelector(".crs-menu-item"))?.focus({ preventScroll: true });
  }

  function crsWeixinCloseMenu(refocus = false) {
    window.removeEventListener("pointerdown", crsWeixinMenuPointerdown, true);
    const menu = document.querySelector(".crs-weixin-menu-popover");
    if (!menu) return;
    const trigger = menu.previousElementSibling;
    menu.remove();
    trigger?.setAttribute("aria-expanded", "false");
    if (refocus) trigger?.focus({ preventScroll: true });
    if (crsWeixinPageState.renderPending) renderCrsWeixinPage();
  }

  function crsWeixinMenuPointerdown(event) {
    const target = event.target instanceof Element ? event.target : null;
    if (target?.closest(".crs-weixin-menu")) return;
    crsWeixinCloseMenu();
  }

  function crsWeixinChooseMenuItem(item) {
    const trigger = item.closest(".crs-weixin-menu-popover")?.previousElementSibling;
    if (!trigger) return;
    const value = item.dataset.crsWeixinMenuValue || "";
    const changed = value !== (trigger.dataset.value || "");
    crsWeixinCloseMenu(true);
    if (!changed) return;
    const field = trigger.dataset.crsWeixinMenu;
    void crsWeixinSave(field === "weixinConnectProjectId" ? crsWeixinProjectPatch(value) : { [field]: value });
  }

  /** 菜单键盘操作：上下移动、Home / End、回车 / 空格选中、Esc / Tab 收起（与供应商页菜单一致）。 */
  function crsWeixinMenuKeydown(event, menu) {
    const items = Array.from(menu.querySelectorAll(".crs-menu-item"));
    const index = items.indexOf(document.activeElement);
    let next = null;
    if (event.key === "ArrowDown") next = items[(index + 1) % items.length];
    else if (event.key === "ArrowUp") next = items[(index - 1 + items.length) % items.length];
    else if (event.key === "Home") next = items[0];
    else if (event.key === "End") next = items[items.length - 1];
    else if (event.key === "Enter" || event.key === " ") {
      if (index < 0) return;
      event.preventDefault();
      crsWeixinChooseMenuItem(items[index]);
      return;
    } else if (event.key === "Escape" || event.key === "Tab") {
      event.preventDefault();
      crsWeixinCloseMenu(event.key === "Escape");
      return;
    } else {
      return;
    }
    event.preventDefault();
    next?.focus({ preventScroll: true });
  }

  /**
   * Codex 在 document 捕获阶段把按键送进它的输入框（页面盖在上面，字会悄悄进 composer），
   * 所以按键在 window 捕获阶段先接：本页内或焦点在 body 时拦下，自己处理菜单导航和输入框回车。
   * 不在输入框里时带 ⌘ / Ctrl / Alt 的组合键放行给 Codex 快捷键。
   */
  function crsWeixinCaptureKeydown(event) {
    const overlay = document.querySelector("[data-crs-weixin-panel]");
    if (!overlay) return;
    const target = event.target instanceof Element ? event.target : null;
    const inside = Boolean(target && overlay.contains(target));
    const idle = event.target === document.body || event.target === document.documentElement;
    if (!inside && !idle) return;
    const typing = Boolean(target?.matches("input, textarea"));
    if (typing || !(event.metaKey || event.ctrlKey || event.altKey)) event.stopPropagation();
    const menu = document.querySelector(".crs-weixin-menu-popover");
    if (menu) {
      crsWeixinMenuKeydown(event, menu);
      return;
    }
    if (typing && event.key === "Enter") {
      event.preventDefault();
      target.blur();
    } else if (typing && event.key === "Escape") {
      // 放弃这次输入：恢复成已保存的值。
      const saved = crsWeixinPageState.data?.settings?.[target.getAttribute("data-crs-weixin-field")];
      if (typeof saved === "string") target.value = saved;
      target.blur();
    }
  }

  /** 输入框改完（失焦、回车）才保存；没变就不提交。 */
  function crsWeixinHandleChange(event) {
    const input = event.target instanceof Element ? event.target.closest("[data-crs-weixin-field]") : null;
    if (!input) return;
    const field = input.getAttribute("data-crs-weixin-field");
    const value = input.value.trim();
    // 要重置的联系人 ID 不是设置，只记下来给「重置」按钮用。
    if (field === "resetPeer") {
      crsWeixinPageState.resetPeer = value;
      return;
    }
    const saved = crsWeixinPageState.data?.settings?.[field] ?? "";
    if (value === saved) return;
    void crsWeixinSave({ [field]: value });
  }

  function crsWeixinModelOptions(state, settings) {
    const catalog = state.catalog;
    const models = Array.isArray(catalog?.models) ? catalog.models : [];
    const metadata = catalog?.modelMetadata || {};
    const inherited = catalog?.model || catalog?.default_model || "";
    const model = settings.weixinConnectModel || "";
    const display = (slug) => metadata[slug]?.displayName || slug;
    const modelOptions = [
      ["", `继承 Codex 默认模型${inherited ? ` (${display(inherited)})` : ""}`],
      ...(model && !models.includes(model) ? [[model, `${model} (${catalog && !state.catalogError ? "不可用" : "当前值"})`]] : []),
      ...models.map((slug) => [slug, display(slug)]),
    ];
    const effective = model || inherited;
    const efforts = Array.from(new Set((metadata[effective]?.supportedReasoningEfforts || [])
      .map((entry) => entry?.reasoningEffort)
      .filter(Boolean)));
    const effort = settings.weixinConnectReasoningEffort || "";
    const effortOptions = [
      ["", "继承推理强度"],
      ...(effort && !efforts.includes(effort) ? [[effort, `${effort} (${catalog && !state.catalogError ? "不可用" : "当前值"})`]] : []),
      ...efforts.map((value) => [value, value]),
    ];
    const hint = state.catalogError
      || (catalog && model && !models.includes(model) ? "当前模型已不在可用模型目录中，请重新选择。" : "")
      || (catalog && effort && !efforts.includes(effort) ? "当前模型不支持已选推理强度，请重新选择或继承。" : "")
      || (catalog && !models.length ? "当前没有可用模型，请检查供应商配置。" : "")
      || "微信里的新会话用这个模型；推理强度跟着模型走。";
    return { modelOptions, effortOptions, hint };
  }

  function crsWeixinProjectOptions(state, settings) {
    const projects = Array.isArray(state.projects) ? state.projects : [];
    const id = settings.weixinConnectProjectId || "";
    const missing = Boolean(id && !projects.some((project) => project.id === id));
    const options = [
      ["", "不归属项目"],
      ...(missing ? [[id, `${id} (${state.projects && !state.projectsError ? "不可用" : "当前值"})`]] : []),
      ...projects.map((project) => [project.id, project.name || project.id]),
    ];
    const hint = state.projectsError
      || (state.projects && missing ? "当前项目已不在项目列表中，请重新选择。" : "")
      || (state.projects ? "新会话归到 Codex 里的哪个项目；选项目会把工作目录换成它的目录。" : "新会话归到 Codex 里的哪个项目；点「刷新」读取项目列表。");
    return { options, hint };
  }

  /** 整页 HTML（纯函数，便于测试）。 */
  function crsWeixinPageHtml(state, inManager) {
    const data = state.data;
    const busy = Boolean(state.busy);
    // 页面名在 CR-Switch 左栏里，分组挂在它下面（installCrsEmbeddedNav），右边每组第一节的标题就是大标题。
    const bannerText = state.error || (data?.connection?.state === "error" ? data.connection.message : "");
    const banner = [
      data?.previousMobilePairing && !data.settings?.loggedIn ? '<div class="crs-remote-banner" role="status">升级后请用微信重新扫码登录。</div>' : "",
      bannerText ? `<div class="crs-remote-banner" data-tone="warn" role="alert">${escapeHtml(bannerText)}</div>` : "",
      state.notice ? `<div class="crs-remote-banner" data-tone="ok" role="status">${escapeHtml(state.notice)}</div>` : "",
    ].join("");
    if (!data) {
      return `${banner}<div class="crs-provider-empty">${busy ? "正在读取…" : '<button type="button" class="crs-action-button" data-crs-weixin-action="reload">重试</button>'}</div>`;
    }
    const settings = data.settings || {};
    const connection = data.connection || {};
    const runtime = connection.state || "stopped";
    const running = ["starting", "running", "retrying"].includes(runtime);
    const stopping = runtime === "stopping";
    const loggedIn = Boolean(settings.loggedIn);
    const account = connection.accountId || settings.weixinConnectAccountId || "未登录";
    const peer = connection.lastPeerId || "暂无";
    const message = connection.message || "微信连接未启动。";
    const tone = runtime === "running" ? "active" : runtime === "error" ? "off" : "";
    const primary = !loggedIn
      ? `<button type="button" class="crs-action-button" data-primary="true" data-crs-weixin-action="qrStart" ${busy ? "disabled" : ""}>${state.busy === "qr" ? "正在生成…" : "扫码登录"}</button>`
      : running || stopping
        ? `<button type="button" class="crs-action-button" data-crs-weixin-action="stop" ${busy || stopping ? "disabled" : ""}>${stopping || state.busy === "stop" ? "正在停止" : "停止"}</button>`
        : `<button type="button" class="crs-action-button" data-primary="true" data-crs-weixin-action="start" ${busy ? "disabled" : ""}>${state.busy === "start" ? "正在启动" : "启动"}</button>`;
    const relogin = loggedIn ? `<button type="button" class="crs-action-button" data-crs-weixin-action="qrStart" ${busy ? "disabled" : ""}>重新登录</button>` : "";
    const ellipsis = (label, value) => `<span class="crs-weixin-meta">${label} <code class="crs-weixin-ellipsis" title="${escapeHtml(value)}">${escapeHtml(value)}</code></span>`;
    const statusSection = `<section class="crs-settings-section" aria-label="连接">
      <h2 class="crs-settings-section-title">连接</h2>
      <div class="crs-settings-card">
        ${crsWeixinRow("个人微信连接",
          `<span class="crs-weixin-ellipsis crs-weixin-status-message" title="${escapeHtml(message)}">${escapeHtml(message)}</span>
          <span class="crs-weixin-meta-line">${ellipsis("账号", account)}<span class="crs-weixin-meta">已处理消息 <b>${Number(connection.processedMessages) || 0}</b></span>${ellipsis("最近联系人", peer)}</span>`,
          `<span class="crs-provider-badge" data-tone="${tone}" data-crs-weixin-state="${escapeHtml(runtime)}">${escapeHtml(crsWeixinStateLabels[runtime] || runtime)}</span>${primary}${relogin}`)}
        ${crsWeixinRow("在手机上用", "微信连接由 CR-Switch 管理工具托管：Codex 没开着也能在微信里发消息给 Codex。")}
      </div>
    </section>`;
    const qr = state.qr;
    const qrSection = qr?.qrContent ? `<section class="crs-settings-section" aria-label="微信扫码登录">
      <h2 class="crs-settings-section-title">${qr.qrStatus === "scaned" ? "已扫码，请在手机上确认" : "微信扫码登录"}</h2>
      <div class="crs-settings-card crs-weixin-qr-card">
        ${qr.qrSvg ? `<div class="crs-remote-qr crs-weixin-qr" data-crs-weixin-qr="true">${qrImage(qr.qrSvg)}</div>` : ""}
        <div class="crs-weixin-qr-side">
          <div class="crs-row-description">用手机微信扫码，或在手机微信里打开登录链接完成确认。</div>
          <code class="crs-weixin-qr-link" title="${escapeHtml(qr.qrContent)}">${escapeHtml(qr.qrContent)}</code>
          <div class="crs-weixin-controls">
            <button type="button" class="crs-action-button" data-crs-weixin-action="openQr">打开登录链接</button>
            <button type="button" class="crs-action-button" data-crs-weixin-action="copyQr">${state.copied ? "已复制" : "复制链接"}</button>
            <button type="button" class="crs-action-button" data-crs-weixin-action="cancelQr">取消</button>
          </div>
        </div>
      </div>
    </section>` : "";
    const { modelOptions, effortOptions, hint } = crsWeixinModelOptions(state, settings);
    const project = crsWeixinProjectOptions(state, settings);
    const sessionSection = `<section class="crs-settings-section" aria-label="对话">
      <h2 class="crs-settings-section-title">对话</h2>
      <div class="crs-settings-card">
        ${crsWeixinRow("允许的微信用户 ID", "每个微信联系人会映射到独立的 Codex 会话；多个用逗号分隔。",
          crsWeixinInput("weixinConnectAllowFrom", settings.weixinConnectAllowFrom, "允许的微信用户 ID", "user@im.wechat"))}
        ${crsWeixinRow("工作目录", "新会话在这个目录里工作。",
          crsWeixinInput("weixinConnectWorkDir", settings.weixinConnectWorkDir, "工作目录", "输入工作目录的完整路径"))}
        ${crsWeixinRow("新会话项目", escapeHtml(project.hint),
          `${crsWeixinMenu("weixinConnectProjectId", settings.weixinConnectProjectId || "", project.options, "新会话项目")}<button type="button" class="crs-action-button" data-crs-weixin-action="projects" ${state.projectsLoading ? "disabled" : ""}>${state.projectsLoading ? "读取中…" : "刷新"}</button>`)}
        ${crsWeixinRow("模型", escapeHtml(hint),
          `${crsWeixinMenu("weixinConnectModel", settings.weixinConnectModel || "", modelOptions, "模型")}${crsWeixinMenu("weixinConnectReasoningEffort", settings.weixinConnectReasoningEffort || "", effortOptions, "推理强度")}<button type="button" class="crs-action-button" data-crs-weixin-action="catalog" ${state.catalogLoading ? "disabled" : ""}>${state.catalogLoading ? "读取中…" : "刷新"}</button>`)}
        ${crsWeixinRow("重置联系人会话", "下一条消息开启新会话，原历史保留。",
          `${crsWeixinInput("resetPeer", state.resetPeer, "需要重置的联系人 ID", connection.lastPeerId || "联系人 ID")}<button type="button" class="crs-action-button" data-crs-weixin-action="resetSession" ${busy || !loggedIn ? "disabled" : ""}>${state.busy === "resetSession" ? "正在重置…" : "重置"}</button>`)}
      </div>
    </section>`;
    const remoteRunning = Boolean(data.remoteControlRunning);
    const jiajiaSection = `<section class="crs-settings-section" aria-label="加加">
      <h2 class="crs-settings-section-title">加加<span class="crs-provider-badge crs-weixin-title-badge" data-tone="${remoteRunning ? "active" : ""}" data-crs-weixin-remote="${String(remoteRunning)}">${remoteRunning ? "远程控制已开" : "远程控制未开"}</span></h2>
      <div class="crs-settings-card">
        ${crsWeixinRow("微信默认模式", remoteRunning
          ? "没单独选过的联系人用这个模式；在微信里发 /加加 或 /直连 可单独切换。"
          : "加加需要先打开远程控制；没开时消息先按直连处理。",
          `${remoteRunning ? "" : '<button type="button" class="crs-action-button" data-crs-weixin-action="openRemote">打开远程控制</button>'}${crsWeixinMenu("weixinConnectDefaultMode", settings.weixinConnectDefaultMode || "jiajia", crsWeixinModeOptions, "微信默认模式")}`)}
        ${crsWeixinRow("推送到微信", "没在对话时，加加的审批卡片和提醒也发到微信；回复数字即可审批。",
          crsWeixinToggle("weixinConnectPushToWeixin", Boolean(settings.weixinConnectPushToWeixin), "推送到微信"))}
      </div>
    </section>`;
    const allowFrom = String(settings.weixinConnectAllowFrom || "").split(",").map((peerId) => peerId.trim());
    const outboundOn = Boolean(settings.weixinConnectAllowOutboundAttachments);
    const outboundBlocked = !outboundOn && (!allowFrom.some(Boolean) || allowFrom.includes("*") || !String(settings.weixinConnectWorkDir || "").trim());
    const permissionSection = `<section class="crs-settings-section" aria-label="权限">
      <h2 class="crs-settings-section-title">权限</h2>
      <div class="crs-settings-card">
        ${crsWeixinRow("允许微信专注操作桌面会话", "远程控制关闭时，仅在此项开启后，已扫码绑定的微信用户仍可进入桌面会话、发消息和处理审批。不会开启网页访问。",
          crsWeixinToggle("weixinFocusEnabled", Boolean(data.weixinFocusEnabled), "允许微信专注操作桌面会话"))}
        ${crsWeixinRow("沙箱权限", "Codex 在工作目录里能做什么。",
          crsWeixinMenu("weixinConnectSandbox", settings.weixinConnectSandbox || "read-only", crsWeixinSandboxOptions, "沙箱权限"))}
        ${crsWeixinRow("工作区附件回传", outboundBlocked ? "先填允许的微信用户 ID（不能是 *）并填好工作目录，才能打开。" : "允许向指定微信用户回传工作区文件。",
          crsWeixinToggle("weixinConnectAllowOutboundAttachments", outboundOn, "允许向指定微信用户回传工作区文件", outboundBlocked))}
      </div>
    </section>`;
    const moreSection = `<section class="crs-settings-section" aria-label="更多设置">
      <h2 class="crs-settings-section-title">更多设置</h2>
      <div class="crs-settings-card">
        ${crsWeixinRow(
          inManager ? "微信高级设置" : "登录凭据、连接参数、Codex CLI 路径",
          inManager ? "扫码后会自动填写登录凭据。需要时可修改 iLink 地址、路由标识和 Codex CLI 路径。" : "登录凭据和账号扫码后自动填好，一般不用改；要手动改它们、iLink 地址或 Codex CLI 路径，到 CR-Switch 管理工具的微信连接页。",
          `<button type="button" class="crs-action-button" data-crs-weixin-action="openManager">${inManager ? "打开设置" : "打开管理工具"}</button>`)}
      </div>
    </section>`;
    return `${banner}${crsSectionGroupHtml("connection", `${statusSection}${qrSection}${moreSection}`)}${crsSectionGroupHtml("session", sessionSection)}${crsSectionGroupHtml("jiajia", jiajiaSection)}${crsSectionGroupHtml("permission", permissionSection)}`;
  }

  /** 正在编辑输入框或开着菜单时不重绘（会丢输入、收掉菜单），等编辑完再补画。 */
  function crsWeixinEditing(panel) {
    const active = document.activeElement;
    return Boolean(panel.querySelector(".crs-weixin-menu-popover")
      || (active instanceof Element && panel.contains(active) && active.matches("[data-crs-weixin-field]")));
  }

  function renderCrsWeixinPage(force = false) {
    const panel = document.querySelector("[data-crs-weixin-panel]");
    if (!panel) return;
    const state = crsWeixinPageState;
    // 保存期间用户已经点进了另一个输入框：照常重绘，但把焦点、光标和没提交的内容放回去。
    const active = document.activeElement;
    const field = active instanceof Element && panel.contains(active) ? active.getAttribute("data-crs-weixin-field") : null;
    if (!force && panel.querySelector(".crs-weixin-menu-popover")) {
      state.renderPending = true;
      return;
    }
    state.renderPending = false;
    const draft = field ? { value: active.value, start: active.selectionStart, end: active.selectionEnd } : null;
    const body = panel.closest(".crs-modal-body");
    const scroll = body?.scrollTop || 0;
    panel.innerHTML = crsWeixinPageHtml(state, document.body.hasAttribute("data-crs-mobile-settings"));
    if (body) body.scrollTop = scroll;
    if (field && draft) {
      const next = panel.querySelector(`[data-crs-weixin-field="${field}"]`);
      if (next) {
        next.value = draft.value;
        next.focus({ preventScroll: true });
        try {
          next.setSelectionRange(draft.start, draft.end);
        } catch {}
      }
    }
  }

  async function crsWeixinHandleClick(event) {
    const target = event.target instanceof Element ? event.target : event.target?.parentElement;
    if (!target) return;
    const item = target.closest(".crs-weixin-menu-popover .crs-menu-item");
    if (item) {
      crsWeixinChooseMenuItem(item);
      return;
    }
    const trigger = target.closest("[data-crs-weixin-menu]");
    if (trigger) {
      if (trigger.disabled) return;
      if (trigger.getAttribute("aria-expanded") === "true") crsWeixinCloseMenu();
      else crsWeixinOpenMenu(trigger);
      return;
    }
    const toggle = target.closest("[data-crs-weixin-toggle]");
    if (toggle) {
      if (toggle.disabled) return;
      const field = toggle.getAttribute("data-crs-weixin-toggle");
      const enabled = toggle.getAttribute("aria-checked") !== "true";
      if (field === "weixinFocusEnabled") await crsWeixinRun("setWeixinFocus", { enabled });
      else await crsWeixinSave({ [field]: enabled });
      return;
    }
    const button = target.closest("[data-crs-weixin-action]");
    if (!button || button.disabled) return;
    const state = crsWeixinPageState;
    const action = button.getAttribute("data-crs-weixin-action");
    switch (action) {
      case "reload":
        await crsWeixinRun("state", {}, "load");
        return;
      case "qrStart":
        await crsWeixinStartQr();
        return;
      case "cancelQr":
        crsWeixinCancelQr();
        return;
      case "openQr":
        if (state.qr?.qrContent) {
          try { await postJson("/mobile/open-link", { kind: "weixin", url: state.qr.qrContent }); }
          catch (error) { state.error = error?.message || String(error); renderCrsWeixinPage(); }
        }
        return;
      case "copyQr":
        if (!state.qr?.qrContent) return;
        try {
          await navigator.clipboard.writeText(state.qr.qrContent);
          state.copied = true;
          renderCrsWeixinPage();
          setTimeout(() => { state.copied = false; renderCrsWeixinPage(); }, 1500);
        } catch (error) {
          state.error = `复制失败：${error?.message || error}`;
          renderCrsWeixinPage();
        }
        return;
      case "start":
      case "stop":
        await crsWeixinRun(action);
        return;
      case "catalog":
        await crsWeixinLoadCatalog();
        return;
      case "projects":
        await crsWeixinLoadProjects();
        return;
      case "resetSession": {
        // 打完字直接点按钮时，输入框失焦的 change 先于 click，resetPeer 已记下。
        if (!state.resetPeer) {
          state.error = "请填写需要重置的微信联系人 ID。";
          renderCrsWeixinPage();
          return;
        }
        if (await crsWeixinRun("resetSession", { peerId: state.resetPeer })) {
          state.resetPeer = "";
          renderCrsWeixinPage();
        }
        return;
      }
      case "openRemote":
        openCrsRemoteControlPage();
        return;
      case "openManager": {
        const result = await postJson("/manager/open", { page: "weixin" });
        if (result?.status !== "ok") {
          state.error = result?.message || "打开 CR-Switch 管理工具失败";
          renderCrsWeixinPage();
        }
        return;
      }
      default:
    }
  }

  /** 连接状态（启动中 → 运行中、处理了几条消息）、别处（管理器）改了设置：静默刷新。 */
  function crsWeixinPoll() {
    const state = crsWeixinPageState;
    const panel = document.querySelector("[data-crs-weixin-panel]");
    if (!panel || state.busy || document.hidden) return;
    void crsWeixinRequest("state").then((data) => {
      if (state.busy) return;
      const before = JSON.stringify(state.data);
      state.data = data;
      if (JSON.stringify(data) === before) return;
      if (crsWeixinEditing(panel)) state.renderPending = true;
      else renderCrsWeixinPage();
    }).catch(() => {});
  }

  /** 左栏目录：页面里的左栏和图标栏悬浮卡片共用。 */
  const crsWeixinSectionNav = {
    title: "微信连接",
    groups: [
      { id: "connection", label: "连接", icon: "core" },
      { id: "session", label: "对话", icon: "chat" },
      { id: "jiajia", label: "加加", icon: "pet" },
      { id: "permission", label: "权限", icon: "feature-lab" },
    ],
  };

  function openCrsWeixinConnectPage() {
    const overlay = runtime.beginPage("weixin", crsWeixinSectionNav);
    const panel = document.createElement("div");
    panel.className = "crs-panel crs-settings";
    panel.setAttribute("data-crs-weixin-panel", "true");
    overlay.appendChild(panel);
    overlay.addEventListener("click", (event) => { void crsWeixinHandleClick(event); });
    overlay.addEventListener("change", crsWeixinHandleChange);
    // 输入框失焦后补画轮询期间攒下的变化（没改内容时不会有 change）。
    overlay.addEventListener("focusout", () => setTimeout(() => {
      const panel = document.querySelector("[data-crs-weixin-panel]");
      if (panel && crsWeixinPageState.renderPending && !crsWeixinEditing(panel)) renderCrsWeixinPage();
    }, 0));
    const state = crsWeixinPageState;
    clearInterval(state.pollTimer);
    state.pollTimer = setInterval(crsWeixinPoll, 2500);
    window.removeEventListener("keydown", crsWeixinCaptureKeydown, true);
    window.addEventListener("keydown", crsWeixinCaptureKeydown, true);
    runtime.cleanup = () => {
      clearInterval(state.pollTimer);
      state.pollTimer = null;
      // 停掉扫码轮询；关页前把正在编辑的输入框存掉（节点马上被移除，不会再有 change）。
      state.qrGeneration += 1;
      state.qr = null;
      window.removeEventListener("keydown", crsWeixinCaptureKeydown, true);
      window.removeEventListener("pointerdown", crsWeixinMenuPointerdown, true);
      const editing = document.activeElement;
      if (editing instanceof Element && editing.matches("[data-crs-weixin-field]") && runtime.editedByUser(editing)) crsWeixinHandleChange({ target: editing });
    };
    Object.assign(state, { error: "", notice: "", copied: false, renderPending: false, qr: null, projects: null, projectsError: "", resetPeer: "" });
    renderCrsWeixinPage();
    void crsWeixinRun("state", {}, "load").then(() => {
      if (state.data?.settings?.weixinConnectProjectId) void crsWeixinLoadProjects();
    });
    void crsWeixinLoadCatalog();
  }

  runtime.register("weixin", openCrsWeixinConnectPage);
})();
