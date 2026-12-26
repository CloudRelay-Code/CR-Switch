import { invoke } from "@tauri-apps/api/core";
import {
  cloudRelayApi,
  type CloudRelayKey,
  type CloudRelayStatus,
} from "@/lib/api/cloudrelay";
import { providersApi } from "@/lib/api/providers";
import { proxyApi } from "@/lib/api/proxy";
import { isCloudRelayKeyRecommended } from "@/lib/cloudrelay/recommendations";
import type { Provider } from "@/types";
import type { AppModeView } from "@/types/proxy";
import { blockedFromRouting } from "@/components/providers/presentation";

export type Client = "claude" | "codex" | "gemini";
export type Line = Pick<Provider, "id" | "icon" | "iconColor"> & {
  title: string;
  key?: CloudRelayKey;
};
export type Choice =
  | { kind: "direct" }
  | { kind: "auto" }
  | { kind: "line"; line: Line };

export function managedElsewhere(mode: AppModeView) {
  return (
    mode.takeoverDeferred ||
    mode.mode === "stack" ||
    (mode.mode === "route" && !mode.attached)
  );
}

export function availableLines(
  app: Client,
  status: CloudRelayStatus | undefined,
  rows: Record<string, Provider>,
  now: number,
): Line[] {
  const keys = new Map(status?.keys.map((key) => [key.providerId, key]));
  const cloud: Line[] = [];
  const local: Line[] = [];
  for (const row of Object.values(rows)) {
    const meta = row.meta?.cloudrelay;
    if (!meta) {
      if (!blockedFromRouting(app, row))
        local.push({
          id: row.id,
          title: row.name,
          icon: row.icon,
          iconColor: row.iconColor,
        });
      continue;
    }
    const key = keys.get(row.id);
    const client = key?.clients?.find((candidate) => candidate.appId === app);
    // A route can translate a protocol that the direct client cannot use.
    if (
      !status?.account ||
      !key ||
      key.detached ||
      meta.detached ||
      key.status !== "active" ||
      (key.expiresAt && !(Date.parse(key.expiresAt) > now)) ||
      (!client?.compatible && client?.reason !== "requiresRouting") ||
      [meta.activationDisabledReason, key.activationDisabledReason].some(
        (reason) => reason && reason !== "requiresRouting",
      )
    )
      continue;
    cloud.push({
      id: row.id,
      title: key.groupName || key.name || row.name,
      icon: row.icon,
      iconColor: row.iconColor,
      key,
    });
  }
  const recommended = (line: Line) =>
    Number(!!line.key && isCloudRelayKeyRecommended(line.key, app, now));
  cloud.sort((a, b) => recommended(b) - recommended(a));
  // Several routes can share a group. Keep their labels distinguishable
  // without ever rendering even a masked credential.
  const counts = new Map<string, number>();
  for (const line of cloud)
    counts.set(line.title, (counts.get(line.title) ?? 0) + 1);
  for (const line of cloud) {
    if ((counts.get(line.title) ?? 0) > 1 && line.key)
      line.title += " · " + line.key.name;
  }
  return [...cloud, ...local];
}

export function preferredLine(lines: Line[], mode: AppModeView) {
  // Resume an explicit route first. Never send traffic to an arbitrary
  // third-party provider just because it happened to be first on disk.
  return (
    lines.find((line) => line.id === mode.routeProviderId) ??
    lines.find((line) => line.key && line.id === mode.directProviderId) ??
    lines.find((line) => line.key)
  );
}

interface Change {
  app: Client;
  expected: AppModeView;
  choice: Choice;
  accountId?: string;
  isCurrent: () => boolean;
}

export async function changeRoute({
  app,
  choice,
  expected,
  accountId,
  isCurrent,
}: Change) {
  const checkCurrent = () => {
    if (!isCurrent()) throw new Error("cancelled");
  };
  const validate = (status: CloudRelayStatus) => {
    checkCurrent();
    if (status.phase === "offline") throw new Error("network");
    if (
      !accountId ||
      status.phase !== "signedIn" ||
      status.account?.id !== accountId
    )
      throw new Error("staleSession");
    if (!status.persistent) throw new Error("credentialStoreUnavailable");
  };
  const readMode = async () => {
    const mode = await proxyApi.getAppMode(app);
    checkCurrent();
    if (managedElsewhere(mode)) throw new Error("modePending");
    if (
      mode.mode !== expected.mode ||
      mode.directProviderId !== expected.directProviderId ||
      mode.routeProviderId !== expected.routeProviderId
    )
      throw new Error("configurationChanged");
    return mode;
  };

  checkCurrent();
  const mode = await readMode();
  let target: string | undefined;
  let changed = true;
  if (choice.kind === "direct") {
    if (mode.mode === "direct") return false;
    await proxyApi.setProxyTakeoverForApp(app, false);
  } else {
    const needsAccount = choice.kind === "auto" || !!choice.line.key;
    let status = needsAccount ? await cloudRelayApi.status() : undefined;
    if (status) validate(status);
    const list = async () =>
      availableLines(app, status, await providersApi.getAll(app), Date.now());
    let lines = await list();
    checkCurrent();
    let selected =
      choice.kind === "line"
        ? lines.find(
            (line) =>
              line.id === choice.line.id &&
              line.key?.id === choice.line.key?.id,
          )
        : lines.find((line) => line.key);
    // Only an explicit automatic selection may create a missing route.
    // A stale manual selection must fail, never silently choose another.
    if (!selected && choice.kind === "auto" && status) {
      status = await invoke<CloudRelayStatus>("cloudrelay_prepare_route", {
        app,
        accountId,
        generation: status.generation,
      });
      validate(status);
      lines = await list();
      selected = lines.find((line) => line.key);
      if (!selected) throw new Error(status.error ?? "noAvailableGroup");
    }
    if (!selected) throw new Error("configurationChanged");
    target = selected.id;
    if (selected.key) {
      const latest = await cloudRelayApi.status();
      validate(latest);
      if (latest.generation !== status?.generation)
        throw new Error("configurationChanged");
    }
    await readMode();
    if (mode.mode === "direct") {
      await proxyApi.setProxyTakeoverForApp(app, true, false, target);
    } else {
      if (mode.routeProviderId === target) return false;
      const result = await proxyApi.setProxyRoute(app, target);
      if (result.kind !== "route") throw new Error("configurationChanged");
      changed = result.clientConfigChanged;
    }
  }

  const applied = await proxyApi.getAppMode(app);
  checkCurrent();
  if (
    managedElsewhere(applied) ||
    (choice.kind === "direct"
      ? applied.mode !== "direct" || applied.attached
      : applied.mode !== "route" || applied.routeProviderId !== target)
  )
    throw new Error("configurationChanged");
  return changed;
}
