import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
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
  beforeEach(() => vi.clearAllMocks());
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
      url: "https://cr-switch-download.cloudrelay.cn/",
    });
    await userEvent.click(
      screen.getByRole("button", { name: en.dbUpgrade.quit }),
    );
    expect(exit).toHaveBeenCalledWith(0);
    expect(invoke).toHaveBeenCalledTimes(2);
  });
  it("opens the source or destination recorded by the backend", async () => {
    const user = userEvent.setup();
    render(
      <DatabaseUpgrade
        payload={{
          kind: "database_recovery",
          reason: "unsupported_schema",
          path: "/legacy/cc-switch.db",
          source_path: "/legacy/cc-switch.db",
          target_path: "/crs/cc-switch.db",
          db_version: 30,
          supported_version: 29,
        }}
      />,
    );
    expect(
      screen.getByText(/Database v30 · New databases use v29/i),
    ).toBeVisible();
    expect(screen.getByText("/legacy/cc-switch.db")).toBeVisible();
    expect(screen.getByText("/crs/cc-switch.db")).toBeVisible();
    expect(invoke).not.toHaveBeenCalled();
    await user.click(
      screen.getByRole("button", { name: /open source folder/i }),
    );
    await user.click(
      screen.getByRole("button", { name: /open destination folder/i }),
    );
    expect(vi.mocked(invoke).mock.calls).toEqual([
      ["open_startup_database_folder", { side: "source" }],
      ["open_startup_database_folder", { side: "target" }],
    ]);
  });

  it("starts one retry for a locked database", async () => {
    const user = userEvent.setup();
    vi.mocked(invoke).mockResolvedValueOnce(true);
    render(
      <DatabaseUpgrade
        payload={{
          kind: "database_recovery",
          reason: "database_busy",
          path: "/crs/cc-switch.db",
          target_path: "/crs/cc-switch.db",
        }}
      />,
    );
    expect(screen.getByText(/close the application/i)).toBeVisible();
    await user.dblClick(
      screen.getByRole("button", { name: /recheck and restart/i }),
    );
    expect(vi.mocked(invoke).mock.calls).toEqual([["restart_app"]]);
  });

  it("lets the user retry again when restarting fails", async () => {
    const user = userEvent.setup();
    vi.mocked(invoke)
      .mockRejectedValueOnce(new Error("unavailable"))
      .mockResolvedValueOnce(true);
    render(
      <DatabaseUpgrade
        payload={{
          kind: "database_recovery",
          reason: "backup_failed",
          path: "/crs/cc-switch.db",
        }}
      />,
    );
    const restart = screen.getByRole("button", {
      name: /recheck and restart/i,
    });
    await user.click(restart);
    expect(screen.getByRole("alert")).toBeVisible();
    expect(restart).toBeEnabled();
    await user.click(restart);
    expect(restart).toBeDisabled();
  });
});
