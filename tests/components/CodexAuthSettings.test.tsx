import {
  act,
  render,
  screen,
  fireEvent,
  waitFor,
} from "@testing-library/react";
import { describe, it, expect, vi, beforeEach } from "vitest";
import { CodexAuthSettings } from "@/components/settings/CodexAuthSettings";
import type { SettingsFormState } from "@/hooks/useSettings";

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

vi.mock("@/lib/api", () => ({
  settingsApi: {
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

  // 新版 Codex 会锁住留在官方组的会话：迁入仍由用户决定，但默认勾上
  it("offers migrating existing sessions, checked by default", async () => {
    const onChange = await renderUnify(false);

    fireEvent.click(screen.getByRole("switch", { name: UNIFY }));
    const checkbox = await screen.findByRole("checkbox");
    expect(
      screen.getByText("confirm.unifyCodexHistory.migrateExisting"),
    ).toBeInTheDocument();
    expect(checkbox).toBeChecked();

    fireEvent.click(
      screen.getByRole("button", { name: "confirm.unifyCodexHistory.confirm" }),
    );
    expect(onChange).toHaveBeenCalledWith({
      unifyCodexSessionHistory: true,
      unifyCodexMigrateExisting: true,
    });
  });

  it("lets the user enable without migrating", async () => {
    const onChange = await renderUnify(false);

    fireEvent.click(screen.getByRole("switch", { name: UNIFY }));
    fireEvent.click(await screen.findByRole("checkbox"));
    fireEvent.click(
      screen.getByRole("button", { name: "confirm.unifyCodexHistory.confirm" }),
    );
    expect(onChange).toHaveBeenCalledWith({
      unifyCodexSessionHistory: true,
      unifyCodexMigrateExisting: false,
    });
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
