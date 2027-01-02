const visibleElement = isVisible;

let activeAnswer = null, answerKey = "", scanFrame = 0, lastModelRefresh=0, nativePet=false, nativeWeixinCatalog=false, nativeChineseLocale=false;
let acceptCurrentPrediction = null;
let modelGroups = new Map(), microphonePermission="unknown";
if(navigator.permissions?.query)void navigator.permissions.query({name:"microphone"}).then(permission=>{
  const record=()=>{microphonePermission=permission.state;};
  record();listen(permission,"change",record);
}).catch(()=>{});

const active = name => crsBackendSettingsLoaded && crsBackendSettings.enhancementsEnabled !== false && crsBackendSettings[name] === true;
function element(tag,text){const el=document.createElement(tag);if(text!=null)el.textContent=text;return el;}
function button(label,handler){const b=element("button",label);b.type="button";b.dataset.crsEnhanceUi="true";b.addEventListener("click",event=>{event.preventDefault();event.stopPropagation();Promise.resolve(handler(event)).catch(e=>showToast(e.message||String(e)));});return b;}
function editor(){return document.querySelector('[data-codex-composer-root] .ProseMirror, [data-codex-composer][contenteditable=true], .ProseMirror[contenteditable=true]');}
function assistantAnswer(){
  const candidates=[...document.querySelectorAll('[data-message-author-role="assistant"],[data-turn-role="assistant"],[data-testid="assistant-message"],[data-message-role="assistant"],[data-turn-id] .markdown,[data-testid^="conversation-turn"] .prose')];
  return candidates.reverse().find(node=>!isExtensionUiNode(node)) || null;
}
function addThreadActions(){
  for(const row of sessionRows()){
    const {session_id:id,host_id:host}=sessionRefFromRow(row);
    const hash=[id,host,active("codexAppSessionDelete"),active("codexAppMarkdownExport")].join("|");
    if(row.dataset.crsActions===hash)continue;
    row.dataset.crsActions=hash;row.querySelector("[data-crs-session-actions]")?.remove();
    if(!id || host!=="local")continue;
    const actions=element("span");actions.dataset.crsSessionActions="true";
    if(active("codexAppMarkdownExport"))actions.append(button("导出 Markdown",async(event)=>{if(!event.isTrusted)return;const r=await desktopRequest({op:"export",threadId:id});if(r.saved)showToast("已导出会话");}));
    if(active("codexAppSessionDelete")){
      const archive=button("移除",()=>{if(!nativeReady)showToast("当前 Codex 没有可用的原生归档接口。");});
      archive.dataset.crsArchive=id;actions.append(archive);
    }
    if(actions.childElementCount)row.append(actions);
  }
}
function fillComposer(text,send){
  const target=editor();if(!target)return;
  if((target.innerText || target.textContent || "").trim()) {showToast("请先处理当前输入框中的草稿。");return;}
  target.focus();if(!document.execCommand("insertText",false,text)){showToast("当前输入框无法接收建议。");return;}
  if(send)timers.add(setTimeout(()=>crsDictationSendButton(target)?.click(),50));
}
function renderAnswer(panel,node,items){
  if(activeAnswer!==node || !node.isConnected)return;
  panel.querySelector("[data-crs-suggestions]")?.remove();
  if(!items?.length)return;
  const group=element("div");group.dataset.crsSuggestions="true";group.append(element("strong","下一步建议"));
  for(const item of items){const text=item.prompt || item.label;if(text)group.append(button(item.label || text,event=>{if(event.isTrusted)fillComposer(text,active("codexAppStepwiseDirectSend"));}));}
  panel.append(group);
}
async function suggestionsAndPrediction(node,panel,id,signature){
  if(!nativeReady || activeAnswer!==node || currentSessionRef().session_id!==id)return;
  async function sample(kind,_prompt,accept){
    const reply=await nativePresentation(kind==="steps"?"steps":"prediction",id,50000).catch(()=>null);
    if(!disposed && answerKey===signature && currentSessionRef().session_id===id && reply!=null)accept(reply);
  }
  const embedded=extractStepwisePayload({node,text:node.innerText || node.textContent||""});
  if(active("codexAppStepwiseEnabled")){
    if(embedded.prompts?.length)renderAnswer(panel,node,embedded.prompts);
    else {
      const generate=button("生成下一步建议",()=>sample("steps","",text=>{
        const payload=parsePayloadCandidate(text||"");if(payload)renderAnswer(panel,node,payloadPrompts(payload));
      }));generate.dataset.crsSampleNow="true";panel.append(generate);
      void sample("steps","",text=>{if(typeof text==="string"){let payload=parsePayloadCandidate(text);if(payload)renderAnswer(panel,node,payloadPrompts(payload));}});
    }
  }
  if(active("codexAppNativePredictions") && authMode==="apiKey")void sample("prediction","",text=>{
    const suggestion=parseSuggestion(text).suggestion;
    if(!suggestion || !editor() || (editor().innerText||editor().textContent||"").trim())return;
    function accept(event){
      if(!event.isTrusted || !control.isConnected || currentSessionRef().session_id!==id)return;
      event.preventDefault();
      fillComposer(suggestion,false);
      control.remove();
      acceptCurrentPrediction=null;
    }
    const control=button(suggestion+"  ⇥",accept);
    control.dataset.crsPrediction=id;control.title="Tab 接受为可编辑草稿";
    acceptCurrentPrediction=accept;
    editor().parentElement?.append(control);
  });
}
function syncAnswer(){
  const node=assistantAnswer(),id=currentSessionRef().session_id;
  const enabled=active("codexAppAnswerOutlineEnabled")||active("codexAppStepwiseEnabled")||active("codexAppNativePredictions")||active("daily-ui");
  const sig=node?[id,(node.innerText||node.textContent||"").length,active("codexAppAnswerOutlineEnabled"),active("codexAppStepwiseEnabled"),active("codexAppNativePredictions"),active("daily-ui")].join("|"):"";
  if(activeAnswer===node&&answerKey===sig)return;
  activeAnswer=node;answerKey=sig;
  acceptCurrentPrediction=null;
  document.querySelectorAll('[data-crs-answer-tools],[data-crs-prediction]').forEach(el=>el.remove());
  if(!node || !enabled || !id)return;
  const panel=element("aside");panel.dataset.crsAnswerTools="true";
  if(active("codexAppAnswerOutlineEnabled")){
    const items=outlineNormalizeDisplayLevels(outlineDedupeItems(outlineCollectHeadingElements(node)));
    if(items.length>=2) { const detail=element("details");detail.append(element("summary","回答大纲"));
      for(const item of items)detail.append(button(item.title,()=>item.node.scrollIntoView({block:"center",behavior:"smooth"})));
      panel.append(detail);
    }
  }
  if(active("daily-ui"))panel.append(button("收藏回答",()=>{
    const saved=JSON.parse(localStorage.getItem("crs.answerBookmarks")||"[]");
    const text=(node.innerText||node.textContent||"").trim().slice(0,1000);if(!text)return;
    const key=id+"/"+text;if(!saved.some(e=>e.key===key))saved.unshift({key,id,text});
    localStorage.setItem("crs.answerBookmarks",JSON.stringify(saved.slice(0,128)));showToast("已收藏回答");
  }));
  node.after(panel);
  void suggestionsAndPrediction(node,panel,id,sig).catch(()=>{});
}
function nativeControls(){
  const buttons=[...document.querySelectorAll('button,[role="menuitem"],[role="switch"],a[href]')].filter(el=>!isExtensionUiNode(el));
  const find=(re)=>{const target=buttons.find(el=>re.test([el.getAttribute("aria-label"),el.getAttribute("title"),el.getAttribute("href"),(el.innerText||el.textContent||"").slice(0,160)].join(" ")));
    return target ? (target.disabled||target.getAttribute("aria-disabled")==="true"?"unavailable":"available") : "unknown";};
  const article=assistantAnswer(),input=editor(),thread=currentSessionRef();
  return {
    codexAppNativeBrowserRequireIdentification:find(/browser identification|浏览器身份|请求身份/i),
    codexAppPluginMarketplaceUnlock:find(/\bplugins?\b|插件目录|插件市场/i),
    codexAppModelWhitelistUnlock:find(/select.*model|choose.*model|选择模型|模型选择/i),
    codexAppNativeFastUnlock:find(/\bfast mode\b|^ fast $|快速模式/i),
    codexAppOfflineAutoReview:find(/替我审批|auto.?review|guardian approval/i),
    codexAppStandaloneQuotaUnlock:document.querySelector('[role="alert"],[data-codex-quota-banner], [data-testid*="quota"]') && /usage limit reached|out of credits|quota exhausted|额度已用尽|已达使用上限|用量已达上限/i.test([...document.querySelectorAll('[role="alert"],[data-codex-quota-banner],[data-testid*="quota"]')].map(e=>e.textContent).join(" "))?"unavailable":"unknown",
    codexAppForceChineseLocale:nativeChineseLocale?"available":"unknown",
    codexAppStatsigOverrides:find(/experimental features|experiment settings|实验功能/i),
    "feature-lab":nativeReady?"available":find(/experimental features|实验功能/i),dictation:microphonePermission==="denied"?"unavailable":microphonePermission==="granted"?find(/dictat|voice input|语音输入|听写/i):"unknown",
    "session-title-hook":find(/rename thread|rename conversation|重命名会话/i),
    codexAppSideChatSave:sideTabs().length && nativeReady?"available":"unknown",
    codexAppTurnRewind:find(/^(?=.*(revert turn|rewind turn|回退本轮|撤销本轮))/i),
    codexAppHistoryTurnRecovery:thread.session_id && document.querySelector('[data-above-composer-conversation-id]')?"available":"unknown",
    codexAppPasteFix:input?"available":"unknown",codexAppPromptArgs:input?"available":"unknown",
    codexAppNativePredictions:input&&authMode==="apiKey"&&nativeReady?"available":"unknown",
    codexAppConversationView:input?"available":"unknown",codexAppThreadScrollRestore:thread.session_id?"available":"unknown",
    codexAppSessionDelete:nativeReady&&sessionRows().length?"available":"unknown",codexAppMarkdownExport:sessionRows().length?"available":"unknown",
    codexAppThreadIdBadge:sessionRows().length?"available":"unknown",codexAppCapacityAutoRetry:find(/retry|重试/i),
    codexAppActivityOverlayRight:document.querySelector('[data-thread-user-message-navigation-rail-list]')?"available":"unknown",
    codexAppPetRealMouseLook:nativePet?"available":"unknown",
    codexAppStepwiseEnabled:article&&nativeReady?"available":"unknown",codexAppAnswerOutlineEnabled:article?"available":"unknown",
    "model-picker-groups":document.querySelector('[role="listbox"]')?"available":"unknown","instance-identity":"available","dream-skin":"available",
    "daily-ui":article?"available":"unknown","weixin-desktop-sync":nativeWeixinCatalog?"available":"unknown",
  };
}
function groupModelPicker(){
  const list=document.querySelector('[role="listbox"]');
  if(!list)return;
  const candidates=[...list.querySelectorAll('[role="option"]')];
  if(!active("model-picker-groups")){
    list.querySelectorAll('[data-crs-model-group]').forEach(el=>el.remove());
    candidates.forEach(el=>{if(el.dataset.crsGroupMember){el.hidden=false;delete el.dataset.crsGroupMember;}});return;
  }
  crsModelPickerLoadCollapsed();
  if(Date.now()-lastModelRefresh>10000){
    lastModelRefresh=Date.now();void desktopRequest({op:"models"}).then(result=>{
      const models=result.catalog?.models || (Array.isArray(result.catalog)?result.catalog:[]);
      modelGroups=new Map(models.flatMap(m=>[m.model,m.slug,m.displayName].filter(Boolean).map(id=>[id,String(m.group||"Codex")])));
      queueScan();
    }).catch(()=>{});
  }
  const groups=new Map();
  for(const opt of candidates){
    const text=opt.dataset.modelId || normalizedText(opt);const known=modelGroups.has(text)?text:[...modelGroups.keys()].sort((a,b)=>b.length-a.length).find(m=>text.startsWith(m+" "));
    if(known){const name=modelGroups.get(known);if(!groups.has(name))groups.set(name,[]);groups.get(name).push(opt);}
  }
  for(const [name,members] of groups){
    let toggle=[...list.querySelectorAll("[data-crs-model-group]")].find(e=>e.dataset.crsModelGroup===name);
    if(!toggle){toggle=button(name,()=>{const collapsed=crsModelPickerGroupsState.collapsed;if(collapsed.has(name))collapsed.delete(name);else collapsed.add(name);crsModelPickerPersistCollapsed();queueScan();});toggle.dataset.crsModelGroup=name;members[0].before(toggle);}
    const folded=crsModelPickerGroupsState.collapsed.has(name);toggle.setAttribute("aria-expanded",String(!folded));
    for(const m of members){m.dataset.crsGroupMember=name;if(m.hidden!==folded)m.hidden=folded;}
  }
}
function scan(){
  if(disposed||!crsBackendSettingsLoaded)return;
  safe(addThreadActions);safe(refreshThreadIdBadges);safe(refreshConversationView);safe(groupModelPicker);safe(syncAnswer);
  if(active("codexAppThreadScrollRestore")) {
    safe(updateThreadScrollHandlers);safe(installThreadScrollProgrammaticScrollGuard);
    safe(installThreadScrollNavigationCapture);safe(installThreadScrollUserIntentCapture);safe(installThreadScrollRouteHooks);safe(scheduleThreadScrollSync);
  }
  if(active("codexAppSideChatSave"))safe(sideButtons);
  else document.querySelectorAll('[data-crs-save-side]').forEach(el=>el.remove());
  if(active("codexAppTurnRewind")){
    const native=[...document.querySelectorAll('[role=menuitem],button')].find(el=>!isExtensionUiNode(el)&&/^(Revert turn|Rewind turn|撤销本轮|回退本轮)$/i.test(normalizedText(el)));
    if(native&&!native.hasAttribute("data-crs-rewind") && currentSessionRef().host_id==="local") {native.dataset.crsRewind="true";native.setAttribute("data-crs-original-title",native.getAttribute("title") || "");native.setAttribute("title","回退到本轮之前");}
  }
}
function clearRewindHints(){for(const native of document.querySelectorAll("[data-crs-rewind]")){if(native.title==="回退到本轮之前"){const original=native.dataset.crsOriginalTitle;if(original)native.title=original;else native.removeAttribute("title");}delete native.dataset.crsOriginalTitle;delete native.dataset.crsRewind;}}
function queueScan(){if(!scanFrame&&!disposed)scanFrame=requestAnimationFrame(()=>{scanFrame=0;scan();});}
let lastNativeSync;
function syncRuntime(result){
  const previousScroll=active("codexAppThreadScrollRestore");
  crsBackendSettings=result.values;authMode=result.auth || "unknown";crsBackendSettingsLoaded=true;
  if(previousScroll && !active("codexAppThreadScrollRestore"))stopThreadScrollRestore();

  if(!active("codexAppTurnRewind"))clearRewindHints();
  if(active("dream-skin"))document.documentElement.setAttribute("data-dream-skin","active");
  else document.documentElement.removeAttribute("data-dream-skin");
  if(skinStyle.isConnected!==active("dream-skin")){if(active("dream-skin"))document.head?.append(skinStyle);else skinStyle.remove();}
  const badge=document.querySelector("[data-crs-instance]");
  if(active("instance-identity")&&!badge){const label=element("span","Codex · "+instance.slice(0,8));label.dataset.crsInstance="true";label.title="本机 Codex 窗口";const head=document.querySelector('[data-app-shell-titlebar],header[role=banner]');head?.append(label);}
  if(!active("instance-identity"))badge?.remove();
  const keys=["enhancementsEnabled","codexAppSessionDelete","codexAppSessionDeleteSkipConfirm","codexAppSideChatSave","codexAppNativePredictions",
    "codexAppStepwiseEnabled","codexAppPetRealMouseLook","codexAppForceChineseLocale","codexAppHistoryTurnRecovery"];
  lastNativeSync = {
    values: Object.fromEntries(keys.map(k=>[k,crsBackendSettings[k]===true])),
    auth: authMode, indexCheckedAt: result.indexCheckedAt,
    automaticChineseLocale: result.automaticChineseLocale === true,
  };
  const nativeSync=nativePresentation("sync",lastNativeSync).then(r=>{
    if(disposed)return;
    const changed=nativeReady!==!!r?.manager;
    nativeChineseLocale=!!r?.chineseLocale;nativeReady=!!r?.manager;nativePet=!!r?.pet;nativeWeixinCatalog=!!r?.weixinCatalog;
    if(changed){answerKey="";queueScan();}
  }).catch(()=>{nativeChineseLocale=false;nativeReady=false;nativePet=false;nativeWeixinCatalog=false;});
  safe(syncCrsCapacityAutoRetry);safe(()=>window.__CRS_ACTIVITY_OVERLAY_SYNC__?.());
  scan();
  return nativeSync;
}
async function runtimeSync(){
  if(runtimeBusy || disposed || typeof window.__crsDesktopRequest!=="function")return;
  runtimeBusy=true;
  try{const result=await desktopRequest({op:"runtime"});if(disposed)return;await syncRuntime(result);if(!disposed)await desktopRequest({op:"report",capabilities:nativeControls()});}
  catch{}finally{runtimeBusy=false;}
}
const runtimeStyle=element("style");runtimeStyle.id="crs-enhancement-runtime-style";
runtimeStyle.textContent=`
[data-crs-session-actions]{display:none;gap:4px;align-items:center;margin-inline-start:auto}
[data-sidebar-thread-id]:is(:hover,:focus-within) [data-crs-session-actions],nav a:is(:hover,:focus-within) [data-crs-session-actions],[data-thread-id]:is(:hover,:focus-within) [data-crs-session-actions]{display:inline-flex}
[data-crs-answer-tools]{display:grid;gap:6px;margin:8px 0;font-size:.88em}
[data-crs-answer-tools] button,[data-crs-session-actions] button,[data-crs-prediction],[data-crs-model-group]{margin:2px;padding:3px 6px;border:1px solid color-mix(in srgb,currentColor 16%, transparent);border-radius:5px}
[data-crs-prediction]{opacity:.68}
[data-crs-instance],.codex-thread-id-badge{font-size:.8em;opacity:.72;margin-inline-end:6px;font-variant-numeric:tabular-nums}
`;
const skinStyle=element("style");skinStyle.textContent=typeof crsDreamSkinCss==="string"?crsDreamSkinCss:"";
document.head?.append(runtimeStyle);
listen(document,"paste",crsPasteFixHandler,true);
listen(document,"input",event=>{
  crsPromptArgsInput(event);if(crsComposerEditorFrom(event.target)){acceptCurrentPrediction=null;document.querySelectorAll("[data-crs-prediction]").forEach(e=>e.remove());}
},true);
listen(document,"keydown",event=>{
  crsPromptArgsKeyDown(event);if(event.key!=="Tab"||event.shiftKey||event.isComposing||!crsComposerEditorFrom(event.target))return;
  acceptCurrentPrediction?.(event);
},true);

listen(window,"resize",queueScan);
const mo=new MutationObserver(records=>{
  if(records.some(r=>[...r.addedNodes,...r.removedNodes].some(n=>n.nodeType===1&&!isExtensionUiNode(n)&&!n.hasAttribute?.("data-crs-session-actions"))))queueScan();
});
if(document.body)mo.observe(document.body,{childList:true,subtree:true});
// The initial sync may be waiting for a listener that was not installed yet.
listen(document,"crs-native-presentation-ready",()=>{
  if (lastNativeSync) safe(()=>nativePresentation("sync",lastNativeSync));
},{once:true});
listen(window,"focus",runtimeSync);
const heartbeat=setInterval(runtimeSync,4000);
listen(window,"pagehide",()=>window.__crsEnhancementRuntime?.dispose(),{once:true});
window.__crsRenderEnhancements=function(host){
  mounted?.dispose();
  const panelRequest=payload=>payload.op==="features" && nativeReady ? nativePresentation("features",null,15000).catch(()=>desktopRequest(payload)) : desktopRequest(payload);
  const panel=renderEnhancements(host,panelRequest,{trustedActions:true,changed(){void runtimeSync();}});
  mounted=panel;
  void panel.ready.then(()=>{
    if(mounted!==panel || !host.isConnected || !active("daily-ui"))return;
    let entries=[];try{entries=JSON.parse(localStorage.getItem("crs.answerBookmarks")||"[]");}catch{}
    if(entries.length){
      const box=element("details");box.append(element("summary","已收藏的回答"));
      for(const entry of entries){
        const line=element("p",entry.text);
        line.append(button("移除",event=>{if(event.isTrusted){entries=entries.filter(e=>e.key!==entry.key);localStorage.setItem("crs.answerBookmarks",JSON.stringify(entries));line.remove();}}));
        box.append(line);
      }
      host.append(box);
    }
  });
  return ()=>{panel.dispose();if(mounted===panel)mounted=null;};
};
window.__crsEnhancementRuntime = {instance,dispose(){
  disposed=true;for(const p of presentationPending.values())p.reject(Error("窗口已关闭"));presentationPending.clear();clearInterval(heartbeat);if(scanFrame)cancelAnimationFrame(scanFrame);
  for(const t of timers)clearTimeout(t);listeners.splice(0).forEach(fn=>fn());mo.disconnect();mounted?.dispose();
  crsBackendSettingsLoaded=false;crsBackendSettings={};acceptCurrentPrediction=null;
  safe(stopThreadScrollRestore);safe(syncCrsCapacityAutoRetry);safe(cleanupConversationView);

  clearRewindHints();runtimeStyle.remove();skinStyle.remove();document.documentElement.removeAttribute("data-dream-skin");document.querySelectorAll("[data-crs-answer-tools],[data-crs-enhance-toast],[data-crs-prediction],[data-crs-session-actions],[data-crs-instance]").forEach(el=>el.remove());
  sessionRows().forEach(el=>delete el.dataset.crsActions);delete window.__crsRenderEnhancements;
}};
void runtimeSync();
