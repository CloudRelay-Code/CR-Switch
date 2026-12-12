import { useState } from "react";
import { Button } from "@/components/ui/button";
import { fieldClass, Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { useCopy } from "@/lib/api/relayConsole";
import { supportText } from "./SupportPrivacy";

const categories = {
  bug: ["故障反馈", "Bug"],
  suggestion: ["建议", "Suggestion"],
  billing: ["账单", "Billing"],
  account: ["账户", "Account"],
  api: ["API 调用", "API"],
  other: ["其他", "Other"],
} as const;
export type Category = keyof typeof categories;
type CreateTicket = {
  subject: string;
  category: Category;
  content: string;
  contact?: string;
};
export type Message = CreateTicket | { content: string };

interface ComposerProps {
  initialText?: string;
  reply?: boolean;
  reopen?: boolean;
  busy: boolean;
  onSend: (body: Message) => void;
}

// Match Go's rune limits rather than counting an emoji as two UTF-16 units.
const lengthOf = (value: string) => Array.from(value.trim()).length;

export function SupportComposer({
  initialText = "",
  reply,
  reopen,
  busy,
  onSend,
}: ComposerProps) {
  const t = useCopy();
  const [subject, setSubject] = useState(
    initialText ? t("CR-Switch 云端使用问题", "CR-Switch cloud issue") : "",
  );
  const [category, setCategory] = useState<Category>(
    initialText ? "api" : "bug",
  );
  const [content, setContent] = useState(initialText);
  const [contact, setContact] = useState("");
  const [preview, setPreview] = useState<Message>();
  const valid =
    lengthOf(content) > 0 &&
    lengthOf(content) <= 5000 &&
    (reply ||
      (lengthOf(subject) > 0 &&
        lengthOf(subject) <= 120 &&
        lengthOf(contact) <= 200));

  function review() {
    if (!valid || busy) return;
    const message = { content: supportText(content) };
    setPreview(
      reply
        ? message
        : {
            subject: supportText(subject),
            category,
            ...message,
            ...(contact.trim() ? { contact: supportText(contact) } : {}),
          },
    );
  }

  if (preview)
    return (
      <div className="cr-stack min-w-0" aria-live="polite">
        <h3 className="font-semibold">
          {t("确认发送内容", "Review before sending")}
        </h3>
        {"subject" in preview && (
          <div className="space-y-1 [overflow-wrap:anywhere]">
            <p>
              {t(
                categories[preview.category][0],
                categories[preview.category][1],
              )}{" "}
              · {preview.subject}
            </p>
            {preview.contact && (
              <p>
                {t("联系方式", "Contact")} · {preview.contact}
              </p>
            )}
          </div>
        )}
        <p className="max-h-72 select-text overflow-auto whitespace-pre-wrap rounded-control bg-subtle p-3 [overflow-wrap:anywhere]">
          {preview.content}
        </p>
        <p className="cr-muted">
          {t(
            "只会发送这里显示的内容。请确认没有 Key、会话内容或其他隐私信息。",
            "Only the information shown here will be sent. Check for keys, conversations and personal details.",
          )}
        </p>
        <div className="cr-row flex-wrap justify-end">
          <Button
            variant="outline"
            size="sm"
            disabled={busy}
            onClick={() => setPreview(undefined)}
          >
            {t("返回编辑", "Edit")}
          </Button>
          <Button size="sm" disabled={busy} onClick={() => onSend(preview)}>
            {busy
              ? t("发送中…", "Sending…")
              : reopen
                ? t("确认回复并重新打开", "Reply and reopen")
                : t("确认发送", "Confirm and send")}
          </Button>
        </div>
      </div>
    );

  return (
    <div className="cr-stack min-w-0">
      {!reply && (
        <>
          <div className="flex flex-wrap items-start gap-3">
            <label className="min-w-0 flex-[1_1_15rem] space-y-1">
              <span>{t("主题", "Subject")}</span>
              <Input
                value={subject}
                aria-invalid={lengthOf(subject) > 120}
                onChange={(e) => setSubject(e.target.value)}
              />
            </label>
            <label className="flex min-w-0 flex-[0_1_10rem] flex-col gap-1">
              {t("分类", "Category")}
              <select
                className={`${fieldClass} h-control`}
                value={category}
                onChange={(e) => setCategory(e.target.value as Category)}
              >
                {Object.entries(categories).map(([value, [zh, en]]) => (
                  <option key={value} value={value}>
                    {t(zh, en)}
                  </option>
                ))}
              </select>
            </label>
          </div>
          {lengthOf(subject) > 120 && (
            <p role="alert" className="cr-error">
              {t(
                "主题最多 120 个字符。",
                "Subject must be at most 120 characters.",
              )}
            </p>
          )}
          <label className="space-y-1">
            <span>{t("联系方式（选填）", "Contact (optional)")}</span>
            <Input
              value={contact}
              aria-invalid={lengthOf(contact) > 200}
              onChange={(e) => setContact(e.target.value)}
            />
          </label>
          {lengthOf(contact) > 200 && (
            <p role="alert" className="cr-error">
              {t(
                "联系方式最多 200 个字符。",
                "Contact must be at most 200 characters.",
              )}
            </p>
          )}
        </>
      )}
      <label className="space-y-1">
        <span>
          {reply ? t("回复内容", "Your reply") : t("问题描述", "Description")}
        </span>
        <Textarea
          rows={reply ? 4 : 7}
          value={content}
          onChange={(e) => setContent(e.target.value)}
          aria-invalid={lengthOf(content) > 5000}
        />
      </label>
      <div className="cr-row flex-wrap justify-between">
        <span className="cr-muted">
          {initialText
            ? t(
                "已预填，可修改或删除。",
                "Edit or remove the prefilled details. ",
              )
            : ""}
          {t(
            "请勿粘贴 Key、聊天记录或登录信息。",
            "Do not paste keys, conversations or login details.",
          )}
        </span>
        <span className={lengthOf(content) > 5000 ? "cr-error" : "cr-muted"}>
          {lengthOf(content)} / 5000
        </span>
      </div>
      <div className="cr-row flex-wrap justify-end">
        {reopen && (
          <span className="cr-muted">
            {t("回复会重新打开这张工单。", "Replying will reopen this ticket.")}
          </span>
        )}
        <Button size="sm" disabled={!valid || busy} onClick={review}>
          {reply
            ? t("预览回复", "Preview reply")
            : t("预览工单", "Preview ticket")}
        </Button>
      </div>
    </div>
  );
}
