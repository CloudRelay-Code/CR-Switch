import { useQuery } from "@tanstack/react-query";
import { ChevronRight } from "lucide-react";
import { cloudRelayApi } from "@/lib/api/cloudrelay";
import {
  credits,
  hasConsole,
  useConsoleQuery,
  type ConsoleStatus,
  type RelayProfile,
} from "@/lib/api/relayConsole";

// Read the current directory on each open, before displaying account-specific data.
export function RelayBalance({
  openId,
  onOpen,
}: {
  openId: number;
  onOpen: () => void;
}) {
  const status = useQuery({
    queryKey: ["tray-relay-status", openId],
    queryFn: cloudRelayApi.status,
    retry: false,
    gcTime: 0,
    refetchOnWindowFocus: false,
  });
  if (!hasConsole(status.data)) return null;
  return <Balance status={status.data} onOpen={onOpen} />;
}

function Balance({
  status,
  onOpen,
}: {
  status: ConsoleStatus;
  onOpen: () => void;
}) {
  const zh = document.documentElement.lang.startsWith("zh");
  const profile = useConsoleQuery<RelayProfile>(status, "/user/profile");
  const stats = useConsoleQuery<{ today_actual_cost: number }>(
    status,
    "/usage/dashboard/stats",
  );
  return (
    <button
      type="button"
      onClick={onOpen}
      className="flex w-full items-center gap-1 rounded-lg px-2.5 py-1.5 text-start text-[13px] hover:bg-black/[0.06] focus-visible:ring-2 dark:hover:bg-white/[0.08]"
    >
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="flex items-center justify-between font-medium">
          <span>CloudRelay</span>
          <span className="tabular-nums">
            {credits(profile.data?.balance)} {zh ? "积分" : "credits"}
          </span>
        </span>
        <span className="mt-0.5 text-xs tabular-nums text-muted-foreground">
          {zh ? "今日消费" : "Spent today"}{" "}
          {credits(stats.data?.today_actual_cost, 4)}
        </span>
      </span>
      <ChevronRight aria-hidden className="size-3.5 text-fg-2" />
    </button>
  );
}
