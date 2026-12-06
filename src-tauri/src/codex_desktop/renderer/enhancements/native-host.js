let crsBackendSettings={},crsBackendSettingsLoaded=false,manager=null,managerLoading=null,retryAfter=0,observeUndo=null,nativeDisposed=false;
const moduleCache=new Map(), eventCleanups=[],sideBoundaries=new Map(),prepared=new Map(), userGranted=new Map();
function on(target,event,listener){target.addEventListener(event,listener,true);eventCleanups.push(()=>target.removeEventListener(event,listener,true));}
function enabled(name){return crsBackendSettingsLoaded && crsBackendSettings.enhancementsEnabled!==false && crsBackendSettings[name]===true;}
function nativeRoot(){
  if(window.__codexRoot?._internalRoot?.current)return window.__codexRoot._internalRoot.current;
  for(const element of [document.querySelector("#root"),document.querySelector("#app"),document.body]){
    if(!element)continue;
    const key=Object.getOwnPropertyNames(element).find(k=>k.startsWith("__reactContainer$"));if(key)return element[key]?.stateNode?.current||element[key];
  }
  return null;
}
const selectors={
  sidebarThread:'[data-sidebar-thread-id], [data-thread-id][data-sidebar-item], nav a[href*="/local/"], [data-testid^="sidebar-thread-"]',
  threadTitle:'[data-sidebar-thread-title], [data-thread-title], .truncate',
};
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
const allowedPrefixes=new Set(["app-server-manager-signals-","app-shared-","app-initial-","vscode-api-","initialize-app-host-services-","app-services-","host-services-","entrypoint-"]);
function trustedAsset(raw,prefix) {
  if(!allowedPrefixes.has(prefix) || !raw)return null;
  try {const u=new URL(raw,location.href);
    if(u.protocol!=="app:" || u.hostname!=="-" || u.search || u.hash || !u.pathname.startsWith("/assets/"+prefix) || !/^\/assets\/[\w.-]+\.js$/.test(u.pathname))return null;
    return u.href;
  }catch{return null;}
}
let modernExports=null;
async function nativeModernExports() {
  if(modernExports)return modernExports;
  const candidates=[...document.querySelectorAll('script[type="module"][src]')].map(s=>s.src).filter(s=>/^app:\/\/-\/assets\/\d+\.[a-f\d]+\.js$/.test(s));
  for(const src of candidates.slice(0,8)){
    const loaded=await import(src);
    const cache=loaded?.__webpack_require__?.c;
    if(!cache)continue;
    const rows=[];
    for(const module of Object.values(cache).slice(0,10000)){
      const api=module?.exports;
      if(typeof api==="function")rows.push(api);
      if(api && (typeof api==="object"||typeof api==="function"))rows.push(...Object.values(api).slice(0,256));
    }
    if(rows.length)return modernExports=rows;
  }
  return [];
}
async function nativeAsset(prefix) {
  if(!allowedPrefixes.has(prefix))return null;
  const resources=[...document.querySelectorAll("script[src],link[href]")].map(e=>e.src||e.href).concat(performance.getEntriesByType?.("resource")?.map(e=>e.name)||[]);
  for(const url of resources){const source=trustedAsset(url,prefix);if(source)return source;}
  if(resources.some(s=>/^app:\/\/-\/assets\/\d+\.[a-f\d]+\.js$/.test(s)))return null;
  // Resolve only package-relative names in the local signed application.
  for(const src of resources.filter(s=>/^app:\/\/-\/assets\/[\w.-]+\.js$/.test(s)).slice(0,8)){
    const res=await fetch(src);if(!res.ok)continue;
    const code=await res.text();if(code.length>16*1024*1024)continue;
    const match=code.match(new RegExp('["\'](\\.\\/(?:assets\\/)?'+prefix+'[\\w.-]+\\.js)["\']'));
    if(match){const name=match[1].split('/').at(-1);const url=trustedAsset("app://-/assets/"+name,prefix);if(url)return url;}
  }
  return null;
}
async function loadNativeModule(prefix){
  const cached=moduleCache.get(prefix);
  if(cached && Date.now()-cached.time<30000)return cached.promise;
  const promise=nativeAsset(prefix).then(url=>url?import(url):null);
  moduleCache.set(prefix,{time:Date.now(),promise});return promise;
}
function dispatcherFromModule(module){return Object.values(module||{}).find(v=>typeof v?.dispatchHostMessage==="function"&&typeof v?.subscribe==="function");}
async function localManager(){
  if(manager?.requestClient?.disposed!==true && manager)return manager;
  if(managerLoading)return managerLoading;
  if(Date.now()<retryAfter)return null;
  managerLoading=sideChatManager().then(m=>{manager=m;observeFork(m);return m;}).catch(()=>{retryAfter=Date.now()+10000;return null;}).finally(()=>managerLoading=null);
  return managerLoading;
}
async function readCodexAppSetting(name){if(name!=="localeOverride")throw Error("未知设置");return (await (await codexHostServices()).settings.readAll())?.values?.localeOverride;}
async function writeCodexAppSetting(name,value){if(name!=="localeOverride")throw Error("未知设置");await (await codexHostServices()).settings.write("localeOverride",value);}

  async function refreshRecentConversationsForHost() {
    try {
      const signals = await loadNativeModule("app-server-manager-signals-");
      const sendRequest = Object.values(signals || {}).find((candidate) => {
        if (typeof candidate !== "function") return false;
        try {
          const source = Function.prototype.toString.call(candidate).replace(/\s+/g, "");
          return /^function[$\w]+\(e,t\)\{return[$\w]+\.sendRequest\(e,t\)\}$/.test(source);
        } catch {
          return false;
        }
      });
      if (typeof sendRequest !== "function") return false;
      await sendRequest("refresh-recent-conversations-for-host", { hostId: "local", sortKey: "updated_at" });
      return true;
    } catch (error) {
      window.__codexRecentConversationRefreshFailures = window.__codexRecentConversationRefreshFailures || [];
      window.__codexRecentConversationRefreshFailures.push(String(error?.stack || error));
      return false;
    }
  }
function observeFork(client){
  if(observeUndo || !client || typeof client.sendRequest!=="function" || !enabled("codexAppSideChatSave"))return;
  const original=client.sendRequest,owned=Object.hasOwn(client,"sendRequest");
  const capture=function(method,params,...rest){
    const result=original.call(this,method,params,...rest);
    if(method==="thread/fork" && params?.ephemeral===true && normalizedCodexThreadUuid(params.threadId)){
      const boundary={source_id:params.threadId,last_turn_id:params.lastTurnId,before_turn_id:params.beforeTurnId};
      Promise.resolve(result).then(reply=>{
        if(normalizedCodexThreadUuid(reply?.thread?.id))sideBoundaries.set(reply.thread.id,boundary);
        if(sideBoundaries.size>128)sideBoundaries.delete(sideBoundaries.keys().next().value);
      }).catch(()=>{});
    }
    return result;
  };
  client.sendRequest=capture;
  observeUndo=()=>{if(client.sendRequest===capture){if(owned)client.sendRequest=original;else delete client.sendRequest;}observeUndo=null;};
}
