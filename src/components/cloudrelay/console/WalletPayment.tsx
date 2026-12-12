import { useEffect, useRef, useState } from "react";
import { QRCodeSVG } from "qrcode.react";
import { Button } from "@/components/ui/button";
import {
  consoleRequest,
  useCopy,
  type ConsoleProps,
} from "@/lib/api/relayConsole";
import { subscribeWindowFocus } from "@/lib/windowActivity";
import { WalletExternal } from "./WalletCheckout";
import {
  checkable,
  credits,
  methodName,
  money,
  processing,
  statusName,
  type Order,
  type Payment,
} from "./WalletModel";

export function useOrderCheck(
  status: ConsoleProps["status"],
  onChecked: (order: Order, previous: Order) => void,
) {
  const busy = useRef(false);
  const mounted = useRef(false);
  const [checking, setChecking] = useState<number>();
  const [failed, setFailed] = useState<number>();
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const check = async (order: Order, verify = true) => {
    if (busy.current) return;
    busy.current = true;
    setChecking(order.id);
    try {
      const trade = order.out_trade_no?.trim();
      const result =
        verify &&
        trade &&
        (order.status === "PENDING" || order.status === "EXPIRED")
          ? await consoleRequest<Order>(
              status,
              "POST",
              "/payment/orders/verify",
              { out_trade_no: trade },
            )
          : await consoleRequest<Order>(
              status,
              "GET",
              `/payment/orders/${order.id}`,
            );
      if (!mounted.current) return;
      if (
        result.id !== order.id ||
        !result.status ||
        (trade && result.out_trade_no && trade !== result.out_trade_no)
      ) {
        throw new Error("Unexpected order");
      }
      const updated = { ...order, ...result };
      setFailed(undefined);
      onChecked(updated, order);
      return updated;
    } catch {
      if (mounted.current) setFailed(order.id);
    } finally {
      busy.current = false;
      if (mounted.current) setChecking(undefined);
    }
  };
  return { check, checking, failed };
}

export type OrderCheck = ReturnType<typeof useOrderCheck>;

interface Props {
  payment: Payment;
  lookup: OrderCheck;
  visible: boolean;
  onOrders: () => void;
  onClose: () => void;
}

export function WalletPayment({
  payment,
  lookup,
  visible,
  onOrders,
  onClose,
}: Props) {
  const c = useCopy();
  const { order, qr, url } = payment;
  const [now, setNow] = useState(Date.now);
  const [confirm, setConfirm] = useState(false);
  const [checked, setChecked] = useState(false);
  const expires = Date.parse(order.expires_at);
  const pending = order.status === "PENDING";
  const expired =
    pending && Number.isFinite(expires) && expires <= Math.max(now, Date.now());
  const state = expired ? "EXPIRED" : order.status;
  const remaining = Math.ceil((expires - Math.max(now, Date.now())) / 1000);
  const active = state === "PENDING" || processing(state);
  const attempts = useRef(0);
  const lastVerify = useRef(Date.now());
  const poll = useRef<() => void>();
  poll.current = () => {
    if (
      lookup.checking ||
      document.hidden ||
      (pending && Date.now() >= expires)
    )
      return;
    const verify =
      pending &&
      !!order.out_trade_no &&
      /^(alipay|wxpay)(_direct)?$/.test(order.payment_type) &&
      attempts.current < 6 &&
      Date.now() - lastVerify.current >= 15000;
    if (verify) {
      attempts.current++;
      lastVerify.current = Date.now();
    }
    void lookup.check(order, verify);
  };

  useEffect(() => {
    if (!visible || !pending || !Number.isFinite(expires) || expired) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [pending, expires, expired, visible]);
  useEffect(() => {
    if (!active || !visible) return;
    const timer = window.setInterval(() => poll.current?.(), 3000);
    const unsubscribe = subscribeWindowFocus(() => {
      setNow(Date.now());
      poll.current?.();
    });
    return () => {
      window.clearInterval(timer);
      unsubscribe();
    };
  }, [active, visible]);
  if (!visible) return null;

  const manualCheck = async () => {
    lastVerify.current = Date.now();
    const result = await lookup.check(order);
    setChecked(result?.status === "PENDING");
  };
  const name = methodName(order.payment_type, c);
  const showPay = state === "PENDING";
  return (
    <section className="cr-panel cr-stack min-w-0">
      <div className="flex flex-wrap items-center gap-5">
        {showPay && qr && (
          <QRCodeSVG
            value={qr}
            size={196}
            level="M"
            marginSize={4}
            className="h-auto max-w-full"
            role="img"
            aria-label={c("付款二维码", "Payment QR code")}
          />
        )}
        <div className="grid min-w-0 flex-1 basis-56 justify-items-start gap-2">
          <h3
            className={
              state === "COMPLETED"
                ? "font-semibold text-success-text"
                : "font-semibold"
            }
            role="status"
          >
            {showPay && qr
              ? c(`请用${name}扫码支付`, `Scan with ${name}`)
              : statusName(state, c)}
          </h3>
          <div className="flex flex-wrap items-baseline gap-x-3 tabular-nums">
            <strong className="text-lg">
              {money(order.pay_amount, order.currency)}
            </strong>
            <span>
              {name} · {c("充值额度", "Credits")} {credits(order.amount)}
            </span>
          </div>
          <p className="cr-muted select-text break-all">
            {c("订单号", "Order")} {order.out_trade_no || `#${order.id}`}
          </p>
          {showPay && url && <WalletExternal url={url} />}
          {showPay && !qr && !url && (
            <p className="cr-error" role="alert">
              {c(
                "订单已创建，但未收到可安全使用的支付信息。请先核对订单，勿重复付款。",
                "Order created without a usable payment link. Check the order before paying again.",
              )}
            </p>
          )}
          {showPay && Number.isFinite(remaining) && (
            <p className="cr-muted tabular-nums">
              {c("支付剩余时间", "Time left")} {Math.floor(remaining / 60)}:
              {String(remaining % 60).padStart(2, "0")}
            </p>
          )}
          {processing(state) && (
            <p className="cr-muted">
              {c(
                "正在确认到账，请勿再次支付。",
                "Checking your balance. Do not pay again.",
              )}
            </p>
          )}
          {(state === "EXPIRED" || state === "FAILED") && (
            <p className="cr-error">
              {c(
                "如已扣款，请先核对充值订单，勿重复付款。",
                "If you were charged, check the order before paying again.",
              )}
            </p>
          )}
          {lookup.failed === order.id ? (
            <p role="alert" className="cr-error">
              {c(
                "暂时查不到支付结果，请稍后再查。",
                "Could not check payment. Try again shortly.",
              )}
            </p>
          ) : (
            checked &&
            showPay && (
              <p role="status" className="cr-muted">
                {c(
                  "暂未确认付款，正在继续查询。",
                  "Payment not yet confirmed. Still checking.",
                )}
              </p>
            )
          )}
        </div>
      </div>
      <div className="cr-row flex-wrap">
        {checkable(state) && (
          <Button onClick={manualCheck} disabled={!!lookup.checking}>
            {lookup.checking === order.id
              ? c("查询中…", "Checking…")
              : c("查询到账", "Check payment")}
          </Button>
        )}
        <Button variant="outline" onClick={onOrders}>
          {c("查看充值订单", "View orders")}
        </Button>
        {!processing(state) && (
          <Button
            variant={active ? "ghost" : "outline"}
            disabled={!!lookup.checking}
            onClick={() => (active ? setConfirm(true) : onClose())}
          >
            {active
              ? c("更换金额或方式", "Change amount or method")
              : c("继续充值", "New top-up")}
          </Button>
        )}
      </div>
      {confirm && showPay && (
        <div className="cr-row flex-wrap" role="alert">
          <span className="text-warning-text">
            {c(
              "原订单仍有效，请勿支付两次。",
              "This order is still valid. Do not pay twice.",
            )}
          </span>
          <Button size="sm" variant="outline" onClick={() => setConfirm(false)}>
            {c("保留订单", "Keep this order")}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={!!lookup.checking}
            onClick={onClose}
          >
            {c("尚未付款，重新选择", "Unpaid, start over")}
          </Button>
        </div>
      )}
    </section>
  );
}
