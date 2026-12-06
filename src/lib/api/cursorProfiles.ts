import { invoke } from "@tauri-apps/api/core";

export type ProfileFields = Record<string, unknown>;
export interface ProfileModel {
  adapterId: string;
  modelId: string;
  displayName: string;
  groupName?: string;
  bindingState: "missing" | "ambiguous" | "invalid";
  fields: ProfileFields;
  changes: string[];
}
export interface ProfileCandidate {
  providerId: string;
  slotId: string;
  name: string;
  source: "manual" | "cloudrelay";
  available: boolean;
  status:
    | "verified"
    | "referencePresent"
    | "missing"
    | "offline"
    | "inactive"
    | "ambiguous"
    | "invalidEndpoint";
  version: string;
  fields: ProfileFields;
  explicitFields: string[];
  modelWindows: Record<string, number>;
}
export interface ProfilePreview {
  profile: { id: string; name: string; domains: string[] };
  models: ProfileModel[];
  candidates: ProfileCandidate[];
  routing?: { mode?: string; policy?: ProfileFields };
  skippedDomains: string[];
}
export interface ProfileBinding {
  adapterId: string;
  providerId: string;
  slotId: string;
  version: string;
  keepLocal: boolean;
}
export interface CursorDraftSelection {
  adapterId: string;
  providerId: string;
  model: string;
  publicModel: string;
  slotIds: string[];
  fields: ProfileFields;
  bindingVersion: string;
}
export interface CursorProfileDraft {
  id: string;
  name: string;
  selections: CursorDraftSelection[];
  routingMode?: string;
  policy?: ProfileFields;
}
export const cursorProfilesApi = {
  preview: (content: string) =>
    invoke<ProfilePreview>("cursor_preview_profile", { content }),
  save: async (
    content: string,
    bindings: ProfileBinding[],
    includeRouting: boolean,
  ) => {
    const draft = await invoke<CursorProfileDraft>(
      "cursor_save_profile_draft",
      { content, bindings, includeRouting },
    );
    window.dispatchEvent(new Event("cursor-profile-drafts-changed"));
    return draft;
  },
  list: () => invoke<CursorProfileDraft[]>("cursor_list_profile_drafts"),
};
