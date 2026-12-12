import { createContext, useContext } from "react";
import type { AppId } from "@/lib/api/types";
import type { CloudRelayKey, CloudRelayStatus } from "@/lib/api/cloudrelay";
import { APP_DISPLAY_NAME } from "@/components/shell/AppGlyph";

export interface KeySelection {
  keyId?: string;
  groupId?: string;
}

export interface ProviderKeys {
  app: AppId;
  status: CloudRelayStatus;
  selection?: KeySelection;
  open: (selection?: KeySelection) => void;
  close: () => void;
  changeGroup: (keyId: string) => void;
  copy: (keyId: string) => void;
  refresh: () => Promise<void>;
  apply: (action: () => void) => void;
}

export const ProviderKeysContext = createContext<ProviderKeys | null>(null);
export const useProviderKeys = () => useContext(ProviderKeysContext);

export function localConnections(key: CloudRelayKey, except?: AppId) {
  return key.usedByApps
    ?.filter((id) => id !== except)
    .map((id) => APP_DISPLAY_NAME[id] ?? id)
    .join("、");
}

export function matchesApp(key: CloudRelayKey, app: AppId, now: number) {
  const client = key.clients?.find((item) => item.appId === app);
  return Boolean(
    key.providerId &&
      key.status === "active" &&
      (!key.expiresAt || Date.parse(key.expiresAt) > now) &&
      (client?.compatible || client?.reason === "requiresRouting"),
  );
}
