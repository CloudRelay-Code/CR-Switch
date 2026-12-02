import type { PropsWithChildren } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  CloudRelayEditorContext,
  useProviderModelFetch,
} from "@/components/providers/forms/hooks/useCloudRelayEditor";
import { cloudRelayApi, type CloudRelayStatus } from "@/lib/api/cloudrelay";
import type { FetchedModel } from "@/lib/api/model-fetch";
import { createTestQueryClient } from "../utils/testQueryClient";

const connection = { appId: "dsh" as const, providerId: "cloudrelay-key" };
const signedIn: CloudRelayStatus = {
  phase: "signedIn",
  account: { id: "account-1", email: "user@example.test" },
  keys: [],
  browserAvailable: true,
  passwordAvailable: true,
  noticePending: false,
  generation: 1,
  persistent: true,
  syncing: false,
};

function renderFetch() {
  const client = createTestQueryClient();
  client.setQueryData(["cloudrelay", "status"], signedIn);
  let editorConnection = connection;
  const hook = renderHook(() => useProviderModelFetch(), {
    wrapper: ({ children }: PropsWithChildren) => (
      <QueryClientProvider client={client}>
        <CloudRelayEditorContext.Provider value={editorConnection}>
          {children}
        </CloudRelayEditorContext.Provider>
      </QueryClientProvider>
    ),
  });
  return {
    ...hook,
    client,
    switchProvider: () => {
      editorConnection = { ...connection, providerId: "cloudrelay-next" };
      hook.rerender();
    },
  };
}

describe("CloudRelay editor model requests", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it("uses the actual client and provider identity with managed credentials", async () => {
    const models = [{ id: "catalog-model", ownedBy: "CloudRelay" }];
    const modelApi = vi
      .spyOn(cloudRelayApi, "models")
      .mockResolvedValue(models);
    const hook = renderFetch();
    await expect(hook.result.current("ignored-address", "")).resolves.toEqual(
      models,
    );
    expect(modelApi).toHaveBeenCalledWith("dsh", "cloudrelay-key");
  });

  it.each(["switch", "close", "logout"] as const)(
    "ignores successful responses after %s",
    async (change) => {
      let resolve!: (models: FetchedModel[]) => void;
      vi.spyOn(cloudRelayApi, "models").mockImplementation(
        () =>
          new Promise((done) => {
            resolve = done;
          }),
      );
      const hook = renderFetch();
      const pending = hook.result.current("", "");
      const assertion = expect(pending).rejects.toMatchObject({
        name: "AbortError",
      });
      if (change === "switch") hook.switchProvider();
      if (change === "close") hook.unmount();
      if (change === "logout")
        hook.client.setQueryData(["cloudrelay", "status"], {
          ...signedIn,
          phase: "signedOut",
          account: null,
          generation: 2,
        });
      resolve([{ id: "old-model", ownedBy: "CloudRelay" }]);
      await assertion;
    },
  );

  it("ignores a network failure from a closed editor", async () => {
    let reject!: (error: Error) => void;
    vi.spyOn(cloudRelayApi, "models").mockImplementation(
      () =>
        new Promise((_, fail) => {
          reject = fail;
        }),
    );
    const hook = renderFetch();
    const pending = hook.result.current("", "");
    const assertion = expect(pending).rejects.toMatchObject({
      name: "AbortError",
    });
    hook.unmount();
    reject(new Error("network"));
    await assertion;
  });

  it("preserves current request errors for the existing form error feedback", async () => {
    const failure = new Error("network");
    vi.spyOn(cloudRelayApi, "models").mockRejectedValue(failure);
    const hook = renderFetch();
    await expect(hook.result.current("", "")).rejects.toBe(failure);
  });
});
