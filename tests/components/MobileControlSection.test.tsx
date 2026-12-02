import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { focusManager } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MobileControlSection } from "@/components/settings/sections/MobileControlSection";
import { copyText } from "@/lib/clipboard";
import { renderWithQueryClient } from "../utils/testQueryClient";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@/lib/clipboard", () => ({ copyText: vi.fn() }));

function deferred<T>() {
  let resolve!: (result: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

const keys = (name: string) => `settings.mobileControl.${name}`;
const button = (name: string) =>
  screen.getByRole("button", { name: keys(name) });
const tokenField = () => screen.queryByRole("textbox", { name: keys("token") });
const fixture = {
  pairing_token: "synthetic-mobile-ui-fixture",
  code: "01234567",
  expires_at: null as string | null,
};
let running: boolean;
let status: () => Promise<{ running: boolean }>;
let start: () => Promise<{ running: boolean }>;
let stop: () => Promise<{ running: boolean }>;
let pair: () => Promise<{
  pairing_token: string;
  code: string | null;
  expires_at: string | null;
}>;

beforeEach(() => {
  running = false;
  status = async () => ({ running });
  start = async () => {
    running = true;
    return { running };
  };
  stop = async () => {
    running = false;
    return { running };
  };
  pair = async () => fixture;
  invoke.mockReset().mockImplementation((name: string) => {
    switch (name) {
      case "mobile_control_status":
        return status();
      case "mobile_control_start":
        return start();
      case "mobile_control_stop":
        return stop();
      case "mobile_control_pair":
        return pair();
      default:
        throw new Error("Unexpected command");
    }
  });
  vi.mocked(copyText).mockReset().mockResolvedValue();
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe("mobile control", () => {
  it("starts, pairs and stops with the keyboard and clears the displayed credentials", async () => {
    const user = userEvent.setup();
    renderWithQueryClient(<MobileControlSection />);
    await screen.findByText(keys("stopped"));
    expect(button("pair")).toBeDisabled();
    await user.tab();
    expect(button("start")).toHaveFocus();
    await user.keyboard("{Enter}");
    await screen.findByText(keys("running"));
    button("pair").focus();
    await user.keyboard(" ");
    await screen.findByRole("img", { name: keys("qrAlt") });
    expect(screen.getByRole("img")).toHaveAttribute(
      "src",
      expect.stringMatching(/^data:image\/svg\+xml,/),
    );
    expect(tokenField()).toHaveValue(fixture.pairing_token);
    expect(screen.getByText("0123-4567")).toBeVisible();
    expect(screen.queryByText(keys("expires"))).toBeNull();
    await user.click(button("copy"));
    expect(copyText).toHaveBeenCalledWith(fixture.pairing_token);
    expect(button("copied")).toBeVisible();
    await user.click(button("stop"));
    await screen.findByText(keys("stopped"));
    expect(tokenField()).toBeNull();
    expect(screen.queryByRole("img")).toBeNull();
    expect(screen.queryByText("0123-4567")).toBeNull();
    expect(button("pair")).toBeDisabled();
  });

  it("blocks repeated start, pair and stop, even after leaving the section", async () => {
    const starting = deferred<{ running: boolean }>();
    const pairing = deferred<typeof fixture>();
    const stopping = deferred<{ running: boolean }>();
    start = () => starting.promise;
    pair = () => pairing.promise;
    stop = () => stopping.promise;
    const view = renderWithQueryClient(<MobileControlSection />);
    await screen.findByText(keys("stopped"));
    function doubleClick(name: string) {
      const target = button(name);
      act(() => {
        target.click();
        target.click();
      });
    }
    doubleClick("start");
    await waitFor(() => expect(button("start")).toBeDisabled());
    expect(
      invoke.mock.calls.filter(([name]) => name === "mobile_control_start"),
    ).toHaveLength(1);
    running = true;
    starting.resolve({ running });
    await waitFor(() => expect(button("pair")).toBeEnabled());
    doubleClick("pair");
    view.rerender(<></>);
    view.rerender(<MobileControlSection />);
    expect(button("pair")).toBeDisabled();
    pairing.resolve(fixture);
    await waitFor(() => expect(button("pair")).toBeEnabled());
    expect(
      invoke.mock.calls.filter(([name]) => name === "mobile_control_pair"),
    ).toHaveLength(1);
    expect(tokenField()).toBeNull();
    doubleClick("stop");
    await waitFor(() => expect(button("stop")).toBeDisabled());
    expect(
      invoke.mock.calls.filter(([name]) => name === "mobile_control_stop"),
    ).toHaveLength(1);
    running = false;
    stopping.resolve({ running });
    await screen.findByText(keys("stopped"));
  });

  it("retries a failed status check without enabling gateway actions or exposing native errors", async () => {
    status = async () => {
      throw new Error(fixture.pairing_token);
    };
    renderWithQueryClient(<MobileControlSection />);
    await screen.findByText(keys("statusFailed"));
    expect(button("pair")).toBeDisabled();
    expect(screen.queryByText(fixture.pairing_token)).toBeNull();
    status = async () => ({ running: true });
    fireEvent.click(screen.getByRole("button", { name: "common.retry" }));
    await screen.findByText(keys("running"));
    expect(button("pair")).toBeEnabled();
  });

  it("removes the pairing details when the gateway has stopped outside the page", async () => {
    running = true;
    renderWithQueryClient(<MobileControlSection />);
    await screen.findByText(keys("running"));
    fireEvent.click(button("pair"));
    await screen.findByRole("img");
    await waitFor(() => expect(button("regenerate")).toBeEnabled());
    try {
      act(() => {
        focusManager.setFocused(false);
        running = false;
        focusManager.setFocused(true);
      });
      await screen.findByText(keys("stopped"));
      expect(tokenField()).toBeNull();
      expect(screen.queryByRole("img")).toBeNull();
      expect(button("pair")).toBeDisabled();
    } finally {
      focusManager.setFocused(undefined);
    }
  });

  it("recovers from an unexpected start state, pairing rejection and stop failure", async () => {
    start = async () => ({ running: false });
    renderWithQueryClient(<MobileControlSection />);
    await screen.findByText(keys("stopped"));
    fireEvent.click(button("start"));
    await screen.findByText(keys("startFailed"));
    expect(button("pair")).toBeDisabled();
    start = async () => {
      running = true;
      return { running };
    };
    fireEvent.click(button("start"));
    await waitFor(() => expect(button("pair")).toBeEnabled());
    pair = async () => {
      throw new Error(fixture.pairing_token);
    };
    fireEvent.click(button("pair"));
    await screen.findByText(keys("pairFailed"));
    expect(screen.queryByText(fixture.pairing_token)).toBeNull();
    pair = async () => ({ ...fixture, code: null });
    fireEvent.click(button("pair"));
    await screen.findByRole("img");
    expect(screen.queryByText(keys("shortCode"))).toBeNull();
    stop = async () => {
      throw new Error(fixture.pairing_token);
    };
    fireEvent.click(button("stop"));
    await screen.findByText(keys("stopFailed"));
    expect(tokenField()).toBeNull();
    expect(button("stop")).toBeEnabled();
    expect(button("pair")).toBeEnabled();
  });

  it("expires at the supplied deadline and accepts a fresh pairing without an expiry", async () => {
    running = true;
    const time = Date.now();
    const clock = vi.spyOn(Date, "now").mockReturnValue(time);
    pair = async () => ({
      ...fixture,
      expires_at: new Date(time + 500).toISOString(),
    });
    renderWithQueryClient(<MobileControlSection />);
    await screen.findByText(keys("running"));
    fireEvent.click(button("pair"));
    await screen.findByRole("img");
    expect(screen.getByText(keys("expires"))).toBeVisible();
    clock.mockReturnValue(time + 501);
    await screen.findByText(keys("expired"));
    expect(tokenField()).toBeNull();
    expect(screen.queryByRole("img")).toBeNull();
    pair = async () => ({ ...fixture, code: null, expires_at: null });
    fireEvent.click(button("regenerate"));
    await screen.findByRole("img");
    expect(screen.queryByText(keys("expires"))).toBeNull();
    expect(screen.queryByText(keys("shortCode"))).toBeNull();
  });

  it("checks the clock again before copying after a suspended window resumes", async () => {
    running = true;
    const time = Date.now();
    const clock = vi.spyOn(Date, "now").mockReturnValue(time);
    pair = async () => ({
      ...fixture,
      expires_at: new Date(time + 60_000).toISOString(),
    });
    renderWithQueryClient(<MobileControlSection />);
    await screen.findByText(keys("running"));
    fireEvent.click(button("pair"));
    await screen.findByRole("img");
    clock.mockReturnValue(time + 60_001);
    fireEvent.click(button("copy"));
    await screen.findByText(keys("expired"));
    expect(copyText).not.toHaveBeenCalled();
  });

  it.each([
    [{ ...fixture, expires_at: new Date(0).toISOString() }, "expired"],
    [{ ...fixture, expires_at: "invalid-date" }, "pairFailed"],
    [{ ...fixture, pairing_token: "" }, "pairFailed"],
  ] as const)(
    "withholds expired or invalid pairing material (%#)",
    async (response, message) => {
      running = true;
      pair = async () => response;
      renderWithQueryClient(<MobileControlSection />);
      await screen.findByText(keys("running"));
      fireEvent.click(button("pair"));
      await screen.findByText(keys(message));
      expect(screen.queryByRole("img")).toBeNull();
      expect(tokenField()).toBeNull();
    },
  );

  it("keeps the token selectable when QR encoding or clipboard copy fails", async () => {
    running = true;
    pair = async () => ({
      ...fixture,
      pairing_token: "x".repeat(5000),
      code: "short",
    });
    vi.mocked(copyText).mockRejectedValueOnce(
      new Error("Clipboard unavailable"),
    );
    renderWithQueryClient(<MobileControlSection />);
    await screen.findByText(keys("running"));
    fireEvent.click(button("pair"));
    await screen.findByText(keys("qrFailed"));
    expect(tokenField()).toHaveAttribute("readonly");
    expect(screen.queryByText(keys("shortCode"))).toBeNull();
    fireEvent.click(button("copy"));
    await screen.findByText(keys("copyFailed"));
    fireEvent.click(button("copy"));
    await screen.findByText(keys("copied"));
  });
});
