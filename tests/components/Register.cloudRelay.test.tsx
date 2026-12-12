import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CloudRelayLoginDialog } from "@/components/cloudrelay/CloudRelayLoginDialog";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const status: CloudRelayStatus = {
  phase: "signedOut",
  keys: [],
  passwordAvailable: true,
  browserAvailable: true,
  noticePending: false,
  generation: 0,
  persistent: false,
  syncing: false,
};
const button = (name: string) => screen.getByRole("button", { name });
const fill = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

function openRegistration(settings: object, passwordAvailable = true) {
  invoke.mockResolvedValueOnce({
    registration_enabled: true,
    email_verify_enabled: false,
    ...settings,
  });
  const actions = {
    onPassword: vi.fn(),
    onClose: vi.fn(),
    onBrowser: vi.fn(),
    onTotp: vi.fn(),
    onCancel: vi.fn(),
  };
  render(
    <CloudRelayLoginDialog
      open
      status={{ ...status, passwordAvailable }}
      {...actions}
    />,
  );
  fireEvent.click(button("注册账号"));
  return actions;
}

function enterPassword() {
  fill("密码", " test pass ");
  fill("确认密码", " test pass ");
}

beforeEach(() => {
  invoke.mockReset();
});

describe("CloudRelay email registration", () => {
  it("sends only the email, respects the countdown, and lets Rust finish sign-in once", async () => {
    const actions = openRegistration({
      email_verify_enabled: true,
      invitation_code_enabled: true,
      affiliate_enabled: true,
      promo_code_enabled: true,
    });
    await screen.findByLabelText("邮箱");
    expect(invoke).toHaveBeenCalledWith("cloudrelay_public_request", {
      method: "GET",
      path: "/settings/public",
      data: {},
    });
    expect(screen.queryByLabelText(/推广码/)).not.toBeInTheDocument();
    fill("邮箱", "new@example.com");
    invoke.mockResolvedValueOnce({ countdown: 83 });
    fireEvent.click(button("发送验证码"));
    expect(
      await screen.findByRole("button", { name: "83 秒后重发" }),
    ).toBeDisabled();
    expect(invoke).toHaveBeenCalledWith("cloudrelay_public_request", {
      method: "POST",
      path: "/auth/send-verify-code",
      data: { email: "new@example.com" },
    });
    fill("邮箱验证码", "001234");
    enterPassword();
    fill("邀请码", "  invite  ");
    fill("优惠码（选填）", "  offer  ");
    invoke.mockResolvedValueOnce(undefined);
    fireEvent.click(button("注册并登录"));
    await screen.findByText(/注册成功，正在同步/);
    expect(invoke).toHaveBeenCalledTimes(3);
    expect(invoke).toHaveBeenLastCalledWith("cloudrelay_register", {
      data: {
        email: "new@example.com",
        password: " test pass ",
        verify_code: "001234",
        invitation_code: "invite",
        promo_code: "offer",
      },
    });
    expect(actions.onPassword).not.toHaveBeenCalled();
    expect(actions.onClose).not.toHaveBeenCalled();
    expect(screen.queryByLabelText("密码")).not.toBeInTheDocument();
  });

  it("uses aff_code without optional disabled fields and explains an uncertain login", async () => {
    const actions = openRegistration({ affiliate_enabled: true });
    await screen.findByLabelText("邮箱");
    expect(
      screen.queryByLabelText(/邮箱验证码|邀请码|优惠码/),
    ).not.toBeInTheDocument();
    fill("邮箱", "new@example.com");
    enterPassword();
    fill("推广码（选填）", " A1B2 ");
    invoke.mockRejectedValueOnce("invalidResponse");
    fireEvent.click(button("注册并登录"));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "若账号已创建，请返回登录",
    );
    expect(invoke).toHaveBeenLastCalledWith("cloudrelay_register", {
      data: {
        email: "new@example.com",
        password: " test pass ",
        aff_code: "A1B2",
      },
    });
    expect(actions.onPassword).not.toHaveBeenCalled();
    fireEvent.click(button("返回登录"));
    expect(screen.getByLabelText("cloudrelay.email")).toHaveValue(
      "new@example.com",
    );
    expect(screen.getByLabelText("cloudrelay.password")).toHaveValue("");
  });

  it.each([
    "turnstile_enabled",
    "tencent_captcha_enabled",
    "aliyun_captcha_enabled",
    "login_agreement_enabled",
  ])("defers %s to the site without sending any credentials", async (flag) => {
    openRegistration({ [flag]: true, email_verify_enabled: true });
    fireEvent.click(
      await screen.findByRole("button", { name: "前往网站注册" }),
    );
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("open_external", {
        url: "https://vpsairobot.com/register",
      }),
    );
    expect(screen.queryByLabelText("密码")).not.toBeInTheDocument();
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("uses the website when native authentication is unavailable", async () => {
    openRegistration({}, false);
    expect(
      await screen.findByRole("button", { name: "前往网站注册" }),
    ).toBeEnabled();
    expect(screen.queryByLabelText("密码")).not.toBeInTheDocument();
  });

  it("does not assume registration is safe if the settings request fails", async () => {
    invoke.mockRejectedValueOnce("network");
    openRegistration({});
    await screen.findByText("无法读取注册设置。");
    expect(screen.queryByLabelText("密码")).not.toBeInTheDocument();
    fireEvent.click(button("重试"));
    await screen.findByLabelText("密码");
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("leaves domain quotas to the server and allows retry after a send failure", async () => {
    openRegistration({
      email_verify_enabled: true,
      registration_email_domain_quota_enabled: true,
      registration_email_suffix_whitelist: ["@example.org"],
    });
    await screen.findByLabelText("邮箱");
    fill("邮箱", "user@other.example");
    invoke.mockRejectedValueOnce("rateLimited");
    fireEvent.click(button("发送验证码"));
    expect(await screen.findByRole("alert")).toHaveTextContent("发送过于频繁");
    expect(button("发送验证码")).toBeEnabled();
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("keeps registration closed when disabled", async () => {
    openRegistration({ registration_enabled: false });
    await screen.findByText("暂未开放邮箱注册。");
    expect(
      screen.queryByRole("button", { name: "注册并登录" }),
    ).not.toBeInTheDocument();
    expect(invoke).toHaveBeenCalledTimes(1);
  });

  it("checks the domain before sending a code and clears an old code after an email change", async () => {
    openRegistration({
      email_verify_enabled: true,
      registration_email_suffix_whitelist: ["*.example.org"],
    });
    await screen.findByLabelText("邮箱");
    fill("邮箱", "user@badexample.org");
    fireEvent.click(button("发送验证码"));
    expect(screen.getByRole("alert")).toHaveTextContent("域名");
    expect(invoke).toHaveBeenCalledTimes(1);
    fill("邮箱验证码", "123456");
    fill("邮箱", "user@a.example.org");
    expect(screen.getByLabelText("邮箱验证码")).toHaveValue("");
    invoke.mockResolvedValueOnce({ countdown: 30 });
    fireEvent.click(button("发送验证码"));
    expect(
      await screen.findByRole("button", { name: /秒后重发/ }),
    ).toBeDisabled();
  });
});
