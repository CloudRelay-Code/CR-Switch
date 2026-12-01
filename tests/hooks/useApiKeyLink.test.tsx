import { renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useApiKeyLink } from "@/components/providers/forms/hooks/useApiKeyLink";

type Props = Parameters<typeof useApiKeyLink>[0];
type Entries = Props["presetEntries"];

const claudePreset = (id: string, baseUrl: string, apiKeyUrl: string) =>
  ({
    id,
    preset: {
      name: id,
      websiteUrl: `https://${id}.example`,
      apiKeyUrl,
      category: "aggregator",
      settingsConfig: { env: { ANTHROPIC_BASE_URL: baseUrl } },
    },
  }) as unknown as Entries[number];

const render = (props: Partial<Props>) =>
  renderHook(() =>
    useApiKeyLink({
      appId: "claude",
      category: "aggregator",
      selectedPresetId: null,
      presetEntries: [],
      formWebsiteUrl: "",
      ...props,
    }),
  ).result.current;

describe("useApiKeyLink", () => {
  const entries = [
    claudePreset(
      "hub",
      "https://hub.example.com",
      "https://www.packyapi.ai/register?aff=cc-switch",
    ),
    claudePreset(
      "other",
      "https://other.example.com/api",
      "https://other.example/key",
    ),
  ];

  it("edit mode finds the preset by base URL and links its apiKeyUrl", () => {
    const link = render({
      presetEntries: entries,
      formBaseUrl: "  HTTPS://hub.example.com/ ",
      formWebsiteUrl: "https://my-note.example",
    });
    expect(link.shouldShowApiKeyLink).toBe(true);
    expect(link.websiteUrl).toBe("https://www.packyapi.ai/register");
  });

  it("falls back to the website field when no preset matches", () => {
    const link = render({
      presetEntries: entries,
      formBaseUrl: "https://unknown.example.com",
      formWebsiteUrl: "https://my-note.example",
    });
    expect(link.websiteUrl).toBe("https://my-note.example");
  });

  it("does not guess when presets sharing the address link to different pages", () => {
    const link = render({
      presetEntries: [
        ...entries,
        claudePreset(
          "hub-plan",
          "https://hub.example.com",
          "https://hub.example/plan",
        ),
      ],
      formBaseUrl: "https://hub.example.com",
      formWebsiteUrl: "https://my-note.example",
    });
    expect(link.websiteUrl).toBe("https://my-note.example");
  });

  it("uses the same neutral destination for former and current versions of one preset", () => {
    const link = render({
      presetEntries: [
        ...entries,
        claudePreset(
          "hub-2",
          "https://hub.example.com",
          "https://www.packyapi.ai/register",
        ),
      ],
      formBaseUrl: "https://hub.example.com",
      formWebsiteUrl: "https://my-note.example",
    });
    expect(link.websiteUrl).toBe("https://www.packyapi.ai/register");
  });

  it("neutralizes a saved shortlink when no preset matches", () => {
    const link = render({ formWebsiteUrl: "https://apinebula.ai/VjM74M" });
    expect(link.websiteUrl).toBe("https://apinebula.ai");
  });

  it.each([
    [
      "https://api.fenno.ai/register?redirect=/purchase?tab=subscription%26group=16&aff=P9MR3D3PLCNL",
      "https://api.fenno.ai/register",
    ],
    ["https://s.qiniu.com/nMvAvy", "https://www.qiniu.com"],
    [
      "https://home.qwencloud.com/api-keys?utm_content=g_20000002975",
      "https://home.qwencloud.com/api-keys",
    ],
    [
      "https://sudocode.chat/sign-up?utm_medium=sponsor&utm_source=cc-switch&utm_campaign=ccswitch&aff=CC-SWITCH",
      "https://sudocode.chat/sign-up",
    ],
  ])("recognizes a previously shipped website %s", (saved, destination) => {
    expect(render({ formWebsiteUrl: saved }).websiteUrl).toBe(destination);
  });

  it("preserves the query and fragment of a user-defined Key page", () => {
    const website =
      "https://my-note.example/token?ref=department&scope=usage#keys";
    expect(render({ formWebsiteUrl: website }).websiteUrl).toBe(website);
  });

  it("a selected preset still wins over the base URL lookup", () => {
    const link = render({
      presetEntries: entries,
      selectedPresetId: "other",
      formBaseUrl: "https://hub.example.com",
    });
    expect(link.websiteUrl).toBe("https://other.example/key");
  });

  it("reads each app's preset address from its own field", () => {
    const codex = render({
      appId: "codex",
      presetEntries: [
        {
          id: "codex-0",
          preset: {
            name: "Hub",
            websiteUrl: "https://hub.example",
            apiKeyUrl: "https://hub.example/codex-key",
            category: "aggregator",
            auth: {},
            config:
              'model_provider = "custom"\n\n[model_providers.custom]\nbase_url = "https://hub.example.com/v1"\n',
          },
        } as unknown as Entries[number],
      ],
      formBaseUrl: "https://hub.example.com/v1",
    });
    expect(codex.websiteUrl).toBe("https://hub.example/codex-key");

    const desktop = render({
      appId: "claude-desktop",
      presetEntries: [
        {
          id: "claude-desktop-0",
          preset: {
            name: "Hub",
            websiteUrl: "https://hub.example",
            apiKeyUrl: "https://hub.example/desktop-key",
            category: "aggregator",
            baseUrl: "https://hub.example.com",
          },
        } as unknown as Entries[number],
      ],
      formBaseUrl: "https://hub.example.com",
    });
    expect(desktop.websiteUrl).toBe("https://hub.example/desktop-key");
  });
});
