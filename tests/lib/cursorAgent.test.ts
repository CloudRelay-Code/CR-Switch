import { describe, expect, it, vi } from "vitest";
import {
  cursorAgentApi,
  validDraft,
  type AgentProfile,
} from "@/lib/api/cursorAgent";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const row = {
  id: "A",
  providerId: "p",
  model: "m",
  slotIds: ["primary"],
  auto: false,
};
const profile: AgentProfile = {
  revision: 7,
  strategy: "manual",
  retries: 5,
  control: "native",
  rows: [row],
};

describe("desktop Agent grants", () => {
  it("supports native-only selection, a saved channel or explicit Auto candidates", () => {
    expect(validDraft(profile)).toBe(true);
    expect(validDraft({ ...profile, control: "A", retries: 0 })).toBe(true);
    expect(
      validDraft({
        ...profile,
        control: "auto",
        rows: [
          { ...row, id: "", auto: true },
          { ...row, id: "", providerId: "other" },
        ],
      }),
    ).toBe(true);
  });

  it.each([
    { revision: -1 },
    { revision: Number.MAX_SAFE_INTEGER + 1 },
    { control: "auto" },
    { control: "deleted" },
    { control: "", rows: [{ ...row, id: "" }] },
    { retries: -1 },
    { retries: 1.5 },
    { retries: 6 },
    { rows: [] },
    { rows: [row, { ...row, id: "B" }] },
    { rows: [row, { ...row, model: "other" }] },
    { rows: [{ ...row, providerId: " " }] },
    { rows: [{ ...row, providerId: "p " }] },
    { rows: [{ ...row, model: " m" }] },
    { rows: [{ ...row, model: " " }] },
    { rows: [{ ...row, slotIds: [] }] },
    { rows: [{ ...row, slotIds: [""] }] },
    { rows: [{ ...row, slotIds: ["primary "] }] },
    { rows: [{ ...row, slotIds: ["primary", "primary"] }] },
    {
      rows: [
        { ...row, slotIds: Array.from({ length: 65 }, (_, i) => String(i)) },
      ],
    },
    {
      rows: Array.from({ length: 513 }, (_, i) => ({
        ...row,
        id: "",
        model: String(i),
      })),
    },
  ])("rejects invalid or ambiguous grant %#", (patch) => {
    expect(validDraft({ ...profile, ...patch })).toBe(false);
  });

  it("only sends the saved revision and optional verified client ID to start", async () => {
    await cursorAgentApi.start(7);
    await cursorAgentApi.start(8, "cursor");
    expect(invoke.mock.calls).toEqual([
      ["cursor_agent_start", { revision: 7 }],
      ["cursor_agent_start", { revision: 8, client: "cursor" }],
    ]);
  });
});
