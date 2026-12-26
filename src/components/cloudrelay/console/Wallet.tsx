import { useEffect, useState } from "react";
import { skipToken, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import {
  consoleRequest,
  useCopy,
  type ConsoleProps,
} from "@/lib/api/relayConsole";
import { WalletCheckout } from "./WalletCheckout";
import { WalletPayment, useOrderCheck } from "./WalletPayment";
import { WalletOrders, WalletRedeem } from "./WalletRecords";
import {
  orderPayload,
  processing,
  toPayment,
  type CreatedOrder,
  type Method,
  type Order,
  type Payment,
} from "./WalletModel";
import "./console.css";

type Checkout = Payment | "creating" | "uncertain" | null;
type WalletProps = Omit<ConsoleProps, "navigate"> & {
  navigate?: ConsoleProps["navigate"];
};

function action(value?: string) {
  return value === "orders" || value === "redeem" ? value : "pay";
}

export function Wallet(props: WalletProps) {
  const { account, sessionRevision, generation } = props.status;
  return (
    <WalletSession
      key={`${account.id}:${sessionRevision ?? generation}`}
      {...props}
    />
  );
}

function WalletSession({
  status,
  refresh,
  initialAction,
  navigate,
}: WalletProps) {
  const c = useCopy();
  const client = useQueryClient();
  const [tab, setTab] = useState(() => action(initialAction));
  const [refreshFailed, setRefreshFailed] = useState(false);
  useEffect(() => setTab(action(initialAction)), [initialAction]);
  const select = (next: ReturnType<typeof action>) => {
    setTab(next);
    navigate?.("wallet", next);
  };
  const sync = async () => {
    try {
      await refresh();
      setRefreshFailed(false);
    } catch {
      setRefreshFailed(true);
    }
  };

  // Keep one in-memory payment per login across navigation and dialog dismissal.
  // Refetching can never replay the POST.
  // Key synchronization changes generation, but must not release an in-flight order.
  const key = [
    "relay-console",
    status.account.id,
    "wallet-payment",
    status.sessionRevision ?? status.generation,
  ];
  const { data: slot } = useQuery<Checkout>({
    queryKey: key,
    queryFn: skipToken,
    gcTime: 15 * 60_000,
  });
  const payment = slot && typeof slot === "object" ? slot : undefined;
  const save = (value: Checkout) => client.setQueryData<Checkout>(key, value);
  const create = async (method: Method, amount: number) => {
    if (method.browserOnly || client.getQueryData(key)) return;
    save("creating");
    try {
      const result = await consoleRequest<CreatedOrder>(
        status,
        "POST",
        "/payment/orders",
        orderPayload(amount, method.type),
      );
      const created = toPayment(result, method);
      if (client.getQueryData(key) !== "creating") return;
      save(created ?? "uncertain");
      if (created?.order.status === "COMPLETED") void sync();
    } catch {
      // The provider may have accepted the order before the response was lost.
      if (client.getQueryData(key) === "creating") save("uncertain");
    }
  };
  const onChecked = (order: Order, previous: Order) => {
    const current = client.getQueryData<Checkout>(key);
    if (
      current &&
      typeof current === "object" &&
      current.order.id === order.id
    ) {
      // A slow lookup must never restore a QR that the order list has retired.
      if (
        current.order.status !== previous.status &&
        order.status !== "COMPLETED"
      )
        return;
      if (current.order.status === "COMPLETED") return;
      save(order.status === "PENDING" ? { ...current, order } : { order });
    }
    if (
      order.status === "COMPLETED" ||
      (processing(order.status) && !processing(previous.status))
    )
      void sync();
  };
  const lookup = useOrderCheck(status, onChecked);

  const tabs = [
    ["pay", c("充值", "Top up")],
    ["redeem", c("兑换码", "Redeem")],
    ["orders", c("充值订单", "Orders")],
  ] as const;
  return (
    <div className="cr-stack min-w-0">
      <div className="cr-row flex-wrap justify-between">
        <div
          className="cr-tabs flex-wrap"
          role="group"
          aria-label={c("钱包", "Wallet")}
        >
          {tabs.map(([value, label]) => (
            <button
              key={value}
              type="button"
              aria-pressed={tab === value}
              onClick={() => select(value)}
            >
              {label}
            </button>
          ))}
        </div>
        <span className="cr-muted min-w-0 break-all">
          {status.account.email}
        </span>
      </div>
      {refreshFailed && (
        <div className="cr-row cr-error flex-wrap" role="alert">
          {c(
            "账户信息刷新失败，请重新刷新余额。",
            "Could not refresh your account. Refresh the balance again.",
          )}
          <Button size="sm" variant="outline" onClick={sync}>
            {c("刷新余额", "Refresh balance")}
          </Button>
        </div>
      )}
      {payment ? (
        <WalletPayment
          key={payment.order.id}
          payment={payment}
          lookup={lookup}
          visible={tab === "pay"}
          onOrders={() => select("orders")}
          onClose={() => save(null)}
        />
      ) : (
        <WalletCheckout
          status={status}
          visible={tab === "pay"}
          submitting={slot === "creating"}
          uncertain={slot === "uncertain"}
          onSubmit={create}
          onReturn={sync}
          onReset={() => save(null)}
          onOrders={() => select("orders")}
        />
      )}
      {tab === "orders" && (
        <WalletOrders
          status={status}
          lookup={lookup}
          active={payment?.order}
          onChecked={onChecked}
          onResume={() => select("pay")}
        />
      )}
      <WalletRedeem status={status} visible={tab === "redeem"} refresh={sync} />
    </div>
  );
}
