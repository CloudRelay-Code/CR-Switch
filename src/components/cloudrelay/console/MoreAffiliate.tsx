import { useState } from "react";
import { Copy } from "lucide-react";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { Button } from "@/components/ui/button";
import {
  consoleRequest,
  useConsoleQuery,
  useCopy,
  type ConsoleProps,
  type RelaySettings,
} from "@/lib/api/relayConsole";
import { copyText } from "@/lib/clipboard";
import { toast } from "@/lib/toast";
import { MoreQueryState, points } from "./MoreShared";
import { registrationURL } from "./RegisterPolicy";

interface Affiliate {
  aff_code: string;
  aff_count: number;
  effective_rebate_rate_percent: number;
  aff_quota: number;
  aff_frozen_quota: number;
  aff_history_quota: number;
  invitees: {
    user_id: number;
    email: string;
    username: string;
    total_rebate: number;
    created_at?: string;
  }[];
}

interface Transfer {
  transferred_quota: number;
  balance: number;
}

export function MoreAffiliate({
  status,
  refresh,
}: Pick<ConsoleProps, "status" | "refresh">) {
  const t = useCopy();
  const settings = useConsoleQuery<RelaySettings>(status, "/settings/public");
  if (!settings.data) return <MoreQueryState query={settings} />;
  if (!settings.data.affiliate_enabled) {
    return (
      <p className="cr-panel cr-muted">
        {t("暂未开放邀请返利。", "Referrals are currently unavailable.")}
      </p>
    );
  }
  return (
    <div className="cr-stack">
      {settings.isError && <MoreQueryState query={settings} />}
      <AffiliateDetails
        key={`${status.account.id}:${status.generation}`}
        status={status}
        refresh={refresh}
        settingsUnavailable={settings.isError}
      />
    </div>
  );
}

function AffiliateDetails({
  status,
  refresh,
  settingsUnavailable,
}: Pick<ConsoleProps, "status" | "refresh"> & {
  settingsUnavailable: boolean;
}) {
  const t = useCopy();
  const query = useConsoleQuery<Affiliate>(status, "/user/aff");
  const [confirming, setConfirming] = useState(false);
  const [pending, setPending] = useState(false);
  const [result, setResult] = useState<Transfer | "unknown">();
  const detail = query.data;
  if (!detail) return <MoreQueryState query={query} />;
  const link = `${registrationURL}?aff=${encodeURIComponent(detail.aff_code)}`;
  const available = points(detail.aff_quota);
  const canTransfer =
    detail.aff_quota > 0 &&
    !pending &&
    !settingsUnavailable &&
    !query.isError &&
    !query.isFetching;
  const stats = [
    [t("已邀请", "Invited"), detail.aff_count.toLocaleString()],
    [t("返利比例", "Rebate rate"), `${detail.effective_rebate_rate_percent}%`],
    [t("冻结中", "Frozen"), points(detail.aff_frozen_quota)],
    [t("累计返利", "Total rebates"), points(detail.aff_history_quota)],
  ];

  async function copyLink() {
    try {
      await copyText(link);
      toast.success(t("已复制邀请链接", "Invitation link copied"));
    } catch {
      toast.error(
        t(
          "复制失败，请手动复制邀请链接。",
          "Could not copy. Select the link and copy it manually.",
        ),
      );
    }
  }

  async function transfer() {
    if (!confirming || !canTransfer) return;
    setPending(true);
    setResult(undefined);
    try {
      const receipt = await consoleRequest<Transfer>(
        status,
        "POST",
        "/user/aff/transfer",
      );
      setResult(
        Number.isFinite(receipt?.transferred_quota) &&
          Number.isFinite(receipt.balance)
          ? receipt
          : "unknown",
      );
    } catch {
      setResult("unknown");
    } finally {
      setConfirming(false);
    }
    // The hub refreshes the rebate and balance queries together. A refresh failure is not a failed transfer.
    try {
      await refresh();
    } catch {
      await query.refetch();
    } finally {
      setPending(false);
    }
  }

  return (
    <>
      <section className="cr-panel cr-stack min-w-0">
        <div className="cr-row flex-wrap justify-between">
          <h3 className="font-semibold">{t("邀请链接", "Invitation link")}</h3>
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={!detail.aff_code}
            onClick={copyLink}
          >
            <Copy className="size-3.5" aria-hidden="true" />
            {t("复制邀请链接", "Copy invitation link")}
          </Button>
        </div>
        <code className="select-all break-all rounded-control bg-subtle px-3 py-2 text-sm">
          {detail.aff_code ? link : "—"}
        </code>
        <p className="cr-muted">
          {t("推广码", "Referral code")}{" "}
          <strong className="select-all text-fg-1">{detail.aff_code}</strong>
        </p>
      </section>
      <section className="cr-panel cr-stack">
        <div className="cr-row flex-wrap justify-between">
          <div>
            <h3 className="cr-muted">{t("可转入返利", "Available rebates")}</h3>
            <p className="text-xl font-semibold tabular-nums">{available}</p>
          </div>
          <Button
            type="button"
            disabled={!canTransfer}
            onClick={() => setConfirming(true)}
          >
            {t("转入余额", "Transfer to balance")}
          </Button>
        </div>
        {result === "unknown" ? (
          <p role="alert" className="cr-error">
            {t(
              "转入结果未确认，请先核对余额和可转入返利。",
              "Could not confirm the transfer. Check your balance and available rebates before trying again.",
            )}
          </p>
        ) : (
          result && (
            <p role="status" className="text-action-text">
              {t(
                `已转入 ${points(result.transferred_quota)}，转入后余额 ${points(result.balance)}。`,
                `Transferred ${points(result.transferred_quota)}. The new balance is ${points(result.balance)}.`,
              )}
            </p>
          )
        )}
        {query.isError && <MoreQueryState query={query} />}
        <dl className="grid grid-cols-2 gap-3 border-t border-border pt-3 md:grid-cols-4">
          {stats.map(([name, value]) => (
            <div key={name}>
              <dt className="cr-muted">{name}</dt>
              <dd className="mt-1 break-words font-medium tabular-nums">
                {value}
              </dd>
            </div>
          ))}
        </dl>
      </section>
      {!!detail.invitees?.length && (
        <section className="cr-panel cr-stack min-w-0">
          <h3 className="font-semibold">{t("邀请记录", "Invited users")}</h3>
          <div className="cr-scroll">
            <table className="cr-table">
              <thead>
                <tr>
                  <th>{t("受邀用户", "Invitee")}</th>
                  <th>{t("注册时间", "Joined")}</th>
                  <th>{t("累计返利", "Total rebates")}</th>
                </tr>
              </thead>
              <tbody>
                {detail.invitees.map((user) => (
                  <tr key={user.user_id}>
                    <td>{user.email || user.username || "—"}</td>
                    <td>
                      {user.created_at
                        ? new Date(user.created_at).toLocaleDateString()
                        : "—"}
                    </td>
                    <td>{points(user.total_rebate)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}
      <ConfirmDialog
        isOpen={confirming && (pending || canTransfer)}
        variant="info"
        zIndex="top"
        title={t("将返利转入余额？", "Transfer rebates to balance?")}
        message={t(
          `将全部可用返利（当前为 ${available}）转入 ${status.account.email} 的账户余额。冻结中的返利不参与本次转入。`,
          `Transfer all available rebates (currently ${available}) to the balance of ${status.account.email}. Frozen rebates are excluded.`,
        )}
        cancelText={t("取消", "Cancel")}
        confirmText={
          pending
            ? t("转入中…", "Transferring…")
            : t("确认转入", "Confirm transfer")
        }
        pending={pending}
        onCancel={() => setConfirming(false)}
        onConfirm={transfer}
      />
    </>
  );
}
