import { fireEvent, screen, waitFor } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { describe, expect, it, vi } from "vitest";
import { Wallet } from "@/components/cloudrelay/console/Wallet";
import type { ConsoleProps } from "@/lib/api/relayConsole";
import { server } from "../msw/server";
import { renderWithQueryClient } from "../utils/testQueryClient";

const status: ConsoleProps["status"] = {
  phase: "signedIn",
  account: { id: "8", email: "wallet@example.com" },
  generation: 7,
  keys: [],
  passwordAvailable: true,
  browserAvailable: true,
  noticePending: false,
  syncing: false,
  persistent: true,
};
const checkout = {
  methods: {
    alipay_direct: { single_min: 10, single_max: 40, currency: "CNY" },
    wxpay: { single_min: 50, single_max: 90, currency: "CNY" },
  },
  balance_recharge_multiplier: 0.2,
};
const order = {
  id: 21,
  status: "PENDING",
  amount: 6,
  pay_amount: 30,
  currency: "CNY",
  payment_type: "alipay",
  out_trade_no: "fixture-order",
  expires_at: "2099-01-01T00:00:00Z",
};
const created = {
  ...order,
  order_id: order.id,
  qr_code: "https://pay.example/scan",
};
const page = (items: object[] = []) => ({
  items,
  total: items.length,
  pages: 1,
});
const button = (name: string | RegExp) => screen.getByRole("button", { name });
const click = (name: string) => fireEvent.click(button(name));

function fixture(
  initialAction = "pay",
  overrides: Record<string, unknown> = {},
) {
  const replies: Record<string, unknown> = {
    "/settings/public": { payment_enabled: true },
    "/payment/checkout-info": checkout,
    "/payment/orders": created,
    "/payment/orders/my": page([order]),
    "/payment/orders/21": order,
    "/payment/orders/verify": { ...order, status: "COMPLETED" },
    "/redeem/history": page(),
    ...overrides,
  };
  const request = vi.fn();
  const open = vi.fn();
  server.use(
    http.post(
      "http://tauri.local/cloudrelay_public_request",
      () => new HttpResponse(JSON.stringify(replies["/settings/public"])),
    ),
    http.post(
      "http://tauri.local/cloudrelay_console_request",
      async ({ request: req }) => {
        const { path, method, data } = (await req.json()) as {
          path: string;
          method: string;
          data: object;
        };
        request(method, path, data);
        const reply = replies[path];
        if (reply == null) return HttpResponse.json({}, { status: 503 });
        return new HttpResponse(
          JSON.stringify(
            typeof reply === "function" ? await reply(data) : reply,
          ),
        );
      },
    ),
    http.post("http://tauri.local/open_external", async ({ request: req }) => {
      open(await req.json());
      return HttpResponse.json(true);
    }),
  );
  const props = {
    status,
    initialAction,
    navigate: vi.fn(),
    refresh: vi.fn<() => Promise<void>>().mockResolvedValue(undefined),
  };
  const view = renderWithQueryClient(<Wallet {...props} />);
  return { props, view, replies, request, open };
}

const findCreate = () => screen.findByRole("button", { name: "创建充值订单" });
const findQr = () => screen.findByRole("img", { name: "付款二维码" });

describe("CloudRelay Wallet", () => {
  it("keeps a single payment across key sync and drops it in a different login", async () => {
    const { props, view, request } = fixture();
    view.rerender(
      <Wallet {...props} status={{ ...props.status, sessionRevision: 2 }} />,
    );
    fireEvent.click(await findCreate());
    await findQr();
    view.rerender(
      <Wallet
        {...props}
        status={{ ...props.status, generation: 8, sessionRevision: 2 }}
      />,
    );
    await findQr();
    expect(
      request.mock.calls.filter(([, path]) => path === "/payment/orders"),
    ).toHaveLength(1);
    view.rerender(
      <Wallet
        {...props}
        status={{ ...props.status, generation: 9, sessionRevision: 3 }}
      />,
    );
    await findCreate();
    expect(screen.queryByRole("img", { name: "付款二维码" })).toBeNull();
  });

  it("checks current limits and honors both the public and checkout switches", async () => {
    const { replies, request } = fixture("pay", {
      "/settings/public": { payment_balance_disabled: true },
    });
    await screen.findByText("暂未开放余额充值。");
    expect(request).not.toHaveBeenCalled();
    replies["/settings/public"] = { payment_enabled: true };
    replies["/payment/checkout-info"] = { ...checkout, balance_disabled: true };
    click("重新加载");
    await waitFor(() =>
      expect(request).toHaveBeenCalledWith("GET", "/payment/checkout-info", {}),
    );
    await screen.findByText("暂未开放余额充值。");
    replies["/payment/checkout-info"] = checkout;
    click("重新加载");
    const submit = await findCreate();
    const amount = screen.getByLabelText(/^充值金额/);
    fireEvent.change(amount, { target: { value: "46" } });
    expect(submit).toBeDisabled();
    fireEvent.change(amount, { target: { value: "51.50" } });
    expect(button(/^微信支付/)).toHaveAttribute("aria-pressed", "true");
    expect(submit).toBeEnabled();
    replies["/payment/checkout-info"] = null;
    click("刷新限额");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "无法加载充值方式",
    );
    expect(screen.queryByRole("button", { name: "创建充值订单" })).toBeNull();
  });

  it("submits the original amount once, resumes the same QR and only reports confirmed credit", async () => {
    const { request, view, props, open, replies } = fixture("pay", {
      "/payment/orders/verify": { ...order, status: "PAID" },
    });
    const submit = await findCreate();
    fireEvent.click(submit);
    fireEvent.click(submit);
    await findQr();
    expect(request).toHaveBeenCalledWith("POST", "/payment/orders", {
      amount: 30,
      payment_type: "alipay",
      order_type: "balance",
      payment_source: "hosted_redirect",
      is_mobile: false,
      return_url: "https://vpsairobot.com/payment/result",
    });
    view.rerender(<div />);
    view.rerender(<Wallet {...props} />);
    await findQr();
    expect(
      request.mock.calls.filter(([, path]) => path === "/payment/orders"),
    ).toHaveLength(1);
    expect(open).not.toHaveBeenCalled();
    click("查询到账");
    await screen.findByText("已支付，待入账");
    expect(request).toHaveBeenCalledWith("POST", "/payment/orders/verify", {
      out_trade_no: order.out_trade_no,
    });
    expect(screen.queryByRole("img", { name: "付款二维码" })).toBeNull();
    expect(screen.queryByText("已到账")).toBeNull();
    replies["/payment/orders/21"] = { ...order, status: "COMPLETED" };
    props.refresh.mockClear();
    fireEvent.focus(window);
    await screen.findByText("已到账");
    expect(request).toHaveBeenCalledWith("GET", "/payment/orders/21", {});
    expect(props.refresh).toHaveBeenCalledTimes(1);
  });

  it("retires the QR when the orders page sees completion first", async () => {
    const { props } = fixture("pay", {
      "/payment/orders/my": page([{ ...order, status: "COMPLETED" }]),
    });
    fireEvent.click(await findCreate());
    await findQr();
    click("查看充值订单");
    await waitFor(() => expect(props.refresh).toHaveBeenCalledTimes(1));
    click("充值");
    await screen.findByText("已到账");
    expect(screen.queryByRole("img", { name: "付款二维码" })).toBeNull();
  });

  it("keeps the order after a failed check and isolates account changes", async () => {
    const { view, props } = fixture("pay", { "/payment/orders/verify": null });
    fireEvent.click(await findCreate());
    await findQr();
    click("查询到账");
    expect(await screen.findByRole("alert")).toHaveTextContent("暂时查不到");
    await findQr();
    view.rerender(
      <Wallet
        {...props}
        status={{
          ...status,
          account: { id: "10", email: "other@example.com" },
        }}
      />,
    );
    await findCreate();
    expect(screen.queryByText(/fixture-order/)).toBeNull();
    expect(props.refresh).not.toHaveBeenCalled();
  });

  it("requires a user click to open a validated redirect and hides expired QR codes", async () => {
    const pay_url = "https://pay.example/checkout";
    const { open, replies } = fixture("pay", {
      "/payment/orders": { ...created, payment_mode: "redirect", pay_url },
    });
    fireEvent.click(await findCreate());
    await screen.findByText("pay.example");
    expect(open).not.toHaveBeenCalled();
    click("在浏览器中支付");
    await waitFor(() => expect(open).toHaveBeenCalledWith({ url: pay_url }));
    replies["/payment/orders/verify"] = { ...order, status: "EXPIRED" };
    click("查询到账");
    await screen.findByText("已过期");
    expect(screen.queryByText("在浏览器中支付")).toBeNull();
    expect(screen.queryByRole("img", { name: "付款二维码" })).toBeNull();
  });

  it("opens the site before placing browser-only orders and does not forward a payment secret", async () => {
    const { request, open } = fixture("pay", {
      "/payment/checkout-info": { methods: { stripe: { currency: "USD" } } },
    });
    fireEvent.click(
      await screen.findByRole("button", { name: "在浏览器中支付" }),
    );
    await waitFor(() =>
      expect(open).toHaveBeenCalledWith({
        url: "https://vpsairobot.com/purchase/checkout",
      }),
    );
    expect(request.mock.calls.some(([method]) => method === "POST")).toBe(
      false,
    );
  });

  it("does not automatically resubmit a timed-out create, even across wallet navigation", async () => {
    const { request } = fixture("pay", { "/payment/orders": null });
    fireEvent.click(await findCreate());
    await screen.findByText(/未能确认下单结果/);
    click("查看充值订单");
    await screen.findByText(order.out_trade_no);
    expect(request).toHaveBeenCalledWith("GET", "/payment/orders/my", {
      order_type: "balance",
      page: 1,
      page_size: 20,
    });
    click("充值");
    expect(screen.queryByText("创建充值订单")).toBeNull();
    expect(
      request.mock.calls.filter(([method]) => method === "POST"),
    ).toHaveLength(1);
  });

  it("verifies a previous order without creating a new one and refreshes the list", async () => {
    const { props, replies, request } = fixture("orders");
    await screen.findByText(order.out_trade_no);
    replies["/payment/orders/my"] = page([{ ...order, status: "COMPLETED" }]);
    click("查询到账");
    await screen.findByText("已到账");
    expect(props.refresh).toHaveBeenCalledTimes(1);
    expect(request.mock.calls.filter(([method]) => method === "POST")).toEqual([
      ["POST", "/payment/orders/verify", { out_trade_no: order.out_trade_no }],
    ]);
  });

  it("keeps the entered code on failure and lets the user retry", async () => {
    const { props, replies } = fixture("redeem");
    const input = screen.getByLabelText("兑换码");
    fireEvent.change(input, { target: { value: "TEST-CODE" } });
    click("立即兑换");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "未能确认兑换结果",
    );
    expect(input).toHaveValue("TEST-CODE");
    expect(props.refresh).not.toHaveBeenCalled();
    replies["/redeem"] = { id: 9, type: "balance", value: 5 };
    click("立即兑换");
    await screen.findByText(/兑换成功/);
    expect(props.refresh).toHaveBeenCalledTimes(1);
  });

  it("trims codes, paginates real history DTOs and never replays a successful redemption on refresh failure", async () => {
    const entry = {
      id: 3,
      type: "subscription",
      value: 0,
      validity_days: 30,
      group: { name: "Plus" },
    };
    const { props, request, replies } = fixture("redeem", {
      "/redeem": entry,
      "/redeem/history": ({ page: index }: { page: number }) => ({
        items:
          index === 1
            ? [{ id: 1, code: "PAY-21-12345", type: "balance", value: 6 }]
            : [{ id: 2, type: "admin_balance", value: -1 }],
        pages: 2,
        total: 21,
      }),
    });
    await screen.findByText("在线充值");
    expect(screen.queryByText(/PAY-21/)).toBeNull();
    click("下一页");
    await screen.findByText("管理员调整余额");
    expect(request).toHaveBeenCalledWith("GET", "/redeem/history", {
      page: 2,
      page_size: 20,
    });
    props.refresh.mockRejectedValueOnce(new Error("offline"));
    replies["/redeem/history"] = page([entry]);
    const input = screen.getByLabelText("兑换码");
    fireEvent.change(input, { target: { value: "  TEST-CODE  " } });
    click("立即兑换");
    await screen.findByText(/兑换成功/);
    await screen.findByText("Plus · 30 天");
    expect(input).toHaveValue("");
    click("刷新余额");
    await waitFor(() => expect(props.refresh).toHaveBeenCalledTimes(2));
    expect(request.mock.calls.filter(([method]) => method === "POST")).toEqual([
      ["POST", "/redeem", { code: "TEST-CODE" }],
    ]);
  });
});
