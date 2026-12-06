const previouslyInstalled = window.__crsEnhancementRuntime;
previouslyInstalled?.dispose();
const instance = previouslyInstalled?.instance || window.crypto.randomUUID();
let crsBackendSettings = {}, crsBackendSettingsLoaded = false, authMode="unknown", disposed = false;
let nativeReady = false;
let mounted = null, runtimeBusy = false;
const timers = new Set(), listeners = [];
const ROOT_ATTR="data-crs-answer-tools";
const selectors={
  sidebarThread:'[data-sidebar-thread-id], [data-thread-id][data-sidebar-item], nav a[href*="/local/"], [data-testid^="sidebar-thread-"]',
  threadTitle:'[data-sidebar-thread-title], [data-thread-title], .truncate',
};
const desktopRequest=(payload)=>window.__crsDesktopRequest("/enhancements",{...payload,instance});

function listen(target,event,callback,capture=false) { target.addEventListener(event,callback,capture); listeners.push(()=>target.removeEventListener(event,callback,capture)); }
function safe(fn){try {const p=fn();if(p?.catch)p.catch(()=>{});}catch{}}
function isExtensionUiNode(el){return !!el?.closest?.(".crs-enhancements,[data-crs-answer-tools], [data-crs-enhance-ui]");}
function normalizedText(x){return String(x?.textContent??x??"").replace(/\s+/g," ").trim();}
function isVisible(el){return !!el && !el.hidden && el.getAttribute?.("aria-hidden")!=="true";}
function configuredMaxPromptItems(){return 3;}
function normalizedCodexThreadUuid(value){return String(value||"").replace(/^local:/,"").match(/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i)?.[0] || "";}
function sessionRows(){return Array.from(document.querySelectorAll(selectors.sidebarThread));}
function sessionRefFromRow(row) {
  const id=row?.getAttribute("data-sidebar-thread-id") || row?.getAttribute("data-thread-id") || row?.getAttribute("data-testid")?.replace(/^sidebar-thread-/,"") || row?.getAttribute("href")?.split("/").at(-1);
  const identity=String(id||"").split(":");
  return {session_id:normalizedCodexThreadUuid(identity.at(-1)),host_id:row?.getAttribute("data-host-id") || (identity.length>1?identity[0]:"local")};
}
function currentSessionRef() {
  const mountedId=document.querySelector('[data-codex-composer-root][data-composer-placement="thread"] [data-above-composer-conversation-id]')?.getAttribute("data-above-composer-conversation-id");
  if(mountedId){
    const [prefix,...rest]=mountedId.split(":");
    return {host_id:rest.length?prefix:"local",session_id:normalizedCodexThreadUuid(rest.length?rest.join(":"):prefix)};
  }
  const selected=sessionRows().find(r=>r.matches('[aria-current="page"],[data-active="true"],[aria-selected="true"]')||r.closest('[aria-current="page"],[data-active="true"]'));
  if(selected)return sessionRefFromRow(selected);
  const route=window.location.pathname.match(/\/(local|thread)\/([0-9a-f-]{36})(?:\/|$)/i);
  return {host_id:route?"local":"",session_id:normalizedCodexThreadUuid(route?.[2])};
}
function currentThreadScrollSessionId(){const s=currentSessionRef();return s.session_id?s.host_id+":"+s.session_id:"";}
function threadScrollRestoreEnabled(){return crsSettings().threadScrollRestore;}
function conversationViewWidth(){return crsBackendSettings.conversationViewMaxWidth ?? 900;}
function crsSettings() {
  if(!crsBackendSettingsLoaded) return {};
  const values=crsBackendSettings;
  const gate=values.enhancementsEnabled!==false;
  return {
    sessionDelete:gate && values.codexAppSessionDelete,markdownExport:gate && values.codexAppMarkdownExport,
    sideChatSave:gate && values.codexAppSideChatSave,pasteFix:gate && values.codexAppPasteFix,promptArgs:gate && values.codexAppPromptArgs,
    threadIdBadge:gate && values.codexAppThreadIdBadge,threadScrollRestore:gate && values.codexAppThreadScrollRestore,
    conversationView:gate && values.codexAppConversationView,conversationViewMaxWidth:conversationViewWidth(),
    activityOverlayRight:gate && values.codexAppActivityOverlayRight,capacityAutoRetry:gate && values.codexAppCapacityAutoRetry,
    capacityAutoRetryMaxAttempts:values.capacityAutoRetryMaxAttempts,capacityAutoRetryIntervalSeconds:values.capacityAutoRetryIntervalSeconds,
  };
}
function showToast(message,opts={}){
  document.querySelector("[data-crs-enhance-toast]")?.remove();
  const node=document.createElement("div");node.dataset.crsEnhanceToast="true";node.dataset.crsEnhanceUi="true";node.textContent=String(message);
  node.setAttribute("role","status");Object.assign(node.style,{position:"fixed",bottom:"20px",right:"20px",zIndex:9999,padding:"7px 14px",borderRadius:"6px",background:"Canvas",color:"CanvasText",boxShadow:"0 1px 8px #8886"});
  if(opts.action){const button=document.createElement("button");button.type="button";button.textContent=opts.action.label;button.onclick=()=>void opts.action.run().catch(e=>showToast(e.message));node.append(" ",button);}
  document.body.append(node);timers.add(setTimeout(()=>node.remove(),opts.action?15000:4000));
}
function runScanStep(fn){safe(fn);}
function refreshConversationViewControls(){}
function sendCrsDiagnostic(event,_detail){console.debug("[CRS Codex]",event);}
function scheduleDeferredScan(){queueScan();}
function threadIdVariants(sessionId) {
  if (typeof sessionId !== "string" || !sessionId.trim()) return [];
  const id = sessionId.trim();
  const bareId = id.startsWith("local:") ? id.slice("local:".length) : id;
  return [...new Set([id, bareId, "local:" + bareId])];
}
function sessionKey(sessionId) {
    const variants = threadIdVariants(sessionId);
    const bareId = variants.find((id) => !id.startsWith("local:"));
    return bareId || variants[0] || "";
  }

  function uuidV7TimestampMs(sessionId) {
    const id = sessionKey(sessionId).replaceAll("-", "");
    if (!/^[0-9a-fA-F]{12}/.test(id)) return 0;
    const timestamp = Number.parseInt(id.slice(0, 12), 16);
    return Number.isFinite(timestamp) ? timestamp : 0;
  }


const presentationPending=new Map();
function nativePresentation(op,value,timeout=1700){
  const id=crypto.randomUUID();
  return new Promise((resolve,reject)=>{
    const retire=()=>{clearTimeout(timer);presentationPending.delete(id);};
    const timer=window.setTimeout(()=>{retire();reject(Error("当前 Codex 尚未提供此原生能力。"));},timeout);
    presentationPending.set(id,{resolve:v=>{retire();resolve(v);},reject:e=>{retire();reject(e);}});
    document.dispatchEvent(new CustomEvent("crs-native-presentation-request",{detail:JSON.stringify({id,op,value})}));
  });
}
listen(document,"crs-native-presentation-result",event=>{
  if(typeof event.detail!=="string"||event.detail.length>12*1024*1024)return;
  let reply;try{reply=JSON.parse(event.detail);}catch{return;}
  const pending=presentationPending.get(reply.id);if(!pending)return;
  if(reply.error)pending.reject(Error(String(reply.error).slice(0,1000)));else pending.resolve(reply.result);
});
function sideTabs(){return [...document.querySelectorAll('[data-tab-id^="sidechat:"]')].filter(tab=>tab.querySelector(':scope > [data-app-shell-tab-close-button]'));}
function sideButtons(){
  for(const tab of sideTabs()){
    const id=normalizedCodexThreadUuid(tab.dataset.tabId.slice(9));if(!id||tab.querySelector("[data-crs-save-side]"))continue;
    const b=document.createElement("button");b.type="button";b.dataset.crsSaveSide=id;b.textContent="保存";b.setAttribute("aria-label","保存为普通会话");
    b.addEventListener("click",async event=>{
      if(!event.isTrusted || !active("codexAppSideChatSave") || !tab.isConnected || tab.dataset.tabId!=="sidechat:"+id)return;
      event.preventDefault();event.stopPropagation();b.disabled=true;
      try{
        const record=await nativePresentation("read-side",id,8000);
        if(!normalizedCodexThreadUuid(record.sourceId)||record.saveId===id||!normalizedCodexThreadUuid(record.saveId))throw Error("原生旁支标识无效");
        const bounded=record.cut?.source_id===record.sourceId && (record.cut.last_turn_id||record.cut.before_turn_id);
        const source=await desktopRequest({op:"sideChatSource",data:{host_id:"local",source_id:record.sourceId,
          ...(bounded?{last_turn_id:record.cut.last_turn_id,before_turn_id:record.cut.before_turn_id}:{check_timestamps:true})}});
        if(!bounded && !(source.timestamps||[]).every(stamp=>Number.isFinite(Date.parse(stamp))&&Date.parse(stamp)<=record.createdAt))throw Error("主会话在创建旁支后已有变化，原旁支已保留。");
        const written=await desktopRequest({op:"sideChatSave",data:{host_id:"local",side_id:id,source_id:record.sourceId,source_ref:source.source_ref,save_id:record.saveId,saved_at:record.savedAt,turns:record.turns}});
        await nativePresentation("open-side",{id,result:{session_id:written.session_id,path:written.path}},20000);
        showToast("已保存为普通会话");
      }catch(e){showToast(e.message||String(e));}finally{b.disabled=false;}
    });
    const close=tab.querySelector(':scope > [data-app-shell-tab-close-button]');close.before(b);
  }
}
