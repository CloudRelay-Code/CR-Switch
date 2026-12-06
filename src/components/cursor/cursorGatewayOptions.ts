import type { Provider } from "@/types";
import type { CursorProfileDraft } from "@/lib/api/cursorProfiles";
import type { CursorToolsState } from "@/lib/api/cursorTools";

export interface CredentialSlot {
  id: string;
  label: string;
}
export interface GatewayOption {
  key: string;
  provider: Provider;
  model: string;
  publicModel: string;
  slots: CredentialSlot[];
}

export function cardSlots(card: Provider, primary: string): CredentialSlot[] {
  const managed = card.meta?.cloudrelay;
  if (managed)
    return managed.detached || managed.activationDisabledReason
      ? []
      : [{ id: "primary", label: primary }];
  const slots: CredentialSlot[] = card.settingsConfig.credentialRef
    ? [{ id: "primary", label: primary }]
    : [];
  const saved: unknown = card.settingsConfig.credentialSlots;
  if (Array.isArray(saved)) {
    for (const slot of saved) {
      if (typeof slot?.id === "string" && typeof slot?.label === "string")
        slots.push({ id: slot.id, label: slot.label });
    }
  }
  return slots;
}

export function gatewayOptions(
  providers: Record<string, Provider>,
  states: Record<string, CursorToolsState>,
  draft: CursorProfileDraft | undefined,
  primary: string,
): GatewayOption[] {
  const options: GatewayOption[] = [];
  for (const provider of Object.values(providers)) {
    const state = states[provider.id];
    if (!state) continue;
    const available = cardSlots(provider, primary);
    const models = draft
      ? draft.selections
          .filter((s) => s.providerId === provider.id)
          .map((s) => ({
            model: s.model,
            publicModel: s.publicModel,
            slots: available.filter((slot) => s.slotIds.includes(slot.id)),
          }))
      : state.models
          .filter((m) => m.saved)
          .map((m) => ({ model: m.id, publicModel: m.id, slots: available }));
    for (const m of models) {
      const known = state.models.find((item) => item.id === m.model);
      if (m.slots.length === 0 || known?.manualDisabled || known?.autoDisabled)
        continue;
      const key = JSON.stringify([provider.id, m.model, m.publicModel]);
      const existing = options.find((option) => option.key === key);
      if (existing) {
        for (const slot of m.slots)
          if (!existing.slots.some((s) => s.id === slot.id))
            existing.slots.push(slot);
      } else options.push({ key, provider, ...m, slots: [...m.slots] });
    }
  }
  return options;
}
