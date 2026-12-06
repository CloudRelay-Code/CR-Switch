import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CursorUsageSource } from "@/components/cursor/CursorUsageSource";

const api = vi.hoisted(() => ({
  list: vi.fn(),
  requests: vi.fn(),
  usage: vi.fn(),
  saveExport: vi.fn(),
  config: vi.fn(),
  balance: vi.fn(),
}));
vi.mock("@/lib/api/cursorGateway", () => ({ cursorGatewayApi: api }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ i18n: { language: "en" } }),
}));
const west = {
  id: "west",
  name: "West",
  address: "https://west.example.test",
  hasChatToken: false,
};
const east = {
  id: "east",
  name: "East",
  address: "https://east.example.test",
  hasChatToken: true,
};
const req = {
  requestId: "r-first",
  modelId: "alpha",
  timestampUnixMs: 1710000001000,
  durationMs: 45,
  result: "succeeded",
  sessionHash: "h-session",
  usage: { inputTokens: 4, outputTokens: 0 },
  attempts: [
    {
      providerId: "source-a",
      slotId: "primary",
      status: 429,
      result: "failed",
      errorCode: "upstream_rate_limit",
      durationMs: 12,
      usage: {},
    },
    {
      providerId: "source-b",
      slotId: "spare",
      status: 200,
      result: "succeeded",
      durationMs: 33,
      ttftMs: 17,
      estimatedCost: 0,
      currency: "USD",
      usage: { inputTokens: 4, outputTokens: 0 },
    },
  ],
  decision: {
    decisionId: "dec",
    strategy: "balanced",
    selectedChannelId: "source-b",
    candidates: [
      {
        channelId: "source-b",
        score: 75,
        eligible: true,
        reasonCodes: ["balanced"],
      },
    ],
  },
};
const later = {
  ...req,
  requestId: "r-second",
  sessionHash: undefined,
  usage: {},
  attempts: [],
  decision: { decisionId: "dec2", strategy: "manual", candidates: [] },
};
const totals = {
  requests: 2,
  attempts: 2,
  withUsage: 1,
  inputTokens: 4,
  outputTokens: 0,
  cacheReadTokens: null,
  cacheWriteTokens: null,
  reasoningTokens: null,
  estimatedCosts: { USD: 0 },
  pricedAttempts: 1,
};
function deferred<T>() {
  let finish!: (value: T) => void;
  return {
    promise: new Promise<T>((resolve) => {
      finish = resolve;
    }),
    finish,
  };
}
async function choose(id = "west") {
  await screen.findByRole("option", { name: "West" });
  fireEvent.change(screen.getByLabelText("Observation source"), {
    target: { value: id },
  });
}
beforeEach(() => {
  vi.resetAllMocks();
  api.list.mockResolvedValue([west, east]);
  api.usage.mockResolvedValue(totals);
  api.requests.mockResolvedValue({ rows: [req] });
  api.config.mockResolvedValue({ revision: 1, routes: [] });
});
describe("CursorUsageSource", () => {
  it("keeps direct requests unobserved and reports an empty gateway separately", async () => {
    render(<CursorUsageSource />);
    expect(
      screen.getByText("CRS has not observed this request."),
    ).toBeVisible();
    await screen.findByRole("option", { name: "West" });
    expect(api.requests).not.toHaveBeenCalled();
    expect(api.usage).not.toHaveBeenCalled();
    expect(api.balance).not.toHaveBeenCalled();
    api.requests.mockResolvedValue({ rows: [] });
    api.usage.mockResolvedValue({
      ...totals,
      requests: 0,
      attempts: 0,
      withUsage: 0,
    });
    await choose();
    expect(
      await screen.findByText("This gateway has no request records."),
    ).toBeVisible();
  });
  it("shows one logical request, each upstream attempt, actual zero and unreported token totals", async () => {
    render(<CursorUsageSource />);
    await choose();
    await screen.findByRole("button", { name: "r-first" });
    const summary = screen.getByRole("region", { name: "Gateway totals" });
    expect(within(summary).getByLabelText("Output tokens")).toHaveTextContent(
      /^0$/,
    );
    expect(within(summary).getByLabelText("Cache reads")).toHaveTextContent(
      "Unknown",
    );
    expect(within(summary).getByLabelText("Estimated cost")).toHaveTextContent(
      "USD",
    );
    fireEvent.click(screen.getByRole("button", { name: "r-first" }));
    const detail = screen.getByRole("region", { name: "r-first" });
    expect(within(detail).getByText("source-a")).toBeVisible();
    expect(within(detail).getByText("spare")).toBeVisible();
    expect(within(detail).getByText("Upstream rate limit")).toBeVisible();
    expect(within(detail).getByText("17 ms")).toBeVisible();
    expect(within(detail).getByText("dec")).toBeVisible();
    expect(within(detail).getByText("balanced")).toBeVisible();
  });
  it("retries the same page and groups observed sessions while keeping requests without an ID accessible", async () => {
    api.requests
      .mockResolvedValueOnce({ rows: [req], nextCursor: 12 })
      .mockRejectedValueOnce(new Error("gateway response TOP_SECRET"))
      .mockResolvedValueOnce({ rows: [req, later] });
    render(<CursorUsageSource />);
    await choose();
    await screen.findByRole("button", { name: "r-first" });
    fireEvent.click(screen.getByRole("button", { name: "Load more" }));
    await screen.findByRole("alert");
    expect(document.body.textContent).not.toContain("TOP_SECRET");
    fireEvent.click(screen.getByRole("button", { name: "Load more" }));
    await screen.findByRole("button", { name: "r-second" });
    expect(screen.getAllByRole("button", { name: "r-first" })).toHaveLength(1);
    expect(api.requests.mock.calls[1]).toEqual(api.requests.mock.calls[2]);
    expect(api.requests.mock.calls[1][1]).toMatchObject({ cursor: "12" });
    expect(api.usage).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Group by session" }));
    expect(screen.getByText("No session ID supplied")).toBeVisible();
    api.requests.mockResolvedValue({ rows: [req] });
    fireEvent.click(
      screen.getByRole("button", { name: "View session h-session" }),
    );
    await waitFor(() =>
      expect(api.usage.mock.lastCall?.[1]).toMatchObject({
        session: "h-session",
      }),
    );
  });
  it("replaces observations on source changes and ignores late results from the prior gateway", async () => {
    const old = deferred<{ rows: (typeof req)[] }>();
    api.requests
      .mockReturnValueOnce(old.promise)
      .mockResolvedValueOnce({ rows: [later] });
    render(<CursorUsageSource />);
    await choose("west");
    await choose("east");
    await screen.findByRole("button", { name: "r-second" });
    await act(async () => old.finish({ rows: [req] }));
    expect(screen.queryByRole("button", { name: "r-first" })).toBeNull();
    await choose("");
    expect(
      screen.getByText("CRS has not observed this request."),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: "r-second" })).toBeNull();
  });
  it("exports all filtered pages once using the metadata allowlist, including explicit zero and safe attempt diagnostics", async () => {
    const marker = "TEST_ONLY_PRIVATE_CONTENT";
    const unsafe = {
      ...req,
      content: marker,
      errorCode: "upstream_error",
      requestHeaders: { authorization: marker },
      attempts: req.attempts.map((a) => ({
        ...a,
        rawError: marker,
        usage: { ...a.usage, prompt: marker },
      })),
      decision: {
        ...req.decision,
        selectedChannelId: "p".repeat(512) + "/primary",
        output: marker,
      },
    };
    api.requests
      .mockResolvedValueOnce({ rows: [req] })
      .mockResolvedValueOnce({ rows: [unsafe], nextCursor: 7 })
      .mockResolvedValueOnce({ rows: [later] });
    api.saveExport.mockResolvedValue("/fixture/metadata.jsonl");
    render(<CursorUsageSource />);
    await choose();
    await screen.findByRole("button", { name: "r-first" });
    fireEvent.change(screen.getByLabelText("Model filter"), {
      target: { value: "alpha" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Apply filters" }));
    await screen.findByRole("button", { name: "r-first" });
    fireEvent.click(
      screen.getByRole("button", { name: "Export request metadata" }),
    );
    await waitFor(() => expect(api.saveExport).toHaveBeenCalledTimes(1));
    const rows = api.saveExport.mock.calls[0][0];
    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatchObject({
      requestId: "r-first",
      errorCode: "upstream_error",
      decision: { selectedChannelId: "p".repeat(512) + "/primary" },
      usage: { outputTokens: 0 },
      attempts: [
        { errorCode: "upstream_rate_limit" },
        { estimatedCost: 0, currency: "USD" },
      ],
    });
    expect(JSON.stringify(rows)).not.toContain(marker);
    expect(api.requests.mock.lastCall?.[1]).toMatchObject({
      model: "alpha",
      cursor: "7",
    });
    expect(await screen.findByText("/fixture/metadata.jsonl")).toBeVisible();
  });
  it("cancels export on a target switch and rejects a cursor that never advances", async () => {
    const pending = deferred<{ rows: (typeof req)[]; nextCursor: number }>();
    api.requests
      .mockResolvedValueOnce({ rows: [req], nextCursor: 9 })
      .mockReturnValueOnce(pending.promise)
      .mockResolvedValueOnce({ rows: [req], nextCursor: 9 })
      .mockResolvedValueOnce({ rows: [req], nextCursor: 9 });
    render(<CursorUsageSource />);
    await choose();
    await screen.findByRole("button", { name: "r-first" });
    fireEvent.click(
      screen.getByRole("button", { name: "Export request metadata" }),
    );
    await choose("east");
    await screen.findByRole("button", { name: "r-first" });
    await act(async () => pending.finish({ rows: [req], nextCursor: 8 }));
    expect(api.saveExport).not.toHaveBeenCalled();
    fireEvent.click(
      screen.getByRole("button", { name: "Export request metadata" }),
    );
    await screen.findByRole("alert");
    expect(api.saveExport).not.toHaveBeenCalled();
  });

  it("checks the balance only for the explicitly selected published slot", async () => {
    api.config.mockResolvedValue({
      revision: 8,
      routes: [
        {
          id: "p",
          model: "alpha",
          enabled: true,
          slots: [{ id: "primary" }, { id: "secondary" }],
        },
      ],
    });
    api.balance.mockResolvedValue({
      status: "available",
      currency: "USD",
      remaining: 0,
    });
    render(<CursorUsageSource />);
    await choose();
    await screen.findByRole("button", { name: "r-first" });
    expect(api.balance).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Provider balance" }));
    const select = await screen.findByLabelText("Published credential slot");
    fireEvent.change(select, { target: { value: "1" } });
    fireEvent.click(screen.getByRole("button", { name: "Check balance" }));
    expect(api.balance).toHaveBeenCalledWith("west", "p", "alpha", "secondary");
    await waitFor(() =>
      expect(screen.getByLabelText("Remaining balance")).toHaveTextContent("0"),
    );
  });
});
