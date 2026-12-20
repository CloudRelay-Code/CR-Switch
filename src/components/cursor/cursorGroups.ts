import type { AgentProfile } from "@/lib/api/cursorAgent";
import type { Provider } from "@/types";
import type { AppMode } from "@/types/proxy";
import { destination, type Channel } from "./useCursorAgent";

export type GroupPick = NonNullable<AgentProfile["quick"]>;
export interface CursorGroup {
  providerId: string;
  groupId?: string;
  models: string[];
}

// Provider IDs identify the key. Two rows can share a CloudRelay group
// without being interchangeable for billing or authorization.
export function cursorGroups(
  providers: Record<string, Provider>,
  options: Map<string, Channel>,
) {
  const groups = new Map<string, CursorGroup>();
  for (const { providerId, model, slots } of options.values()) {
    if (!slots.some((s) => s.id === "primary")) continue;
    const relay = providers[providerId].meta?.cloudrelay;
    if (
      relay?.cursorModels &&
      !Object.prototype.hasOwnProperty.call(relay.cursorModels, model)
    )
      continue;
    let group = groups.get(providerId);
    if (!group) {
      group = { providerId, groupId: relay?.groupId || undefined, models: [] };
      groups.set(providerId, group);
    }
    group.models.push(model);
  }
  for (const card of Object.values(providers)) {
    // Only direct connection can discover the catalog on first use.
    if (
      !groups.has(card.id) &&
      !card.meta?.cloudrelay &&
      card.settingsConfig.credentialRef &&
      !card.settingsConfig.model &&
      destination(card)
    ) {
      groups.set(card.id, { providerId: card.id, models: [] });
    }
  }
  return groups;
}

export function profileMode(profile: AgentProfile): AppMode {
  if (profile.quick || !profile.rows.length) return "direct";
  return profile.control === "auto" ? "route" : "stack";
}

export function sameModels(a: string[], b: string[]) {
  return a.length === b.length && a.every((model) => b.includes(model));
}

// Never translate partial approvals or backup slots into whole-group consent.
// The full advanced configuration remains available in the editor.
export function savedGroups(
  profile: AgentProfile,
  groups: Map<string, CursorGroup>,
  mode: AppMode,
) {
  if (
    mode === "direct" ||
    profile.control !== (mode === "route" ? "auto" : "native")
  )
    return [];
  const byCard = new Map<string, string[]>();
  for (const row of profile.rows) {
    if (
      row.auto !== (mode === "route") ||
      row.slotIds.length !== 1 ||
      row.slotIds[0] !== "primary"
    )
      return [];
    const models = byCard.get(row.providerId) ?? [];
    byCard.set(row.providerId, [...models, row.model]);
  }
  const selected: CursorGroup[] = [];
  for (const [id, models] of byCard) {
    const group = groups.get(id);
    if (!group || !sameModels(group.models, models)) return [];
    selected.push({ ...group, models });
  }
  return selected;
}

export function groupProfile(
  saved: AgentProfile,
  selected: CursorGroup[],
  mode: "route" | "stack",
): AgentProfile {
  const auto = mode === "route";
  return {
    revision: saved.revision,
    strategy: saved.strategy,
    retries: saved.retries,
    control: auto ? "auto" : "native",
    rows: selected.flatMap(({ providerId, models }) =>
      models.map((model) => ({
        id: "", // The native side validates and reuses IDs for known pairs.
        providerId,
        model,
        slotIds: ["primary"],
        auto,
      })),
    ),
  };
}
