import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  consoleRequest,
  useConsoleQuery,
  useCopy,
  type ConsoleProps,
} from "@/lib/api/relayConsole";
import {
  checkable,
  credits,
  methodName,
  money,
  processing,
  statusName,
  type Order,
  type Redemption,
} from "./WalletModel";
import type { OrderCheck } from "./WalletPayment";

type Status = ConsoleProps["status"];
type Copy = ReturnType<typeof useCopy>;
const pageSize = 20;

function useRecords<T>(
  status: Status,
  path: "/redeem/history" | "/payment/orders/my",
  visible = true,
) {
  const [page, setPage] = useState(1);
  const query = useConsoleQuery<{ items: T[]; total: number; pages: number }>(
    status,
    path,
    {
      page,
      page_size: pageSize,
      ...(path === "/payment/orders/my" ? { order_type: "balance" } : {}),
    },
    visible,
  );
  const { refetch } = query;
  // A newly placed order may not yet be in the otherwise fresh console cache.
  useEffect(() => {
    if (visible) void refetch({ cancelRefetch: false });
  }, [visible, page, refetch]);
  const invalid = query.isSuccess && !Array.isArray(query.data?.items);
  return {
    data: invalid ? undefined : query.data,
    isError: query.isError || invalid,
    isFetching: query.isFetching,
    refetch,
    page,
    setPage,
  };
}

function Records<T>({
  query,
  title,
  columns,
  row,
}: {
  query: ReturnType<typeof useRecords<T>>;
  title: string;
  columns: string[];
  row: (item: T) => ReactNode;
}) {
  const c = useCopy();
  const { data, page, setPage, isFetching, isError, refetch } = query;
  const pages = Math.max(
    1,
    data?.pages ?? Math.ceil((data?.total ?? 0) / pageSize),
  );
  return (
    <section className="cr-panel cr-stack" aria-busy={isFetching}>
      <div className="cr-row justify-between">
        <h3 className="font-semibold">
          {title}
          {data && (
            <span className="cr-muted ms-2 tabular-nums">{data.total}</span>
          )}
        </h3>
        <Button
          variant="outline"
          size="sm"
          disabled={isFetching}
          onClick={() => void refetch()}
        >
          {isError ? c("重试", "Retry") : c("刷新", "Refresh")}
        </Button>
      </div>
      {isError && (
        <p role="alert" className="cr-error">
          {c("记录加载失败，请重试。", "Could not load records. Try again.")}
        </p>
      )}
      {!data && !isError && (
        <p role="status" className="cr-muted">
          {c("正在加载…", "Loading…")}
        </p>
      )}
      {data &&
        (!data.items.length ? (
          <p role="status" className="cr-muted">
            {c("暂无记录", "No records yet")}
          </p>
        ) : (
          <div className="cr-scroll">
            <table className="cr-table" aria-label={title}>
              <thead>
                <tr>
                  {columns.map((label) => (
                    <th key={label} scope="col">
                      {label}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>{data.items.map(row)}</tbody>
            </table>
          </div>
        ))}
      {(pages > 1 || page > 1) && (
        <div className="cr-row justify-end">
          <Button
            size="sm"
            variant="outline"
            disabled={isFetching || page === 1}
            onClick={() => setPage(page - 1)}
          >
            {c("上一页", "Previous")}
          </Button>
          <span className="cr-muted tabular-nums">
            {page} / {data ? pages : "—"}
          </span>
          <Button
            size="sm"
            variant="outline"
            disabled={isFetching || page >= pages}
            onClick={() => setPage(page + 1)}
          >
            {c("下一页", "Next")}
          </Button>
        </div>
      )}
    </section>
  );
}

function when(value?: string) {
  if (!value || !Number.isFinite(Date.parse(value))) return "—";
  return new Date(value).toLocaleString(undefined, {
    dateStyle: "short",
    timeStyle: "short",
  });
}

export function WalletOrders({
  status,
  lookup,
  active,
  onChecked,
  onResume,
}: {
  status: Status;
  lookup: OrderCheck;
  active?: Order;
  onChecked: (order: Order, previous: Order) => void;
  onResume: () => void;
}) {
  const c = useCopy();
  const orders = useRecords<Order>(status, "/payment/orders/my");
  const listed = orders.data?.items.find((item) => item.id === active?.id);
  useEffect(() => {
    if (
      !listed ||
      !active ||
      listed.status === active.status ||
      orders.isFetching ||
      orders.isError
    )
      return;
    if (
      (active.status === "PENDING" && listed.status !== "PENDING") ||
      (processing(active.status) &&
        !processing(listed.status) &&
        listed.status !== "PENDING") ||
      (active.status === "EXPIRED" && listed.status === "COMPLETED")
    )
      onChecked(listed, active);
  }, [listed, active, orders.isFetching, orders.isError, onChecked]);
  const verify = async (order: Order) => {
    if (await lookup.check(order))
      void orders.refetch({ cancelRefetch: false });
  };
  return (
    <Records<Order>
      query={orders}
      title={c("充值订单", "Top-up orders")}
      columns={[
        c("订单号 / 时间", "Order / Time"),
        c("支付方式", "Method"),
        c("实付", "Total"),
        c("充值额度", "Credits"),
        c("状态", "Status"),
        c("操作", "Actions"),
      ]}
      row={(order) => (
        <tr key={order.id}>
          <td>
            <div className="select-text whitespace-nowrap">
              {order.out_trade_no || `#${order.id}`}
            </div>
            <div className="cr-muted whitespace-nowrap">
              {when(order.created_at)}
            </div>
          </td>
          <td className="whitespace-nowrap">
            {methodName(order.payment_type, c)}
          </td>
          <td className="whitespace-nowrap">
            {money(order.pay_amount, order.currency)}
          </td>
          <td>{credits(order.amount)}</td>
          <td className="whitespace-nowrap">
            <span
              className={
                order.status === "COMPLETED"
                  ? "text-success-text"
                  : order.status === "FAILED"
                    ? "text-danger-text"
                    : ""
              }
            >
              {statusName(order.status, c)}
            </span>
            {lookup.failed === order.id && (
              <p className="cr-error" role="alert">
                {c("查询失败，请重试", "Check failed. Retry.")}
              </p>
            )}
          </td>
          <td>
            <div className="flex items-center gap-1">
              {checkable(order.status) && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={!!lookup.checking}
                  onClick={() => verify(order)}
                >
                  {lookup.checking === order.id
                    ? c("查询中…", "Checking…")
                    : c("查询到账", "Check payment")}
                </Button>
              )}
              {order.id === active?.id && (
                <Button size="sm" variant="ghost" onClick={onResume}>
                  {c("查看详情", "Details")}
                </Button>
              )}
            </div>
          </td>
        </tr>
      )}
    />
  );
}

function entry(item: Redemption, c: Copy) {
  const delta = item.value > 0 ? "+" : "";
  const online =
    item.type === "balance" && /^PAY-\d+-\d+$/.test(item.code ?? "");
  const credit = delta + credits(item.value);
  const code = item.code
    ? item.code.length > 8
      ? `${item.code.slice(0, 8)}…`
      : "••••"
    : "";
  switch (item.type) {
    case "admin_balance":
      return [c("管理员调整余额", "Balance adjustment"), credit, item.notes];
    case "invoice_fee":
      return [c("开票手续费", "Invoice fee"), credit, item.notes];
    case "balance":
      return online
        ? [c("在线充值", "Online top-up"), credit]
        : [c("余额兑换", "Balance code"), credit, code];
    case "admin_concurrency":
      return [
        c("管理员调整并发", "Concurrency adjustment"),
        `${delta}${item.value}`,
        item.notes,
      ];
    case "concurrency":
      return [c("并发兑换", "Concurrency code"), `${delta}${item.value}`, code];
    case "subscription": {
      const days = item.validity_days || Math.round(item.value);
      return [
        c("订阅兑换", "Subscription code"),
        [item.group?.name, c(`${days} 天`, `${days} days`)]
          .filter(Boolean)
          .join(" · "),
        code,
      ];
    }
    default:
      return [item.type, `${delta}${item.value}`, code];
  }
}

export function WalletRedeem({
  status,
  visible,
  refresh,
}: Pick<ConsoleProps, "status" | "refresh"> & { visible: boolean }) {
  const c = useCopy();
  const id = useId();
  const [code, setCode] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [result, setResult] = useState<Redemption>();
  const [failed, setFailed] = useState(false);
  const busy = useRef(false);
  const history = useRecords<Redemption>(status, "/redeem/history", visible);
  if (!visible) return null;
  const redeem = async () => {
    const trimmed = code.trim();
    if (busy.current || !trimmed) return;
    busy.current = true;
    setSubmitting(true);
    setResult(undefined);
    setFailed(false);
    try {
      const redeemed = await consoleRequest<Redemption>(
        status,
        "POST",
        "/redeem",
        { code: trimmed },
      );
      if (!redeemed?.type || !Number.isFinite(redeemed.value)) {
        setFailed(true);
        return;
      }
      setCode("");
      setResult(redeemed);
      void refresh();
      if (history.page === 1) void history.refetch({ cancelRefetch: false });
      else history.setPage(1);
    } catch {
      setFailed(true);
    } finally {
      busy.current = false;
      setSubmitting(false);
    }
  };
  return (
    <>
      <form
        className="cr-panel cr-stack"
        onSubmit={(event) => {
          event.preventDefault();
          void redeem();
        }}
      >
        <label className="font-semibold" htmlFor={id}>
          {c("兑换码", "Redemption code")}
        </label>
        <div className="cr-row">
          <Input
            id={id}
            className="min-w-0 flex-1 basis-48"
            value={code}
            disabled={submitting}
            aria-invalid={failed}
            placeholder={c("输入兑换码", "Enter your code")}
            onChange={(event) => {
              setCode(event.target.value);
              setResult(undefined);
              setFailed(false);
            }}
          />
          <Button type="submit" disabled={!code.trim() || submitting}>
            {submitting
              ? c("兑换中…", "Redeeming…")
              : c("立即兑换", "Redeem code")}
          </Button>
        </div>
        {failed && (
          <p className="cr-error" role="alert">
            {c(
              "未能确认兑换结果，请核对兑换码和历史记录后重试。",
              "Could not confirm redemption. Check the code and history before retrying.",
            )}
          </p>
        )}
        {result && (
          <p role="status" className="text-success-text">
            {c("兑换成功", "Redeemed")} ·{" "}
            {entry(result, c).slice(0, 2).join(" ")}
          </p>
        )}
      </form>
      <Records<Redemption>
        query={history}
        title={c("兑换与变动记录", "Redemption and account history")}
        columns={[
          c("时间", "Time"),
          c("类型", "Type"),
          c("变动", "Change"),
          c("来源", "Reference"),
        ]}
        row={(item) => {
          const [title, change, source] = entry(item, c);
          return (
            <tr key={item.id}>
              <td className="whitespace-nowrap">
                {when(item.used_at || item.created_at)}
              </td>
              <td className="whitespace-nowrap">{title}</td>
              <td
                className={
                  item.value < 0 ? "text-danger-text" : "text-success-text"
                }
              >
                {change}
              </td>
              <td className="break-words">{source || "—"}</td>
            </tr>
          );
        }}
      />
    </>
  );
}
