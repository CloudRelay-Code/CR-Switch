import { fireEvent, screen, waitFor } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { describe, expect, it, vi } from "vitest";
import { KeyCreate, KeyEdit } from "@/components/cloudrelay/console/Keys";
import type { ConsoleProps } from "@/lib/api/relayConsole";
import type { AppId } from "@/lib/api/types";
import { server } from "../msw/server";
import { renderWithQueryClient } from "../utils/testQueryClient";

function fixture(usedByApps?: AppId[]) {
  const item = {
    id: "17",
    name: "Desk",
    maskedKey: "••••",
    status: "active",
    usedByApps,
  };
  const status: ConsoleProps["status"] = {
    phase: "signedIn",
    account: { id: "9", email: "user@example.com" },
    keys: [item],
    generation: 1,
    passwordAvailable: true,
    browserAvailable: true,
    noticePending: false,
    syncing: false,
    persistent: true,
  };
  const writes = vi.fn();
  const refresh = vi.fn<() => Promise<void>>().mockResolvedValue(undefined);
  server.use(
    http.post("http://tauri.local/cloudrelay_public_request", () =>
      HttpResponse.json({ channel_monitor_enabled: false }),
    ),
    http.post(
      "http://tauri.local/cloudrelay_console_request",
      async ({ request }) => {
        const { method, path, data } = (await request.json()) as {
          method: string;
          path: string;
          data: object;
        };
        if (method !== "GET") {
          writes(method, path, data);
          return HttpResponse.json({ id: 18 });
        }
        if (path === "/keys/17")
          return HttpResponse.json({
            id: 17,
            name: item.name,
            status: item.status,
            quota: 20,
            quota_used: 1,
            expires_at: "2030-01-01T10:30:37Z",
          });
        if (path === "/groups/available")
          return HttpResponse.json([
            { id: 1, name: "Default", platform: "openai", rate_multiplier: 1 },
            { id: 2, name: "Team", platform: "openai", rate_multiplier: 2 },
          ]);
        return HttpResponse.json({});
      },
    ),
  );
  return { props: { status, navigate: vi.fn(), refresh }, item, writes };
}

const button = (name: string) => screen.getByRole("button", { name });
const change = (field: HTMLElement, value: string) =>
  fireEvent.change(field, { target: { value } });

describe("CloudRelay key scope", () => {
  it("reviews the actual global changes and retries sync without a second PUT", async () => {
    const { props, item, writes } = fixture(["codex", "claude"]);
    props.refresh.mockRejectedValueOnce(new Error("offline"));
    renderWithQueryClient(
      <KeyEdit {...props} item={item} trigger={<button>修改密钥</button>} />,
    );
    expect(button("修改密钥")).toHaveAttribute("type", "button");
    fireEvent.click(button("修改密钥"));
    const name = await screen.findByLabelText(/^Key 名称/);
    expect(screen.getByText(/所有使用这把密钥的配置都会生效/)).toBeVisible();
    change(name, "Office");
    change(screen.getByLabelText(/^额度上限/), "12");
    change(screen.getByLabelText(/^到期时间/), "");
    fireEvent.click(screen.getByRole("switch"));
    fireEvent.click(button("保存"));
    const review = await screen.findByRole("alertdialog");
    expect(review).toHaveTextContent("Codex、Claude Code");
    expect(review).toHaveTextContent("改名为「Office」");
    expect(review).toHaveTextContent("额度上限 $12");
    expect(review).toHaveTextContent("清除到期时间");
    expect(review).toHaveTextContent("停用后");
    expect(button("返回编辑")).toHaveFocus();
    fireEvent.submit(name.closest("form")!);
    fireEvent.click(button("返回编辑"));
    expect(name).toHaveValue("Office");
    expect(writes).not.toHaveBeenCalled();
    change(name, "Studio");
    fireEvent.click(button("保存"));
    expect(screen.getByRole("alertdialog")).toHaveTextContent(
      "改名为「Studio」",
    );
    fireEvent.click(button("确认保存"));
    expect(await screen.findByRole("alert")).toHaveTextContent("站点已保存");
    expect(writes).toHaveBeenCalledWith("PUT", "/keys/17", {
      name: "Studio",
      quota: 12,
      expires_at: "",
      status: "inactive",
    });
    fireEvent.click(button("重试同步"));
    await waitFor(() => expect(props.refresh).toHaveBeenCalledTimes(2));
    expect(writes).toHaveBeenCalledOnce();
  });

  it.each<{ scopeApp?: AppId; usedByApps?: AppId[] }>([
    {},
    { scopeApp: "codex" },
    { scopeApp: "codex", usedByApps: ["claude"] },
  ])(
    "asks about unknown or other users only for a real change (%j)",
    async ({ scopeApp, usedByApps }) => {
      const { props, item, writes } = fixture(usedByApps);
      renderWithQueryClient(
        <KeyEdit {...props} item={item} scopeApp={scopeApp} />,
      );
      fireEvent.click(button("编辑 Key Desk"));
      const quota = await screen.findByLabelText(/^额度上限/);
      change(quota, "");
      fireEvent.click(button("保存"));
      const review = await screen.findByRole("alertdialog");
      expect(review).toHaveTextContent(
        usedByApps ? "Claude Code" : "本机使用范围未知",
      );
      expect(review).toHaveTextContent("不限额");
      fireEvent.click(button("返回编辑"));
      change(quota, "20");
      fireEvent.click(button("保存"));
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(screen.queryByRole("alertdialog")).toBeNull();
      expect(writes).not.toHaveBeenCalled();
      expect(props.refresh).not.toHaveBeenCalled();
    },
  );

  it("saves directly when the scoped app is the only local user", async () => {
    const { props, item, writes } = fixture(["codex"]);
    renderWithQueryClient(<KeyEdit {...props} item={item} scopeApp="codex" />);
    fireEvent.click(button("编辑 Key Desk"));
    change(await screen.findByLabelText(/^Key 名称/), "Personal");
    fireEvent.click(button("保存"));
    await waitFor(() => expect(props.refresh).toHaveBeenCalledOnce());
    expect(writes).toHaveBeenCalledWith("PUT", "/keys/17", {
      name: "Personal",
    });
  });

  it.each(["2", "99"])(
    "honors group %s or waits for an explicit replacement",
    async (id) => {
      const { props, writes } = fixture();
      const onCreated = vi.fn();
      renderWithQueryClient(
        <KeyCreate
          {...props}
          forApp="codex"
          initialGroupId={id}
          trigger={<button>创建专用密钥</button>}
          onCreated={onCreated}
        />,
      );
      expect(button("创建专用密钥")).toHaveAttribute("type", "button");
      fireEvent.click(button("创建专用密钥"));
      const group = screen.getByRole("combobox", { name: "使用线路" });
      await screen.findByRole("option", { name: /Team/ });
      if (id === "99") {
        expect(group).toHaveValue("");
        fireEvent.click(button("创建"));
        expect(writes).not.toHaveBeenCalled();
        change(group, "2");
      }
      expect(group).toHaveValue("2");
      fireEvent.click(button("创建"));
      await waitFor(() =>
        expect(onCreated).toHaveBeenCalledWith("18", "codex"),
      );
      expect(writes).toHaveBeenCalledOnce();
      expect(writes).toHaveBeenCalledWith("POST", "/keys", {
        name: "Codex",
        group_id: 2,
      });
    },
  );
});
