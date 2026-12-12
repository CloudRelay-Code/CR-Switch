import { describe, expect, it } from "vitest";
import {
  checkoutUrl,
  paymentMethods,
  quote,
  toPayment,
  type CheckoutInfo,
  type CreatedOrder,
} from "@/components/cloudrelay/console/WalletModel";

const config: CheckoutInfo = {
  methods: { alipay: { currency: "CNY", single_min: 10, single_max: 100 } },
  balance_recharge_multiplier: 0.15,
  recharge_bonus_tiers: [
    { min_amount: 100, bonus_percent: 10 },
    { min_amount: 50, bonus_percent: 5 },
  ],
};
const [alipay] = paymentMethods(config);

describe("Wallet pricing", () => {
  it("allows omitted available, prefers canonical limits and keeps named custom methods", () => {
    const options = paymentMethods({
      methods: {
        wxpay_direct: { single_min: 20 },
        alipay: { single_min: 5 },
        alipay_direct: { single_min: 80 },
        custom: { display_name: "Local Pay" },
        stripe: { available: false },
      },
    });
    expect(options.map((m) => m.type)).toEqual(["alipay", "wxpay", "custom"]);
    expect(options[0].min).toBe(5);
    expect(options[1].min).toBe(20);
    expect(options[2].name).toBe("Local Pay");
  });

  it("separates original amount, tier bonus and discount, and checks the final charge", () => {
    expect(quote(config, alipay, "100")).toMatchObject({
      total: 100,
      credited: 16.5,
      bonus: 1.5,
      fits: true,
    });
    expect(quote(config, alipay, "50")).toMatchObject({
      bonus: 0.38,
      credited: 7.88,
    });
    expect(
      quote({ ...config, recharge_fee_rate: 0.01 }, alipay, "100")?.fits,
    ).toBe(false);
    const discount = {
      ...config,
      recharge_bonus_mode: "discount",
      recharge_fee_rate: 1.25,
    };
    expect(quote(discount, alipay, "105")).toMatchObject({
      amount: 105,
      total: 95.69,
      credited: 15.75,
      discount: 10.5,
      fee: 1.19,
      fits: true,
    });
  });

  it("handles currency precision and limits without inventing a daily balance", () => {
    const [jpy, kwd, unlimited] = paymentMethods({
      methods: {
        a: { currency: "JPY", daily_limit: 50, daily_remaining: 0 },
        b: { currency: "KWD", daily_limit: 10, daily_used: 8 },
        c: { single_max: 0, daily_limit: 0, daily_remaining: 0 },
      },
    });
    expect(quote(config, jpy, "1.2")).toBeNull();
    expect(quote(config, jpy, "10")?.fits).toBe(false);
    expect(quote(config, kwd, "2.001")?.fits).toBe(false);
    expect(quote(config, kwd, "1.234")?.fits).toBe(true);
    expect(quote(config, unlimited, "10000")?.fits).toBe(true);
    for (const input of [
      "",
      "1e2",
      "NaN",
      "-1",
      "0",
      "10.001",
      "1.2.3",
      "Infinity",
    ]) {
      expect(quote(config, alipay, input)).toBeNull();
    }
  });
});

describe("Wallet payment launch", () => {
  const response: CreatedOrder = {
    order_id: 12,
    amount: 3,
    pay_amount: 20,
    expires_at: "2030-01-01T00:00:00Z",
    qr_code: "weixin://wxpay/bizpayurl?pr=fixture",
    pay_url: "https://pay.example/checkout",
  };
  it("prefers local QR generation unless the provider mandates redirect", () => {
    const native = toPayment(response, alipay);
    expect(native?.qr).toBe(response.qr_code);
    expect(native?.url).toBeUndefined();
    const popup = toPayment({ ...response, payment_mode: "popup" }, alipay);
    expect(popup?.url).toBe(response.pay_url);
    expect(popup?.qr).toBeUndefined();
    expect(
      toPayment(
        { ...response, order_id: 0, result_type: "oauth_required" },
        alipay,
      ),
    ).toBeNull();
  });
  it("never sends custom schemes, local destinations or embedded credentials to the OS", () => {
    for (const url of [
      "//pay.example",
      "http://pay.example",
      "javascript:alert(1)",
      "file:///tmp/order",
      "https://user:password@example.com",
      "https://localhost/pay",
      "https://127.0.0.1/pay",
      "https://[::1]/pay",
      "https://pay.example/\ncheckout",
      "weixin://wxpay/fixture",
    ]) {
      expect(checkoutUrl(url)).toBeUndefined();
    }
  });
});
