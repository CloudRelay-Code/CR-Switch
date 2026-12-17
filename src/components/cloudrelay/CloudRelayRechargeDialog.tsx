import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  refreshConsoleAccount,
  useCopy,
  type ConsoleStatus,
} from "@/lib/api/relayConsole";

const Wallet = lazy(() =>
  import("./console/Wallet").then((module) => ({ default: module.Wallet })),
);

interface Props {
  status?: ConsoleStatus;
  balance?: number;
  canTopUp: boolean;
  walletVisible: boolean;
  blocked: boolean;
}

export function CloudRelayRechargeDialog({
  status,
  balance,
  canTopUp,
  walletVisible,
  blocked,
}: Props) {
  const c = useCopy();
  const client = useQueryClient();
  const prompted = useRef(new Set<string>());
  const [openFor, setOpenFor] = useState<{ id: string; revision?: number }>();
  const accountId = status?.account.id;
  const revision = status?.sessionRevision;
  const open =
    !!openFor &&
    openFor.id === accountId &&
    openFor.revision === revision &&
    !walletVisible;
  const depleted =
    typeof balance === "number" && Number.isFinite(balance) && balance <= 0;

  useEffect(() => {
    if (openFor && !open) setOpenFor(undefined);
    if (!accountId || typeof balance !== "number" || !Number.isFinite(balance))
      return;
    if (balance > 0) {
      prompted.current.delete(accountId);
      return;
    }
    if (open || walletVisible) {
      prompted.current.add(accountId);
      return;
    }
    if (blocked || !canTopUp || prompted.current.has(accountId)) return;
    prompted.current.add(accountId);
    setOpenFor({ id: accountId, revision });
  }, [
    accountId,
    balance,
    blocked,
    canTopUp,
    open,
    openFor,
    revision,
    walletVisible,
  ]);

  if (!status) return null;
  return (
    <Dialog open={open} onOpenChange={(next) => !next && setOpenFor(undefined)}>
      <DialogContent
        zIndex="alert"
        className="w-[calc(100%-2rem)] max-w-2xl motion-reduce:animate-none"
      >
        <DialogHeader>
          <DialogTitle>
            {depleted
              ? c("CloudRelay 余额不足", "CloudRelay balance depleted")
              : c("CloudRelay 充值", "CloudRelay top-up")}
          </DialogTitle>
          <DialogDescription>
            {depleted
              ? c(
                  "余额已用完。充值后可继续使用按量服务。",
                  "Your balance is depleted. Top up to continue using pay-as-you-go services.",
                )
              : c(
                  "充值将到账到当前登录的账户。",
                  "Top-ups go to the account shown below.",
                )}
          </DialogDescription>
        </DialogHeader>
        <div className="min-h-0 flex-auto overflow-y-auto px-6 py-1">
          <Suspense fallback={<p role="status">{c("加载中…", "Loading…")}</p>}>
            <Wallet
              status={status}
              refresh={() => refreshConsoleAccount(client, status)}
            />
          </Suspense>
        </div>
        <DialogFooter>
          <DialogClose asChild>
            <Button variant="outline">
              {depleted ? c("稍后", "Later") : c("关闭", "Close")}
            </Button>
          </DialogClose>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
