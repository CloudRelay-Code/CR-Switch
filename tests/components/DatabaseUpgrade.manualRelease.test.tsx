import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { exit } from "@tauri-apps/plugin-process";
import { DatabaseUpgrade } from "@/components/DatabaseUpgrade";
import en from "@/i18n/locales/en.json";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => null) }));
vi.mock("@tauri-apps/plugin-process", () => ({ exit: vi.fn() }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, values?: { db?: number; supported?: number }) => {
      const name = key.split(".")[1] as keyof typeof en.dbUpgrade;
      const text = en.dbUpgrade[name] ?? key;
      return text
        .replace("{{db}}", String(values?.db))
        .replace("{{supported}}", String(values?.supported));
    },
  }),
}));

describe("manual database recovery", () => {
  it("shows versions and recovery actions without querying the updater", async () => {
    render(
      <DatabaseUpgrade
        payload={{
          db_version: 300,
          supported_version: 200,
          path: "/example/cc-switch.db",
        }}
      />,
    );
    expect(screen.getByText(/Database v300.*v200/)).toBeVisible();
    expect(screen.getByText(/\/example\/cc-switch\.db/)).toBeVisible();
    expect(screen.getByText("wyhh233")).toBeVisible();
    expect(invoke).not.toHaveBeenCalled();
    expect(screen.getByText(/back up/i)).toBeVisible();
    await userEvent.click(
      screen.getByRole("button", { name: en.dbUpgrade.openConfigDir }),
    );
    expect(invoke).toHaveBeenCalledWith("open_app_config_folder");
    await userEvent.click(
      screen.getByRole("button", { name: en.dbUpgrade.openReleases }),
    );
    expect(invoke).toHaveBeenCalledWith("open_external", {
      url: "https://github.com/CloudRelay-Code/CR-Switch/releases",
    });
    await userEvent.click(
      screen.getByRole("button", { name: en.dbUpgrade.quit }),
    );
    expect(exit).toHaveBeenCalledWith(0);
    expect(invoke).toHaveBeenCalledTimes(2);
  });
});
