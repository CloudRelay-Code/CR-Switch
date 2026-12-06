"""Exercise the two enhancement programs in Chromium's real default and isolated worlds."""

import json
import re
import unittest
from pathlib import Path

from playwright.sync_api import sync_playwright


RENDERER = Path(__file__).resolve().parents[1]
RUST = RENDERER.parents[1] / "enhancements" / "mod.rs"
CATALOG = json.loads((RUST.parent / "catalog.json").read_text())
THREAD = "aaaaaaaa-bbbb-4ccc-8ddd-000000000001"
SIDE = "aaaaaaaa-bbbb-4ccc-8ddd-000000000002"


def programs():
    source = RUST.read_text()
    isolated = source.partition("pub fn renderer()")[2].partition("fn native_renderer()")[0]
    native = source.partition("fn native_renderer()")[2].partition("#[cfg(test)]")[0]

    def fragments(section):
        names = re.findall(r'include_str!\("\.\./renderer/enhancements/([^"]+\.js)"\)', section)
        return "\n".join((RENDERER / name).read_text() for name in names)

    return (
        "(function(){\n" + fragments(isolated).replace("export function renderEnhancements", "function renderEnhancements") + "\n})();",
        "(function(){\n" + fragments(native) + "\n})();",
    )


class BrowserWorlds(unittest.TestCase):
    def test_management_binding_stays_isolated_and_native_actions_use_trusted_clicks(self):
        isolated, native = programs()
        self.assertNotRegex(native, r"__crsDesktopRequest|\beval\s*\(|new\s+Function\s*\(")
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(executable_path=playwright.chromium.executable_path)
            page = browser.new_page()
            html = f'''<header role="banner"></header>
            <nav><div data-sidebar-thread-id="{THREAD}" data-active="true"><span>Fixture thread</span></div></nav>
            <main><div id="settings"></div><article data-message-author-role="assistant"><h2>One</h2>Okay<h2>Two</h2></article>
            <div data-tab-id="sidechat:{SIDE}"><button data-app-shell-tab-close-button>Close</button></div>
            <div data-codex-composer-root data-composer-placement="thread">
            <div data-above-composer-conversation-id="local:{THREAD}"></div>
            <div class="ProseMirror" contenteditable="true"></div><button data-fixture-send>Send</button></div></main>'''
            page.route("https://crs.test/**", lambda route: route.fulfill(body=html, content_type="text/html"))
            page.goto("https://crs.test/index.html")
            cdp = page.context.new_cdp_session(page)
            cdp.send("Page.enable")
            frame = cdp.send("Page.getFrameTree")["frameTree"]["frame"]["id"]
            world = cdp.send("Page.createIsolatedWorld", {"frameId": frame, "worldName": "CRS-fixture"})["executionContextId"]

            def injected(script):
                result = cdp.send("Runtime.evaluate", {"contextId": world, "expression": script, "returnByValue": True, "awaitPromise": True})
                self.assertNotIn("exceptionDetails", result, str(result))
                return result["result"].get("value")

            page.evaluate("""() => {
              window.nativeCalls=[];
              window.__crsWeixinDesktopSync={services:{localThreadCatalog:{notifyThread(){}}}};
              window.fixtures={getHostId:()=>"local",requestClient:{disposed:false},
                getConversation:id=>({hostId:"local",turns:[{turnId:"turn-1",status:"completed",items:[]}],requests:[]}),
                sendRequest:async(method,args)=>{window.nativeCalls.push([method,args]);return {text:JSON.stringify({suggestion:"Review the change"})};}};
              document.querySelector('[data-fixture-send]').onclick=()=>{
                document.querySelector(".ProseMirror").replaceChildren();
                const answer=document.createElement("p");
                answer.textContent="Here is the new answer.";
                document.querySelector("article").append(answer);
              };
            }""")
            page.evaluate("() => {" + native + "}")
            page.evaluate("() => window.__crsSideChatSaveState.manager = new WeakRef(window.fixtures)")
            values = {r["key"]: r["default"] for r in CATALOG["items"]}
            values.update({"codexAppPasteFix": True, "codexAppSessionDelete": True, "codexAppSessionDeleteSkipConfirm": True,
                           "codexAppSideChatSave": True, "codexAppStepwiseEnabled": True, "codexAppNativePredictions": True, "enhancementsEnabled": True})
            snapshot = json.dumps({"platform": "linux", "catalog": CATALOG, "values": values, "auth": "apiKey", "statuses": {}, "mode": "direct"})
            injected("window.testSnapshot=" + snapshot + "; window.backendCalls=[];window.__crsDesktopRequest=async(path,data)=>{"
                     "if(path!='/enhancements')throw Error('unknown route');backendCalls.push(data);"
                     "if(data.op==='set')testSnapshot.values[data.key]=data.value;"
                     "if(data.op==='report')document.documentElement.dataset.testWeixinCatalog=data.capabilities['weixin-desktop-sync'];return testSnapshot;};")
            injected(isolated)
            injected("window.__crsRenderEnhancements(document.querySelector('#settings'))")
            self.assertIsNone(page.evaluate("() => window.__crsDesktopRequest"))
            self.assertTrue(injected("typeof window.__crsDesktopRequest==='function' && !window.fixtures && !window.__crsNativePresentation"))
            self.assertTrue(page.evaluate("() => !!window.__crsNativePresentation && !window.__crsEnhancementRuntime"))
            page.wait_for_function("() => document.documentElement.dataset.testWeixinCatalog==='available'")
            check = page.locator('[data-setting="codexAppPasteFix"] input')
            check.evaluate("e=>e.click()")
            self.assertEqual(injected("backendCalls.filter(m=>m.op==='set').length"), 0)
            page.locator('[data-setting="codexAppPasteFix"]').evaluate('e=>e.closest("details").open=true')
            check.click()
            self.assertEqual(injected("backendCalls.filter(m=>m.op==='set').length"), 1)
            check.click()
            page.locator(".ProseMirror").focus()
            page.evaluate("""() => {
              const data=new DataTransfer();data.setData("text/plain","two-world paste");
              document.querySelector(".ProseMirror").dispatchEvent(new ClipboardEvent("paste",{clipboardData:data,bubbles:true,cancelable:true}));
            }""")
            self.assertEqual(page.locator(".ProseMirror").text_content(), "two-world paste")

            row=page.locator('[data-sidebar-thread-id]')
            row.hover()
            archive = page.locator('[data-crs-archive]')
            archive.evaluate("e=>e.click()")
            page.locator('[data-crs-save-side]').evaluate("e=>e.click()")
            page.evaluate("""id=>document.dispatchEvent(new CustomEvent('crs-native-presentation-request',
              {detail:JSON.stringify({id:'synthetic-sample',op:'steps',value:id})}))""", THREAD)
            self.assertEqual(page.evaluate("() => nativeCalls.length"), 0)
            self.assertEqual(injected("backendCalls.filter(m=>m.op==='sideChatSource'||m.op==='sideChatSave').length"),0)
            archive.click()
            page.wait_for_function("() => nativeCalls.some(call=>call[0]==='thread/archive')")
            self.assertEqual(page.evaluate("() => nativeCalls[0]"), ["thread/archive",{"threadId":THREAD}])
            page.locator("[data-crs-native-banner] button").click()
            page.wait_for_function("() => nativeCalls.some(call=>call[0]==='thread/unarchive')")
            self.assertEqual(page.evaluate("() => nativeCalls[1]"), ["thread/unarchive",{"threadId":THREAD}])
            page.locator("[data-fixture-send]").click()
            suggestion = page.locator("[data-crs-prediction]")
            suggestion.wait_for()
            suggestion.evaluate("e=>e.click()")
            editor = page.locator(".ProseMirror")
            editor.evaluate("e=>e.dispatchEvent(new KeyboardEvent('keydown',{key:'Tab',bubbles:true,cancelable:true}))")
            self.assertEqual(editor.text_content(), "")
            editor.focus()
            page.keyboard.press("Tab")
            self.assertEqual(editor.text_content(), "Review the change")
            self.assertEqual(suggestion.count(), 0)
            injected("window.__crsEnhancementRuntime.dispose()")
            page.evaluate("() => window.__crsNativePresentation.dispose()")
            browser.close()


if __name__ == "__main__":
    unittest.main()
