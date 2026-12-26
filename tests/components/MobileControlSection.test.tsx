import { fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { MobileControlSection } from "@/components/settings/sections/MobileControlSection";
import { renderWithQueryClient } from "../utils/testQueryClient";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const advanced = {
  hasToken: true,
  weixinConnectAccountId: "test-account",
  weixinConnectBaseUrl: "https://ilink.example",
  weixinConnectRouteTag: "",
  weixinConnectCodexPath: "",
};
const key = (name: string) => `settings.mobileControl.${name}`;

beforeEach(() => {
  invoke.mockReset().mockResolvedValue({ status: "ok", advanced });
});
describe("Codex mobile control", () => {
  it("opens the Weixin and remote management pages with a separate manager-only advanced form", async () => {
    renderWithQueryClient(<MobileControlSection />);
    const frame = screen.getByTitle(key("panelTitle"));
    expect(frame).toHaveAttribute(
      "src",
      expect.stringContaining("codex-mobile.html"),
    );
    fireEvent.click(screen.getByRole("button", { name: key("advanced") }));
    expect(await screen.findByDisplayValue("test-account")).toBeVisible();
    expect(screen.getByLabelText(key("token"))).toHaveValue("");
    fireEvent.change(screen.getByLabelText(key("cli")), {
      target: { value: "/opt/codex/bin/codex" },
    });
    fireEvent.click(screen.getByRole("button", { name: key("save") }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("codex_desktop_request", {
        route: "/weixin-connect",
        payload: {
          action: "saveAdvanced",
          settings: { weixinConnectCodexPath: "/opt/codex/bin/codex" },
        },
      }),
    );
  });
  it("keeps a failed save visible and preserves the unsaved CLI edit", async () => {
    renderWithQueryClient(<MobileControlSection />);
    fireEvent.click(screen.getByRole("button", { name: key("advanced") }));
    await screen.findByDisplayValue("test-account");
    fireEvent.change(screen.getByLabelText(key("cli")), {
      target: { value: "/test/cli" },
    });
    invoke.mockRejectedValueOnce(new Error("temporary error"));
    fireEvent.click(screen.getByRole("button", { name: key("save") }));
    expect(await screen.findByRole("alert")).toBeVisible();
    expect(screen.getByDisplayValue("/test/cli")).toBeVisible();
  });
});

it("allows the packaged child to use the owning WebView only while it is mounted", async () => {
  const { unmount } = renderWithQueryClient(<MobileControlSection />);
  const frame = screen.getByTitle(key("panelTitle")) as HTMLIFrameElement;
  await waitFor(() => expect(screen.getByRole("switch")).toBeEnabled());
  const connect = vi.fn();
  Object.assign(frame.contentWindow!, { __crsConnectMobilePage: connect });
  fireEvent.load(frame);
  expect(connect).toHaveBeenCalledTimes(1);
  const request = connect.mock.calls[0][0];
  await request("/remote-control", { action: "status" });
  expect(invoke).toHaveBeenCalledWith("codex_desktop_request", {
    route: "/mobile/page",
    payload: { route: "/remote-control", args: { action: "status" } },
  });
  unmount();
  await expect(
    request("/remote-control", { action: "status" }),
  ).rejects.toThrow("页面已关闭");
  expect(
    invoke.mock.calls.filter(([cmd]) => cmd === "codex_desktop_request"),
  ).toHaveLength(1);
});

it("turns off same-account CR-Code access independently of Codex and Weixin", async () => {
  let enabled = true;
  invoke.mockImplementation(
    async (command: string, args?: { enabled: boolean }) => {
      if (command === "cr_code_set_enabled") enabled = !!args?.enabled;
      return { enabled, phase: enabled ? "online" : "disabled" };
    },
  );
  renderWithQueryClient(<MobileControlSection />);
  const toggle = screen.getByRole("switch", { name: key("crCode.title") });
  await waitFor(() => expect(toggle).toBeChecked());
  fireEvent.click(toggle);
  await waitFor(() => expect(toggle).not.toBeChecked());
  expect(invoke).toHaveBeenCalledWith("cr_code_set_enabled", {
    enabled: false,
  });
  expect(screen.getByText(key("crCode.disabled"))).toBeVisible();
  expect(screen.getByTitle(key("panelTitle"))).toBeVisible();
});
