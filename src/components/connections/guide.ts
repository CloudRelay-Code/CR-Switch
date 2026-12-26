import { markdownLanguage } from "@codemirror/lang-markdown";
import { useQuery } from "@tanstack/react-query";
import { USER_GUIDE_URL } from "@/lib/crSwitch";
import { readLocalCache, writeLocalCache } from "@/lib/localCache";
import { useCopy } from "@/lib/api/relayConsole";
import en from "../../../docs/guides/cr-switch-en.md?raw";
import zh from "../../../docs/guides/cr-switch-zh.md?raw";

const MAX_BYTES = 128 * 1024;
const TIMEOUT_MS = 8000;

// Use the reader's Markdown grammar so a line starting with ## in a code
// example cannot become a table-of-contents entry.
function chapters(markdown: string) {
  const source = markdown.replace(/\r\n?/g, "\n").trim();
  const root = markdownLanguage.parser.parse(source).topNode;
  const title = root.firstChild;
  const headings = root.getChildren("ATXHeading2");
  if (title?.name !== "ATXHeading1" || !headings.length) return;
  const sections = headings.map((heading, index) => ({
    title: source.slice(heading.from + 2, heading.to).trim(),
    body: source.slice(heading.to, headings[index + 1]?.from).trim(),
  }));
  const name = source.slice(title.from + 1, title.to).trim();
  if (!name || sections.some((section) => !section.title || !section.body))
    return;
  return {
    title: name,
    introduction: source.slice(title.to, headings[0].from).trim(),
    sections,
  };
}

function parseGuide(value: unknown, language: string) {
  if (!value || typeof value !== "object") return;
  const guide = value as Record<string, unknown>;
  if (
    guide.schema !== 1 ||
    guide.slug !== "cr-switch" ||
    guide.language !== language ||
    typeof guide.markdown !== "string" ||
    guide.markdown.length > MAX_BYTES
  )
    return;
  return chapters(guide.markdown);
}

async function downloadGuide(language: string, signal: AbortSignal) {
  const url = new URL(
    `/assets/docs/cr-switch/${language}.json`,
    USER_GUIDE_URL,
  );
  const controller = new AbortController();
  const abort = () => controller.abort();
  signal.addEventListener("abort", abort, { once: true });
  const timer = setTimeout(abort, TIMEOUT_MS);
  try {
    const response = await fetch(url.href, {
      signal: controller.signal,
      credentials: "omit",
      cache: "no-cache",
      referrerPolicy: "no-referrer",
      redirect: "error",
    });
    if (
      response.status !== 200 ||
      !/^application\/json(?:\s*;|$)/i.test(
        response.headers.get("content-type") ?? "",
      ) ||
      Number(response.headers.get("content-length")) > MAX_BYTES ||
      !response.body
    )
      throw new Error("Invalid guide response");

    // Content-Length may be missing or describe the compressed response.
    const reader = response.body.getReader();
    const decoder = new TextDecoder("utf-8", { fatal: true });
    let size = 0;
    let text = "";
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > MAX_BYTES) throw new Error("Guide too large");
      text += decoder.decode(value, { stream: true });
    }
    return JSON.parse(text + decoder.decode()) as unknown;
  } finally {
    clearTimeout(timer);
    signal.removeEventListener("abort", abort);
    controller.abort();
  }
}

const bundled = { zh: chapters(zh)!, en: chapters(en)! };

export function useGuide() {
  const c = useCopy();
  const language = c("zh", "en") as keyof typeof bundled;
  const cacheKey = "cr-switch-guide-v1-" + language;
  const { data } = useQuery({
    queryKey: ["cr-switch-guide", language],
    initialData: () => parseGuide(readLocalCache(cacheKey), language),
    // Restoring a language from disk is not a successful network check.
    initialDataUpdatedAt: 0,
    queryFn: async ({ signal }) => {
      const payload = await downloadGuide(language, signal);
      const guide = parseGuide(payload, language);
      if (!guide || signal.aborted) throw new Error("Invalid guide");
      writeLocalCache(cacheKey, payload);
      return guide;
    },
    retry: false,
    refetchOnMount: "always",
    refetchOnReconnect: "always",
    refetchInterval: 15 * 60_000,
    staleTime: 5 * 60_000,
  });
  return data ?? bundled[language];
}
