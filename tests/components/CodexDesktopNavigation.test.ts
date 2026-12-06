import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { beforeEach, afterEach, expect, test, vi } from "vitest";
import { within } from "@testing-library/react";
import { existsSync } from "node:fs";
import { resolve } from "node:path";
import vm from "node:vm";

const path = resolve(
  process.cwd(),
  "src-tauri/src/codex_desktop/renderer/navigation.js",
);
const source = existsSync(path) ? readFileSync(path, "utf8") : "";
const functions = [
  "crsNativeBackButton",
  "restoreCrsPageBackButton",
  "syncCrsPageBackButton",
  "installCrsPageNavigationCloseHandler",
  "closeCrsPageAfterNativeNavigation",
]
  .map((name) => {
    const match = source.match(
      new RegExp(`^  function ${name}\\([^]*?^  \\}`, "m"),
    );
    return match?.[0] || "";
  })
  .join("\n");

class Element {
  attributes = new Map<string, string>();
  title = "";
  button: Element | null = null;
  thread = false;
  backIcon = false;
  constructor(attributes: Record<string, string> = {}) {
    Object.entries(attributes).forEach(([key, value]) =>
      this.attributes.set(key, value),
    );
  }
  getAttribute(name: string) {
    return this.attributes.get(name) ?? null;
  }
  setAttribute(name: string, value: string) {
    this.attributes.set(name, value);
  }
  removeAttribute(name: string) {
    this.attributes.delete(name);
  }
  querySelector(_selector: string) {
    return this.backIcon ? {} : null;
  }
  closest(selector: string) {
    if (selector === "button") return this.button;
    if (selector === "[data-thread]") return this.thread ? this : null;
    return null;
  }
}

function harness(disabled = false, label = "返回") {
  let pageOpen = true;
  let pageNode = {};
  let closes = 0;
  let navigations = 0;
  const button = new Element({
    "aria-label": label,
    ...(disabled
      ? {
          disabled: "",
          "aria-disabled": "true",
          tabindex: "-1",
          "data-disabled": "",
        }
      : {}),
  });
  button.button = button;
  let current: Element | null = button;
  const listeners = new Set<Function>();
  const timers = new Map<number, Function>();
  let timerId = 0;
  const context = vm.createContext({
    setTimeout: (callback: Function) => {
      navigations++;
      timers.set(++timerId, callback);
      return timerId;
    },
    clearTimeout: (id: number) => timers.delete(id),
    window: {
      addEventListener: (_: string, handler: Function) =>
        listeners.add(handler),
      removeEventListener: (_: string, handler: Function) =>
        listeners.delete(handler),
    },
    Element,
    crsPageSelector: "#crs-desktop-panel",
    selectors: { appHeader: ".header, .tint", sidebarThread: "[data-thread]" },
    document: {
      querySelector: () => (pageOpen ? pageNode : null),
      querySelectorAll: (selector: string) => {
        assert.equal(selector, ".header button, .tint button");
        return current ? [current] : [];
      },
      addEventListener: (_: string, handler: Function) =>
        listeners.add(handler),
      removeEventListener: (_: string, handler: Function) =>
        listeners.delete(handler),
    },
    closeCrsPage: () => {
      closes++;
      pageOpen = false;
      timers.delete(context.window.__crsPageNavigationCloseTimer);
      context.window.__crsPageNavigationCloseTimer = null;
      vm.runInContext("restoreCrsPageBackButton()", context);
    },
  });
  vm.runInContext(functions, context);
  const install = () =>
    vm.runInContext("installCrsPageNavigationCloseHandler()", context);
  const click = (target: Element) => {
    const event = {
      target,
      prevented: false,
      stopped: false,
      preventDefault() {
        this.prevented = true;
      },
      stopImmediatePropagation() {
        this.stopped = true;
      },
    };
    listeners.forEach((listener) => listener(event));
    return event;
  };
  return {
    button,
    install,
    click,
    listeners,
    context,
    flushTimers: () => {
      const pending = [...timers.values()];
      timers.clear();
      pending.forEach((callback) => callback());
    },
    setPage: (open: boolean) => {
      pageOpen = open;
      pageNode = {};
    },
    setButton: (next: Element | null) => {
      current = next;
    },
    counts: () => ({ closes, navigations }),
  };
}

test("Back closes the page without also executing native history navigation", () => {
  const h = harness();
  h.install();
  const icon = new Element();
  icon.button = h.button;
  const event = h.click(icon);
  assert.ok(event.prevented && event.stopped);
  assert.deepEqual(h.counts(), { closes: 1, navigations: 0 });
  assert.equal(h.click(icon).prevented, false);
});

test("a disabled native Back becomes available and restores all original attributes on close", () => {
  const h = harness(true, "Back");
  const initial = [...h.button.attributes];
  h.install();
  h.install();
  assert.equal(h.listeners.size, 1);
  assert.equal(h.button.getAttribute("disabled"), null);
  assert.equal(h.button.getAttribute("aria-disabled"), null);
  assert.equal(h.button.getAttribute("tabindex"), null);
  h.click(h.button);
  assert.deepEqual([...h.button.attributes], initial);
});

test("button replacement restores old state and reacquires the new native control", () => {
  const h = harness(true);
  h.install();
  const replacement = new Element({ "aria-label": "Go back" });
  replacement.button = replacement;
  h.setButton(replacement);
  h.install();
  assert.equal(h.button.getAttribute("disabled"), "");
  assert.ok(h.click(replacement).stopped);
  assert.equal(replacement.getAttribute("disabled"), null);
});

test("missing Back, unrelated clicks and thread navigation keep their existing behavior", () => {
  const h = harness();
  h.setButton(null);
  h.install();
  const other = new Element();
  assert.equal(h.click(other).prevented, false);
  other.thread = true;
  assert.equal(h.click(other).prevented, false);
  assert.deepEqual(h.counts(), { closes: 0, navigations: 1 });
});

test("native navigation keeps its new Back state after deferred page close and intervening scans", () => {
  const h = harness(true);
  h.install();
  const thread = new Element();
  thread.thread = true;
  assert.equal(h.click(thread).prevented, false);
  assert.equal(h.button.getAttribute("disabled"), "");
  for (const name of ["disabled", "aria-disabled", "tabindex", "data-disabled"])
    h.button.removeAttribute(name);
  h.install();
  assert.equal(h.context.window.__crsPageBackButtonState, null);
  h.flushTimers();
  assert.deepEqual([...h.button.attributes], [["aria-label", "返回"]]);
  assert.deepEqual(h.counts(), { closes: 1, navigations: 1 });
});

test("pending native navigation does not override a replacement Back button", () => {
  const h = harness();
  h.install();
  vm.runInContext("closeCrsPageAfterNativeNavigation()", h.context);
  const replacement = new Element({
    "aria-label": "Back",
    disabled: "",
    "aria-disabled": "true",
  });
  h.setButton(replacement);
  h.install();
  h.flushTimers();
  assert.equal(replacement.getAttribute("disabled"), "");
  assert.equal(replacement.getAttribute("aria-disabled"), "true");
});

test("a navigation timer cannot close a replacement page", () => {
  const h = harness(true);
  h.install();
  vm.runInContext("closeCrsPageAfterNativeNavigation()", h.context);
  h.setPage(true);
  h.flushTimers();
  assert.equal(h.counts().closes, 0);
  h.install();
  assert.equal(h.button.getAttribute("disabled"), null);
});

test("closing and reopening a page cancels pending navigation close", () => {
  const h = harness(true);
  h.install();
  vm.runInContext(
    "closeCrsPageAfterNativeNavigation();closeCrsPage()",
    h.context,
  );
  h.setPage(true);
  h.install();
  assert.equal(h.button.getAttribute("disabled"), null);
  h.flushTimers();
  assert.equal(h.counts().closes, 1);
});

test("localized Back is identified by its native unmirrored arrow", () => {
  for (const label of ["戻る", "Zurück"]) {
    const h = harness(true, label);
    h.button.backIcon = true;
    h.install();
    assert.equal(h.button.getAttribute("disabled"), null);
    assert.equal(h.click(h.button).stopped, true);
    assert.equal(h.button.getAttribute("disabled"), "");
  }
});

type DesktopWindow = Window & {
  __crsDesktopRequest: ReturnType<typeof vi.fn>;
  __crsDesktopOpenPanel: ReturnType<typeof vi.fn>;
  __crsDesktopClosePanel: ReturnType<typeof vi.fn>;
  __crsDesktopIcon: string;
  __crsDesktopDisposeNavigation?: () => void;
};

const desktop = window as unknown as DesktopWindow;
const getEntry = () =>
  within(document.body).getByRole("button", { name: "CR-Switch" });
const getStatus = () =>
  getEntry().querySelector("[data-status]")?.getAttribute("data-status");
const mount = () => window.eval(source);
async function scan() {
  await vi.advanceTimersByTimeAsync(35);
}

beforeEach(() => {
  vi.useFakeTimers();
  document.body.replaceChildren();
  desktop.__crsDesktopIcon = "data:image/png;base64,AA==";
  desktop.__crsDesktopRequest = vi.fn(async () => ({
    status: "ok",
    version: "1",
  }));
  desktop.__crsDesktopOpenPanel = vi.fn(() => {
    const panel = document.createElement("section");
    panel.id = "crs-desktop-panel";
    document.body.appendChild(panel);
  });
  desktop.__crsDesktopClosePanel = vi.fn(() =>
    document.getElementById("crs-desktop-panel")?.remove(),
  );
});

afterEach(() => {
  desktop.__crsDesktopDisposeNavigation?.();
  vi.useRealTimers();
});

test.each(["Plugins", "插件"])(
  "opens CRS immediately below the native %s row",
  async (plugins) => {
    document.body.innerHTML =
      '<nav role="navigation"><button>Plugins</button></nav><aside class="app-shell-left-panel"><nav role="navigation"><div><button>New chat</button><button class="native-row">' +
      plugins +
      "</button><button>Scheduled</button></div></nav></aside>";
    mount();
    await scan();
    const nav = document.querySelector("aside nav")!;
    const button = getEntry();
    expect(
      nav.querySelector(".native-row")?.nextElementSibling?.contains(button),
    ).toBe(true);
    expect(button).toHaveClass("native-row");
    expect(button).toHaveTextContent("CR-Switch");
    expect(button.querySelector("img")).toHaveAttribute(
      "src",
      desktop.__crsDesktopIcon,
    );
    button.click();
    await scan();
    expect(desktop.__crsDesktopOpenPanel).toHaveBeenCalledTimes(1);
    expect(button).toHaveAttribute("aria-current", "page");
    within(nav as HTMLElement)
      .getByText("Scheduled")
      .click();
    await scan();
    expect(desktop.__crsDesktopClosePanel).toHaveBeenCalledTimes(1);
    expect(button).not.toHaveAttribute("aria-current");
  },
);

test("places a missing Plugins entry at the end of its group, then returns it below Plugins after a native remount", async () => {
  document.body.innerHTML =
    '<aside class="app-shell-left-panel"><nav><div id="group"><button>New chat</button><button>Scheduled</button></div><div id="thread"><button data-app-action-sidebar-thread-id="123">A conversation</button></div></nav></aside>';
  mount();
  await scan();
  const group = document.getElementById("group")!;
  expect(group.lastElementChild?.contains(getEntry())).toBe(true);
  group.innerHTML =
    '<button>New chat</button><button class="plugin"><svg><path d="M7.94562 14.0277L9.0"></path></svg></button><button>Scheduled</button>';
  await scan();
  expect(
    group.querySelector(".plugin")?.nextElementSibling?.contains(getEntry()),
  ).toBe(true);
  mount();
  await scan();
  expect(
    within(document.body).getAllByRole("button", { name: "CR-Switch" }),
  ).toHaveLength(1);
  getEntry().click();
  expect(desktop.__crsDesktopOpenPanel).toHaveBeenCalledTimes(1);
});

test("follows the visible Plugins row in a div-based Codex sidebar", async () => {
  document.body.innerHTML = `
    <div class="app-shell-left-panel"><div data-sidebar-navigation-root>
      <nav><div><button>Scheduled</button><button>Plugins</button><button>Projects</button></div></nav>
    </div></div>`;
  const plugins = within(document.querySelector("nav")!).getByRole("button", {
    name: "Plugins",
  });
  plugins.hidden = true;
  mount();
  await scan();
  expect(plugins.parentElement?.lastElementChild?.contains(getEntry())).toBe(
    true,
  );
  plugins.hidden = false;
  await scan();
  expect(plugins.nextElementSibling?.contains(getEntry())).toBe(true);
});

test("shows only the icon and status on the native rail with its hover tooltip", async () => {
  document.body.innerHTML =
    '<aside class="app-shell-left-panel"><nav data-app-navigation-rail><div><button data-sidebar-destination="builtin:projects"></button><button class="native-rail" data-sidebar-destination="builtin:plugins" data-slate-sidebar-peek-area="" aria-label="Plugins"></button><button data-sidebar-destination="builtin:library"></button></div></nav></aside>';
  mount();
  await scan();
  const button = getEntry();
  expect(
    document
      .querySelector(".native-rail")
      ?.nextElementSibling?.contains(button),
  ).toBe(true);
  expect(button.textContent?.trim()).toBe("");
  expect(button).not.toHaveAttribute("data-sidebar-destination");
  expect(button).not.toHaveAttribute("data-slate-sidebar-peek-area");
  expect(button.querySelector("img")).toHaveAttribute(
    "src",
    desktop.__crsDesktopIcon,
  );
  button.dispatchEvent(new Event("pointerenter"));
  await vi.advanceTimersByTimeAsync(151);
  expect(within(document.body).getByRole("tooltip")).toHaveTextContent(
    "CR-Switch",
  );
  button.dispatchEvent(new Event("pointerleave"));
  expect(within(document.body).queryByRole("tooltip")).toBeNull();
});

test("moves the single entry when the native sidebar expands and collapses without replacing its shell", async () => {
  document.body.innerHTML =
    '<aside class="app-shell-left-panel"><nav data-app-navigation-rail><button data-sidebar-destination="builtin:projects" aria-label="Projects"></button></nav><nav role="navigation" hidden><button>Plugins</button></nav></aside>';
  const wide = document.querySelector<HTMLElement>("nav[role=navigation]")!;
  const rail = document.querySelector("nav[data-app-navigation-rail]")!;
  mount();
  await scan();
  expect(rail.contains(getEntry())).toBe(true);
  wide.hidden = false;
  await scan();
  expect(wide.contains(getEntry())).toBe(true);
  wide.hidden = true;
  await scan();
  expect(rail.contains(getEntry())).toBe(true);
});

test("reports only a successful backend round trip, drops the green dot after three failures, and recovers", async () => {
  document.body.innerHTML =
    '<aside class="app-shell-left-panel"><nav role="navigation"><button>Plugins</button></nav></aside>';
  desktop.__crsDesktopRequest.mockResolvedValueOnce({ status: "failed" });
  mount();
  await scan();
  expect(getStatus()).not.toBe("ok");
  expect(desktop.__crsDesktopRequest).toHaveBeenCalledWith(
    "/backend/status",
    {},
  );
  await vi.advanceTimersByTimeAsync(5000);
  expect(getStatus()).toBe("ok");
  desktop.__crsDesktopRequest.mockRejectedValue(new Error("CRS closed"));
  await vi.advanceTimersByTimeAsync(10_000);
  expect(getStatus()).toBe("ok");
  await vi.advanceTimersByTimeAsync(5000);
  expect(getStatus()).toBe("failed");
  desktop.__crsDesktopRequest.mockResolvedValue({ status: "ok" });
  await vi.advanceTimersByTimeAsync(5000);
  expect(getStatus()).toBe("ok");
  desktop.__crsDesktopDisposeNavigation?.();
  const calls = desktop.__crsDesktopRequest.mock.calls.length;
  await vi.advanceTimersByTimeAsync(15_000);
  expect(desktop.__crsDesktopRequest).toHaveBeenCalledTimes(calls);
});

test("a health response arriving during panel opening cannot unpause the desktop mirror", async () => {
  document.body.innerHTML =
    '<aside class="app-shell-left-panel"><nav><button>Plugins</button></nav></aside>';
  let complete!: (status: { status: string }) => void;
  let opening = false;
  const request = vi.fn();
  desktop.__crsDesktopRequest = request;
  request.mockImplementation((route) => {
    if (route === "/backend/status")
      return new Promise((resolve) => {
        complete = resolve;
      });
    return Promise.resolve({ status: "ok" });
  });
  const showNative = vi.fn(async () => {
    if (!opening)
      await desktop.__crsDesktopRequest("/panel/visibility", {
        visible: false,
      });
  });
  Object.assign(desktop, { __crsDesktopShowNativeSurface: showNative });
  desktop.__crsDesktopOpenPanel = vi.fn(() => {
    opening = true;
    void desktop.__crsDesktopRequest("/panel/visibility", { visible: true });
  });
  try {
    mount();
    getEntry().click();
    complete({ status: "ok" });
    await scan();
    expect(showNative).toHaveBeenCalledTimes(1);
    expect(request).toHaveBeenCalledWith("/panel/visibility", {
      visible: true,
    });
    expect(request).not.toHaveBeenCalledWith("/panel/visibility", {
      visible: false,
    });
  } finally {
    Reflect.deleteProperty(desktop, "__crsDesktopShowNativeSurface");
  }
});

test("a native thread click cancels an open waiting for its backend acknowledgement", () => {
  const h = harness();
  h.install();
  h.setPage(false);
  Object.assign(h.context.window, {
    __crsManagementPanel: { isOpening: () => true },
  });
  const thread = new Element();
  thread.thread = true;
  const event = h.click(thread);
  assert.equal(event.prevented, false);
  assert.deepEqual(h.counts(), { closes: 1, navigations: 0 });
});

test("the native back control retains a dirty provider form when its user cancels", () => {
  const h = harness();
  h.install();
  Object.assign(h.context.window, {
    __crsManagementPanel: { canLeave: () => false },
  });
  const event = h.click(h.button);
  assert.ok(event.prevented && event.stopped);
  assert.deepEqual(h.counts(), { closes: 0, navigations: 0 });
});
