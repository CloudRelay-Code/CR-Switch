import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useCloudRelayExpiry } from "@/hooks/useCloudRelayExpiry";
import type { CloudRelayKey } from "@/lib/api/cloudrelay";
import { isCloudRelayKeyRecommended } from "@/lib/cloudrelay/recommendations";

const start = Date.parse("2026-12-02T00:00:00Z");

function keyWithExpiry(id: string, delay: number): CloudRelayKey {
  return {
    id,
    name: "Fixture",
    maskedKey: "••••",
    status: "active",
    platform: "openai",
    expiresAt: new Date(start + delay).toISOString(),
    clients: [{ appId: "codex", compatible: true }],
  };
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(start);
});

afterEach(() => {
  vi.useRealTimers();
});

it("removes each recommendation at its expiry while later keys remain", () => {
  const keys = [keyWithExpiry("1", 1_000), keyWithExpiry("2", 3_000)];
  const { result } = renderHook(() => {
    const now = useCloudRelayExpiry(keys);
    return keys
      .filter((key) => isCloudRelayKeyRecommended(key, "codex", now))
      .map(({ id }) => id);
  });

  expect(result.current).toEqual(["1", "2"]);
  act(() => {
    vi.advanceTimersByTime(1_000);
  });
  expect(result.current).toEqual(["2"]);
  act(() => {
    vi.advanceTimersByTime(2_000);
  });
  expect(result.current).toEqual([]);
});

it("rechecks long expiries without overflowing the timer", () => {
  const maxDelay = 2_147_483_647;
  const expiryDelay = maxDelay + 1_000;
  const keys = [keyWithExpiry("1", expiryDelay)];
  const { result } = renderHook(() => useCloudRelayExpiry(keys));

  act(() => {
    vi.advanceTimersByTime(maxDelay);
  });
  expect(result.current).toBe(start);
  expect(vi.getTimerCount()).toBe(1);
  act(() => {
    vi.advanceTimersByTime(1_000);
  });
  expect(result.current).toBe(start + expiryDelay);
  expect(vi.getTimerCount()).toBe(0);
});

it("cancels the previous timer when the Key list changes and on unmount", () => {
  const { rerender, unmount } = renderHook(
    ({ keys }) => useCloudRelayExpiry(keys),
    { initialProps: { keys: [keyWithExpiry("1", 1_000)] } },
  );

  expect(vi.getTimerCount()).toBe(1);
  rerender({ keys: [] });
  expect(vi.getTimerCount()).toBe(0);
  rerender({ keys: [keyWithExpiry("2", 2_000)] });
  expect(vi.getTimerCount()).toBe(1);
  unmount();
  expect(vi.getTimerCount()).toBe(0);
});
