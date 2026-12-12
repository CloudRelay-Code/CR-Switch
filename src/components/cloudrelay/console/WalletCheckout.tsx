import { useEffect, useId, useState } from "react";
import { ExternalLink } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  useConsoleQuery,
  useCopy,
  type ConsoleProps,
  type RelaySettings,
} from "@/lib/api/relayConsole";
import { settingsApi } from "@/lib/api/settings";
import { cn } from "@/lib/utils";
import { subscribeWindowFocus } from "@/lib/windowActivity";
import {
  checkoutUrl,
  credits,
  methodName,
  money,
  paymentMethods,
  quote,
  siteCheckout,
  type CheckoutInfo,
  type Method,
} from "./WalletModel";

const presets = [10, 30, 50, 100, 200, 500];
const selectedStyle =
  "border-action-text bg-action-soft text-action-text hover:bg-action-soft";

export function WalletExternal({
  url,
  onReturn,
}: {
  url: string;
  onReturn?: () => void;
}) {
  const c = useCopy();
  const [opening, setOpening] = useState(false);
  const [failed, setFailed] = useState(false);
  const [outside, setOutside] = useState(false);
  useEffect(() => {
    if (!outside || !onReturn) return;
    return subscribeWindowFocus(() => {
      setOutside(false);
      onReturn();
    });
  }, [outside, onReturn]);
  const target = checkoutUrl(url);
  const open = async () => {
    if (opening || !target) return;
    setOpening(true);
    setFailed(false);
    try {
      await settingsApi.openExternal(target);
      if (onReturn) setOutside(true);
    } catch {
      setFailed(true);
    } finally {
      setOpening(false);
    }
  };
  return (
    <div className="grid justify-items-start gap-1">
      <Button type="button" onClick={open} disabled={!target || opening}>
        <ExternalLink size={14} aria-hidden />
        {c("在浏览器中支付", "Pay in browser")}
      </Button>
      {target && (
        <span className="cr-muted break-all">{new URL(target).hostname}</span>
      )}
      {failed && (
        <p role="alert" className="cr-error">
          {c(
            "浏览器打开失败，请重试。",
            "Could not open the browser. Try again.",
          )}
        </p>
      )}
    </div>
  );
}

function limits(method: Method, c: ReturnType<typeof useCopy>) {
  const { min, max, remaining, daily, currency } = method;
  const fmt = (n: number) => money(n, currency);
  const range =
    min && max
      ? `${fmt(min)} – ${fmt(max)}`
      : min
        ? `≥ ${fmt(min)}`
        : max
          ? `≤ ${fmt(max)}`
          : "";
  const day =
    remaining != null
      ? c(`今日剩余 ${fmt(remaining)}`, `${fmt(remaining)} left today`)
      : daily
        ? c(`每日上限 ${fmt(daily)}`, `Daily limit ${fmt(daily)}`)
        : "";
  return (
    [range && c(`单笔 ${range}`, `Per order ${range}`), day]
      .filter(Boolean)
      .join(" · ") || currency
  );
}

interface Props {
  status: ConsoleProps["status"];
  visible: boolean;
  submitting: boolean;
  uncertain: boolean;
  onReset: () => void;
  onSubmit: (method: Method, amount: number) => void;
  onOrders: () => void;
  onReturn: () => void;
}

export function WalletCheckout({
  status,
  visible,
  submitting,
  uncertain,
  onReset,
  onSubmit,
  onOrders,
  onReturn,
}: Props) {
  const c = useCopy();
  const id = useId();
  const [selected, setSelected] = useState("");
  const [input, setInput] = useState<string>();
  const settings = useConsoleQuery<RelaySettings>(
    status,
    "/settings/public",
    undefined,
    visible,
  );
  const disabled =
    settings.data?.payment_enabled === false ||
    settings.data?.payment_balance_disabled;
  const checkout = useConsoleQuery<CheckoutInfo>(
    status,
    "/payment/checkout-info",
    undefined,
    visible && !!settings.data && !disabled && !settings.isError,
  );
  if (!visible) return null;
  const info = checkout.data;
  const methods = info ? paymentMethods(info) : [];
  const method = methods.find((m) => m.type === selected) ?? methods[0];
  const loading = settings.isFetching || checkout.isFetching;
  const unavailable = disabled || info?.balance_disabled || !method;
  const failed =
    settings.isError ||
    (settings.isSuccess && !settings.data) ||
    (!disabled && (checkout.isError || (checkout.isSuccess && !info?.methods)));
  const reload = () => {
    void settings.refetch();
    if (!disabled && settings.data) void checkout.refetch();
  };

  if (uncertain)
    return (
      <div className="cr-panel cr-stack">
        <p role="alert" className="cr-error">
          {c(
            "未能确认下单结果。请先核对充值订单，避免重复付款。",
            "Order not confirmed. Check your orders before trying again.",
          )}
        </p>
        <div className="cr-row">
          <Button onClick={onOrders}>{c("查看充值订单", "View orders")}</Button>
          <Button
            variant="outline"
            onClick={() => {
              onReset();
              reload();
            }}
          >
            {c("确认未下单，重新选择", "No order found, start over")}
          </Button>
        </div>
      </div>
    );

  if (failed || !settings.data || !info || unavailable) {
    const waiting = !failed && !disabled && (!settings.data || !info);
    return (
      <div className="cr-panel cr-row">
        <p
          role={failed ? "alert" : "status"}
          className={failed ? "cr-error" : "cr-muted"}
        >
          {failed
            ? c(
                "无法加载充值方式和限额。",
                "Could not load payment methods and limits.",
              )
            : waiting
              ? c("正在加载充值方式…", "Loading payment methods…")
              : c("暂未开放余额充值。", "Balance top-ups are unavailable.")}
        </p>
        {!waiting && (
          <Button variant="outline" disabled={loading} onClick={reload}>
            {c("重新加载", "Reload")}
          </Button>
        )}
      </div>
    );
  }

  const fits = (m: Method, amount: string) => quote(info, m, amount)?.fits;
  const defaultAmount = [30, ...presets].find((n) => fits(method, String(n)));
  const raw = input ?? String(defaultAmount ?? "");
  const price = quote(info, method, raw);
  const fmt = (value: number) => money(value, method.currency);
  const matching = (amount: string) =>
    methods.find(
      (m) =>
        !m.browserOnly && m.currency === method.currency && fits(m, amount),
    );
  const changeAmount = (amount: string) => {
    setInput(amount);
    if (!fits(method, amount)) {
      const alternative = matching(amount);
      if (alternative) setSelected(alternative.type);
    }
  };
  const invalid = !!raw && !price?.fits;
  const submit = () => {
    if (!submitting && !loading && price?.fits && !method.browserOnly)
      onSubmit(method, price.amount);
  };

  return (
    <section className="cr-panel cr-stack">
      <div className="cr-row justify-between">
        <h3 className="font-semibold">{c("支付方式", "Payment method")}</h3>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          onClick={reload}
          disabled={submitting || loading}
        >
          {c("刷新限额", "Refresh limits")}
        </Button>
      </div>
      <div
        className="flex flex-wrap gap-2"
        role="group"
        aria-label={c("支付方式", "Payment method")}
      >
        {methods.map((m) => (
          <Button
            key={m.type}
            type="button"
            variant="outline"
            aria-pressed={m === method}
            disabled={submitting}
            onClick={() => setSelected(m.type)}
            className={cn(
              "h-auto min-w-0 flex-col items-start gap-0.5 whitespace-normal break-words py-2 text-left",
              m === method && selectedStyle,
            )}
          >
            <span className="font-semibold">
              {m.name || methodName(m.type, c)}
            </span>
            <span className="text-xs font-normal tabular-nums">
              {limits(m, c)}
            </span>
          </Button>
        ))}
      </div>
      {method.browserOnly ? (
        <>
          <p className="cr-muted">
            {c(
              "请在官网选择金额并完成支付，回来后可在充值订单中查询。",
              "Choose the amount and pay on the website, then check your orders here.",
            )}
          </p>
          <WalletExternal url={siteCheckout} onReturn={onReturn} />
        </>
      ) : (
        <>
          {info.recharge_bonus_notice?.trim() && (
            <p className="whitespace-pre-line break-words text-action-text">
              {info.recharge_bonus_notice}
            </p>
          )}
          <div className="grid gap-2">
            <label className="font-semibold" htmlFor={id}>
              {c("充值金额", "Top-up amount")} ({method.currency})
            </label>
            <div className="flex flex-wrap items-center gap-2">
              {presets.map((value) => (
                <Button
                  key={value}
                  type="button"
                  variant="outline"
                  aria-pressed={price?.amount === value}
                  disabled={submitting || !matching(String(value))}
                  className={cn(
                    "min-w-14 flex-1 tabular-nums",
                    price?.amount === value && selectedStyle,
                  )}
                  onClick={() => changeAmount(String(value))}
                >
                  {value}
                </Button>
              ))}
              <Input
                id={id}
                inputMode="decimal"
                className="min-w-0 basis-32 grow tabular-nums"
                value={raw}
                disabled={submitting}
                placeholder={c("自定义金额", "Custom amount")}
                aria-invalid={invalid}
                aria-describedby={invalid ? `${id}-hint` : undefined}
                onChange={(e) => changeAmount(e.target.value)}
              />
            </div>
            {invalid && (
              <p className="cr-error" role="alert" id={`${id}-hint`}>
                {price
                  ? c(
                      "实付金额超出当前方式的限额，请调整金额或切换方式。",
                      "The total is outside this method’s limits. Change the amount or payment method.",
                    )
                  : method.digits
                    ? c(
                        `请输入正数，最多 ${method.digits} 位小数。`,
                        `Use a positive amount with up to ${method.digits} decimals.`,
                      )
                    : c("请输入正整数。", "Enter a positive whole number.")}
              </p>
            )}
          </div>
          <div className="flex flex-wrap items-end justify-between gap-3 border-t border-border pt-3">
            <div className="grid gap-1 tabular-nums" aria-live="polite">
              {price && price.discount > 0 && (
                <span className="text-success-text">
                  {c("优惠", "Discount")} −{fmt(price.discount)}
                </span>
              )}
              {price && price.fee > 0 && (
                <span className="cr-muted">
                  {c("手续费", "Fee")} ({info.recharge_fee_rate}%) +
                  {fmt(price.fee)}
                </span>
              )}
              <span>
                {c("预计到账", "Estimated credit")}{" "}
                <strong className="text-action-text">
                  {price ? credits(price.credited) : "—"}
                </strong>
                {price && price.bonus > 0 && (
                  <span className="text-success-text">
                    {" "}
                    {c("含赠送", "incl. bonus")} {credits(price.bonus)}
                  </span>
                )}
              </span>
              <span>
                {c("实付金额", "Total due")}{" "}
                <strong className="text-base">
                  {price ? fmt(price.total) : "—"}
                </strong>
              </span>
            </div>
            <Button
              size="lg"
              type="button"
              disabled={!price?.fits || submitting || loading}
              onClick={submit}
            >
              {submitting
                ? c("正在创建订单…", "Creating order…")
                : c("创建充值订单", "Create order")}
            </Button>
          </div>
        </>
      )}
      {info.help_text?.trim() && (
        <details className="cr-muted">
          <summary className="cursor-pointer">
            {c("充值说明", "Payment help")}
          </summary>
          <p className="mt-2 whitespace-pre-line break-words">
            {info.help_text}
          </p>
        </details>
      )}
    </section>
  );
}
