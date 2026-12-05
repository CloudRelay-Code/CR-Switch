import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AboutSection } from "@/components/settings/AboutSection";
import { renderWithQueryClient } from "../utils/testQueryClient";

const api = vi.hoisted(() => ({ openExternal: vi.fn(async () => undefined) }));
const update = vi.hoisted(() => ({
  check: vi.fn(),
  install: vi.fn(async () => true),
}));
vi.mock("@/lib/api", () => ({ settingsApi: api }));
vi.mock("@/lib/query/appUpdate", async (load) => ({
  ...(await load<typeof import("@/lib/query/appUpdate")>()),
  appUpdateApi: update,
}));
vi.mock("@tauri-apps/api/app", () => ({
  getVersion: vi.fn(async () => "4.0.45"),
}));
vi.mock("@/components/WhatsNewDialog", () => ({ WhatsNewDialog: () => null }));

describe("CR-Switch about page", () => {
  beforeEach(() => vi.clearAllMocks());

  it("shows the author contact and opens the release notes on request", async () => {
    renderWithQueryClient(<AboutSection isPortable />);
    expect(screen.getByText("wyhh233")).toBeVisible();
    expect(
      screen.getByRole("button", { name: "help.copyWechat" }),
    ).toBeVisible();
    expect(screen.queryByRole("switch")).toBeNull();
    expect(api.openExternal).not.toHaveBeenCalled();
    await userEvent.click(
      screen.getByRole("button", { name: "settings.releaseNotes" }),
    );
    expect(api.openExternal).toHaveBeenCalledTimes(1);
    expect(api.openExternal).toHaveBeenCalledWith(
      "https://cr-switch-download.cloudrelay.cn/",
    );
  });

  it("shows the installed version and offers a download for the portable edition", async () => {
    update.check.mockResolvedValue({ version: "4.0.48", canInstall: false });
    const { container } = renderWithQueryClient(<AboutSection isPortable />);
    expect(await screen.findByText(/v4\.0\.45/)).toBeVisible();
    expect(screen.getByText("CR-Switch")).toBeVisible();
    const logo = container.querySelector(
      'img[src$="/assets/icons/cloudrelay-logo.png"]',
    );
    expect(logo).toHaveAttribute("alt", "");
    expect(api.openExternal).not.toHaveBeenCalled();
    await userEvent.click(
      screen.getByRole("button", { name: "appUpdate.check" }),
    );
    await userEvent.click(
      await screen.findByRole("button", { name: "appUpdate.download" }),
    );
    expect(api.openExternal).toHaveBeenCalledTimes(1);
    expect(api.openExternal).toHaveBeenCalledWith(
      "https://cr-switch-download.cloudrelay.cn/",
    );
    expect(update.install).not.toHaveBeenCalled();
  });

  it("installs only the version the user confirmed", async () => {
    update.check.mockResolvedValue({ version: "4.0.48", canInstall: true });
    renderWithQueryClient(<AboutSection isPortable={false} />);
    await userEvent.click(
      screen.getByRole("button", { name: "appUpdate.check" }),
    );
    await userEvent.click(
      await screen.findByRole("button", { name: "appUpdate.install" }),
    );
    const dialog = await screen.findByRole("dialog");
    expect(update.install).not.toHaveBeenCalled();
    await userEvent.click(
      within(dialog).getByRole("button", { name: "appUpdate.install" }),
    );
    expect(update.install).toHaveBeenCalledWith("4.0.48", expect.any(Function));
  });
});
