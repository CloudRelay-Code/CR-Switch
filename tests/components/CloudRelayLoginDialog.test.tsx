import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { CloudRelayLoginDialog } from "@/components/cloudrelay/CloudRelayLoginDialog";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";

const status: CloudRelayStatus = {
  phase: "signedOut",
  keys: [],
  passwordAvailable: true,
  browserAvailable: true,
  noticePending: true,
  generation: 0,
  persistent: false,
  syncing: false,
};

function props() {
  return {
    open: true,
    status,
    onClose: vi.fn(),
    onPassword: vi.fn().mockResolvedValue(undefined),
    onTotp: vi.fn().mockResolvedValue(undefined),
    onBrowser: vi.fn().mockResolvedValue(undefined),
    onCancel: vi.fn().mockResolvedValue(undefined),
    onSwitchAccount: vi.fn().mockResolvedValue(undefined),
    onForgetAccount: vi.fn().mockResolvedValue(undefined),
  };
}

describe("CloudRelay sign-in dialog", () => {
  const remembered = { id: "42", email: "saved@example.test" };
  const picker = {
    ...status,
    generation: 12,
    rememberedAccounts: [remembered],
  };
  const active: CloudRelayStatus = {
    ...picker,
    phase: "signedIn",
    account: { id: "21", email: "active@example.test" },
    sessionRestorable: true,
  };

  it.each([picker, active])(
    "uses a saved account directly from $phase",
    async (next) => {
      const callbacks = props();
      render(<CloudRelayLoginDialog {...callbacks} status={next} />);
      fireEvent.click(
        screen.getByRole("button", { name: /saved@example.test.*一键登录/ }),
      );
      await waitFor(() =>
        expect(callbacks.onSwitchAccount).toHaveBeenCalledWith(12, "42"),
      );
      expect(callbacks.onBrowser).not.toHaveBeenCalled();
      expect(callbacks.onPassword).not.toHaveBeenCalled();
    },
  );

  it("keeps the current session when the account picker is dismissed", () => {
    const callbacks = props();
    render(<CloudRelayLoginDialog {...callbacks} status={active} />);
    expect(screen.getByText(/active@example.test/)).toBeInTheDocument();
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(callbacks.onClose).toHaveBeenCalledOnce();
    expect(callbacks.onSwitchAccount).not.toHaveBeenCalled();
    expect(callbacks.onBrowser).not.toHaveBeenCalled();
  });

  it("only adds another browser account after retaining the previous grant", async () => {
    const callbacks = props();
    render(<CloudRelayLoginDialog {...callbacks} status={active} />);
    callbacks.onSwitchAccount.mockRejectedValueOnce(
      "credentialStoreUnavailable",
    );
    const add = screen.getByRole("button", { name: /用浏览器登录其他账号/ });
    fireEvent.click(add);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "cloudrelay.errors.credentialStoreUnavailable",
    );
    expect(callbacks.onBrowser).not.toHaveBeenCalled();
    fireEvent.click(add);
    await waitFor(() => expect(callbacks.onBrowser).toHaveBeenCalledOnce());
    expect(callbacks.onSwitchAccount).toHaveBeenCalledWith(12, null);
  });

  it("confirms signing out of one saved account without signing in", async () => {
    const callbacks = props();
    render(<CloudRelayLoginDialog {...callbacks} status={picker} />);
    fireEvent.click(
      screen.getByRole("button", { name: "退出 saved@example.test" }),
    );
    expect(callbacks.onForgetAccount).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "确认退出" }));
    await waitFor(() =>
      expect(callbacks.onForgetAccount).toHaveBeenCalledWith(12, "42"),
    );
    expect(callbacks.onSwitchAccount).not.toHaveBeenCalled();
    expect(callbacks.onBrowser).not.toHaveBeenCalled();
  });

  it("hides saved accounts during a browser or two-factor challenge", () => {
    const callbacks = props();
    const { rerender } = render(
      <CloudRelayLoginDialog
        {...callbacks}
        status={{ ...picker, phase: "browserPending" }}
      />,
    );
    expect(screen.queryByText(remembered.email)).toBeNull();
    rerender(
      <CloudRelayLoginDialog
        {...callbacks}
        status={{ ...picker, phase: "totpRequired" }}
      />,
    );
    expect(screen.queryByText(remembered.email)).toBeNull();
    expect(screen.getByLabelText("cloudrelay.totpCode")).toBeInTheDocument();
  });

  it("submits transient password input and clears it", async () => {
    const callbacks = props();
    render(<CloudRelayLoginDialog {...callbacks} />);
    fireEvent.change(screen.getByLabelText("cloudrelay.email"), {
      target: { value: "user@example.com" },
    });
    const input = screen.getByLabelText("cloudrelay.password");
    fireEvent.change(input, { target: { value: "fixture-password" } });
    fireEvent.click(
      screen.getByRole("button", { name: "cloudrelay.signInPassword" }),
    );
    await waitFor(() =>
      expect(callbacks.onPassword).toHaveBeenCalledWith(
        "user@example.com",
        "fixture-password",
      ),
    );
    expect(input).toHaveValue("");
  });

  it("accepts a six-digit TOTP and allows the browser flow to be cancelled", async () => {
    const callbacks = props();
    const { rerender } = render(
      <CloudRelayLoginDialog
        {...callbacks}
        status={{ ...status, phase: "totpRequired" }}
      />,
    );
    const input = screen.getByLabelText("cloudrelay.totpCode");
    fireEvent.change(input, { target: { value: "123456" } });
    fireEvent.click(
      screen.getByRole("button", { name: "cloudrelay.verifyTotp" }),
    );
    await waitFor(() =>
      expect(callbacks.onTotp).toHaveBeenCalledWith("123456"),
    );
    rerender(
      <CloudRelayLoginDialog
        {...callbacks}
        status={{ ...status, phase: "browserPending" }}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "cloudrelay.cancelSignIn" }),
    );
    await waitFor(() => expect(callbacks.onCancel).toHaveBeenCalledOnce());
  });

  it("closes on Escape without requiring sign-in", () => {
    const callbacks = props();
    render(<CloudRelayLoginDialog {...callbacks} />);
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(callbacks.onClose).toHaveBeenCalledOnce();
  });

  it("shows the author's WeChat ID alongside a sign-in failure", async () => {
    const callbacks = props();
    callbacks.onBrowser.mockRejectedValueOnce("network");
    render(<CloudRelayLoginDialog {...callbacks} />);
    expect(screen.queryByText(/wyhh233/)).not.toBeInTheDocument();

    fireEvent.click(
      screen.getByRole("button", { name: "cloudrelay.signInBrowser" }),
    );

    const error = await screen.findByRole("alert");
    expect(error).toHaveTextContent("cloudrelay.errors.network");
    expect(error).toHaveTextContent("wyhh233");
  });
});
