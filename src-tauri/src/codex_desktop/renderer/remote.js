(() => {
  const runtime = window.__crsManagementPanel;
  const { postJson, escapeHtml, sectionGroupHtml: crsSectionGroupHtml, qrImage } = runtime;
  const crsAsk = runtime.ask;
  const crsRemoteRoleLabels = { view: "只能查看", message: "可发消息", full: "完全控制" };
  const crsRemoteRoleHints = {
    view: "看会话和输出",
    message: "还能发消息、插话、停止、新建会话",
    full: "还能审批命令、回答提问、改模型和权限",
  };
  const crsRemotePageState = {
    data: null,
    busy: "",
    error: "",
    notice: "",
    pairRole: "message",
    copied: false,
    pollTimer: null,
    tickTimer: null,
    deviceCount: null,
    robots: null,
    robotError: "",
    // 正在配置的机器人：{ provider, webhook, secret, clearSecret, network }，同一时间只配一个；关页即丢掉（含密钥草稿）。
    robotEdit: null,
  };
  const crsRemoteRobotLabels = { dingtalk: "钉钉", feishu: "飞书" };
  const crsRemoteRobotNetworks = [["lan", "局域网"], ["relay", "CloudRelay 公网"], ["tailscale", "Tailscale"], ["none", "仅通知"]];

  async function crsRemoteRequest(action, args = {}) {
    const result = await postJson("/remote-control", { action, ...args });
    if (result?.status !== "ok") throw new Error(result?.message || "远程控制操作失败");
    return result;
  }

  async function crsRemoteRobotRequest(action, provider = null, update = null) {
    const result = await postJson("/remote-control/robots", { action, provider, update });
    if (result?.status !== "ok") throw new Error(result?.message || "机器人操作失败");
    return result;
  }

  async function crsRemoteLoadRobots() {
    const state = crsRemotePageState;
    try {
      state.robots = await crsRemoteRobotRequest("status");
      state.robotError = "";
    } catch (error) {
      state.robotError = error?.message || String(error);
    }
    renderCrsRemotePage();
  }

  async function crsRemoteRobotRun(action, provider, update = null) {
    const state = crsRemotePageState;
    state.busy = "robot";
    state.robotError = "";
    renderCrsRemotePage();
    try {
      state.robots = await crsRemoteRobotRequest(action, provider, update);
      return true;
    } catch (error) {
      state.robotError = error?.message || String(error);
      return false;
    } finally {
      state.busy = "";
      renderCrsRemotePage();
    }
  }

  /** 保存正在配置的机器人：Webhook、密钥留空表示保留已保存的（同管理器）。 */
  async function crsRemoteRobotSave() {
    const state = crsRemotePageState;
    const edit = state.robotEdit;
    if (!edit || state.busy) return;
    const webhook = edit.webhook.trim();
    const secret = edit.secret.trim();
    if (!state.robots?.[edit.provider]?.hasWebhook && !webhook) {
      state.robotError = "请填写机器人 Webhook。";
      renderCrsRemotePage();
      return;
    }
    const update = { ...(webhook ? { webhook } : {}), ...(secret ? { secret } : {}), clearSecret: edit.clearSecret, linkNetwork: edit.network };
    if (await crsRemoteRobotRun("save", edit.provider, update)) {
      state.robotEdit = null;
      renderCrsRemotePage();
    }
  }

  function crsRemoteApply(data) {
    const state = crsRemotePageState;
    const count = Array.isArray(data?.devices) ? data.devices.length : 0;
    if (state.deviceCount != null && count > state.deviceCount) {
      state.notice = `已配对：${data.devices[count - 1]?.name || "新设备"}`;
      setTimeout(() => {
        if (state.notice.startsWith("已配对")) {
          state.notice = "";
          renderCrsRemotePage();
        }
      }, 4000);
    }
    state.deviceCount = count;
    state.data = data;
  }

  async function crsRemoteRun(action, args = {}, busy = action) {
    const state = crsRemotePageState;
    state.busy = busy;
    state.error = "";
    renderCrsRemotePage();
    try {
      crsRemoteApply(await crsRemoteRequest(action, args));
    } catch (error) {
      state.error = error?.message || String(error);
      try {
        crsRemoteApply(await crsRemoteRequest("status"));
      } catch {}
    } finally {
      state.busy = "";
      renderCrsRemotePage();
    }
  }

  function crsRemoteRelative(seconds) {
    if (!seconds) return "从未";
    const diff = Date.now() / 1000 - seconds;
    if (diff < 90) return "刚刚";
    if (diff < 3600) return `${Math.floor(diff / 60)} 分钟前`;
    if (diff < 86400) return `${Math.floor(diff / 3600)} 小时前`;
    return new Date(seconds * 1000).toLocaleDateString();
  }

  function crsRemoteCountdown(expiresAt) {
    const left = Math.max(0, Math.round(Number(expiresAt || 0) - Date.now() / 1000));
    return { left, text: `${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")}` };
  }

  function crsRemoteToggle(action, on, label) {
    const busy = Boolean(crsRemotePageState.busy);
    return `<button type="button" class="crs-toggle" role="switch" aria-label="${escapeHtml(label)}" aria-checked="${String(on)}" data-enabled="${String(on)}" data-pending="${String(busy)}" data-crs-remote-action="${action}" ${busy ? "disabled" : ""}><span></span></button>`;
  }

  /** 访问方式的短名；配对二维码和地址列表共用。 */
  function crsRemoteLinkKind(kind) {
    if (kind === "tailscale") return "Tailscale";
    if (kind === "relay") return "CloudRelay 公网";
    return "局域网";
  }

  function crsRemoteRow(title, description, control = "", extra = "") {
    return `<div class="crs-row"${extra}>
      <div><div class="crs-row-title">${title}</div>${description ? `<div class="crs-row-description">${description}</div>` : ""}</div>
      ${control ? `<div class="crs-remote-controls">${control}</div>` : ""}
    </div>`;
  }

  /** 三档权限的分段按钮；`target` 是设备 ID，空串表示「添加设备」时选的权限。 */
  function crsRemoteRoleSwitch(current, target = "") {
    const busy = Boolean(crsRemotePageState.busy);
    return `<div class="crs-remote-segmented" role="radiogroup" aria-label="权限">${Object.entries(crsRemoteRoleLabels)
      .map(([role, label]) => `<button type="button" role="radio" aria-checked="${String(role === current)}" data-crs-remote-role="${role}" data-crs-remote-device="${escapeHtml(target)}" title="${escapeHtml(crsRemoteRoleHints[role])}" ${busy ? "disabled" : ""}>${label}</button>`)
      .join("")}</div>`;
  }

  function renderCrsRemotePairing(pairing) {
    if (!pairing) return "";
    const countdown = crsRemoteCountdown(pairing.expiresAt);
    if (countdown.left <= 0) return "";
    const links = Array.isArray(pairing.links) ? pairing.links : [];
    return `<div class="crs-remote-pairing">
      <div class="crs-remote-pairing-head">
        <span>配对码 <strong class="crs-remote-code">${escapeHtml(pairing.code)}</strong> · ${escapeHtml(crsRemoteRoleLabels[pairing.role] || pairing.role)} · <span data-crs-remote-countdown="${Number(pairing.expiresAt)}">${countdown.text}</span></span>
        <button type="button" class="crs-action-button" data-crs-remote-action="cancelPairing">取消</button>
      </div>
      <div class="crs-remote-qrs">${links.map((link) => `<figure>
        ${link.qrSvg ? `<div class="crs-remote-qr">${qrImage(link.qrSvg)}</div>` : ""}
        <figcaption>${crsRemoteLinkKind(link.kind)} · <code>${escapeHtml(link.address)}</code></figcaption>
      </figure>`).join("")}</div>
      <div class="crs-row-description">用手机相机扫码，在打开的页面里确认设备名称即可。扫不了码时，在手机浏览器打开上面的访问地址，再输入配对码。</div>
    </div>`;
  }

  /** 一个机器人：标题行（配置 / 测试 / 开关），配置中时展开 Webhook、签名密钥、会话链接与保存。 */
  function crsRemoteRobotRows(provider, robot) {
    const state = crsRemotePageState;
    const busy = Boolean(state.busy);
    const name = crsRemoteRobotLabels[provider];
    const edit = state.robotEdit?.provider === provider ? state.robotEdit : null;
    const attrs = `data-crs-remote-robot="${provider}"`;
    const toggleOff = busy || !robot.hasWebhook || Boolean(edit);
    const head = crsRemoteRow(name, escapeHtml(robot.lastResult || (robot.hasWebhook ? "已保存机器人" : "尚未配置机器人")),
      `<button type="button" class="crs-action-button" data-crs-remote-action="robotEdit" ${attrs} ${busy ? "disabled" : ""}>${edit ? "取消" : "配置机器人"}</button>${robot.hasWebhook ? `<button type="button" class="crs-action-button" data-crs-remote-action="robotTest" ${attrs} ${busy || edit ? "disabled" : ""}>测试通知</button>` : ""}<button type="button" class="crs-toggle" role="switch" aria-label="${name}通知" aria-checked="${String(Boolean(robot.enabled))}" data-enabled="${String(Boolean(robot.enabled))}" data-pending="${String(busy)}" data-crs-remote-action="robotToggle" ${attrs} ${toggleOff ? "disabled" : ""}><span></span></button>`);
    if (!edit) return head;
    const input = (field, label, placeholder, disabled = false) => `<input class="crs-provider-input crs-service-input crs-remote-robot-input" type="password" data-crs-remote-robot-field="${field}" value="${escapeHtml(edit[field])}" placeholder="${escapeHtml(placeholder)}" aria-label="${escapeHtml(label)}" autocomplete="off" spellcheck="false" ${busy || disabled ? "disabled" : ""}>`;
    const clearSecret = robot.hasSecret
      ? `<button type="button" class="crs-toggle" role="switch" aria-label="清除签名" aria-checked="${String(edit.clearSecret)}" data-enabled="${String(edit.clearSecret)}" data-crs-remote-action="robotClearSecret" ${busy ? "disabled" : ""}><span></span></button><span class="crs-row-description">清除签名</span>`
      : "";
    const networks = `<div class="crs-remote-segmented" role="radiogroup" aria-label="消息中的会话链接">${crsRemoteRobotNetworks
      .map(([id, label]) => `<button type="button" role="radio" aria-checked="${String(id === edit.network)}" data-crs-remote-robot-network="${id}" ${busy ? "disabled" : ""}>${label}</button>`)
      .join("")}</div>`;
    return `${head}
      ${crsRemoteRow("机器人 Webhook", "在群里添加自定义机器人，复制它的 Webhook 地址。如果启用关键词校验，请添加 CR-Switch。",
        input("webhook", `${name} Webhook`, robot.hasWebhook ? "已保存，留空保留" : "https://…"))}
      ${crsRemoteRow("机器人签名密钥", "使用加签的机器人请填写密钥。更换 Webhook 时同时填写新机器人的密钥。",
        `${input("secret", `${name} 机器人签名密钥`, robot.hasSecret ? "已保存，留空保留" : "可选", edit.clearSecret)}${clearSecret}`)}
      ${crsRemoteRow("消息中的会话链接", "手机需能访问所选网络，审批使用已配对设备的完全控制权限。", networks)}
      ${crsRemoteRow("机器人配置", "",
        `${robot.hasWebhook ? `<button type="button" class="crs-action-button" data-crs-remote-action="robotClear" ${attrs} ${busy ? "disabled" : ""}>清除</button>` : ""}<button type="button" class="crs-action-button" data-primary="true" data-crs-remote-action="robotSave" ${busy ? "disabled" : ""}>${state.busy === "robot" ? "正在保存…" : "保存"}</button>`)}`;
  }

  function crsRemoteRobotSection(data) {
    const state = crsRemotePageState;
    const robots = state.robots;
    const reachable = Boolean(data.lan?.running || (data.relay?.enabled && data.relay?.host));
    const note = !data.running ? "打开远程控制后开始监听任务通知。" : !reachable ? "要在手机上打开会话，请启用局域网访问或 CloudRelay 公网访问，并配对设备。" : "";
    const body = robots
      ? ["dingtalk", "feishu"].map((provider) => crsRemoteRobotRows(provider, robots[provider] || {})).join("")
      : crsRemoteRow("机器人", state.robotError ? "读取失败。" : "正在读取…",
        state.robotError ? '<button type="button" class="crs-action-button" data-crs-remote-action="robotReload">重试</button>' : "");
    return `<section class="crs-settings-section" aria-label="钉钉与飞书通知">
      <h2 class="crs-settings-section-title">钉钉与飞书通知</h2>
      ${state.robotError ? `<div class="crs-remote-banner crs-remote-robot-error" data-tone="warn" role="alert">${escapeHtml(state.robotError)}</div>` : ""}
      <div class="crs-settings-card">
        ${crsRemoteRow("任务通知", `任务完成、出错或等待审批时，向选定的群发送状态和会话短编号。启用局域网或 CloudRelay 公网访问后，可从通知打开会话处理审批。${note ? `<br>${note}` : ""}`)}
        ${body}
      </div>
    </section>`;
  }

  function renderCrsRemotePage() {
    const panel = document.querySelector("[data-crs-remote-panel]");
    if (!panel) return;
    const state = crsRemotePageState;
    const data = state.data;
    const busy = Boolean(state.busy);
    // 页面名和「实验」标在 CR-Switch 左栏里，分组挂在它下面（installCrsEmbeddedNav），右边每组第一节的标题就是大标题。
    const banner = [
      data?.previousMobilePairing && !data.devices?.length ? '<div class="crs-remote-banner" role="status">升级后请在此生成新配对码，并用手机重新配对。</div>' : "",
      state.error || data?.error || data?.lan?.error ? `<div class="crs-remote-banner" data-tone="warn" role="alert">${escapeHtml(state.error || data?.error || data?.lan?.error)}</div>` : "",
      state.notice ? `<div class="crs-remote-banner" data-tone="ok" role="status">${escapeHtml(state.notice)}</div>` : "",
    ].join("");
    if (!data) {
      panel.innerHTML = `${banner}<div class="crs-provider-empty">${state.busy ? "正在读取…" : ""}
        ${state.busy ? "" : '<button type="button" class="crs-action-button" data-crs-remote-action="reload">重试</button>'}</div>`;
      return;
    }
    const lan = data.lan || {};
    const devices = Array.isArray(data.devices) ? data.devices : [];
    const url = data.url || "";
    const main = `<section class="crs-settings-section" aria-label="远程控制">
      <h2 class="crs-settings-section-title">远程控制</h2>
      <div class="crs-settings-card">
        ${crsRemoteRow("启用远程控制", `在浏览器或手机上查看 Codex 的会话、发消息、停止，处理命令审批和模型提问，切换模型、权限和计划模式。${data.weixinFocusEnabled && !data.running ? "开启远程控制会中断正在独立后台运行的微信专注轮次。" : ""}`,
          `${data.running ? '<span class="crs-provider-badge" data-tone="active">运行中</span>' : ""}${crsRemoteToggle(data.enabled ? "disable" : "enable", Boolean(data.enabled), "启用远程控制")}`)}
        ${crsRemoteRow("允许微信专注操作桌面会话", "远程控制关闭时，仅在此项开启后，已扫码绑定的微信用户仍可进入桌面会话、发消息和处理审批。不会开启网页访问。",
          crsRemoteToggle("setWeixinFocus", Boolean(data.weixinFocusEnabled), "允许微信专注操作桌面会话"))}
        ${url ? crsRemoteRow("本机访问链接", `<code class="crs-remote-url">${escapeHtml(url.replace(/#token=.*/, "#token=…"))}</code><br>链接里带着访问令牌，拿到链接就能操控 Codex，不要发给别人。`,
          `<button type="button" class="crs-action-button" data-crs-remote-action="copy">${state.copied ? "已复制" : "复制"}</button>
           <button type="button" class="crs-action-button" data-crs-remote-action="openBrowser">在浏览器打开</button>`) : ""}
        ${data.enabled ? crsRemoteRow("更换令牌", "之前打开的本机页面会立刻失效；已配对的手机不受影响。",
          `<button type="button" class="crs-action-button" data-crs-remote-action="resetToken" ${busy ? "disabled" : ""}>更换</button>`) : ""}
      </div>
    </section>`;
    const addresses = Array.isArray(lan.addresses) ? lan.addresses : [];
    const relay = data.relay || {};
    const phones = `<section class="crs-settings-section" aria-label="手机与其它设备">
      <h2 class="crs-settings-section-title">手机与其它设备</h2>
      <div class="crs-settings-card">
        ${!data.enabled ? crsRemoteRow("先启用远程控制", "启用后，同一 Wi-Fi、Tailscale，或经 CloudRelay 的公网地址都能配对访问。",
          `<button type="button" class="crs-action-button" data-crs-remote-action="enable" ${busy ? "disabled" : ""}>启用远程控制</button>`) : ""}
        ${data.enabled ? crsRemoteRow("允许局域网访问", "同一 Wi-Fi 或同一 Tailscale 网络里的设备经 HTTPS 访问，只有配对过的设备能用。",
          `${lan.running ? `<span class="crs-provider-badge" data-tone="active">端口 ${Number(lan.port)}</span>` : ""}${crsRemoteToggle(lan.enabled ? "disableLan" : "enableLan", Boolean(lan.enabled), "允许局域网访问")}`) : ""}
        ${data.enabled ? crsRemoteRow("通过CloudRelay公网访问", "不在同一 Wi-Fi、也没有 Tailscale 时，用分配到这台电脑的 <code>.remote.cloudrelay.cn</code> HTTPS 地址访问。请求经 CloudRelay 服务器转发，只有配对过的设备能用。",
          `${relay.connected ? '<span class="crs-provider-badge" data-tone="active">已连接</span>' : relay.enabled ? '<span class="crs-provider-badge" data-tone="warn">正在连接</span>' : ""}${crsRemoteToggle(relay.enabled ? "disableRelay" : "enableRelay", Boolean(relay.enabled), "通过CloudRelay公网访问")}`) : ""}
        ${lan.running ? `
          ${crsRemoteRow("局域网访问地址", addresses.length
            ? addresses.map((item) => `<span class="crs-remote-address"><code>${escapeHtml(item.url)}</code><span class="crs-provider-badge">${crsRemoteLinkKind(item.kind)}</span></span>`).join("")
            : "没有找到可用的网络地址，检查一下是否连着 Wi-Fi。")}
          ${lan.fingerprint ? crsRemoteRow("证书指纹", `<code class="crs-remote-fingerprint">${escapeHtml(lan.fingerprint)}</code><br>证书是这台电脑自己签的，手机第一次打开会提示不受信任。可以在浏览器的证书详情里核对这串指纹，一致再继续访问。`) : ""}` : ""}
        ${relay.enabled && relay.host ? crsRemoteRow("公网访问地址", `<span class="crs-remote-address"><code>${escapeHtml(relay.url || `https://${relay.host}/`)}</code><span class="crs-provider-badge">CloudRelay</span></span><br>公网入口会一起放进下面的配对二维码，用手机蜂窝网络扫码就能验证。`) : ""}
        ${relay.enabled && relay.error ? crsRemoteRow("公网访问状态", `<span class="crs-remote-address">${escapeHtml(relay.error)}</span>`) : ""}
        ${(data.enabled && (lan.running || (relay.enabled && relay.host))) ? crsRemoteRow("添加设备", "选好权限后生成一次性配对码（5 分钟内有效），用手机相机扫码打开，确认后即配对完成。",
          `${crsRemoteRoleSwitch(state.pairRole)}<button type="button" class="crs-action-button" data-crs-remote-action="startPairing" ${busy ? "disabled" : ""}>${data.pairing ? "重新生成" : "生成配对码"}</button>`)
          + renderCrsRemotePairing(data.pairing) : ""}
      </div>
    </section>`;
    const deviceList = devices.length ? `<section class="crs-settings-section" aria-label="已配对设备">
      <h2 class="crs-settings-section-title">已配对设备（${devices.length}）</h2>
      <div class="crs-settings-card">
        ${devices.map((device) => crsRemoteRow(escapeHtml(device.name),
          `最近活动 ${crsRemoteRelative(device.lastSeenAt)}${device.lastAddress ? ` · ${escapeHtml(device.lastAddress)}` : ""}`,
          `${crsRemoteRoleSwitch(device.role, device.id)}<button type="button" class="crs-action-button" data-crs-remote-action="revoke" data-crs-remote-device="${escapeHtml(device.id)}" data-crs-remote-name="${escapeHtml(device.name)}" ${busy ? "disabled" : ""}>移除</button>`)).join("")}
      </div>
    </section>` : "";
    const help = `<section class="crs-settings-section" aria-label="使用说明">
      <h2 class="crs-settings-section-title">使用说明</h2>
      <div class="crs-settings-card">
        ${crsRemoteRow("会话在这里执行", "手机上的操作都落到这个 Codex 里。没打开的会话，手机发消息时会自动在这里打开。")}
        ${crsRemoteRow("审批与提问", "命令审批、模型提问会同时出现在这里和手机上，任一端处理即可。")}
        ${crsRemoteRow("不在同一网络时", "打开「通过CloudRelay公网访问」，用手机蜂窝网络扫码就能连上，不要求和电脑在同一个 Wi-Fi。也可以两边都装 Tailscale 走自己的私有网络，那样不经过 CloudRelay 服务器。")}
        ${crsRemoteRow("提醒", "手机页面开着时，需要审批、模型提问或一轮跑完会用标题、振动和系统通知提醒；页面关掉后收不到。")}
      </div>
    </section>`;
    // 轮询重绘时正在填机器人 Webhook / 密钥：草稿在 robotEdit 里，重绘后把焦点和光标放回去。
    const active = document.activeElement;
    const field = active instanceof Element && panel.contains(active) ? active.getAttribute("data-crs-remote-robot-field") : null;
    const selection = field ? [active.selectionStart, active.selectionEnd] : null;
    const scroll = panel.closest(".crs-modal-body")?.scrollTop || 0;
    panel.innerHTML = `${banner}${crsSectionGroupHtml("remote", main)}${crsSectionGroupHtml("devices", `${phones}${deviceList}`)}${crsSectionGroupHtml("notify", crsRemoteRobotSection(data))}${crsSectionGroupHtml("help", help)}`;
    const body = panel.closest(".crs-modal-body");
    if (body) body.scrollTop = scroll;
    const next = field ? panel.querySelector(`[data-crs-remote-robot-field="${field}"]`) : null;
    if (next && !next.disabled) {
      next.focus({ preventScroll: true });
      try {
        next.setSelectionRange(...selection);
      } catch {}
    }
  }

  async function crsRemoteHandleClick(event) {
    const target = event.target instanceof Element ? event.target : event.target?.parentElement;
    const state = crsRemotePageState;
    const roleButton = target?.closest("[data-crs-remote-role]");
    if (roleButton && !roleButton.disabled) {
      const role = roleButton.getAttribute("data-crs-remote-role");
      const deviceId = roleButton.getAttribute("data-crs-remote-device") || "";
      if (!deviceId) {
        state.pairRole = role;
        renderCrsRemotePage();
        return;
      }
      const device = state.data?.devices?.find((item) => item.id === deviceId);
      if (device && device.role !== role) await crsRemoteRun("setDeviceRole", { id: deviceId, role });
      return;
    }
    const networkButton = target?.closest("[data-crs-remote-robot-network]");
    if (networkButton && !networkButton.disabled && state.robotEdit) {
      state.robotEdit.network = networkButton.getAttribute("data-crs-remote-robot-network");
      renderCrsRemotePage();
      return;
    }
    const button = target?.closest("[data-crs-remote-action]");
    if (!button || button.disabled) return;
    const action = button.getAttribute("data-crs-remote-action");
    const provider = button.getAttribute("data-crs-remote-robot") || "";
    const robot = state.robots?.[provider] || {};
    switch (action) {
      case "robotReload":
        await crsRemoteLoadRobots();
        return;
      case "robotEdit":
        state.robotError = "";
        state.robotEdit = state.robotEdit?.provider === provider
          ? null
          : { provider, webhook: "", secret: "", clearSecret: false, network: robot.linkNetwork || "lan" };
        renderCrsRemotePage();
        document.querySelector('[data-crs-remote-robot-field="webhook"]')?.focus({ preventScroll: true });
        return;
      case "robotClearSecret":
        if (!state.robotEdit) return;
        state.robotEdit.clearSecret = !state.robotEdit.clearSecret;
        if (state.robotEdit.clearSecret) state.robotEdit.secret = "";
        renderCrsRemotePage();
        return;
      case "robotSave":
        await crsRemoteRobotSave();
        return;
      case "robotTest":
        await crsRemoteRobotRun("test", provider);
        return;
      case "robotToggle":
        await crsRemoteRobotRun("save", provider, { enabled: !robot.enabled });
        return;
      case "robotClear": {
        const answer = await crsAsk({
          title: `清除${crsRemoteRobotLabels[provider] || ""}机器人配置？`,
          message: "清除后将停止向这个机器人推送。",
          options: [{ value: "clear", label: "清除" }],
        });
        if (answer && await crsRemoteRobotRun("clear", provider)) {
          state.robotEdit = null;
          renderCrsRemotePage();
        }
        return;
      }
      case "reload":
        await crsRemoteRun("status", {}, "load");
        return;
      case "copy": {
        if (!state.data?.url) return;
        try {
          await navigator.clipboard.writeText(state.data.url);
          state.copied = true;
          renderCrsRemotePage();
          setTimeout(() => { state.copied = false; renderCrsRemotePage(); }, 1500);
        } catch (error) {
          state.error = `复制失败：${error?.message || error}`;
          renderCrsRemotePage();
        }
        return;
      }
      case "openBrowser":
        if (state.data?.url) {
          try { await postJson("/mobile/open-link", { kind: "remote" }); }
          catch (error) { state.error = error?.message || String(error); renderCrsRemotePage(); }
        }
        return;
      case "startPairing":
        await crsRemoteRun("startPairing", { role: state.pairRole });
        return;
      case "setWeixinFocus":
        await crsRemoteRun("setWeixinFocus", { enabled: !state.data?.weixinFocusEnabled });
        return;
      case "revoke": {
        const name = button.getAttribute("data-crs-remote-name") || "这台设备";
        const answer = await crsAsk({
          title: `移除「${name}」？`,
          message: "移除后这台设备立刻无法访问，要再用需重新配对。",
          options: [{ value: "remove", label: "移除" }],
        });
        if (answer) await crsRemoteRun("revokeDevice", { id: button.getAttribute("data-crs-remote-device") || "" });
        return;
      }
      case "enable":
      case "disable":
      case "enableLan":
      case "disableLan":
      case "enableRelay":
      case "disableRelay":
      case "resetToken":
      case "cancelPairing":
        await crsRemoteRun(action);
        return;
      default:
    }
  }

  /** 手机配上、设备活动、别处（管理器）改了开关：静默刷新；倒计时每秒走。 */
  function crsRemotePoll() {
    const state = crsRemotePageState;
    if (!document.querySelector("[data-crs-remote-panel]") || state.busy || document.hidden) return;
    void crsRemoteRequest("status").then((data) => {
      if (state.busy) return;
      const before = JSON.stringify(state.data);
      crsRemoteApply(data);
      if (JSON.stringify(state.data) !== before) renderCrsRemotePage();
    }).catch(() => {});
  }

  function crsRemoteTick() {
    document.querySelectorAll("[data-crs-remote-countdown]").forEach((node) => {
      const countdown = crsRemoteCountdown(node.getAttribute("data-crs-remote-countdown"));
      node.textContent = countdown.text;
      if (countdown.left <= 0) renderCrsRemotePage();
    });
  }

  /** 机器人输入框的草稿记进 robotEdit，轮询重绘不丢。 */
  function crsRemoteHandleInput(event) {
    const input = event.target instanceof Element ? event.target.closest("[data-crs-remote-robot-field]") : null;
    const edit = crsRemotePageState.robotEdit;
    if (input && edit) edit[input.getAttribute("data-crs-remote-robot-field")] = input.value;
  }

  /**
   * Codex 在 document 捕获阶段把按键送进它的输入框，所以在 window 捕获阶段先接住机器人输入框里的按键；
   * 回车保存，Esc 取消配置。
   */
  function crsRemoteCaptureKeydown(event) {
    const target = event.target instanceof Element ? event.target : null;
    if (!target?.matches("[data-crs-remote-robot-field]") || !target.closest("[data-crs-remote-panel]")) return;
    event.stopPropagation();
    if (event.key === "Enter") {
      event.preventDefault();
      void crsRemoteRobotSave();
    } else if (event.key === "Escape") {
      event.preventDefault();
      crsRemotePageState.robotEdit = null;
      renderCrsRemotePage();
    }
  }

  /** 左栏目录：页面里的左栏和图标栏悬浮卡片共用。 */
  const crsRemoteSectionNav = {
    title: "远程控制",
    titleHtml: '远程控制<em class="crs-feature-tag" data-tone="experimental">实验</em>',
    groups: [
      { id: "remote", label: "远程控制", icon: "core" },
      { id: "devices", label: "手机与其它设备", icon: "standalone" },
      { id: "notify", label: "钉钉与飞书通知", icon: "chat" },
      { id: "help", label: "使用说明", icon: "tools" },
    ],
  };

  function openCrsRemoteControlPage() {
    const overlay = runtime.beginPage("remote", crsRemoteSectionNav);
    const panel = document.createElement("div");
    panel.className = "crs-panel crs-settings";
    panel.setAttribute("data-crs-remote-panel", "true");
    overlay.appendChild(panel);
    overlay.addEventListener("click", (event) => { void crsRemoteHandleClick(event); });
    overlay.addEventListener("input", crsRemoteHandleInput);
    const state = crsRemotePageState;
    clearInterval(state.pollTimer);
    clearInterval(state.tickTimer);
    state.pollTimer = setInterval(crsRemotePoll, 2500);
    state.tickTimer = setInterval(crsRemoteTick, 1000);
    window.removeEventListener("keydown", crsRemoteCaptureKeydown, true);
    window.addEventListener("keydown", crsRemoteCaptureKeydown, true);
    runtime.cleanup = () => {
      clearInterval(state.pollTimer);
      clearInterval(state.tickTimer);
      state.pollTimer = null;
      state.tickTimer = null;
      state.robotEdit = null;
      window.removeEventListener("keydown", crsRemoteCaptureKeydown, true);
    };
    Object.assign(state, { error: "", notice: "", copied: false, deviceCount: null, robotError: "", robotEdit: null });
    renderCrsRemotePage();
    void crsRemoteRun("status", {}, "load");
    void crsRemoteLoadRobots();
  }

  runtime.register("remote", openCrsRemoteControlPage);
})();
