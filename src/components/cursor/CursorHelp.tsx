import { lazy, Suspense, useState, type ReactNode } from "react";
import { CircleHelp } from "lucide-react";
import { useTranslation } from "react-i18next";
import { AuthorContact } from "@/components/AuthorContact";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import manualEn from "../../../docs/user-manual/en/2-providers/2.7-cursor.md?raw";
import manualJa from "../../../docs/user-manual/ja/2-providers/2.7-cursor.md?raw";
import manualZh from "../../../docs/user-manual/zh/2-providers/2.7-cursor.md?raw";
import deployment from "../../../deploy/cursor-gateway/README.md?raw";

const Markdown = lazy(() =>
  import("@/components/sessions/reader/SessionMarkdown").then(
    ({ SessionMarkdown }) => ({ default: SessionMarkdown }),
  ),
);
type Topic = "setup" | "models" | "gateway";
const text = {
  zh: {
    manual: manualZh,
    help: "Cursor 帮助",
    close: "关闭",
    all: "完整指南",
    contact: "联系作者",
    loading: "正在打开指南…",
    setup: "在 Cursor 完成一次聊天",
    models: "模型测试与旧配置导入",
    gateway: "发布和诊断",
  },
  en: {
    manual: manualEn,
    help: "Cursor help",
    close: "Close",
    all: "Full guide",
    contact: "Contact the author",
    loading: "Opening guide…",
    setup: "Send a chat",
    models: "Test models and import profiles",
    gateway: "Publish and inspect requests",
  },
  ja: {
    manual: manualJa,
    help: "Cursor ヘルプ",
    close: "閉じる",
    all: "ガイド全文",
    contact: "作者に連絡",
    loading: "ガイドを開いています…",
    setup: "チャットを送信する",
    models: "モデルテストと設定のインポート",
    gateway: "公開と診断",
  },
};

function guide(source: string, section?: string) {
  const trimmed = source.trim();
  const [header, ...lines] = trimmed.split("\n");
  if (!section)
    return {
      title: header.replace(/^#+\s+/, ""),
      body: lines.join("\n").trim(),
    };
  const start = lines.findIndex((line) => line.trim() === "## " + section);
  if (start < 0) return guide(trimmed);
  const end = lines.findIndex(
    (line, index) => index > start && line.startsWith("## "),
  );
  return {
    title: section,
    body: lines
      .slice(start + 1, end < 0 ? undefined : end)
      .join("\n")
      .trim(),
  };
}

const deploymentLink =
  /^\[([^\]]+)\]\(\.\.\/\.\.\/\.\.\/\.\.\/deploy\/cursor-gateway\/README\.md\)[ \t]*$/m;

export function CursorHelp({ topic }: { topic?: Topic }) {
  const { i18n } = useTranslation();
  const language = i18n?.language;
  const labels = text[language === "zh" || language === "ja" ? language : "en"];
  const [open, setOpen] = useState(false);
  const [page, setPage] = useState<Topic | "manual" | "deploy">(
    topic ?? "manual",
  );
  const link = labels.manual.match(deploymentLink);
  // The manual references a repository-relative file. Open its bundled copy inside this dialog.
  const contents =
    page === "deploy"
      ? guide(deployment)
      : guide(
          labels.manual.replace(deploymentLink, ""),
          page === "manual" ? undefined : labels[page],
        );
  return (
    <Dialog
      open={open}
      onOpenChange={(value) => {
        if (value) setPage(topic ?? "manual");
        setOpen(value);
      }}
    >
      <DialogTrigger asChild>
        <Button type="button" variant="quiet" size="compact">
          <CircleHelp aria-hidden="true" size={14} />
          {labels.help}
        </Button>
      </DialogTrigger>
      {open && (
        <DialogContent
          zIndex="top"
          className="max-w-2xl"
          aria-describedby={undefined}
        >
          <DialogHeader>
            <DialogTitle>{contents.title}</DialogTitle>
          </DialogHeader>
          <div
            key={page}
            className="min-h-0 flex-auto space-y-4 overflow-y-auto overscroll-contain px-6 pb-4"
          >
            <Suspense fallback={<p role="status">{labels.loading}</p>}>
              <Markdown content={contents.body} />
            </Suspense>
            {page !== "deploy" && link && (
              <Button
                type="button"
                variant="neutral"
                size="compact"
                onClick={() => setPage("deploy")}
              >
                {link[1]}
              </Button>
            )}
            <details className="border-t border-line pt-3 text-body">
              <summary className="cursor-pointer text-fg-2">
                {labels.contact}
              </summary>
              <div className="pt-2">
                <AuthorContact />
              </div>
            </details>
          </div>
          <DialogFooter>
            {page !== "manual" && (
              <Button
                type="button"
                variant="neutral"
                size="compact"
                onClick={() => setPage("manual")}
              >
                {labels.all}
              </Button>
            )}
            <DialogClose asChild>
              <Button type="button" size="compact">
                {labels.close}
              </Button>
            </DialogClose>
          </DialogFooter>
        </DialogContent>
      )}
    </Dialog>
  );
}

export function CursorHelpError({
  topic,
  children,
  className = "text-danger",
}: {
  topic: Topic;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className="flex flex-wrap items-center gap-2">
      <p role="alert" className={className}>
        {children}
      </p>
      <CursorHelp topic={topic} />
    </div>
  );
}
