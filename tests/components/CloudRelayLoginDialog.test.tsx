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
  };
}

describe("CloudRelay sign-in dialog", () => {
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
