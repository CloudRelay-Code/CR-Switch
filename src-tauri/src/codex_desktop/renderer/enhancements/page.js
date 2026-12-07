// The manager and the Codex window both mount this view with their fixed enhancement transport.
export function renderEnhancements(host, request, options = {}) {
  const doc = host.ownerDocument;
  let current = null, disposed = false, pending = false, generation = 0, busy = false;
  let previous = "", refreshTimer = null;
  const message = doc.createElement("p");
  message.setAttribute("role", "status");
  const body = doc.createElement("div");
  const style = doc.createElement("style");
  style.textContent = `
    .crs-enhancements { container-type:inline-size; color:inherit; }
    .crs-enhancements details { border-block-end:1px solid color-mix(in srgb,currentColor 14%,transparent); padding:6px 0; }
    .crs-enhancements summary { cursor:pointer; font-weight:600; padding:9px 2px; }
    .crs-enhancement-row { display:grid; grid-template-columns:minmax(0,1fr) auto; align-items:start; gap:6px 16px; padding:10px 4px; }
    .crs-enhancement-row p { margin:3px 0; color:inherit; opacity:.74; font-size:.88em; line-height:1.5; overflow-wrap:anywhere; }
    .crs-enhancements input[type=checkbox] { width:1rem; height:1rem; margin:4px; accent-color:var(--color-text-primary,currentColor); }
    .crs-enhancements input[type=number] { width:5.5em; padding:2px 6px; border:1px solid color-mix(in srgb,currentColor 25%,transparent); border-radius:5px; background:transparent; color:inherit; }
    .crs-enhancement-state { font-size:.85em; color:inherit; opacity:.74; align-self:center; }
    .crs-enhancement-result { white-space:pre-wrap; overflow-wrap:anywhere; }
    .crs-enhancements button { cursor:pointer; padding:3px 8px; border:1px solid color-mix(in srgb,currentColor 22%,transparent); border-radius:5px; }
    @container (max-width:420px) { .crs-enhancement-row { gap:6px; } }
  `;
  host.classList.add("crs-enhancements");
  host.replaceChildren(style, message, body);
  message.textContent = "正在读取 Codex 增强设置…";
  const label = {available:"可用", unavailable:"当前不可用", unknown:"原生状态待确认", waiting:"等待起效条件"};
  function el(tag, text, cls) {
    const node = doc.createElement(tag);
    if (cls) node.className = cls;
    if (text != null) node.textContent = text;
    return node;
  }
  function section(id, title, open) {
    const group = el("details");
    group.dataset.group = id;
    group.open = open;
    group.append(el("summary", title));
    body.append(group);
    return group;
  }
  async function save(key, value, control, extra = {}) {
    if (pending || disposed) return;
    const previousValue = extra.field ? current.values[key]?.[extra.field] : current.values[key];
    pending = true;
    ++generation; // A poll started before this save cannot repaint its older settings afterward.
    const enabledInputs = [...body.querySelectorAll("input:not(:disabled)")];
    for (const input of enabledInputs) input.disabled = true;
    message.textContent = "正在保存…";
    try {
      const result = await request({op:"set", key, value, ...extra});
      if (disposed) return;
      current = result;
      draw(true);
      message.textContent = "已保存";
      options.changed?.(key);
    } catch (error) {
      if (disposed) return;
      if (control.type === "checkbox") control.checked = !!previousValue;
      else control.value = String(previousValue ?? "");
      message.textContent = String(error?.message || error);
    } finally {
      pending = false;
      for (const input of enabledInputs) input.disabled = false;
    }
  }
  const inputGestures = new WeakSet();
  function trackInputGesture(event) {
    const node=event.target;
    if (!node?.matches?.("input[type=checkbox],input[type=number]")) return;
    if (event.isTrusted) inputGestures.add(node);
    else if (event.type==="click" || event.type==="beforeinput") inputGestures.delete(node);
  }
  const gestureEvents=["pointerdown","click","keydown","beforeinput"];
  if(options.trustedActions)for(const type of gestureEvents)body.addEventListener(type,trackInputGesture,true);
  function acceptsAction(event) {
    if(!options.trustedActions)return true;
    if(event.type==="change"){
      // Chromium emits a trusted change after a script calls checkbox.click().
      const gesture=inputGestures.has(event.target);inputGestures.delete(event.target);
      return gesture && event.isTrusted;
    }
    return event.isTrusted;
  }
  function action(container, title, op, format) {
    const button = el("button", title);
    button.type = "button";
    const output = el("p", "", "crs-enhancement-result");
    button.addEventListener("click", async event => {
      if (!acceptsAction(event)) return;
      button.disabled = true;
      try {
        const result = await request({op});
        output.textContent = format(result);
      } catch(error) { output.textContent = String(error?.message || error); }
      finally { button.disabled = false; }
    });
    container.append(button, output);
  }
  function buildRow(group, item) {
    const key = item.key || item.id;
    const line = el("div", null, "crs-enhancement-row");
    line.dataset.setting = key;
    const detail = el("div");
    detail.append(el("strong", item.title));
    const state = current.statuses?.[key];
    const reason = state?.reason || item.condition || item.description;
    if (reason) detail.append(el("p", reason));
    if (item.restart) detail.append(el("p", "重新启动 Codex 后生效"));
    line.append(detail);
    const masterOff = current.values.enhancementsEnabled === false && item.masterGated !== false && key !== "enhancementsEnabled";
    const parent = item.parent && current.catalog.items.find(parentItem=>parentItem.builtin === item.parent);
    const gated = masterOff || (parent && current.values[parent.key] !== true);
    if (item.binding === "native" || item.binding === "unsupported") {
      line.append(el("span", label[state?.state || "unknown"], "crs-enhancement-state"));
    } else {
      const input = el("input");
      input.type = "checkbox";
      input.setAttribute("aria-label", item.title);
      input.checked = !!current.values[key];
      input.disabled = !!gated || current.values[key] === null;
      input.addEventListener("change", event => {
        if (!acceptsAction(event)) { input.checked=!!current.values[key]; return; }
        const extra={};
        if (key === "providerSyncEnabled") {
          if (input.checked) {
            extra.migrate = doc.defaultView.confirm("是否将已有官方会话迁入共享历史？选择取消将仅统一后续会话。");
          } else if (current.hasHistoryBackup || current.values.unifyCodexMigrateExisting) {
            extra.restore = doc.defaultView.confirm("是否根据备份账本将之前迁入的官方会话还原？选择取消将保留现有归属。");
          }
        }
        void save(key,input.checked,input,extra);
      });
      line.append(input);
      if (state?.state === "waiting" || state?.state === "unknown" || state?.state === "unavailable") detail.append(el("p",label[state.state]));
    }
    for (const child of item.codexInputs || []) {
      const field=el("label",child.label+" ");
      const input=el("input");
      input.type="number";input.min=String(child.min);input.max=String(child.max);
      input.value=String(current.values[child.id] ?? child.default);
      input.disabled=!!gated || !current.values[key];
      input.addEventListener("change",event=>{if (!acceptsAction(event)) {input.value=String(current.values[child.id] ?? child.default);return;} if (input.reportValidity() && Number.isInteger(input.valueAsNumber))void save(child.id,input.valueAsNumber,input);});
      field.append(input);detail.append(field);
    }
    if(key==="codexAppModelWhitelistUnlock") action(detail,"查看有效模型目录","models",r=>{
      const rows=Array.isArray(r.catalog)?r.catalog:r.catalog?.models || [];
      const names=rows.map(model=>typeof model==="string"?model:[model.group, model.model || model.slug].filter(Boolean).join(" · ")).filter(Boolean);
      return names.length?names.join("、"):"当前供应商使用 Codex 原生模型选择器。";
    });
    if(key==="codexAppPluginMarketplaceUnlock") action(detail,"读取原厂插件目录","plugins",r=>r.entries.length?r.entries.join("、"):"原厂插件目录返回 0 项。");
    if(key==="codexAppStandaloneQuotaUnlock") action(detail,"查询当前官方账号额度","quota",r=>{
      const lines=(r.tiers || []).map(t=>[t.name,t.utilization+"%",t.resetsAt].filter(Boolean).join(" · "));
      if(r.queriedAt) lines.push("查询时间 "+new Date(r.queriedAt).toLocaleString());
      return [r.reason,...lines].filter(Boolean).join("\n");
    });
    if(key==="feature-lab") action(detail,"查看实验功能","features",r=>
      (r.features || []).map(f=>[f.name,f.stage,f.enabled?"已启用":"已关闭",f.description].filter(Boolean).join(" · ")).join("\n") || "当前配置未显式设置实验功能。");
    if(key==="context-tuning") action(detail,"查看有效上下文设置","context",r=>
      Object.entries(r.settings || {}).map(([name,value])=>name+"  "+value).join("\n") || "当前 Codex 配置沿用模型的原生默认值。");
    if(key==="hooks-editor") action(detail,"查看原生 Hook 事件","hooks",r=>
      (r.events || []).map(e=>e.name+"  "+e.count).join("\n") || "当前有效配置目录没有已登记的 Hook 事件。");
    if(key==="usageHistoryEnabled" && current.values[key]) action(detail,"读取本机用量","usage",r=>{
      const numbers=Object.entries(r).filter(([,v])=>typeof v==="number");
      return numbers.map(([k,v])=>k+" "+v.toLocaleString()).join(" · ") || "当前没有用量记录。";
    });
    group.append(line);
  }
  function draw(force=false) {
    const stamp=JSON.stringify([current.values,current.statuses,current.mode,current.auth,current.hasHistoryBackup]);
    if (!force && (stamp === previous || (body.contains(doc.activeElement) && doc.activeElement.matches("input[type=number]")))) return;
    previous=stamp;
    const open=new Set(Array.from(body.querySelectorAll("details[open]"),g=>g.dataset.group));
    const first=!body.childElementCount;
    body.replaceChildren();
    if(options.deviceSettings !== false) {
      const group=section("crs","CRS 认证与磁盘会话",first || open.has("crs"));
      for (const [key,title,condition] of [
        ["preserveCodexOfficialAuthOnSwitch","直连切换时保留官方登录","通过 CRS 的现有登录投影立即更新当前有效配置。"],
        ["codexProxyWithoutOfficialLogin","路由与聚合暂停使用官方登录","仅影响 CRS 写入的路由或聚合配置。"],
        ["codexSessionCompression","磁盘会话压缩","写入当前 Codex 配置目录的磁盘存储设置。"]]) buildRow(group,{key,title,condition,masterGated:false});
      if (current.values.codexQuotaProtection) {
        const quota=current.values.codexQuotaProtection;
        const line=el("div",null,"crs-enhancement-row");
        const detail=el("div");detail.append(el("strong","官方账号额度保护"),el("p","路由和聚合使用 CRS 现有额度保护阈值。"));
        const check=el("input");check.type="checkbox";check.checked=quota.enabled;check.setAttribute("aria-label","官方账号额度保护");
        check.onchange=event=>{if(!acceptsAction(event)){check.checked=quota.enabled;return;} void save("codexQuotaProtection",check.checked,check,{field:"enabled"});};
        for(const [key,title] of [["fiveHourThreshold","5 小时阈值 (%)"],["weeklyThreshold","每周阈值 (%)"]]){
          const field=el("label",title+" ");const input=el("input");input.type="number";input.min="1";input.max="99";input.disabled=!quota.enabled;input.value=String(quota[key]);
          input.onchange=event=>{if(!acceptsAction(event)){input.value=String(quota[key]);return;} if(input.reportValidity())void save("codexQuotaProtection",input.valueAsNumber,input,{field:key});};field.append(input);detail.append(field);
        }
        line.append(detail,check);group.append(line);
      }
    }
    for (const group of current.catalog.groups) {
      const sectionNode=section(group.id,group.title,open.has(group.id) || (first && group.id==="core"));
      const visible=current.catalog.items.filter(item=>item.group===group.id && (!item.platforms || item.platforms.includes(current.platform)));
      for(const item of visible.filter(item=>!item.parent)){
        buildRow(sectionNode,item);
        for(const child of visible.filter(child=>item.builtin && child.parent===item.builtin)) buildRow(sectionNode,child);
      }
      for (const builtin of current.catalog.builtins.filter(item=>item.group===group.id)) buildRow(sectionNode,builtin);
    }
  }
  async function refresh() {
    if(disposed || pending || busy) return;
    const seq=++generation;busy=true;
    try {
      const next=await request({op:"get"});
      if(seq!==generation || disposed || pending)return;
      current=next;draw();
      if(message.textContent.startsWith("正在读取"))message.textContent="";
    } catch(error){if(!disposed)message.textContent=String(error?.message || error);}
    finally{busy=false;}
  }
  const ready=refresh();
  const listen=()=>void refresh();
  doc.defaultView.addEventListener("crs-enhancements-changed",listen);
  refreshTimer=doc.defaultView.setInterval(()=>host.isConnected?listen():dispose(),5000);
  function dispose(){
    disposed=true;generation++;
    if(options.trustedActions)for(const type of gestureEvents)body.removeEventListener(type,trackInputGesture,true);
    doc.defaultView.removeEventListener("crs-enhancements-changed",listen);
    doc.defaultView.clearInterval(refreshTimer);
  }
  return { ready, dispose, refresh };
}
