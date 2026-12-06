const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { JSDOM } = require('jsdom');
const dir = path.dirname(__dirname);
const catalog = JSON.parse(fs.readFileSync(path.join(dir,'../../enhancements/catalog.json'),'utf8'));
function read(name) {return fs.readFileSync(path.join(dir,name),'utf8');}
function host(rows = {},fail = false) {
  const values = Object.fromEntries(catalog.items.map(item => [item.key,item.default]));
  Object.assign(values,rows);
  const result = { platform:"linux",catalog,values,statuses:{},auth:"apiKey",mode:"direct" };
  const dom = new JSDOM('<main><div id="settings"></div><div class="ProseMirror" contenteditable="true"></div></main>',{url:'https://local.example/',runScripts:'outside-only',pretendToBeVisual:true});
  let calls=[];dom.window.__crsDesktopRequest=async(route,payload)=>{
    calls.push([route,payload]); assert.equal(route,'/enhancements');
    if(payload.op==='set'){ if(fail)throw Error('模拟写入失败');values[payload.key]=payload.value; }
    return result;
  };
  assert.ok(fs.existsSync(path.join(dir,'runtime.js')),'trusted enhancement runtime is missing');
  const file = fs.readFileSync(path.join(dir,'../../enhancements/mod.rs'),'utf8');
  const isolated = file.slice(file.indexOf("pub fn renderer()"),file.indexOf("fn native_renderer()"));
  const parts=[...isolated.matchAll(/include_str!\("\.\.\/renderer\/enhancements\/([^"]+\.js)"\)/g)].map(m=>read(m[1]));
  assert.ok(parts.length>4,'Rust must ship actual enhancement fragments');
  dom.window.eval('(function(){'+parts.join('\n').replace('export function renderEnhancements','function renderEnhancements')+'\nwindow.__crsTestEnhancementPage=host=>renderEnhancements(host,desktopRequest);})();');
  return {dom,calls};
}
test('mounted Codex controls write exactly one field and rollback failed saves',async()=>{
  const {dom,calls}=host({},true);
  try {
    const element=dom.window.document.querySelector('#settings');
    const view=dom.window.__crsTestEnhancementPage(element);await view.ready;
    const control=element.querySelector('[data-setting="codexAppPasteFix"] input');
    assert.ok(control); assert.equal(control.checked,false);
    control.click();
    await new Promise(r=>setTimeout(r,15));
    assert.equal(control.checked,false);
    assert.ok(element.textContent.includes('模拟写入失败'));
    const patches=calls.filter(([,p])=>p.op==='set');
    assert.equal(patches.length,1); assert.equal(patches[0][1].key,'codexAppPasteFix');
    assert.ok(!element.querySelector('[data-setting="codexAppOfflineAutoReview"] input'));
  } finally{dom.window.__crsEnhancementRuntime.dispose();dom.window.close();}
});
test('a real composer pastes short plain text while large snippets stay with Codex',async()=>{
  const {dom}=host({codexAppPasteFix:true});
  try {
    await new Promise(r=>setTimeout(r,30));
    const {document}=dom.window;
    let inserted=[];
    document.execCommand=(op,_,txt)=>{inserted.push([op,txt]);return true;};
    const composer=document.querySelector('.ProseMirror');
    for (const text of ['hello','x'.repeat(20001)]) {
      const event=new dom.window.Event('paste',{bubbles:true,cancelable:true});
      Object.defineProperty(event,'clipboardData',{value:{getData:()=>text}});
      composer.dispatchEvent(event);
      assert.equal(event.defaultPrevented,text==='hello');
    }
    assert.deepEqual(inserted,[['insertText','hello']]);
  } finally{dom.window.__crsEnhancementRuntime.dispose();dom.window.close();}
});

test('failed edits restore the actual quota field and never submit a stale sibling',async()=>{
  const quota={enabled:true,fiveHourThreshold:91,weeklyThreshold:97};
  const {dom,calls}=host({codexQuotaProtection:quota},true);
  try {
    const element=dom.window.document.querySelector('#settings');
    const view=dom.window.__crsTestEnhancementPage(element);await view.ready;
    const check=element.querySelector('input[aria-label="官方账号额度保护"]');
    const week=Array.from(element.querySelectorAll('label')).find(l=>l.textContent.includes("每周阈值")).querySelector('input');
    week.value="83";week.dispatchEvent(new dom.window.Event('change'));
    await new Promise(r=>setTimeout(r,10));
    assert.equal(week.value,"97");
    const patch=calls.find(([,p])=>p.op==="set")[1];
    assert.equal(patch.field,"weeklyThreshold");assert.equal(patch.value,83);
    check.click();await new Promise(r=>setTimeout(r,10));assert.equal(check.checked,true);
  } finally{dom.window.__crsEnhancementRuntime.dispose();dom.window.close();}
});

test('the embedded enhancement page immediately releases its refresh listener on navigation',async()=>{
  const {dom,calls}=host({});
  try{
    const element=dom.window.document.querySelector('#settings');
    const dispose=dom.window.__crsRenderEnhancements(element);
    assert.equal(typeof dispose,'function');
    await new Promise(resolve=>setTimeout(resolve,15));
    dispose();
    const reads=calls.filter(([,p])=>p.op==='get').length;
    dom.window.dispatchEvent(new dom.window.Event('crs-enhancements-changed'));
    await new Promise(resolve=>setTimeout(resolve,15));
    assert.equal(calls.filter(([,p])=>p.op==='get').length,reads);
  }finally{dom.window.__crsEnhancementRuntime.dispose();dom.window.close();}
});

test('a late poll cannot replace a confirmed edit or re-enable pending controls',async()=>{
  const {dom}=host({});
  const element=dom.window.document.querySelector('#settings');
  const view=dom.window.__crsTestEnhancementPage(element);
  try{
    await view.ready;
    const backend=dom.window.__crsDesktopRequest;
    const snapshot=structuredClone(await backend('/enhancements',{op:'get'}));
    let releaseRead,releaseSave;
    dom.window.__crsDesktopRequest=async(route,payload)=>{
      if(payload.op==='get')return new Promise(resolve=>{releaseRead=()=>resolve(snapshot);});
      const next=await backend(route,payload);
      if(payload.op==='set')return new Promise(resolve=>{releaseSave=()=>resolve(next);});
      return next;
    };
    const poll=view.refresh();
    const check=()=>element.querySelector('[data-setting="codexAppPasteFix"] input');
    check().click();
    assert.equal(element.querySelector('[data-setting="codexAppPromptArgs"] input').disabled,true);
    await new Promise(resolve=>setTimeout(resolve,0));
    releaseSave();
    await new Promise(resolve=>setTimeout(resolve,0));
    assert.equal(check().checked,true);
    releaseRead();
    await poll;
    assert.equal(check().checked,true);
  }finally{view.dispose();dom.window.__crsEnhancementRuntime.dispose();dom.window.close();}
});
