import { useState } from "react";
import { ChevronDown } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  consoleRequest,
  useConsoleQuery,
  useCopy,
  type ConsoleProps,
  type RelayProfile,
  type RelaySettings,
} from "@/lib/api/relayConsole";
import { MoreAffiliate } from "./MoreAffiliate";
import { MoreQueryState, points } from "./MoreShared";

interface Announcement {
  id: number;
  title: string;
  content: string;
  created_at: string;
  read_at?: string | null;
}

interface Profile extends RelayProfile {
  id: number;
  username: string;
  email: string;
  created_at: string;
  concurrency: number;
  balance_notify_extra_emails?: {
    email: string;
    disabled: boolean;
    verified: boolean;
  }[];
}

interface Settings extends RelaySettings {
  affiliate_enabled: boolean;
}

type Tab = "announcements" | "affiliate" | "profile";

export function More(props: ConsoleProps) {
  const { status, initialAction } = props;
  return (
    <MoreContent
      key={`${status.account.id}:${status.generation}:${initialAction ?? ""}`}
      {...props}
    />
  );
}

function MoreContent({ status, refresh, initialAction }: ConsoleProps) {
  const t = useCopy();
  const [tab, setTab] = useState<Tab>(
    initialAction === "affiliate" || initialAction === "invite"
      ? "affiliate"
      : initialAction === "profile" || initialAction === "account"
        ? "profile"
        : "announcements",
  );
  const tabs: [Tab, string][] = [
    ["announcements", t("消息公告", "Announcements")],
    ["affiliate", t("邀请返利", "Referrals")],
    ["profile", t("账户信息", "Account")],
  ];
  const settings = useConsoleQuery<Settings>(
    status,
    "/settings/public",
    undefined,
    tab !== "announcements",
  );
  return (
    <div className="cr-stack min-w-0">
      <div
        className="cr-tabs flex-wrap self-start"
        role="group"
        aria-label={t("更多", "More")}
      >
        {tabs.map(([id, label]) => (
          <button
            type="button"
            key={id}
            aria-pressed={tab === id}
            onClick={() => setTab(id)}
          >
            {label}
          </button>
        ))}
      </div>
      {tab === "announcements" && <Announcements status={status} />}
      {tab === "affiliate" &&
        (!settings.data ? (
          <MoreQueryState query={settings} />
        ) : settings.data.affiliate_enabled ? (
          <>
            {settings.isError && <MoreQueryState query={settings} />}
            <MoreAffiliate
              status={status}
              refresh={refresh}
              settingsUnavailable={settings.isError}
            />
          </>
        ) : (
          <p className="cr-panel cr-muted">
            {t("暂未开放邀请返利。", "Referrals are currently unavailable.")}
          </p>
        ))}
      {tab === "profile" && <Account status={status} settings={settings} />}
    </div>
  );
}

function Announcements({ status }: Pick<ConsoleProps, "status">) {
  const t = useCopy();
  const query = useConsoleQuery<Announcement[]>(status, "/announcements");
  const [expanded, setExpanded] = useState<number>();
  const [reads, setReads] = useState<
    Record<number, "pending" | "read" | "error">
  >({});
  if (!query.data) return <MoreQueryState query={query} />;
  const isRead = (item: Announcement) =>
    !!item.read_at || reads[item.id] === "read";
  const unread = query.data.filter((item) => !isRead(item));

  async function markRead(items: Announcement[]) {
    const ids = items
      .filter((item) => !isRead(item) && reads[item.id] !== "pending")
      .map((item) => item.id);
    if (!ids.length) return;
    setReads((current) => {
      const next = { ...current };
      for (const id of ids) next[id] = "pending";
      return next;
    });
    // Each announcement has its own endpoint. A failed write stays unread and retryable.
    const results = await Promise.allSettled(
      ids.map((id) =>
        consoleRequest(status, "POST", `/announcements/${id}/read`),
      ),
    );
    setReads((current) => {
      const next = { ...current };
      results.forEach((result, i) => {
        next[ids[i]] = result.status === "fulfilled" ? "read" : "error";
      });
      return next;
    });
    if (results.some((result) => result.status === "fulfilled"))
      void query.refetch();
  }

  return (
    <section className="cr-panel min-w-0">
      <header className="cr-row flex-wrap justify-between">
        <p className="cr-muted" role="status">
          {!query.data.length
            ? t("暂无公告", "No announcements")
            : unread.length
              ? t(`${unread.length} 条未读`, `${unread.length} unread`)
              : t("全部已读", "All caught up")}
        </p>
        {unread.length > 0 && (
          <Button
            type="button"
            variant="link"
            size="sm"
            disabled={unread.some((item) => reads[item.id] === "pending")}
            onClick={() => void markRead(unread)}
          >
            {t("全部标为已读", "Mark all as read")}
          </Button>
        )}
      </header>
      {query.isError && <MoreQueryState query={query} />}
      <ul className="divide-y divide-border">
        {query.data.map((item) => {
          const open = expanded === item.id;
          const read = isRead(item);
          return (
            <li key={item.id}>
              <button
                type="button"
                aria-expanded={open}
                className="flex w-full items-center gap-2 rounded-control py-3 text-left hover:bg-subtle"
                onClick={() => {
                  setExpanded(open ? undefined : item.id);
                  if (!open && !read) void markRead([item]);
                }}
              >
                <span className={read ? "cr-muted" : "text-action-text"}>
                  {read ? t("已读", "Read") : t("未读", "Unread")}
                </span>
                <span className="min-w-0 flex-1 break-words font-medium">
                  {item.title}
                </span>
                <time className="cr-muted shrink-0" dateTime={item.created_at}>
                  {new Date(item.created_at).toLocaleDateString()}
                </time>
                <ChevronDown
                  aria-hidden="true"
                  className={`size-4 shrink-0 motion-safe:transition-transform ${open ? "rotate-180" : ""}`}
                />
              </button>
              {open && (
                <p className="select-text whitespace-pre-wrap break-words pb-3 leading-relaxed">
                  {item.content}
                </p>
              )}
              {!read && reads[item.id] === "error" && (
                <div className="cr-row cr-error pb-2" role="alert">
                  {t("未能标为已读。", "Could not mark as read.")}
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    onClick={() => void markRead([item])}
                  >
                    {t("重试", "Retry")}
                  </Button>
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}

function Account({
  status,
  settings,
}: {
  status: ConsoleProps["status"];
  settings: ReturnType<typeof useConsoleQuery<Settings>>;
}) {
  const t = useCopy();
  const profile = useConsoleQuery<Profile>(status, "/user/profile");
  const user = profile.data;
  if (profile.isError || !user) return <MoreQueryState query={profile} />;
  return (
    <>
      <section className="cr-panel cr-stack">
        <h3 className="break-all font-semibold">
          {user.username || t("账户信息", "Account")}
        </h3>
        <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-6 gap-y-2 text-sm">
          <dt className="cr-muted">{t("邮箱", "Email")}</dt>
          <dd className="select-text break-all">{user.email}</dd>
          <dt className="cr-muted">{t("账户 ID", "Account ID")}</dt>
          <dd className="select-text">{user.id}</dd>
          <dt className="cr-muted">{t("账户余额", "Balance")}</dt>
          <dd className="font-medium tabular-nums">{points(user.balance)}</dd>
          <dt className="cr-muted">{t("并发上限", "Concurrency limit")}</dt>
          <dd>{user.concurrency}</dd>
          <dt className="cr-muted">{t("注册时间", "Joined")}</dt>
          <dd>{new Date(user.created_at).toLocaleDateString()}</dd>
        </dl>
      </section>
      <section className="cr-panel cr-stack">
        <h3 className="font-semibold">
          {t("低余额提醒", "Low balance alerts")}
        </h3>
        {settings.isError || !settings.data ? (
          <MoreQueryState query={settings} />
        ) : (
          <BalanceAlert user={user} settings={settings.data} />
        )}
      </section>
    </>
  );
}

function BalanceAlert({
  user,
  settings,
}: {
  user: Profile;
  settings: RelaySettings;
}) {
  const t = useCopy();
  if (!settings.balance_low_notify_enabled)
    return (
      <p className="cr-muted">
        {t("站点未开启低余额提醒。", "Alerts are disabled site-wide.")}
      </p>
    );
  const threshold =
    user.balance_notify_threshold ?? settings.balance_low_notify_threshold;
  if (!user.balance_notify_enabled || !threshold || threshold <= 0)
    return <p className="cr-muted">{t("未开启", "Off")}</p>;
  const percentage =
    user.balance_notify_threshold_type === "percentage" &&
    (user.total_recharged ?? 0) > 0;
  const minimum = percentage
    ? (threshold * (user.total_recharged ?? 0)) / 100
    : threshold;
  const recipients = user.balance_notify_extra_emails
    ?.filter((item) => item.verified && !item.disabled && item.email.trim())
    .map((item) => item.email);
  return (
    <>
      <p>
        {t(
          `余额低于 ${points(minimum)} 时提醒`,
          `Alert below ${points(minimum)}`,
        )}
        {percentage &&
          t(
            `（累计充值的 ${threshold}%）`,
            ` (${threshold}% of total top-ups)`,
          )}
        {user.balance_notify_threshold == null &&
          t(" · 站点默认", " · Site default")}
      </p>
      <p className="cr-muted break-all">
        {recipients?.length
          ? t("接收邮箱：", "Send to ") + recipients.join(", ")
          : t(
              "尚无已验证并启用的接收邮箱。",
              "No verified, enabled recipients.",
            )}
      </p>
    </>
  );
}
