import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
} from "react";
import { QueryClientContext } from "@tanstack/react-query";
import { cloudRelayApi, type CloudRelayStatus } from "@/lib/api/cloudrelay";
import { fetchModelsForConfig } from "@/lib/api/model-fetch";
import type { AppId } from "@/lib/api/types";

export const CloudRelayEditorContext = createContext<{
  appId: AppId;
  providerId: string;
} | null>(null);

export const useCloudRelayEditor = () => useContext(CloudRelayEditorContext);

/** Shared fields inherit the actual client identity from the editor session. */
export function useProviderModelFetch(): typeof fetchModelsForConfig {
  const connection = useCloudRelayEditor();
  const queryClient = useContext(QueryClientContext);
  const generation = useRef(0);
  const currentConnection = useRef(connection);
  currentConnection.current = connection;
  useEffect(() => {
    return () => {
      generation.current += 1;
    };
  }, [connection?.appId, connection?.providerId]);

  return useCallback(
    async (...args: Parameters<typeof fetchModelsForConfig>) => {
      if (!connection) return fetchModelsForConfig(...args);
      const requestGeneration = ++generation.current;
      const status = queryClient?.getQueryData<CloudRelayStatus>([
        "cloudrelay",
        "status",
      ]);
      return cloudRelayApi
        .models(connection.appId, connection.providerId)
        .finally(() => {
          const nextStatus = queryClient?.getQueryData<CloudRelayStatus>([
            "cloudrelay",
            "status",
          ]);
          if (
            generation.current !== requestGeneration ||
            currentConnection.current?.appId !== connection.appId ||
            currentConnection.current?.providerId !== connection.providerId ||
            nextStatus?.generation !== status?.generation ||
            nextStatus?.account?.id !== status?.account?.id
          ) {
            throw new DOMException(
              "The model request belongs to an earlier editor session",
              "AbortError",
            );
          }
        });
    },
    [connection, queryClient],
  );
}
