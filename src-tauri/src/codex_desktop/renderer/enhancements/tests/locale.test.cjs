const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const program = ["native-settings", "locale-i18n", "locale-menu", "locale"]
  .map(name => fs.readFileSync(path.join(__dirname, "..", name + ".js"), "utf8")).join("\n");

function fixture(initial = null) {
  const store = new Map(), writes = [], timers = new Map();
  const config = Object.freeze({ name: "72216192", value: { other: 8 },
    get(key, fallback) { return this.value[key] ?? fallback; } });
  const sdk = { getLayer(){return config;}, getDynamicConfig(){return config;} };
  const menu = { items: [{ label: "Switch between Chat and tabs", nativeCommandId: 34, enabled:false, accelerator:"Alt+Tab" },
    { label: "Go to Chat 2" }, { label: "Codex" }, { label: "Project name" }] };
  const settings = Object.assign(function rpc(){}, {
    async read(key) { assert.equal(key, "localeOverride"); return { effective: initial }; },
    async write(key, value) { assert.equal(key, "localeOverride"); writes.push(value); initial = value; },
  });
  const services = { settings, applicationMenu: { async getSnapshot() {return menu;} } };
  const owner = {appServices:services, setAppServices(value){this.appServices = value;}};
  const controls = [];
  const context = vm.createContext({
    document: {documentElement:{lang:"zh-CN"}, querySelectorAll:()=>controls},
    window:{
      localStorage: {getItem:k=>store.get(k),setItem:(k,v)=>store.set(k,v),removeItem:k=>store.delete(k)},
      setTimeout(fn,ms){const id=Symbol();timers.set(id,{fn,ms});return id;},
      clearTimeout:id=>timers.delete(id),
      __STATSIG__: {firstInstance:sdk,instances:{a:sdk}},
    },
  });
  const controller = vm.runInContext(program + "\ncreateChineseLocaleController()",context);
  context.codexLocaleHost=async()=>({owner,services:owner.appServices});
  return {sync:controller.sync, controller, window:context.window, settings, services, sdk, owner,
    store, writes, config, controls, timers, menu, context, select(value){initial=value;}};
}

test("offline language is limited to the i18n layer and repeated syncs undo cleanly", async()=>{
  const f=fixture(), original=f.sdk.getLayer;
  await f.sync(true,true);
  const read=f.sdk.getLayer;
  await f.sync(true,true);
  assert.equal(f.sdk.getLayer,read);
  assert.deepEqual(f.writes,["zh-CN"]);
  assert.equal(f.controller.ready,true);
  for(const method of ["getLayer","getDynamicConfig"]){
    const layer=f.sdk[method](72216192);
    assert.equal(layer.get("enable_i18n",false),true);
    assert.equal(layer.get("locale_source"),"SYSTEM");
    assert.equal(layer.get("other"),8);
    assert.equal(layer.value.enable_i18n,true);
    assert.equal(f.sdk[method]("another"),f.config);
  }
  assert.equal(f.config.get("enable_i18n",false),false);
  await f.sync(false,false);
  assert.equal(f.sdk.getLayer,original);
  assert.equal(f.owner.appServices,f.services);
  assert.deepEqual(f.writes,["zh-CN",null]);
  assert.equal(f.store.size,0);
  assert.equal(f.timers.size,0);
});

test("automatic mode respects a chosen language and never undoes a later user change", async()=>{
  const f=fixture("ja-JP");
  await f.sync(true,true);
  assert.deepEqual(f.writes,[]);
  assert.equal(f.owner.appServices,f.services);
  await f.sync(true,false);
  await f.sync(false,false);
  assert.deepEqual(f.writes,["zh-CN","ja-JP"]);
  await f.sync(true,false);
  f.select("de-DE");
  await f.sync(false,false);
  assert.deepEqual(f.writes,["zh-CN","ja-JP","zh-CN"]);
  assert.equal(f.store.size,0);
});

test("a locale saved by older CRS versions can be restored without reloading the page",async()=>{
  const f=fixture("zh-CN");
  f.store.set("crs.forceChineseLocale.managed.v1",JSON.stringify({appliedLocale:"zh-CN",previousValue:"en-US"}));
  await f.sync(false,false);
  assert.deepEqual(f.writes,["en-US"]);
});

test("already Chinese with a cached offline layer refreshes only the language provider",async()=>{
  const f=fixture("zh-CN");
  const cache=[[f.config,false],["other"],[42,f.config]];
  let renders=0;
  function provider(){return "enable_i18n";}
  f.controls.push({}, {__reactFiber$test:{return:{type:provider,updateQueue:{memoCache:{data:cache}},
    memoizedState:{memoizedState:null,queue:{dispatch(){renders++;}}}}}});
  await f.sync(true,true);
  assert.equal(cache[2][1].get("enable_i18n"),true);
  assert.equal(cache[0][0],f.config);
  assert.equal(renders,1);
  assert.deepEqual(f.writes,[]);
  cache[0][0]=cache[2][1];
  await f.sync(false,false);
  assert.equal(cache[2][1],f.config);
  assert.deepEqual(f.writes,[]);
});

test("menu fallback preserves RPC handles, command behavior and the original snapshot",async()=>{
  const f=fixture();
  await f.sync(true,false);
  const proxy=f.owner.appServices;
  assert.equal(proxy.settings,f.settings);
  const menu=await proxy.applicationMenu.getSnapshot();
  assert.deepEqual({...menu.items[0]},{...f.menu.items[0],label:"在聊天与标签页之间切换"});
  assert.equal(menu.items[1].label,"转到对话 2");
  assert.equal(menu.items[2].label,"Codex");
  assert.equal(menu.items[3].label,"Project name");
  assert.equal(f.menu.items[0].label,"Switch between Chat and tabs");
  f.context.document.documentElement.lang="ja-JP";
  assert.equal(await proxy.applicationMenu.getSnapshot(),f.menu);
  const replacement={};
  f.owner.setAppServices(replacement);
  f.controller.dispose();
  assert.equal(f.owner.appServices,replacement);
});

test("delayed SDK and legacy settings work without network access",async()=>{
  const f=fixture();
  delete f.window.__STATSIG__;
  delete f.settings.read;
  f.settings.readAll=async()=>({values:{localeOverride:f.writes.at(-1)}});
  await f.sync(true,true);
  f.window.__STATSIG__={instance:f.sdk};
  await f.sync(true,true);
  assert.equal(f.sdk.getLayer("72216192").get("enable_i18n"),true);
  f.controller.dispose();
  assert.equal(f.timers.size,0);
  assert.equal(f.sdk.getLayer("72216192"),f.config);
});

test("an unreadable restore point prevents a write and pending retries stop on opt-out",async()=>{
  const f=fixture("ko-KR");
  f.window.localStorage.setItem=()=>{throw Error("full");};
  const pending=f.sync(true,false);
  await new Promise(setImmediate);
  assert.ok(f.timers.size>0);
  await f.sync(false,false);
  await pending;
  assert.deepEqual(f.writes,[]);
  assert.equal(f.timers.size,0);
});
