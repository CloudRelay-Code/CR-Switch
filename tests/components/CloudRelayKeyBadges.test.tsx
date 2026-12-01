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
    expect(screen.getByText("OpenAI")).toBeInTheDocument();
    expect(screen.getByText("0×")).toBeInTheDocument();
  });

  it("shows unavailable group information separately from a zero rate", () => {
    render(<CloudRelayKeyBadges metadata={{ name: "Ungrouped" }} />);
    expect(screen.getByText("cloudrelay.ungrouped")).toBeInTheDocument();
    expect(screen.getAllByText("—")).toHaveLength(2);
    expect(screen.queryByText("0×")).not.toBeInTheDocument();
  });
});
