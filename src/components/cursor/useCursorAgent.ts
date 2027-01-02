import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { cursorAgentApi } from "@/lib/api/cursorAgent";
import { cursorToolsApi, type CursorToolsState } from "@/lib/api/cursorTools";
import { agentProblem, type AgentMessage } from "@/i18n/cursorAgent";
import type { Provider } from "@/types";
import { gatewayOptions, type CredentialSlot } from "./cursorGatewayOptions";

// Reads of the three resources are independent. A journal or profile failure
// must never hide the controls for a running process.
export function useAgentRead<T>(read: () => Promise<T>) {
  const [value, setValue] = useState<T>();
  const [failed, setFailed] = useState(false);
  const generation = useRef(0);

  const refresh = useCallback(async () => {
    const current = ++generation.current;
    try {
      const next = await read();
      if (current !== generation.current) return;
      setValue(next);
      setFailed(false);
    } catch {
      if (current === generation.current) setFailed(true);
    }
  }, [read]);

  useEffect(() => {
    void refresh();
    return () => {
      ++generation.current;
    };
  }, [refresh]);

  function replace(next: T | undefined) {
    ++generation.current;
    setValue(next);
    setFailed(false);
  }
  return { value, failed, refresh, replace };
}

export function useAgentSession() {
  const status = useAgentRead(cursorAgentApi.status);
  const [action, setAction] = useState<"start" | "stop">();
  const [error, setError] = useState<AgentMessage>();
  const [reloaded, setReloaded] = useState(false);
  const generation = useRef(0);
  const { refresh, value } = status;
  const active =
    value?.phase === "connected" ||
    value?.phase === "starting" ||
    value?.phase === "waitingForExit" ||
    value?.phase === "waiting";

  useEffect(() => {
    if (!active || action) return;
    const timer = window.setInterval(refresh, 2000);
    return () => window.clearInterval(timer);
  }, [active, action, refresh]);

  useEffect(
    () => () => {
      ++generation.current;
    },
    [],
  );

  // Stop supersedes even a pending launch. Never let an old start or poll
  // resurrect the session in the UI after cancellation.
  async function run(start?: { revision: number; client?: string }) {
    const current = ++generation.current;
    setAction(start ? "start" : "stop");
    setError(undefined);
    setReloaded(false);
    try {
      if (start) {
        status.replace({ phase: "starting", clients: value?.clients });
        const next = await cursorAgentApi.start(start.revision, start.client);
        if (current === generation.current)
          status.replace({ ...next, clients: next.clients ?? value?.clients });
      } else {
        await cursorAgentApi.stop();
        if (current === generation.current) {
          status.replace({ phase: "stopped", clients: value?.clients });
          void refresh();
        }
      }
    } catch (e) {
      if (current !== generation.current) return;
      setError(agentProblem(e, start ? "error" : "stopError"));
      void refresh();
    } finally {
      if (current === generation.current) setAction(undefined);
    }
  }
  const reported =
    value?.phase === "failed" || value?.code
      ? agentProblem(value.code)
      : undefined;
  // Reading the profile does not reset the backend's last launch failure.
  const problem =
    error ?? (reloaded && reported === "revision" ? undefined : reported);
  return {
    value,
    active,
    action,
    problem,
    failed: status.failed,
    run,
    refresh,
    clearError: (reloadedProfile = false) => {
      setError(undefined);
      if (reloadedProfile) setReloaded(true);
    },
  };
}

export interface Channel {
  key: string;
  providerId: string;
  model: string;
  label: string;
  target: string;
  slots: CredentialSlot[];
}

export function channelKey(providerId: string, model: string) {
  return JSON.stringify([providerId, model]);
}

export function destination({ settingsConfig: config }: Provider) {
  if (typeof config.baseUrl !== "string") return;
  let url: URL;
  try {
    url = new URL(config.baseUrl);
  } catch {
    return;
  }
  const loopback =
    url.protocol === "http:" && ["127.0.0.1", "[::1]"].includes(url.hostname);
  if (
    (!loopback && url.protocol !== "https:") ||
    url.username ||
    url.password ||
    url.search ||
    url.hash
  )
    return;
  const protocol =
    config.upstreamProtocol ??
    (config.connectionMode === "anthropic"
      ? "messages"
      : config.connectionMode === "gemini"
        ? "gemini_native"
        : "chat_completions");
  switch (protocol) {
    case "messages":
      return url.host + " · Anthropic Messages";
    case "responses":
      return url.host + " · Responses";
    case "gemini_native":
      return url.host + " · Gemini";
    case "chat_completions":
      return url.host + " · Chat Completions";
  }
}

export function useAgentChannels(
  providers: Record<string, Provider>,
  primary: string,
) {
  const [catalog, setCatalog] = useState<{
    states: Record<string, CursorToolsState>;
    incomplete: boolean;
  }>();
  const [version, setVersion] = useState(0);
  const reload = useCallback(() => setVersion((n) => n + 1), []);
  useEffect(() => {
    window.addEventListener("cursor-model-tools-changed", reload);
    return () =>
      window.removeEventListener("cursor-model-tools-changed", reload);
  }, [reload]);

  useEffect(() => {
    let active = true;
    const ids = Object.keys(providers);
    setCatalog(undefined);
    void Promise.allSettled(ids.map((id) => cursorToolsApi.state(id))).then(
      (results) => {
        if (!active) return;
        const states: Record<string, CursorToolsState> = {};
        let incomplete = false;
        results.forEach((result, index) => {
          if (result.status === "fulfilled") states[ids[index]] = result.value;
          else incomplete = true;
        });
        setCatalog({ states, incomplete });
      },
    );
    return () => {
      active = false;
    };
  }, [providers, version]);

  const options = useMemo(() => {
    const map = new Map<string, Channel>();
    if (!catalog) return map;
    for (const { provider, model, slots } of gatewayOptions(
      providers,
      catalog.states,
      undefined,
      primary,
    )) {
      const target = destination(provider);
      if (!target) continue;
      const key = channelKey(provider.id, model);
      map.set(key, {
        key,
        providerId: provider.id,
        model,
        label: provider.name + " / " + model,
        target,
        slots,
      });
    }
    return map;
  }, [catalog, providers, primary]);
  return {
    options,
    incomplete: catalog?.incomplete,
    loading: !catalog,
    reload,
  };
}
