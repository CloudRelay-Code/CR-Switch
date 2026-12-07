"""Exercise Codex navigation and the management page in separate Chromium worlds."""
import unittest
from pathlib import Path

from playwright.sync_api import sync_playwright

RENDERER = Path(__file__).resolve().parents[2] / "src-tauri/src/codex_desktop/renderer"


class PanelInput(unittest.TestCase):
    def test_management_waits_for_local_input_and_visibility(self):
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(executable_path=playwright.chromium.executable_path)
            page = browser.new_page()
            page.set_content("""
              <aside class="app-shell-left-panel" style="width:200px">
                <nav><div><button id="plugins">Plugins</button></div></nav>
              </aside><main id="native"></main>
            """)
            session = page.context.new_cdp_session(page)
            session.send("Page.enable")
            main = session.send("Page.getFrameTree")["frameTree"]["frame"]["id"]
            world = session.send("Page.createIsolatedWorld", {"frameId": main, "worldName": "CRS local management test"})["executionContextId"]

            def isolated(expression):
                result = session.send("Runtime.evaluate", {
                    "contextId": world, "expression": expression, "returnByValue": True,
                    "awaitPromise": True,
                })
                self.assertNotIn("exceptionDetails", result, result.get("exceptionDetails"))
                return result["result"].get("value")

            isolated("""
              window.__crsDesktopCall = function(){};
              window.requests = [];
              window.__crsDesktopRequest = async (route, payload) => {
                requests.push([route, payload]);
                if (route === '/panel/visibility' && payload.visible) {
                  await new Promise(resolve => { window.acknowledgeVisibility = resolve; });
                }
                return {status:'ok'};
              };
            """)
            isolated((RENDERER / "panel.js").read_text())
            isolated("""
              window.opens = 0; window.submissions = 0; window.changes = 0;
              __crsManagementPanel.register("providers", () => {
                opens++;
                const body = __crsManagementPanel.beginPage("providers");
                body.innerHTML = '<form><input aria-label="Name"><input type="checkbox" aria-label="Enable"><button type="submit">Save</button></form>';
                const form = body.firstChild;
                form.addEventListener('submit', event => { event.preventDefault(); submissions++; });
                form.addEventListener('change', event => { if (event.target.type === 'checkbox') changes++; });
              });
            """)
            isolated((RENDERER / "navigation.js").read_text())
            entry = page.get_by_role("button", name="CR-Switch", exact=True)
            entry.wait_for()

            entry.evaluate("button => button.click()")
            self.assertEqual(isolated("requests.filter(([r,p]) => r === '/panel/visibility' && p.visible).length"), 0)
            entry.click()
            self.assertEqual(isolated("requests.filter(([r,p]) => r === '/panel/visibility' && p.visible).length"), 1)
            self.assertEqual(page.locator("#crs-desktop-panel").count(), 0)
            page.locator("#plugins").click()
            isolated("acknowledgeVisibility()")
            self.assertEqual(isolated("opens"), 0)

            entry.focus()
            page.keyboard.press("Enter")
            isolated("acknowledgeVisibility()")
            check = page.get_by_role("checkbox", name="Enable")
            check.wait_for()
            check.evaluate("element => element.click()")
            self.assertEqual(isolated("changes"), 0)
            self.assertFalse(check.is_checked())
            check.focus()
            page.keyboard.press("Space")
            self.assertTrue(check.is_checked())
            self.assertEqual(isolated("changes"), 1)
            page.locator("form").evaluate("form => form.requestSubmit()")
            self.assertEqual(isolated("submissions"), 0)
            page.get_by_role("button", name="Save").click()
            self.assertEqual(isolated("submissions"), 1)
            page.locator("#plugins").evaluate("element => element.click()")
            self.assertEqual(page.locator("#crs-desktop-panel").count(), 1)
            page.locator("#plugins").click()
            page.locator("#crs-desktop-panel").wait_for(state="detached")
            self.assertFalse(isolated("requests.filter(([r]) => r === '/panel/visibility').at(-1)[1].visible"))
            browser.close()


if __name__ == "__main__":
    unittest.main()
