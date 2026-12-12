import type { useCopy } from "@/lib/api/relayConsole";

type Copy = ReturnType<typeof useCopy>;

interface MethodLimit {
  display_name?: string;
  currency?: string;
  available?: boolean;
  single_min?: number;
  single_max?: number;
  daily_limit?: number;
  daily_used?: number;
  daily_remaining?: number;
}

export interface CheckoutInfo {
  methods: Record<string, MethodLimit>;
  global_min?: number;
  global_max?: number;
  balance_disabled?: boolean;
  balance_recharge_multiplier?: number;
  recharge_fee_rate?: number;
  recharge_bonus_tiers?: { min_amount: number; bonus_percent: number }[] | null;
  recharge_bonus_mode?: string;
  recharge_bonus_notice?: string;
  help_text?: string;
}

export interface Order {
  id: number;
  out_trade_no?: string;
  status: string;
  amount: number;
  pay_amount: number;
  payment_type: string;
  currency?: string;
  expires_at: string;
  created_at?: string;
}

export interface CreatedOrder
  extends Omit<Order, "id" | "status" | "payment_type"> {
  order_id: number;
  status?: string;
  payment_type?: string;
  payment_mode?: string;
  result_type?: string;
  qr_code?: string;
  pay_url?: string;
}

export interface Payment {
  order: Order;
  qr?: string;
  url?: string;
}

export interface Redemption {
  id: number;
  code?: string;
  type: string;
  value: number;
  notes?: string;
  used_at?: string | null;
  created_at?: string;
  validity_days?: number;
  group?: { name: string };
}

export const siteCheckout = "https://vpsairobot.com/purchase/checkout";

function currencyCode(value?: string) {
  const code = value?.trim().toUpperCase() ?? "";
  return /^[A-Z]{3}$/.test(code) ? code : "CNY";
}

// Match the gateway's charge precision, including its zero-decimal exceptions.
function digits(currency: string) {
  if (
    /^(BIF|CLP|DJF|GNF|JPY|KMF|KRW|MGA|PYG|RWF|VND|VUV|XAF|XOF|XPF|ISK|UGX)$/.test(
      currency,
    )
  )
    return 0;
  return /^(BHD|IQD|JOD|KWD|LYD|OMR|TND)$/.test(currency) ? 3 : 2;
}

export function money(amount: number, currency?: string) {
  if (!Number.isFinite(amount)) return "—";
  const code = currencyCode(currency);
  return `${code === "CNY" ? "¥" : `${code} `}${amount.toFixed(digits(code))}`;
}

export function credits(amount: number) {
  return Number.isFinite(amount)
    ? `${amount.toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 4 })}✦`
    : "—";
}

function canonical(type: string) {
  return type.trim().replace(/^(alipay|wxpay)_direct$/, "$1");
}

export function methodName(type: string, c: Copy) {
  switch (canonical(type)) {
    case "alipay":
      return c("支付宝", "Alipay");
    case "wxpay":
      return c("微信支付", "WeChat Pay");
    case "stripe":
      return "Stripe";
    case "airwallex":
      return "Airwallex";
    default:
      return type;
  }
}

export function paymentMethods(info: CheckoutInfo) {
  const visible = new Map<string, MethodLimit>();
  for (const [key, limit] of Object.entries(info.methods ?? {})) {
    const type = canonical(key);
    if (type && (type === key || !visible.has(type))) visible.set(type, limit);
  }
  const priority = ["alipay", "wxpay", "stripe", "airwallex"];
  const rank = (type: string) =>
    priority.includes(type) ? priority.indexOf(type) : priority.length;
  return [...visible]
    .filter(([, limit]) => limit && limit.available !== false)
    .sort(([a], [b]) => rank(a) - rank(b))
    .map(([type, limit]) => {
      const currency = currencyCode(limit.currency);
      const daily = limit.daily_limit ?? 0;
      const remaining =
        limit.daily_remaining ??
        (daily > 0 && limit.daily_used != null
          ? Math.max(
              0,
              Number((daily - limit.daily_used).toFixed(digits(currency))),
            )
          : undefined);
      return {
        type,
        currency,
        digits: digits(currency),
        name: limit.display_name?.trim(),
        min: limit.single_min ?? info.global_min ?? 0,
        max: limit.single_max ?? info.global_max ?? 0,
        daily,
        remaining: limit.daily_limit === 0 ? undefined : remaining,
        // These SDKs require a payment snapshot created in the same browser.
        browserOnly: type === "stripe" || type === "airwallex",
      };
    });
}

export type Method = ReturnType<typeof paymentMethods>[number];

// Work in payment minor units. Drop binary floating point noise before rounding
// so an exact fee of e.g. 7 cents does not round up to 8.
const round = (n: number) => Math.round(Number(n.toPrecision(15)));

export function quote(info: CheckoutInfo, method: Method, input: string) {
  const raw = input.trim();
  const amount = Number(raw);
  const unit = 10 ** method.digits;
  if (
    !/^\d+(\.\d+)?$/.test(raw) ||
    (raw.split(".")[1]?.length ?? 0) > method.digits ||
    !(amount > 0) ||
    !Number.isSafeInteger(round(amount * unit))
  )
    return null;

  const original = round(amount * unit);
  const rate = info.balance_recharge_multiplier ?? 1;
  const base = round(amount * (rate > 0 ? rate : 1) * 10000) / 10000;
  let threshold = -1;
  let percent = 0;
  for (const tier of info.recharge_bonus_tiers ?? []) {
    if (
      tier.min_amount >= 0 &&
      tier.min_amount <= amount &&
      tier.min_amount > threshold
    ) {
      threshold = tier.min_amount;
      percent = Math.max(0, tier.bonus_percent);
    }
  }
  let subtotal = original;
  let bonus = 0;
  if (info.recharge_bonus_mode === "discount") {
    const discounted = round((original * (100 - percent)) / 100);
    if (discounted > 0 && discounted < original) subtotal = discounted;
  } else {
    bonus = round(base * percent) / 100;
  }
  const fee = Math.ceil(
    Number(
      ((subtotal * Math.max(0, info.recharge_fee_rate ?? 0)) / 100).toPrecision(
        15,
      ),
    ),
  );
  const total = (subtotal + fee) / unit;
  const credited = bonus > 0 ? round((base + bonus) * 100) / 100 : base;
  if (
    credited <= 0 ||
    !Number.isFinite(credited) ||
    !Number.isSafeInteger(subtotal + fee)
  )
    return null;
  // The load balancer compares channel limits against pay_amount, including fees.
  const fits =
    total >= method.min &&
    (!method.max || total <= method.max) &&
    (!method.daily || total <= method.daily) &&
    (method.remaining == null || total <= method.remaining);
  return {
    amount,
    total,
    credited,
    bonus,
    discount: (original - subtotal) / unit,
    fee: fee / unit,
    fits,
  };
}

export function orderPayload(amount: number, payment_type: string) {
  return {
    amount,
    payment_type,
    order_type: "balance",
    payment_source: "hosted_redirect",
    is_mobile: false,
    return_url: "https://vpsairobot.com/payment/result",
  };
}

// Only a user-confirmed HTTPS URL goes to the OS. QR payloads never go to the opener.
export function checkoutUrl(raw?: string) {
  if (
    !raw ||
    !/^https:\/\//i.test(raw) ||
    /[\s\\\u0000-\u001f\u007f]/.test(raw)
  )
    return;
  try {
    const url = new URL(raw);
    if (
      url.username ||
      url.password ||
      url.port ||
      !/\.[a-z][a-z0-9-]+$/i.test(url.hostname) ||
      /\.(localhost|local|internal)$/i.test(url.hostname)
    )
      return;
    return url.href;
  } catch {
    return;
  }
}

export function toPayment(
  result: CreatedOrder,
  method: Method,
): Payment | null {
  if (
    !Number.isSafeInteger(result.order_id) ||
    result.order_id <= 0 ||
    !Number.isFinite(result.pay_amount) ||
    result.pay_amount <= 0 ||
    !Number.isFinite(result.amount) ||
    result.amount <= 0
  )
    return null;
  const order: Order = {
    id: result.order_id,
    out_trade_no: result.out_trade_no,
    status: result.status || "PENDING",
    amount: result.amount,
    pay_amount: result.pay_amount,
    expires_at: result.expires_at,
    currency: result.currency || method.currency,
    payment_type: result.payment_type || method.type,
  };
  if (result.result_type && result.result_type !== "order_created")
    return { order };
  const url = checkoutUrl(result.pay_url);
  const qr = result.qr_code?.trim();
  const redirect = /^(redirect|popup)$/i.test(
    result.payment_mode?.trim() ?? "",
  );
  if (
    (!url || !redirect) &&
    qr &&
    !/^(javascript|file|data|vbscript):/i.test(qr) &&
    new TextEncoder().encode(qr).length <= 2300
  )
    return { order, qr };
  return { order, url };
}

export const processing = (s: string) => s === "PAID" || s === "RECHARGING";
export const checkable = (s: string) =>
  s === "PENDING" || s === "EXPIRED" || processing(s);

export function statusName(status: string, c: Copy) {
  switch (status) {
    case "PENDING":
      return c("待支付", "Awaiting payment");
    case "PAID":
      return c("已支付，待入账", "Paid, awaiting credit");
    case "RECHARGING":
      return c("正在入账", "Crediting balance");
    case "COMPLETED":
      return c("已到账", "Credited");
    case "CANCELLED":
      return c("已取消", "Cancelled");
    case "EXPIRED":
      return c("已过期", "Expired");
    case "FAILED":
      return c("订单失败", "Order failed");
    case "REFUND_REQUESTED":
      return c("已申请退款", "Refund requested");
    case "REFUND_PENDING":
      return c("等待退款", "Refund pending");
    case "REFUNDING":
      return c("退款中", "Refunding");
    case "PARTIALLY_REFUNDED":
      return c("部分退款", "Partially refunded");
    case "REFUNDED":
      return c("已退款", "Refunded");
    case "REFUND_FAILED":
      return c("退款失败", "Refund failed");
    default:
      return status || c("状态未知", "Unknown");
  }
}
