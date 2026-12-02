import { useCallback, useEffect, useRef, useState } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  DESKTOP_APP_IDS,
  desktopAppsApi,
  type DesktopAction,
  type DesktopAppId,
  type DesktopAppStatus,
  type DesktopOperation,
} from "@/lib/api/desktopApps";
import { extractErrorMessage } from "@/utils/errorUtils";

export interface DesktopAppState {
  status: DesktopAppStatus | null;
  operation: DesktopOperation | null;
  checking: boolean;
  recheckingLocal: boolean;
  submitting: boolean;
  continuingSequence: number | null;
  checkError: string | null;
  actionError: string | null;
}

function initialState(): DesktopAppState {
  return {
    status: null,
    operation: null,
    checking: true,
    recheckingLocal: false,
    submitting: false,
    continuingSequence: null,
    checkError: null,
    actionError: null,
  };
}

export function isDesktopActionActive(operation: DesktopOperation | null) {
  return (
    operation !== null &&
    !["completed", "cancelled", "failed"].includes(operation.phase)
  );
}

export function desktopInstalled(
  state: DesktopAppState,
): boolean | "unknown" | null {
  if (state.checkError || state.status?.localError) return "unknown";
  return state.status ? state.status.installations.length > 0 : null;
}

export function useDesktopApps() {
  const [apps, setApps] = useState(() => ({
    "claude-desktop": initialState(),
    "chatgpt-desktop": initialState(),
  }));
  const current = useRef(apps);
  const mounted = useRef(false);
  const checks = useRef<Record<DesktopAppId, number>>({
    "claude-desktop": 0,
    "chatgpt-desktop": 0,
  });
  const patch = useCallback(
    (id: DesktopAppId, changes: Partial<DesktopAppState>) => {
      if (!mounted.current) return;
      // Pressing twice before React renders must see the first submission.
      current.current = {
        ...current.current,
        [id]: { ...current.current[id], ...changes },
      };
      setApps(current.current);
    },
    [],
  );

  const refresh = useCallback(
    async (id: DesktopAppId, force = true, afterAction = false) => {
      const request = ++checks.current[id];
      const localFirst = afterAction || current.current[id].recheckingLocal;
      patch(id, { checking: true, recheckingLocal: localFirst });
      // The two reads belong to one refresh, so a newer check supersedes both.
      const publish = (status: DesktopAppStatus, checking: boolean) => {
        const previous = current.current[id].operation;
        const operation =
          status.operation &&
          (!previous || status.operation.sequence > previous.sequence)
            ? status.operation
            : previous;
        patch(id, {
          status,
          operation,
          checking,
          recheckingLocal: false,
          checkError: null,
        });
      };
      let local: DesktopAppStatus | undefined;
      try {
        if (localFirst) {
          local = await desktopAppsApi.getStatus(id, false, true);
          if (request !== checks.current[id]) return;
          publish(local, true);
        }
        const status = await desktopAppsApi.getStatus(id, force);
        if (request === checks.current[id]) publish(status, false);
      } catch (error) {
        if (request !== checks.current[id]) return;
        const message = extractErrorMessage(error) || String(error);
        if (local) {
          publish({ ...local, error: message, errorCode: null }, false);
        } else {
          patch(id, {
            checking: false,
            recheckingLocal: false,
            checkError: message,
          });
        }
      }
    },
    [patch],
  );

  const refreshAll = useCallback(
    async (force = true) => {
      await Promise.all(DESKTOP_APP_IDS.map((id) => refresh(id, force)));
    },
    [refresh],
  );

  const acceptOperation = useCallback(
    (operation: DesktopOperation) => {
      if (!mounted.current) return;
      const id = operation.product;
      const previous = current.current[id].operation;
      if (previous && operation.sequence <= previous.sequence) return;
      patch(id, { operation, actionError: null });
      // Only the system probe can supply the installed version after a terminal event.
      if (!isDesktopActionActive(operation)) void refresh(id, false, true);
    },
    [patch, refresh],
  );

  useEffect(() => {
    mounted.current = true;
    let disposed = false;
    let unlisten: UnlistenFn | undefined;
    let poll: number | undefined;
    const subscribe = async () => {
      try {
        const stop = await listen<DesktopOperation>(
          "desktop-app-progress",
          ({ payload }) => {
            if (!disposed) acceptOperation(payload);
          },
        );
        if (disposed) {
          stop();
          return;
        }
        unlisten = stop;
      } catch {
        if (disposed) return;
        // If this webview cannot subscribe, it can still recover the active OS job.
        poll = window.setInterval(() => {
          for (const id of DESKTOP_APP_IDS) {
            if (
              isDesktopActionActive(current.current[id].operation) &&
              !current.current[id].checking
            )
              void refresh(id, false);
          }
        }, 2000);
      }
      void refreshAll(false);
    };
    void subscribe();
    return () => {
      disposed = true;
      mounted.current = false;
      for (const id of DESKTOP_APP_IDS) checks.current[id]++;
      unlisten?.();
      window.clearInterval(poll);
    };
  }, [refreshAll, refresh, acceptOperation]);

  const submit = async (
    id: DesktopAppId,
    request: () => Promise<DesktopOperation>,
  ) => {
    if (current.current[id].submitting) return;
    patch(id, { submitting: true, actionError: null });
    try {
      acceptOperation(await request());
    } catch (error) {
      patch(id, {
        actionError: extractErrorMessage(error) || String(error),
        continuingSequence: null,
      });
      if (mounted.current) void refresh(id);
    } finally {
      patch(id, { submitting: false });
    }
  };

  const start = async (
    id: DesktopAppId,
    action: DesktopAction,
    installationId: string | null,
    expectedVersion: string | null,
  ) => {
    if (isDesktopActionActive(current.current[id].operation)) return;
    await submit(id, () =>
      desktopAppsApi.start(id, action, installationId, expectedVersion),
    );
  };
  const continueOperation = async (id: DesktopAppId) => {
    const { operation, submitting, continuingSequence } = current.current[id];
    if (
      operation?.phase !== "awaitingExit" ||
      submitting ||
      continuingSequence === operation.sequence
    )
      return;
    // Acknowledgement of this click can arrive before the native process check.
    // A still-running client re-enters awaitingExit with a new sequence.
    patch(id, { continuingSequence: operation.sequence });
    await submit(id, () => desktopAppsApi.continueAction(operation.id));
  };

  return { apps, refresh, refreshAll, start, continueOperation };
}
