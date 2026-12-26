import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import i18n from "i18next";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Documentation from "@/components/connections/Documentation";
import { readLocalCache, writeLocalCache } from "@/lib/localCache";

const fetchGuide = vi.fn<typeof fetch>();
const cacheKey = "cr-switch-guide-v1-zh";
const guide = {
  schema: 1,
  slug: "cr-switch",
  language: "zh",
  markdown: "# 站点指南\n\n简介\n\n## 第一步\n\n线上内容",
};

function response(payload: unknown, type = "application/json; charset=utf-8") {
  const bytes = new TextEncoder().encode(JSON.stringify(payload));
  return {
    status: 200,
    headers: new Headers({ "content-type": type }),
    body: new ReadableStream({
      start(controller) {
        controller.enqueue(bytes.slice(0, 70));
        controller.enqueue(bytes.slice(70));
        controller.close();
      },
    }),
  } as Response;
}

function mount(client = new QueryClient()) {
  const view = render(
    <QueryClientProvider client={client}>
      <Documentation />
    </QueryClientProvider>,
  );
  return { client, ...view };
}

beforeEach(() => {
  fetchGuide.mockReset();
  vi.stubGlobal("fetch", fetchGuide);
});
afterEach(async () => {
  cleanup();
  vi.unstubAllGlobals();
  if (i18n.language !== "zh") await i18n.changeLanguage("zh");
});

describe("published CR-Switch guides", () => {
  it("paints the built-in copy, revalidates on every visit and persists the last good guide across restarts", async () => {
    let deliver!: (res: Response) => void;
    fetchGuide.mockReturnValueOnce(
      new Promise((resolve) => {
        deliver = resolve;
      }),
    );
    const first = mount();
    expect(screen.getByRole("article")).toHaveAccessibleName(
      "CR-Switch 使用指南",
    );
    expect(fetchGuide).toHaveBeenCalledWith(
      "https://vpsairobot.com/assets/docs/cr-switch/zh.json",
      expect.objectContaining({
        credentials: "omit",
        redirect: "error",
        cache: "no-cache",
        referrerPolicy: "no-referrer",
      }),
    );
    deliver(response(guide));
    expect(await screen.findByText("线上内容")).toBeVisible();
    first.unmount();

    const next = {
      ...guide,
      markdown: guide.markdown.replace("线上内容", "新版正文"),
    };
    fetchGuide.mockResolvedValueOnce(response(next));
    const second = mount(first.client);
    expect(await screen.findByText("新版正文")).toBeVisible();
    expect(readLocalCache(cacheKey)).toEqual(next);
    second.unmount();

    fetchGuide.mockRejectedValueOnce(new Error("offline"));
    const { client } = mount();
    expect(screen.getByText("新版正文")).toBeVisible();
    await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(screen.getByText("新版正文")).toBeVisible();
    expect(fetchGuide).toHaveBeenCalledTimes(3);
  });

  it.each([
    ["wrong language", { ...guide, language: "en" }],
    ["another guide", { ...guide, slug: "codex" }],
    ["unsupported format", { ...guide, schema: 2 }],
    ["incomplete Markdown", { ...guide, markdown: "# Truncated\n\n## Empty" }],
    [
      "oversize download",
      { ...guide, markdown: guide.markdown + "中".repeat(48000) },
    ],
    ["HTML fallback", guide, "text/html"],
  ] as const)(
    "keeps the cached guide on %s",
    async (_reason, payload, type?: string) => {
      const cached = {
        ...guide,
        markdown: guide.markdown.replace("线上内容", "离线正文"),
      };
      writeLocalCache(cacheKey, cached);
      fetchGuide.mockResolvedValueOnce(response(payload, type));
      const { client } = mount();
      await waitFor(() => expect(client.isFetching()).toBe(0));
      expect(screen.getByText("离线正文")).toBeVisible();
      expect(readLocalCache(cacheKey)).toEqual(cached);
    },
  );

  it("rejects a damaged cache, resolves site links and never treats site content as local files", async () => {
    writeLocalCache(cacheKey, { schema: 1, markdown: "broken" });
    fetchGuide.mockResolvedValueOnce(
      response({
        ...guide,
        markdown:
          guide.markdown +
          "\n\n[密钥](/keys) [本机](file:///tmp/local) [异站](https://elsewhere.invalid/) ![图](https://elsewhere.invalid/image.png)\n\n```text\n## code only\n```",
      }),
    );
    mount();
    expect(screen.getByRole("article")).toHaveAccessibleName(
      "CR-Switch 使用指南",
    );
    expect(await screen.findByRole("link", { name: "密钥" })).toHaveAttribute(
      "href",
      "https://vpsairobot.com/keys",
    );
    expect(screen.getAllByRole("link")).toHaveLength(1);
    expect(
      screen.queryByRole("button", { name: /本机|异站|code only/ }),
    ).toBeNull();
    expect(screen.queryByRole("img")).toBeNull();
    expect(fetchGuide).toHaveBeenCalledTimes(1);
  });

  it("cancels the previous download and selects the new language's cache", async () => {
    const en = {
      ...guide,
      language: "en",
      markdown: "# English guide\n\n## Start\n\nLocal text",
    };
    writeLocalCache("cr-switch-guide-v1-en", en);
    fetchGuide
      .mockReturnValueOnce(new Promise(() => {}))
      .mockRejectedValueOnce(new Error("offline"));
    mount();
    const signal = fetchGuide.mock.calls[0][1]?.signal;
    await act(() => i18n.changeLanguage("en").then(() => undefined));
    expect(signal?.aborted).toBe(true);
    expect(await screen.findByText("Local text")).toBeVisible();
    expect(fetchGuide.mock.calls[1][0]).toBe(
      "https://vpsairobot.com/assets/docs/cr-switch/en.json",
    );
    expect(readLocalCache(cacheKey)).toBeUndefined();
  });
});
