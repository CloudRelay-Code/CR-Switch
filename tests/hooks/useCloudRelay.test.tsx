import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { expect, it, vi } from "vitest";
import { useCloudRelay } from "@/hooks/useCloudRelay";
import { cloudRelayApi, type CloudRelayStatus } from "@/lib/api/cloudrelay";

vi.mock("@/lib/api/cloudrelay", () => ({
  cloudRelayApi: { status: vi.fn(), sync: vi.fn() },
}));

it("keeps the last directory and indicates progress during manual synchronization", async () => {
  const status: CloudRelayStatus = {
    phase: "signedIn",
    account: { id: "1", email: "test@example.test" },
    keys: [{ id: "1", name: "Existing", maskedKey: "****", status: "active" }],
    generation: 1,
    syncing: false,
    persistent: true,
    noticePending: false,
    browserAvailable: true,
    passwordAvailable: true,
  };
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const invalidate = vi.spyOn(client, "invalidateQueries");
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  vi.mocked(cloudRelayApi.status).mockResolvedValue(status);
  let finish!: (status: CloudRelayStatus) => void;
  vi.mocked(cloudRelayApi.sync).mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const { result } = renderHook(useCloudRelay, { wrapper });
  await waitFor(() => expect(result.current.status).toEqual(status));
  await waitFor(() =>
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ["providers"] }),
  );
  act(() => {
    void result.current.synchronize();
  });
  await waitFor(() => expect(result.current.status?.syncing).toBe(true));
  expect(result.current.status?.keys).toEqual(status.keys);

  await act(async () => {
    finish({ ...status, generation: 2, keys: [] });
  });
  await waitFor(() =>
    expect(result.current.status).toMatchObject({
      generation: 2,
      keys: [],
      syncing: false,
    }),
  );
});
