import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import postcss from "postcss";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

const backgroundDeclaration = "--test-tray-background";
const css = postcss.parse(
  readFileSync(
    resolve(__dirname, "../../src/tray-panel/tray-panel.css"),
    "utf8",
  ),
);
// JSDOM cannot compute these background colors from var() and color-mix().
// Mirror the declarations so JSDOM can select them with the same cascade.
css.walkDecls(/^background(?:-color)?$/, (declaration) => {
  declaration.cloneAfter({ prop: backgroundDeclaration });
});
const stylesheet = document.createElement("style");
stylesheet.textContent = css.toString();
const root = document.documentElement;
const originalClassName = root.className;
const originalGlass = root.dataset.glass;
const originalLayout = root.dataset.layout;
let canvas: HTMLDivElement;

beforeAll(() => document.head.append(stylesheet));
afterAll(() => stylesheet.remove());
afterEach(() => {
  canvas.remove();
  root.className = originalClassName;
  if (originalGlass === undefined) delete root.dataset.glass;
  else root.dataset.glass = originalGlass;
  if (originalLayout === undefined) delete root.dataset.layout;
  else root.dataset.layout = originalLayout;
});

function cardFor(platform: "windows" | "macos" | "linux", dark: boolean) {
  root.classList.toggle("dark", dark);
  root.dataset.glass = platform === "macos" ? "native" : "frosted";
  root.dataset.layout = platform === "macos" ? "floating" : "joined";
  canvas = document.createElement("div");
  canvas.dataset.platform = platform;
  const card = document.createElement("div");
  card.className = "tp-card";
  canvas.append(card);
  document.body.append(canvas);
  return getComputedStyle(card);
}

describe("TrayPanel backgrounds stay scoped to each platform", () => {
  it.each([false, true])("keeps Windows cards opaque (dark=%s)", (dark) => {
    const style = cardFor("windows", dark);
    expect(style.getPropertyValue(backgroundDeclaration)).toBe(
      dark ? "var(--bg-card)" : "var(--bg-app)",
    );
    const canvasStyle = getComputedStyle(root);
    expect(canvasStyle.getPropertyValue(backgroundDeclaration)).toBe(
      "transparent",
    );
    expect(canvasStyle.backgroundColor).toBe("rgba(0, 0, 0, 0)");
  });

  it.each([false, true])(
    "keeps the Linux canvas and cards opaque (dark=%s)",
    (dark) => {
      const style = cardFor("linux", dark);
      const expected = dark ? "var(--bg-card)" : "var(--bg-app)";
      expect(style.getPropertyValue(backgroundDeclaration)).toBe(expected);
      expect(
        getComputedStyle(canvas).getPropertyValue(backgroundDeclaration),
      ).toBe(expected);
    },
  );

  it.each([false, true])(
    "preserves the macOS overlay on native glass (dark=%s)",
    (dark) => {
      const style = cardFor("macos", dark);
      const token = dark ? "--bg-card" : "--bg-app";
      expect(style.getPropertyValue(backgroundDeclaration)).toBe(
        `color-mix(in srgb, var(${token}) 76%, transparent)`,
      );
      expect(style.boxShadow).toContain("0 6px 16px");
      const canvasStyle = getComputedStyle(root);
      expect(canvasStyle.getPropertyValue(backgroundDeclaration)).toBe(
        "transparent",
      );
      expect(canvasStyle.backgroundColor).toBe("rgba(0, 0, 0, 0)");
    },
  );
});
