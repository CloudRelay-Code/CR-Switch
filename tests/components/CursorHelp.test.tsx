import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import i18next from "i18next";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CursorHelp } from "@/components/cursor/CursorHelp";
import { CursorSetupDialog } from "@/components/cursor/CursorSetupDialog";
import { CursorModelTools } from "@/components/cursor/CursorModelTools";
import { CursorProfileImport } from "@/components/cursor/CursorProfileImport";
import { CursorGatewayPanel } from "@/components/cursor/CursorGatewayPanel";
import { CursorUsageSource } from "@/components/cursor/CursorUsageSource";
import type { Provider } from "@/types";

const work = vi.hoisted(() => ({
  state: vi.fn(),
  copy: vi.fn(),
  preview: vi.fn(),
  list: vi.fn(),
}));
vi.mock("@/lib/api/cursorTools", () => ({
  cursorToolsApi: { state: work.state },
}));
vi.mock("@/lib/api/cursorProfiles", () => ({
  cursorProfilesApi: { preview: work.preview, list: vi.fn(async () => []) },
}));
vi.mock("@/lib/api/cursorGateway", () => ({
  cursorGatewayApi: { list: work.list },
}));
vi.mock("@/lib/clipboard", () => ({ copyText: work.copy }));

const card: Provider = {
  id: "fixture",
  name: "Fixture",
  settingsConfig: {
    connectionMode: "openai-compatible",
    baseUrl: "https://supplier.example/v1",
    model: "demo",
    credentialRef: "synthetic-reference",
  },
};
const providers = { fixture: card };
beforeEach(async () => {
  vi.resetAllMocks();
  await i18next.changeLanguage("en");
});
afterEach(async () => {
  cleanup();
  await i18next.changeLanguage("zh");
});

describe("bundled Cursor help", () => {
  it.each([
    [
      "zh",
      "Cursor 帮助",
      "在 Cursor 中使用自己的模型",
      "在 Cursor 完成一次聊天",
      "个人 HTTPS 网关部署说明",
      "关闭",
    ],
    [
      "en",
      "Cursor help",
      "Use your own model in Cursor",
      "Send a chat",
      "Deploy a personal HTTPS gateway",
      "Close",
    ],
    [
      "ja",
      "Cursor ヘルプ",
      "Cursor で自分のモデルを使う",
      "チャットを送信する",
      "個人用 HTTPS ゲートウェイの構築手順",
      "閉じる",
    ],
    [
      "de",
      "Cursor help",
      "Use your own model in Cursor",
      "Send a chat",
      "Deploy a personal HTTPS gateway",
      "Close",
    ],
    [
      "zh-TW",
      "Cursor help",
      "Use your own model in Cursor",
      "Send a chat",
      "Deploy a personal HTTPS gateway",
      "Close",
    ],
  ])(
    "opens the manual and deployment instructions offline for %s",
    async (lang, help, title, setup, deploy, close) => {
      await i18next.changeLanguage(lang);
      render(<CursorHelp />);
      fireEvent.click(screen.getByRole("button", { name: help }));
      const dialog = await screen.findByRole("dialog", { name: title });
      expect(
        await within(dialog).findByRole("heading", { name: setup }),
      ).toBeVisible();
      expect(within(dialog).queryByText(/\.\.\/\.\.\//)).toBeNull();
      fireEvent.click(within(dialog).getByRole("button", { name: deploy }));
      const guide = await screen.findByRole("dialog", {
        name: "Deploy a personal Cursor gateway",
      });
      expect(
        await within(guide).findByText(/docker compose build gateway/),
      ).toBeVisible();
      expect(
        within(guide).getByRole("heading", {
          name: "Storage, upgrades and recovery",
        }),
      ).toBeVisible();
      fireEvent.click(within(guide).getByRole("button", { name: close }));
      expect(screen.queryByRole("dialog")).toBeNull();
    },
  );
  it.each([
    ["setup", "Send a chat"],
    ["catalog", "Test models and import profiles"],
    ["import", "Test models and import profiles"],
    ["publication", "Publish and inspect requests"],
    ["observations", "Publish and inspect requests"],
  ])(
    "opens the relevant manual section at the %s error path",
    async (path, heading) => {
      const fail = new Error("private fixture credential");
      switch (path) {
        case "setup":
          work.copy.mockRejectedValue(fail);
          render(<CursorSetupDialog provider={card} onClose={() => {}} />);
          fireEvent.click(
            screen.getByRole("button", { name: "cursor.setup.copyModel" }),
          );
          break;
        case "catalog":
          work.state.mockRejectedValue(fail);
          render(<CursorModelTools providers={providers} />);
          break;
        case "import": {
          work.preview.mockRejectedValue(fail);
          render(<CursorProfileImport providers={providers} />);
          const file = new File(["{}"], "fixture.json", {
            type: "application/json",
          });
          Object.defineProperty(file, "text", { value: async () => "{}" });
          fireEvent.change(screen.getByLabelText("Choose legacy JSON"), {
            target: { files: [file] },
          });
          break;
        }
        case "publication":
          work.list.mockRejectedValue(fail);
          render(<CursorGatewayPanel providers={providers} />);
          break;
        default:
          work.list.mockRejectedValue(fail);
          render(<CursorUsageSource />);
      }
      expect(await screen.findByRole("alert")).toBeVisible();
      fireEvent.click(screen.getByRole("button", { name: "Cursor help" }));
      const guide = await screen.findByRole("dialog", { name: heading });
      expect(
        (
          await within(guide).findAllByText(
            /Override OpenAI|JSON profile|admin token/,
          )
        )[0],
      ).toBeVisible();
      expect(document.body).not.toHaveTextContent("private fixture credential");
    },
  );
});
