import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { CloudRelayKeyBadges } from "@/components/cloudrelay/CloudRelayKeyBadges";

describe("CloudRelay key metadata", () => {
  it("shows four distinct badges and preserves a zero rate", () => {
    const { container } = render(
      <CloudRelayKeyBadges
        metadata={{
          name: "Team",
          groupName: "Fast",
          platform: "openai",
          groupRateMultiplier: "0",
        }}
      />,
    );
    expect(container.querySelectorAll("[data-cloudrelay-badge]")).toHaveLength(
      4,
    );
    expect(screen.getByText("Team")).toBeInTheDocument();
    expect(screen.getByText("Fast")).toBeInTheDocument();
    expect(
      screen.getByText("OpenAI", { selector: "span" }),
    ).toBeInTheDocument();
    const rateBadge = container.querySelector('[data-cloudrelay-badge="rate"]');
    expect(rateBadge).toHaveTextContent("0×");
    expect(
      rateBadge?.querySelectorAll('svg.lucide-coins[aria-hidden="true"]'),
    ).toHaveLength(1);
  });

  it("shows unavailable group information separately from a zero rate", () => {
    render(<CloudRelayKeyBadges metadata={{ name: "Ungrouped" }} />);
    expect(screen.getByText("cloudrelay.ungrouped")).toBeInTheDocument();
    expect(screen.getAllByText("—")).toHaveLength(2);
    expect(screen.queryByText("0×")).not.toBeInTheDocument();
  });

  it.each([
    ["anthropic", "Anthropic", "Claude", "bg-amber-50", "dark:bg-amber-950/50"],
    ["openai", "OpenAI", "OpenAI", "bg-green-50", "dark:bg-green-950/50"],
    ["gemini", "Gemini", "Gemini", "bg-sky-50", "dark:bg-sky-950/50"],
    ["grok", "Grok", "Grok", "bg-zinc-100", "dark:bg-zinc-800"],
    ["kimi", "Kimi", "Kimi", "bg-pink-50", "dark:bg-pink-950/50"],
    ["deepseek", "DeepSeek", "DeepSeek", "bg-teal-50", "dark:bg-teal-950/50"],
    ["zhipu", "Zhipu GLM", "Zhipu", "bg-indigo-50", "dark:bg-indigo-950/50"],
  ])(
    "gives %s a recognizable platform badge",
    (platform, label, iconTitle, light, dark) => {
      render(<CloudRelayKeyBadges metadata={{ name: "Team", platform }} />);
      const badge = screen
        .getByText(label, { selector: "span" })
        .closest('[data-cloudrelay-badge="platform"]');
      expect(badge).toHaveClass(light, dark);
      expect(
        badge?.querySelector('span[aria-hidden="true"] svg title'),
      ).toHaveTextContent(iconTitle);
    },
  );

  it.each(["future_platform", "constructor", "__proto__"])(
    "shows unrecognized platform %s with the neutral badge",
    (platform) => {
      render(<CloudRelayKeyBadges metadata={{ name: "Team", platform }} />);
      expect(
        screen
          .getByText(platform)
          .closest('[data-cloudrelay-badge="platform"]'),
      ).toHaveClass("border-border", "bg-subtle");
    },
  );
});
