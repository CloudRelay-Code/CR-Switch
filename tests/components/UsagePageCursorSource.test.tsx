import { fireEvent, render, screen } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { UsagePage } from "@/components/usage/UsagePage";
vi.mock("@/hooks/useSettings", () => ({
  useSettings: () => ({ settings: null, autoSaveSettings: vi.fn() }),
}));
vi.mock("@/hooks/useAutoExchangeRates", () => ({
  useAutoExchangeRates: vi.fn(),
}));
vi.mock("@/components/usage/UsageDashboard", () => ({
  UsageDashboard: () => <p>existing local dashboard</p>,
}));
vi.mock("@/components/cursor/CursorUsageSource", () => ({
  CursorUsageSource: () => <p>cursor observed requests</p>,
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ i18n: { language: "en" } }),
}));
describe("UsagePage observation sources", () => {
  it("opens local usage by default and reaches Cursor observations from the global page", () => {
    render(<UsagePage />);
    expect(screen.getByText("existing local dashboard")).toBeVisible();
    fireEvent.change(screen.getByLabelText("Usage data source"), {
      target: { value: "cursor" },
    });
    expect(screen.getByText("cursor observed requests")).toBeVisible();
    fireEvent.change(screen.getByLabelText("Usage data source"), {
      target: { value: "local" },
    });
    expect(screen.getByText("existing local dashboard")).toBeVisible();
  });
  it("can enter the Cursor data source from its app page", () => {
    render(<UsagePage initialSource="cursor" />);
    expect(screen.getByText("cursor observed requests")).toBeVisible();
  });
});
