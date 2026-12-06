(() => {
  const runtime = window.__crsManagementPanel;
  const { escapeHtml, postJson, ask } = runtime;
  function crsProviderCard(title, rows, note = "") {
    return `<section class="crs-provider-group"><div class="crs-provider-section-title">${escapeHtml(title)}</div><div class="crs-provider-card">${rows}</div>${note ? `<div class="crs-provider-group-note">${escapeHtml(note)}</div>` : ""}</section>`;
  }

  /** 卡片里的一行：左边标题（+ 说明），右边控件；stack 为 true 时控件换到下一行铺满（多行文本框用）。 */
  function crsProviderLine(label, control, help = "", stack = false) {
    return `<label class="crs-provider-line"${stack ? ' data-stack="true"' : ""}><span class="crs-provider-line-copy"><span class="crs-provider-line-title">${escapeHtml(label)}</span>${help ? `<span class="crs-provider-line-help">${escapeHtml(help)}</span>` : ""}</span><span class="crs-provider-line-control">${control}</span></label>`;
  }

  const action = (name, label, id = "") => '<button type="button" data-provider-action="' + escapeHtml(name) + '" data-id="' + escapeHtml(id) + '">' + escapeHtml(label) + '</button>';
  const field = (label, name, value = "", type = "text", disabled = false) => crsProviderLine(label,
    '<input type="' + type + '" name="' + name + '" value="' + escapeHtml(value ?? "") + '"' + (disabled ? " disabled" : "") + '>');
  const multiline = (label, name, value, help = "") => crsProviderLine(label, '<textarea name="' + name + '" spellcheck="false">' + escapeHtml(value) + '</textarea>', help, true);

  function select(label, name, options, selected, disabled = false) {
    const choices = [...options];
    if (selected && !choices.some(([value]) => value === selected)) choices.push([selected, selected]);
    return crsProviderLine(label, '<select name="' + name + '"' + (disabled ? ' disabled' : '') + '>' +
      choices.map(([value, text]) => '<option value="' + escapeHtml(value) + '"' + (value === (selected || '') ? ' selected' : '') + '>' +
        escapeHtml(text) + '</option>').join('') + '</select>');
  }

  function endpointRows(options, editable) {
    if (!options.length) return "";
    return '<ul class="crs-provider-list">' + options.map(({ id, label }) =>
      '<li><span>' + escapeHtml(label) + '</span>' +
      (editable ? action("remove-endpoint", "移除", id) : "") + '</li>').join("") + '</ul>';
  }

  function openProviders() {
    const body = runtime.beginPage("providers");
    let draft;
    let formValues;
    let dirty = false;
    let revision = 0;
    let busy = false;
    const message = document.createElement("p");
    message.setAttribute("role", "status");
    const content = document.createElement("div");
    body.append(message, content);
    runtime.canLeave = () => !dirty || window.confirm("离开并放弃未保存的供应商修改？");
    const active = () => body.isConnected;
    const note = (text) => { if (active()) message.textContent = text; };

    async function list() {
      const generation = ++revision;
      const data = await postJson("/providers/list", {});
      if (!active() || generation !== revision) return;
      draft = null;
      formValues = null;
      dirty = false;
      const rows = data.providers.map((p) =>
        '<li>' + action("edit", p.name, p.id) + '<div class="crs-actions">' +
        (p.id === data.current ? '<span>使用中</span>' : action("switch", "使用", p.id)) +
        action("test", "检测连接", p.id) + action("models", "获取模型", p.id) +
        (!p.managed && !p.official && !p.accountManaged ? action("duplicate", "复制", p.id) : "") +
        (p.managed || p.official || p.id === data.current ? "" : action("delete", "删除", p.id)) + '</div></li>'
      ).join("");
      content.innerHTML = '<div class="crs-actions">' + action("add", "添加供应商") + action("reload", "刷新") + '</div><ul class="crs-provider-list">' + rows + '</ul>';
    }

    async function edit(id, scope, duplicate = false, preset = null) {
      const generation = ++revision;
      const data = await postJson("/providers/edit", { ...(id ? { id } : {}), ...(scope ? { scope } : {}), ...(duplicate ? { duplicate: true } : {}), ...(preset !== null ? { preset } : {}) });
      if (!active() || generation !== revision) return;
      draft = data;
      dirty = false;
      const presetSelect = Array.isArray(data.presets) ? select("供应商预设", "preset", [
        ["", "自定义供应商"], ...data.presets.map((name, index) => [String(index), name]),
      ], data.preset == null ? "" : String(data.preset)) : "";
      const credential = field(data.hasKey ? "替换已保存的 API Key" : "API Key", "apiKey", "", "password", data.managed || data.official || data.accountManaged)
        + (data.hasKey && !data.managed && !data.official && !data.accountManaged ? crsProviderLine("清除已保存的 API Key", '<input type="checkbox" name="clearKey">') : "");
      const details = field("名称", "name", data.name) + field("网站", "websiteUrl", data.websiteUrl, "url")
        + field("备注", "notes", data.notes) + field("图标", "icon", data.icon) + field("图标颜色", "iconColor", data.iconColor);
      const scopeSelect = data.managed ? crsProviderLine("CloudRelay 参数范围",
        '<select data-scope><option value="direct">直连</option><option value="route">路由</option></select>') : "";
      const basic = data.basic || {};
      const type = data.accountProvider;
      const formatKey = type === "github_copilot" ? "codexCopilotApiFormat" : "apiFormat";
      const formats = [["", "默认"], ["openai_responses", "OpenAI Responses"], ["openai_chat", "OpenAI Chat Completions"]];
      if (type !== "github_copilot") formats.push(["anthropic", "Anthropic Messages"]);
      const format = data.official ? "" : select("上游 API 协议", formatKey, formats, data.metadata?.[formatKey]);
      const account = type ? select("绑定的本机账号", "account", [
        ["", data.official ? "使用 Codex 登录" : "跟随默认账号"],
        ...(data.accounts || []).map((account) => [account.id, account.usable === false ? account.login + "（需要重新登录）" : account.login]),
      ], data.account) : "";
      const categories = [["", "自定义"], ["third_party", "第三方"], ["aggregator", "聚合服务"],
        ["cn_official", "服务商官方 API"], ["cloud_provider", "云服务"], ["local", "本地供应商"]];
      const category = select("分类", "category", categories, data.category, data.official || data.managed || data.accountManaged);
      const model = field("默认模型", "model", basic.model) +
        select("推理强度", "effort", [["", "使用默认值"], ...["none", "minimal", "low", "medium", "high", "xhigh", "max"].map((level) => [level, level])], basic.effort);
      const endpoint = field("API 地址", "baseUrl", basic.baseUrl, "text", data.managed || data.official || data.accountManaged);
      const headers = multiline("请求头（JSON）", "headers", JSON.stringify(basic.headers || {}, null, 2));
      const editableEndpoints = !data.managed && !data.official && !data.accountManaged;
      const endpoints = Array.isArray(data.endpointOptions) && (data.endpointOptions.length || editableEndpoints) ?
        crsProviderCard("候选端点", '<div data-endpoint-list>' + endpointRows(data.endpointOptions, editableEndpoints) + '</div>' +
          (editableEndpoints ? field("新增端点地址", "endpointUrl", "", "url") +
            '<div class="crs-actions">' + action("add-endpoint", "添加端点") + '</div>' : ""),
          editableEndpoints ? (data.endpointsPersisted ? "添加或移除端点会立即保存。" : "候选端点会随供应商一起保存。") : "") : "";
      const editableMetadata = {...data.metadata};
      delete editableMetadata.custom_endpoints;
      const advanced = multiline("Codex TOML", "config", data.config, "配置上下文窗口、供应商地址、重试和请求头。已有凭据以圆点显示。")
        + multiline("高级参数（JSON）", "metadata", JSON.stringify(editableMetadata, null, 2), "可编辑请求转发、模型路由、协议参数和计费倍率。")
        + multiline("模型目录（JSON）", "catalog", data.catalog == null ? "" : JSON.stringify(data.catalog, null, 2), '使用 models 数组，可填写每个模型的名称、显示名及推理档位。');
      content.innerHTML = '<form>' + crsProviderCard("供应商", presetSelect + details + category + account + credential) +
        crsProviderCard("模型与协议", scopeSelect + endpoint + model + format + headers) +
        '<details><summary>高级配置</summary>' + endpoints + crsProviderCard("高级配置", advanced) + '</details>' +
        '<div class="crs-actions"><button type="submit">保存</button>' + action("back", "返回列表") + '</div></form>';
      formValues = new FormData(content.querySelector("form"));
      if (data.managed) content.querySelector("[data-scope]").value = data.scope || "direct";
      note("");
    }

    async function commit() {
      if (!formValues) return;
      const values = formValues;
      const read = (key) => String(values.get(key) ?? "");
      const metadata = JSON.parse(read("metadata") || "{}");
      if (metadata == null || typeof metadata !== "object" || Array.isArray(metadata)) throw new Error("高级参数需要 JSON 对象。");
      const basic = {};
      for (const key of ["model", "effort", "baseUrl", "headers"]) {
        if (!values.has(key)) continue;
        const value = key === "headers" ? JSON.parse(read(key) || "{}") : read(key);
        const before = draft.basic?.[key] ?? (key === "headers" ? {} : "");
        if (JSON.stringify(value) !== JSON.stringify(before)) basic[key] = value;
      }
      const format = draft.accountProvider === "github_copilot" ? "codexCopilotApiFormat" : "apiFormat";
      if (values.has(format) && read(format) !== (draft.metadata?.[format] || "")) {
        if (metadata[format] !== draft.metadata?.[format] && metadata[format] !== read(format)) {
          throw new Error("上游 API 协议在表单和高级配置中有不同修改。");
        }
        if (read(format)) metadata[format] = read(format); else delete metadata[format];
      }
      const catalog = read("catalog").trim();
      if (!read("name").trim()) throw new Error("请输入供应商名称。");
      const data = {
        ticket: draft.ticket, name: read("name"), notes: read("notes"), websiteUrl: read("websiteUrl"), icon: read("icon"),
        iconColor: read("iconColor"), config: read("config"), metadata, basic,
        ...(values.has("category") && read("category") !== (draft.category || "") ? { category: read("category") } : {}),
        ...(values.has("account") && read("account") !== (draft.account || "") ? { account: read("account") } : {}),
        ...(catalog ? { catalog: JSON.parse(catalog) } : draft.catalog != null ? { catalog: null } : {}),
        ...(read("apiKey") ? { apiKey: read("apiKey") } : {}), clearKey: values.has("clearKey"), onConflict: "refuse",
      };
      try {
        await postJson("/providers/commit", data);
      } catch (error) {
        const detail = String(error?.message || error);
        if (!/edit.conflict|live.*conflict|外部.*修改|冲突/i.test(detail)) throw error;
        const choice = await ask({ title: "Codex 的实时配置已更改", message: detail, options: [
          { value: "keepTheirs", label: "保留外部修改" }, { value: "keepMine", label: "使用我的修改" },
        ] });
        if (!choice) return;
        await postJson("/providers/commit", { ...data, onConflict: choice });
      }
      dirty = false;
      await list();
      note("供应商已保存。");
    }

    async function run(fn) {
      if (busy) return;
      busy = true;
      content.setAttribute("aria-busy", "true");
      try { await fn(); }
      catch (error) { note(error?.message || String(error)); }
      finally { busy = false; content.removeAttribute("aria-busy"); }
    }
    function captureEdit(event) {
      const control = event.target;
      if (!formValues || !control.form || !content.contains(control.form) || control.disabled ||
          !control.name || control.name === "preset" || !runtime.allowsInput(event)) return;
      if (control.type === "checkbox" && !control.checked) formValues.delete(control.name);
      else formValues.set(control.name, control.value);
      if (control.name !== "endpointUrl") dirty = true;
    }
    body.addEventListener("input", captureEdit);
    body.addEventListener("change", captureEdit);
    body.addEventListener("change", (event) => {
      if (event.target.matches('select[name="preset"]')) {
        if (dirty && !window.confirm("更换预设并放弃未保存的修改？")) {
          event.target.value = draft.preset == null ? "" : String(draft.preset);
          return;
        }
        const index = event.target.value === "" ? null : Number(event.target.value);
        void run(() => edit(null, null, false, index));
        return;
      }
      if (!event.target.matches("[data-scope]")) return;
      if (dirty && !window.confirm("切换范围并放弃本页未保存的修改？")) {
        event.target.value = draft.scope || "direct";
        return;
      }
      void run(() => edit(draft.id, event.target.value));
    });
    body.addEventListener("submit", (event) => {
      event.preventDefault();
      void run(commit);
    });
    body.addEventListener("click", (event) => {
      const button = event.target.closest("[data-provider-action]");
      if (!button) return;
      const { providerAction: op, id } = button.dataset;
      void run(async () => {
        if (op === "add-endpoint" || op === "remove-endpoint") {
          const add = op === "add-endpoint";
          const result = await postJson("/providers/endpoints", {ticket: draft.ticket, action: add ? "add" : "remove",
            ...(add ? {url: formValues.get("endpointUrl") || ""} : {id})});
          if (!active()) return;
          draft.endpointOptions = result.endpointOptions;
          content.querySelector("[data-endpoint-list]").innerHTML = endpointRows(result.endpointOptions, true);
          if (add) {
            content.querySelector('[name="endpointUrl"]').value = "";
            formValues.delete("endpointUrl");
          }
          if (!draft.endpointsPersisted) dirty = true;
          note(draft.endpointsPersisted ? "候选端点已保存。" : "候选端点已更新，保存供应商后生效。");
          return;
        }
        if (["add", "edit", "duplicate"].includes(op)) return edit(id, undefined, op === "duplicate");
        if (op === "back" || op === "reload") { if (runtime.canLeave()) await list(); return; }
        if (op === "delete" && !await ask({title:"删除供应商？",message:"该供应商将从 CRS 中删除。",options:[{value:"delete",label:"删除"}]})) return;
        const reply = await postJson("/providers/" + op, { id });
        if (op === "test") { note(reply.message); return; }
        if (op === "models") {
          note(reply.models.map((model) => model.id || model.name).filter(Boolean).join("、") || "供应商未返回模型。");
          return;
        }
        await list();
        if (op !== "switch") { note("供应商已删除。"); return; }
        const result = reply.result || {};
        const messages = [result.route?.kind === "remembered" ? "已记录下次路由使用的供应商。" : "已切换供应商。", ...(result.warnings || [])];
        if (result.route?.clientConfigChanged) messages.push("重新打开 Codex 后会读取新的客户端配置。");
        if (result.codexHistorySplit?.lockedThreads) messages.push("原供应商下的 " + result.codexHistorySplit.lockedThreads + " 个会话目前只读，可在增强设置中管理统一会话历史。");
        note(messages.join(" "));
      });
    });
    void run(list);
  }
  runtime.register("providers", openProviders);
})();
