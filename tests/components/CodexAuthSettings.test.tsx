import {
  act,
  render,
  screen,
  fireEvent,
  waitFor,
  within,
} from "@testing-library/react";
import { describe, it, expect, vi, beforeEach } from "vitest";
import { CodexAuthSettings } from "@/components/settings/CodexAuthSettings";
import { useState } from "react";
import { AppConfigSection } from "@/components/settings/sections/AppConfigSection";
import type {
  ResolvedDirectories,
  SettingsFormState,
} from "@/hooks/useSettings";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) =>
      options?.size ? `${key}:${options.size}` : key,
  }),
}));

const forcesMultiAgentV2Mock = vi.fn();
const getCompressionMock = vi.fn();
const setCompressionMock = vi.fn();
const diskUsageMock = vi.fn();
const preview = vi.fn();
const migrate = vi.fn();
beforeEach(() => {
  preview.mockReset().mockResolvedValue(null);
  migrate.mockReset().mockResolvedValue({ files: 1, rows: 1 });
});

vi.mock("@/lib/api", () => ({
  settingsApi: {
    previewCodexHistory: () => preview(),
    migrateCodexHistoryOnce: (ticket: string) => migrate(ticket),
    codexForcesMultiAgentV2: () => forcesMultiAgentV2Mock(),
    hasCodexUnifyHistoryBackup: vi.fn().mockResolvedValue(false),
    restoreCodexUnifiedHistory: vi.fn(),
    getCodexSessionCompression: () => getCompressionMock(),
    setCodexSessionCompression: (enabled: boolean) =>
      setCompressionMock(enabled),
    getCodexSessionsDiskUsage: () => diskUsageMock(),
  },
}));

const LABEL = "settings.codexStackClassicSubagents";

/** 挂载后把读取 config.toml / 会话占用的异步更新一并冲刷掉 */
async function renderWith(classic: boolean, onChange = vi.fn()) {
  await act(async () => {
    render(
      <CodexAuthSettings
        settings={{ codexStackClassicTools: classic } as SettingsFormState}
        onChange={onChange}
      />,
    );
  });
  return onChange;
}

describe("CodexAuthSettings classic sub-agent toggle", () => {
  beforeEach(() => {
    forcesMultiAgentV2Mock.mockReset();
    getCompressionMock.mockResolvedValue(false);
    diskUsageMock.mockResolvedValue(0);
  });

  // 开关挪到了 Codex 聚合页签的「聚合设置」（StackSettingsSheet），设置页不再显示
  it("is no longer on the settings page", async () => {
    await renderWith(true);

    expect(
      screen.queryByRole("switch", { name: LABEL }),
    ).not.toBeInTheDocument();
    expect(forcesMultiAgentV2Mock).not.toHaveBeenCalled();
  });
});

describe("CodexAuthSettings session compression toggle", () => {
  const COMPRESSION = "settings.codexSessionCompression";

  beforeEach(() => {
    forcesMultiAgentV2Mock.mockResolvedValue(false);
    getCompressionMock.mockReset();
    setCompressionMock.mockReset();
    diskUsageMock.mockReset();
  });

  it("shows the on default while loading and honors a saved opt-out without writing", async () => {
    let finishRead!: (enabled: boolean) => void;
    getCompressionMock.mockReturnValue(
      new Promise<boolean>((resolve) => {
        finishRead = resolve;
      }),
    );
    diskUsageMock.mockResolvedValue(0);
    const onChange = await renderWith(false);
    const toggle = screen.getByRole("switch", { name: COMPRESSION });
    expect(toggle).toBeChecked();
    expect(toggle).toBeDisabled();

    await act(async () => finishRead(false));
    expect(toggle).not.toBeChecked();
    expect(toggle).toBeEnabled();
    expect(setCompressionMock).not.toHaveBeenCalled();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("keeps the switch disabled and shows a failed config read", async () => {
    getCompressionMock.mockRejectedValue(new Error("invalid TOML"));
    diskUsageMock.mockResolvedValue(0);
    await renderWith(false);

    expect(screen.getByRole("switch", { name: COMPRESSION })).toBeDisabled();
    expect(
      screen.getByText("settings.codexSessionCompressionFailed"),
    ).toBeInTheDocument();
    expect(setCompressionMock).not.toHaveBeenCalled();
  });

  it("reflects config.toml and shows the sessions disk usage", async () => {
    getCompressionMock.mockResolvedValue(true);
    diskUsageMock.mockResolvedValue(3 * 1024 * 1024 * 1024);
    const onChange = await renderWith(false);

    const toggle = screen.getByRole("switch", { name: COMPRESSION });
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));
    expect(
      await screen.findByText("settings.codexSessionCompressionUsage:3.00 GB"),
    ).toBeInTheDocument();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("re-reads config.toml after the saved Codex directory changes", async () => {
    getCompressionMock.mockResolvedValue(false);
    diskUsageMock.mockResolvedValue(1024);
    const props = {
      settings: {} as SettingsFormState,
      onChange: vi.fn(),
    };
    let rerender!: (ui: React.ReactElement) => void;
    await act(async () => {
      ({ rerender } = render(
        <CodexAuthSettings {...props} codexConfigDir="/old/codex" />,
      ));
    });
    const toggle = screen.getByRole("switch", { name: COMPRESSION });
    expect(toggle).toHaveAttribute("aria-checked", "false");

    getCompressionMock.mockResolvedValue(true);
    diskUsageMock.mockResolvedValue(2 * 1024 * 1024 * 1024);
    await act(async () => {
      rerender(<CodexAuthSettings {...props} codexConfigDir="/new/codex" />);
    });

    expect(toggle).toHaveAttribute("aria-checked", "true");
    expect(
      screen.getByText("settings.codexSessionCompressionUsage:2.00 GB"),
    ).toBeInTheDocument();
    expect(getCompressionMock).toHaveBeenCalledTimes(2);
  });

  it.each([true, false])(
    "saves the toggle when the stored value is %s",
    async (before) => {
      getCompressionMock.mockResolvedValue(before);
      diskUsageMock.mockResolvedValue(0);
      setCompressionMock.mockResolvedValue(!before);
      const onChange = await renderWith(false);

      const toggle = screen.getByRole("switch", { name: COMPRESSION });
      await waitFor(() => expect(getCompressionMock).toHaveBeenCalled());
      fireEvent.click(toggle);

      await waitFor(() =>
        expect(toggle).toHaveAttribute("aria-checked", String(!before)),
      );
      expect(setCompressionMock).toHaveBeenCalledWith(!before);
      expect(onChange).not.toHaveBeenCalled();
    },
  );
});

describe("CodexAuthSettings unified session history toggle", () => {
  const UNIFY = "settings.unifyCodexSessionHistory";

  beforeEach(() => {
    getCompressionMock.mockResolvedValue(false);
    diskUsageMock.mockResolvedValue(0);
  });

  it("uses the on default for a missing field without saving or migrating", async () => {
    const onChange = await renderWith(false);
    expect(screen.getByRole("switch", { name: UNIFY })).toBeChecked();
    expect(onChange).not.toHaveBeenCalled();
  });

  async function renderUnify(enabled: boolean, migrateExisting?: boolean) {
    const onChange = vi.fn().mockResolvedValue(true);
    await act(async () => {
      render(
        <CodexAuthSettings
          settings={
            {
              unifyCodexSessionHistory: enabled,
              unifyCodexMigrateExisting: migrateExisting,
            } as SettingsFormState
          }
          onChange={onChange}
        />,
      );
    });
    return onChange;
  }

  it("enables new sessions without granting a recurring migration", async () => {
    const onChange = await renderUnify(false);
    expect(preview).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("switch", { name: UNIFY }));
    const button = await screen.findByRole("button", {
      name: "confirm.unifyCodexHistory.confirm",
    });
    expect(
      screen.queryByText("confirm.unifyCodexHistory.migrateExisting"),
    ).toBeNull();
    fireEvent.click(button);
    expect(onChange).toHaveBeenCalledWith({ unifyCodexSessionHistory: true });
  });

  const manualOffer = {
    directoryKey: "one",
    ticket: "choice",
    count: 3,
    automatic: false,
  };

  it.each([true, false])(
    "waits for the committed toggle before previewing a delayed save (success = %s)",
    async (success) => {
      let finish!: (result: boolean) => void;
      const save = new Promise<boolean>((resolve) => {
        finish = resolve;
      });
      let committed = false;
      preview.mockImplementation(async () => (committed ? manualOffer : null));
      function Settings() {
        const [draft, setDraft] = useState(false);
        const [saved, setSaved] = useState(false);
        return (
          <AppConfigSection
            settings={{ unifyCodexSessionHistory: draft } as SettingsFormState}
            savedSettings={
              { unifyCodexSessionHistory: saved } as SettingsFormState
            }
            resolvedDirs={{} as ResolvedDirectories}
            isSaving={draft !== saved}
            onAutoSave={async (updates) => {
              setDraft(!!updates.unifyCodexSessionHistory);
              committed = await save;
              setSaved(committed);
              setDraft(committed);
              return committed;
            }}
            onDirectoryChange={vi.fn()}
            onBrowseDirectory={vi.fn()}
            onResetDirectory={vi.fn()}
            onSaveDirectories={vi.fn()}
          />
        );
      }
      await act(async () => {
        render(<Settings />);
      });
      fireEvent.click(screen.getByRole("switch", { name: UNIFY }));
      fireEvent.click(
        await screen.findByText("confirm.unifyCodexHistory.confirm"),
      );
      expect(screen.getByRole("switch", { name: UNIFY })).toBeChecked();
      expect(preview).not.toHaveBeenCalled();
      await act(async () => finish(success));
      if (success) {
        expect(
          await screen.findByText("settings.historyImport.action"),
        ).toBeVisible();
        expect(preview).toHaveBeenCalledTimes(1);
      } else {
        expect(screen.getByRole("switch", { name: UNIFY })).not.toBeChecked();
        expect(screen.queryByText("settings.historyImport.action")).toBeNull();
        expect(preview).not.toHaveBeenCalled();
      }
    },
  );

  async function openImport() {
    const action = { name: "settings.historyImport.action" };
    fireEvent.click(await screen.findByRole("button", action));
    return within(await screen.findByRole("dialog")).getByRole(
      "button",
      action,
    );
  }

  it("supports a manual migration after a decline, without turning on recurring consent", async () => {
    preview.mockResolvedValue(manualOffer);
    const onChange = await renderUnify(true, false);
    await openImport();
    fireEvent.click(await screen.findByText("cloudrelay.later"));
    expect(migrate).not.toHaveBeenCalled();
    const confirm = await openImport();
    fireEvent.click(confirm);
    fireEvent.click(confirm);
    await waitFor(() => expect(migrate.mock.calls).toEqual([["choice"]]));
    expect(onChange).not.toHaveBeenCalled();
  });

  it("cancels with Escape, locks while pending and requires a fresh confirmation after failure", async () => {
    preview
      .mockResolvedValueOnce(manualOffer)
      .mockResolvedValueOnce({ ...manualOffer, ticket: "second" })
      .mockResolvedValueOnce({ ...manualOffer, ticket: "fresh" });
    let fail!: () => void;
    migrate.mockReturnValueOnce(
      new Promise((_, reject) => {
        fail = () => reject(new Error("historyChanged"));
      }),
    );
    const onChange = await renderUnify(true, false);
    await openImport();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(migrate).not.toHaveBeenCalled();

    const confirm = await openImport();
    fireEvent.click(confirm);
    expect(confirm).toBeDisabled();
    expect(screen.getByText("cloudrelay.later")).toBeDisabled();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.getByRole("dialog")).toBeVisible();
    expect(preview).toHaveBeenCalledTimes(2);
    await act(async () => fail());
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(preview).toHaveBeenCalledTimes(3);
    expect(migrate.mock.calls).toEqual([["second"]]);

    fireEvent.click(await openImport());
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(migrate.mock.calls).toEqual([["second"], ["fresh"]]);
    expect(preview).toHaveBeenCalledTimes(4);
    expect(onChange).not.toHaveBeenCalled();
  });

  it("dismisses the old confirmation when the saved directory changes", async () => {
    preview.mockResolvedValueOnce(manualOffer);
    const view = (dir: string) => (
      <CodexAuthSettings
        settings={{ codexConfigDir: dir } as SettingsFormState}
        codexConfigDir={dir}
        onChange={vi.fn()}
      />
    );
    const { rerender } = render(view("first"));
    await openImport();
    await act(async () => rerender(view("second")));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByText("settings.historyImport.action")).toBeNull();
    expect(preview).toHaveBeenCalledTimes(2);
    expect(migrate).not.toHaveBeenCalled();
  });

  it("does not use an unsaved directory for a migration", async () => {
    await act(async () => {
      render(
        <CodexAuthSettings
          settings={
            {
              codexConfigDir: "new",
              unifyCodexSessionHistory: true,
            } as SettingsFormState
          }
          codexConfigDir="saved"
          onChange={vi.fn()}
        />,
      );
    });
    expect(preview).not.toHaveBeenCalled();
  });

  it("can retry an unknown count without treating it as zero", async () => {
    preview.mockRejectedValueOnce(new Error("read failed")).mockResolvedValue({
      directoryKey: "one",
      ticket: "ticket",
      count: null,
      automatic: true,
    });
    await renderUnify(true);
    fireEvent.click(
      await screen.findByRole("button", { name: "common.retry" }),
    );
    expect(
      await screen.findByText("settings.historyImport.found"),
    ).toBeVisible();
    expect(migrate).not.toHaveBeenCalled();
  });

  it("offers restore when turning off after opting into migration", async () => {
    await renderUnify(true, true);

    fireEvent.click(screen.getByRole("switch", { name: UNIFY }));
    expect(
      await screen.findByText("confirm.unifyCodexHistoryOff.restoreBackup"),
    ).toBeInTheDocument();
  });

  it("has nothing to restore when migration was never opted into", async () => {
    await renderUnify(true, false);

    fireEvent.click(screen.getByRole("switch", { name: UNIFY }));
    expect(
      await screen.findByText("confirm.unifyCodexHistoryOff.message"),
    ).toBeInTheDocument();
    expect(
      screen.queryByText("confirm.unifyCodexHistoryOff.restoreBackup"),
    ).not.toBeInTheDocument();
  });
});
