import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { AboutSection } from "@/components/settings/AboutSection";

const api = vi.hoisted(() => ({ openExternal: vi.fn(async () => undefined) }));
vi.mock("@/lib/api", () => ({ settingsApi: api }));
vi.mock("@tauri-apps/api/app", () => ({
  getVersion: vi.fn(async () => "4.0.45"),
}));
vi.mock("@/components/WhatsNewDialog", () => ({ WhatsNewDialog: () => null }));

describe("CR-Switch about page", () => {
  it("shows the installed version and opens manual releases on request", async () => {
    render(<AboutSection isPortable />);
    expect(await screen.findByText(/v4\.0\.45/)).toBeVisible();
    expect(screen.getByText("CR-Switch")).toBeVisible();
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
      "https://github.com/CloudRelay-Code/CR-Switch/releases",
    );
  });
});
