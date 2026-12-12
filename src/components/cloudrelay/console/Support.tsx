import { useRef, useState } from "react";
import { ChevronLeft, Plus, RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { fieldClass } from "@/components/ui/input";
import { TablePagination } from "@/components/usage/TablePagination";
import {
  consoleRequest,
  useConsoleQuery,
  useCopy,
  type ConsoleProps,
} from "@/lib/api/relayConsole";
import { SupportComposer, type Message } from "./SupportComposer";
import { supportText, type SupportSummary } from "./SupportPrivacy";

const states = {
  pending: ["待处理", "Pending"],
  in_progress: ["处理中", "In progress"],
  resolved: ["已解决", "Resolved"],
  closed: ["已关闭", "Closed"],
} as const;
type TicketState = keyof typeof states;
interface Ticket {
  id: number;
  subject: string;
  status: TicketState;
  last_message_at: string;
  unread: boolean;
  message_count: number;
}
interface TicketDetail extends Ticket {
  messages: {
    id: number;
    sender: "user" | "staff";
    content: string;
    created_at: string;
    attachments?: { id: number }[];
  }[];
}
interface TicketPage {
  items: Ticket[];
  pages: number;
  total: number;
}
const ticketsPath = "/support/tickets";

function stateLabel(state: TicketState, t: ReturnType<typeof useCopy>) {
  const label = states[state];
  return label ? t(label[0], label[1]) : "—";
}

export function Support({ status, initialAction }: ConsoleProps) {
  const t = useCopy();
  const [draftOwner] = useState(status.account.id);
  const initialText =
    draftOwner === status.account.id ? supportText(initialAction ?? "") : "";
  const summary = useConsoleQuery<SupportSummary>(status, "/support/summary");
  // Match the site's user entry. Do not request tickets before permission is known.
  if (summary.isError || summary.data?.enabled !== true) {
    return (
      <section className="cr-panel cr-row flex-wrap">
        {summary.isPending ? (
          <p role="status" className="cr-muted">
            {t("正在检查工单权限…", "Checking support access…")}
          </p>
        ) : (
          <>
            {summary.isError ? (
              <p className="cr-error" role="alert">
                {t("无法检查工单权限。", "Could not check support access.")}
              </p>
            ) : (
              <p className="cr-muted">
                {t(
                  "站点暂未开放工单。",
                  "Support tickets are currently disabled.",
                )}
              </p>
            )}
            <Button
              size="sm"
              variant="outline"
              disabled={summary.isFetching}
              onClick={() => void summary.refetch()}
            >
              {t("重新检查", "Check again")}
            </Button>
          </>
        )}
      </section>
    );
  }
  return (
    <SupportDesk
      key={`${status.account.id}:${status.generation}:${initialText}`}
      status={status}
      initialText={initialText}
      unread={summary.data.unread_tickets}
      checkAccess={summary.refetch}
    />
  );
}

interface DeskProps {
  status: ConsoleProps["status"];
  initialText: string;
  unread: number;
  checkAccess: () => void;
}

function SupportDesk({ status, initialText, unread, checkAccess }: DeskProps) {
  const t = useCopy();
  const [filter, setFilter] = useState("");
  const [page, setPage] = useState(0);
  const [draft, setDraft] = useState<string | null>(initialText || null);
  const [ticket, setTicket] = useState<TicketDetail>();
  const [closing, setClosing] = useState(false);
  const [sentReplies, setSentReplies] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const lock = useRef(false);
  const listing = !ticket && draft === null;
  const list = useConsoleQuery<TicketPage>(
    status,
    ticketsPath,
    {
      page: page + 1,
      page_size: 20,
      ...(filter ? { status: filter } : {}),
    },
    listing,
  );

  function back() {
    setDraft(null);
    setTicket(undefined);
    setClosing(false);
    setError("");
    void list.refetch();
  }

  // Opening a ticket marks it as read, so only do it on an explicit click.
  // All three writes return the full updated conversation in the same shape.
  async function request(method: "GET" | "POST", path: string, body?: Message) {
    if (lock.current) return;
    lock.current = true;
    setBusy(true);
    setError("");
    try {
      const result = await consoleRequest<TicketDetail>(
        status,
        method,
        path,
        body,
      );
      if (
        !result ||
        !Array.isArray(result.messages) ||
        !Number.isSafeInteger(result.id) ||
        result.id <= 0
      )
        throw new Error();
      setTicket(result);
      setClosing(false);
      setDraft(null);
      if (method === "POST") {
        if (path.endsWith("/messages")) setSentReplies((count) => count + 1);
        setPage(0);
        setFilter("");
      }
      checkAccess();
    } catch (reason) {
      if (reason === "permissionDenied" || reason === "SUPPORT_DISABLED") {
        checkAccess();
        setError(
          t(
            "没有工单权限，请检查站点设置。",
            "Support access denied. Check site permissions.",
          ),
        );
      } else if (reason === "rateLimited") {
        setError(
          t(
            "操作太频繁，请稍后再试。",
            "Too many requests. Please wait and retry.",
          ),
        );
      } else {
        setError(
          method === "POST"
            ? t(
                "未能确认操作结果。请先刷新工单，避免重复发送。",
                "Could not confirm the result. Refresh your tickets before retrying.",
              )
            : t(
                "读取工单失败，请重试。",
                "Could not load the ticket. Try again.",
              ),
        );
      }
    } finally {
      setBusy(false);
      lock.current = false;
    }
  }

  const open = (id: number) => void request("GET", `${ticketsPath}/${id}`);
  const reopen = ticket?.status === "resolved" || ticket?.status === "closed";
  return (
    <section className="cr-panel cr-stack min-w-0">
      <header className="cr-row flex-wrap justify-between">
        {listing ? (
          <h2 className="font-semibold">
            {t("我的工单", "My tickets")}
            {unread > 0 && (
              <span className="ml-2 text-action-text">
                {t(`${unread} 条未读`, `${unread} unread`)}
              </span>
            )}
          </h2>
        ) : (
          <Button variant="ghost" size="sm" disabled={busy} onClick={back}>
            <ChevronLeft aria-hidden="true" className="size-4" />
            {t("工单列表", "All tickets")}
          </Button>
        )}
        <div className="cr-row flex-wrap">
          {listing && (
            <select
              value={filter}
              aria-label={t("工单状态", "Ticket status")}
              className={`${fieldClass} h-control w-auto`}
              disabled={busy}
              onChange={(e) => {
                setPage(0);
                setFilter(e.target.value);
                setError("");
              }}
            >
              <option value="">{t("全部状态", "All statuses")}</option>
              {Object.entries(states).map(([value, [zh, en]]) => (
                <option key={value} value={value}>
                  {t(zh, en)}
                </option>
              ))}
            </select>
          )}
          {draft === null && (
            <Button
              variant="ghost"
              size="icon-compact"
              aria-label={t("刷新工单", "Refresh tickets")}
              disabled={busy || list.isFetching}
              onClick={() => {
                if (ticket) open(ticket.id);
                else {
                  setError("");
                  checkAccess();
                  void list.refetch();
                }
              }}
            >
              <RefreshCw aria-hidden="true" className="size-3.5" />
            </Button>
          )}
          {listing && (
            <Button
              size="sm"
              disabled={busy}
              onClick={() => {
                setDraft("");
                setError("");
              }}
            >
              <Plus className="size-4" aria-hidden="true" />
              {t("新建工单", "New ticket")}
            </Button>
          )}
          {draft !== null && (
            <h2 className="font-semibold">{t("新建工单", "New ticket")}</h2>
          )}
        </div>
      </header>
      {listing &&
        (list.isError ? (
          <div className="cr-row cr-error" role="alert">
            {t("工单列表加载失败。", "Could not load tickets.")}
            <Button
              variant="outline"
              size="sm"
              onClick={() => void list.refetch()}
            >
              {t("重试", "Retry")}
            </Button>
          </div>
        ) : !list.data ? (
          <p role="status" className="cr-muted">
            {t("正在加载工单…", "Loading tickets…")}
          </p>
        ) : (
          <>
            {!list.data.items?.length ? (
              <p className="cr-muted">{t("暂无工单。", "No tickets found.")}</p>
            ) : (
              <ul className="divide-y divide-border">
                {list.data.items.map((item) => (
                  <li key={item.id}>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => open(item.id)}
                      className="flex w-full flex-wrap items-baseline justify-between gap-x-3 gap-y-1 rounded-control px-2 py-3 text-left hover:bg-subtle focus-visible:outline-ring motion-safe:transition-colors"
                    >
                      <span className="min-w-0 flex-[1_1_14rem] [overflow-wrap:anywhere]">
                        {item.unread && (
                          <strong className="mr-2 text-action-text">
                            {t("未读", "Unread")}
                          </strong>
                        )}
                        <span className="mr-2 text-fg-2">#{item.id}</span>
                        {supportText(item.subject)}
                      </span>
                      <span>{stateLabel(item.status, t)}</span>
                      <time
                        className="cr-muted tabular-nums"
                        dateTime={item.last_message_at}
                      >
                        {new Date(item.last_message_at).toLocaleString()}
                      </time>
                    </button>
                  </li>
                ))}
              </ul>
            )}
            <TablePagination
              page={page}
              total={list.data.total}
              totalPages={list.data.pages}
              onPageChange={setPage}
            />
          </>
        ))}
      {draft !== null && (
        <SupportComposer
          busy={busy}
          initialText={draft}
          onSend={(body) => void request("POST", ticketsPath, body)}
        />
      )}
      {ticket && (
        <>
          <div className="cr-row flex-wrap">
            <h2 className="min-w-0 flex-1 font-semibold [overflow-wrap:anywhere]">
              #{ticket.id} · {supportText(ticket.subject)}
            </h2>
            <span className="cr-muted">{stateLabel(ticket.status, t)}</span>
            {ticket.status !== "closed" && !closing && (
              <Button
                variant="outline"
                size="sm"
                disabled={busy}
                onClick={() => setClosing(true)}
              >
                {t("关闭工单", "Close ticket")}
              </Button>
            )}
          </div>
          {closing && (
            <div className="cr-row flex-wrap">
              <p>
                {t(
                  "确认关闭这张工单？之后可以回复并重新打开。",
                  "Close this ticket? You can reopen it by replying.",
                )}
              </p>
              <Button
                size="sm"
                variant="ghost"
                disabled={busy}
                onClick={() => setClosing(false)}
              >
                {t("取消", "Cancel")}
              </Button>
              <Button
                size="sm"
                disabled={busy}
                onClick={() =>
                  void request("POST", `${ticketsPath}/${ticket.id}/close`)
                }
              >
                {t("确认关闭", "Confirm close")}
              </Button>
            </div>
          )}
          <ol className="divide-y divide-border">
            {ticket.messages.map((message) => (
              <li className="space-y-1 py-3" key={message.id}>
                <div className="cr-row flex-wrap">
                  <strong
                    className={
                      message.sender === "staff"
                        ? "text-action-text"
                        : "text-fg-2"
                    }
                  >
                    {message.sender === "staff"
                      ? t("客服", "Support")
                      : t("我", "Me")}
                  </strong>
                  <time className="cr-muted" dateTime={message.created_at}>
                    {new Date(message.created_at).toLocaleString()}
                  </time>
                </div>
                <p className="select-text whitespace-pre-wrap [overflow-wrap:anywhere]">
                  {supportText(message.content)}
                </p>
                {!!message.attachments?.length && (
                  <p className="cr-muted">
                    {t(
                      "此消息含图片，请在站点查看。",
                      "Open the site to view attached images.",
                    )}
                  </p>
                )}
              </li>
            ))}
          </ol>
          {ticket.message_count >= 200 ? (
            <p className="cr-muted">
              {t(
                "已达到消息上限，请新建工单。",
                "Message limit reached. Please open a new ticket.",
              )}
            </p>
          ) : (
            <SupportComposer
              key={`${ticket.id}:${sentReplies}`}
              busy={busy || closing}
              reply
              reopen={reopen}
              onSend={(body) =>
                void request(
                  "POST",
                  `${ticketsPath}/${ticket.id}/messages`,
                  body,
                )
              }
            />
          )}
        </>
      )}
      {error && (
        <p role="alert" className="cr-error">
          {error}
        </p>
      )}
    </section>
  );
}
