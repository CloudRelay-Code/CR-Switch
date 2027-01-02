window.__crsNativePresentation?.dispose();
const gates=["enhancementsEnabled","codexAppSessionDelete","codexAppSessionDeleteSkipConfirm","codexAppSideChatSave",
  "codexAppNativePredictions","codexAppStepwiseEnabled","codexAppPetRealMouseLook","codexAppForceChineseLocale","codexAppHistoryTurnRecovery"];
const chineseLocale = createChineseLocaleController();
let authMode="unknown",repairStamp=null,archiveUndo=null;
const sampled=new Map(),allowedSamples=new Map();
function updateSettings(value){
  crsBackendSettings=Object.fromEntries(gates.map(k=>[k,value?.values?.[k]===true]));crsBackendSettingsLoaded=true;
  authMode=value?.auth==="apiKey"?"apiKey":"unknown";
  void chineseLocale.sync(enabled("codexAppForceChineseLocale"), value?.automaticChineseLocale === true);
  if(enabled("codexAppPetRealMouseLook")&&document.querySelector('[data-avatar-mascot="true"]'))installPet();
  else window.__crsPetRealMouseLook?.stop?.();
  if(enabled("codexAppSideChatSave"))void localManager().then(observeFork).catch(()=>{});
  else observeUndo?.();
  if(enabled("codexAppHistoryTurnRecovery") && Number.isSafeInteger(value?.indexCheckedAt) && repairStamp!==value.indexCheckedAt){
    repairStamp=value.indexCheckedAt;void runHistoryTurnRecovery("crs-index-"+repairStamp).catch(()=>{});
  }
}
function grantPointer(event){
  if(!event.isTrusted)return;
  const side=event.target?.closest?.('[data-crs-save-side]')?.closest('[data-tab-id^="sidechat:"]');
  if(side && side.querySelector(':scope > [data-app-shell-tab-close-button]')){
    const id=normalizedCodexThreadUuid(side.dataset.tabId.slice(9));if(id)userGranted.set(id,Date.now());
  }
  const thread=currentSessionRef();
  if(thread.host_id!=="local" || !thread.session_id)return;
  if(event.target?.closest?.('[data-crs-sample-now], [data-codex-composer-root] button, [data-codex-composer] button') ||
     (event.type==="keydown"&&event.key==="Enter"&&!event.shiftKey&&!event.isComposing&&event.target?.closest?.('[data-codex-composer-root],.ProseMirror'))) {
    allowedSamples.set(thread.session_id,Date.now());if(allowedSamples.size>100)allowedSamples.delete(allowedSamples.keys().next().value);
  }
}
on(document,"pointerdown",grantPointer);on(document,"click",grantPointer);on(document,"keydown",grantPointer);
on(document,"pointermove",e=>{if(e.isTrusted&&enabled("codexAppPetRealMouseLook"))window.__crsPetRealMouseLook?.updateScreenPoint?.({x:e.screenX,y:e.screenY});});
async function prepareSide(id){
  const grant=userGranted.get(id);if(!grant||Date.now()-grant>3000||!enabled("codexAppSideChatSave"))throw Error("请点击本机旁支的保存按钮。");
  userGranted.delete(id);
  const owner=await localManager();if(!owner)throw Error("当前 Codex 没有可用的本机会话管理器。");
  const conversation=owner.getConversation(id);
  const turns=sideChatSaveReady(conversation),sourceId=normalizedCodexThreadUuid(conversation.forkedFromId);
  if(!sourceId)throw Error("原生旁支未记录主会话。");
  const cut=sideBoundaries.get(id);
  const fingerprint=JSON.stringify(turns);let entry=prepared.get(id);
  if(!entry||entry.fingerprint!==fingerprint)entry={saveId:crypto.randomUUID(),savedAt:new Date().toISOString(),fingerprint};
  entry.assignment=await owner.getThreadProjectAssignment(sourceId);
  entry.title=sideChatForkTitle(owner.getConversation(sourceId),owner.getRecentConversations());
  entry.when=Date.now();prepared.set(id,entry);
  if(prepared.size>64)prepared.delete(prepared.keys().next().value);
  return {sourceId,createdAt:conversation.createdAt,cut,turns,saveId:entry.saveId,savedAt:entry.savedAt};
}
async function finishSide(id,result){
  const entry=prepared.get(id);
  if(!entry||entry.saveId!==result?.session_id||Date.now()-entry.when>90000||!enabled("codexAppSideChatSave"))throw Error("旁支保存上下文已变更。");
  if(typeof result.path!=="string"||!result.path.replaceAll("\\","/").endsWith("-"+entry.saveId+".jsonl")||!/[\/]sessions[\/]\d{4}[\/]\d{2}[\/]\d{2}[\/]rollout-/.test(result.path.replaceAll("\\","/")))throw Error("原生会话记录路径不匹配。");
  const owner=await localManager(),conversation=owner?.getConversation(id);
  const turns=sideChatSaveReady(conversation);
  if(JSON.stringify(turns)!==entry.fingerprint)throw Error("旁支内容已变化，请重新保存。");
  await owner.sendRequest("thread/resume",{threadId:entry.saveId,path:result.path,excludeTurns:true,...(conversation.latestModel?{model:conversation.latestModel}:{})});
  const read=await owner.sendRequest("thread/read",{threadId:entry.saveId,includeTurns:true});
  verifySavedSideChat(read.thread,entry.saveId,turns);await assignSavedSideChat(owner,entry.saveId,entry.assignment);
  if(entry.title && typeof owner.renameConversation==="function")await owner.renameConversation(entry.saveId,entry.title);
  await refreshRecentConversationsForHost();await openSavedSideChat(entry.saveId);prepared.delete(id);return true;
}
async function nativeSample(kind,id){
  const permission=kind==="prediction"?"codexAppNativePredictions":"codexAppStepwiseEnabled";
  if(!enabled(permission)||kind==="prediction"&&authMode!=="apiKey"||currentSessionRef().session_id!==id||currentSessionRef().host_id!=="local")return null;
  const grant=allowedSamples.get(id);if(!grant||Date.now()-grant>3600000)return null;
  const owner=await localManager(),conversation=owner?.getConversation?.(id);
  if(!conversation||conversation.hostId!=="local"||conversation.requests?.length)return null;
  const turn=conversation.turns?.at(-1);if(turn?.status!=="completed"||!turn.turnId)return null;
  const key=kind+"/"+id+"/"+turn.turnId;if(sampled.has(key))return await sampled.get(key);
  const promise=owner.sendRequest("thread/sample",{threadId:id,expectedTurnId:turn.turnId,
    prompt:kind==="prediction"?prompt:nextStepsPrompt,turnTrigger:"composer_predictions",disableMcp:true}).then(r=>typeof r?.text==="string"?r.text.slice(0,8192):null).catch(()=>null);
  if(sampled.size>=100)sampled.delete(sampled.keys().next().value);sampled.set(key,promise);
  return await promise;
}
function notifyNativeBanner(text,onUndo){
  document.querySelector("[data-crs-native-banner]")?.remove();
  const banner=document.createElement("div");banner.dataset.crsNativeBanner="true";banner.setAttribute("role","status");banner.textContent=text;
  Object.assign(banner.style,{position:"fixed",bottom:"20px",right:"20px",padding:"7px 12px",background:"Canvas",color:"CanvasText",zIndex:9999,borderRadius:"6px"});
  if(onUndo){const undo=document.createElement("button");undo.textContent="撤销";undo.type="button";undo.onclick=e=>{if(e.isTrusted)void onUndo().then(()=>banner.remove()).catch(e=>notifyNativeBanner(e.message));};banner.append(" ",undo);}
  document.body.append(banner);window.setTimeout(()=>banner.remove(),15000);
}
on(document,"click",async event=>{
  const archive=event.target?.closest?.("[data-crs-archive]");if(!event.isTrusted||!archive||!enabled("codexAppSessionDelete"))return;
  const row=archive.closest(selectors.sidebarThread),ref=sessionRefFromRow(row);
  if(!ref.session_id||ref.host_id!=="local"||ref.session_id!==archive.dataset.crsArchive)return;
  event.preventDefault();event.stopPropagation();
  try{
    if(!crsBackendSettings.codexAppSessionDeleteSkipConfirm&&!window.confirm("将这条本机会话移出列表？可在提示中撤销。"))return;
    const owner=await localManager();if(!owner)throw Error("当前 Codex 版本缺少原生会话归档接口。");
    await owner.sendRequest("thread/archive",{threadId:ref.session_id});await refreshRecentConversationsForHost();
    archiveUndo=ref.session_id;notifyNativeBanner("会话已移入原生归档",async()=>{
      if(archiveUndo!==ref.session_id)return;await owner.sendRequest("thread/unarchive",{threadId:ref.session_id});await refreshRecentConversationsForHost();archiveUndo=null;
    });
  }catch(e){notifyNativeBanner(e.message||String(e));}
});
// Only these presentation operations reach the native world. There is no backend transport here.
on(document,"crs-native-presentation-request",async event=>{
  if(typeof event.detail!=="string"||event.detail.length>8192)return;
  let request;try{request=JSON.parse(event.detail);}catch{return;}
  if(typeof request.id!=="string"||request.id.length>64)return;
  let result,error;
  try{
    switch(request.op){
      case "sync":
        updateSettings(request.value);
        result={
          manager:!!(await localManager()),
          chineseLocale:chineseLocale.ready,
          pet:!!window.__crsPetRealMouseLook?.isReady?.(),
          weixinCatalog:typeof window.__crsWeixinDesktopSync?.services?.localThreadCatalog?.notifyThread==="function",
        };
        break;
      case "features":result={features:await nativeFeatureFetch(await localManager()),source:"app-server"};break;
      case "prediction":case "steps":result=await nativeSample(request.op,normalizedCodexThreadUuid(request.value));break;
      case "read-side": result=await prepareSide(normalizedCodexThreadUuid(request.value));break;
      case "open-side": result=await finishSide(normalizedCodexThreadUuid(request.value?.id),request.value?.result);break;
      default:return;
    }
  }catch(e){error=String(e?.message||e);}
  if(!nativeDisposed)document.dispatchEvent(new CustomEvent("crs-native-presentation-result",{detail:JSON.stringify({id:request.id,result,error})}));
});
window.__crsNativePresentation={dispose(){nativeDisposed=true;chineseLocale.dispose();observeUndo?.();eventCleanups.splice(0).forEach(fn=>fn());prepared.clear();userGranted.clear();allowedSamples.clear();sampled.clear();window.__crsHistoryTurnRecoveryRuntime?.dispose?.();window.__crsPetRealMouseLook?.stop?.();document.querySelector("[data-crs-native-banner]")?.remove();}};
document.dispatchEvent(new CustomEvent("crs-native-presentation-ready"));
