import { useState } from "react";
import {
  Activity,
  ArrowRightToLine,
  Check,
  ChevronDown,
  ChevronUp,
  Copy,
  Gauge,
  Pencil,
  Pin,
  PinOff,
  Plus,
  RefreshCw,
  Settings2,
  Wifi,
} from "lucide-react";
import { useStreamCheck } from "@/hooks/useStreamCheck";
import { hasConsole, useCopy } from "@/lib/api/relayConsole";
import { copyText } from "@/lib/clipboard";
import { toast } from "@/lib/toast";
import { supportsConnectivityCheck } from "@/utils/providerCapabilities";
import { cloudId } from "../cloudrelay/console/UsageData";
import { APP_DISPLAY_NAME } from "../shell/AppGlyph";
import type { ConnectionsProps, UsageTarget } from "./Connections";
import {
  displayRate,
  displaySpeed,
  displayTtft,
  type Metrics,
} from "./performance";
import { preferredLine, type Line } from "./routes";
import type { MenuAction } from "./RouteMenu";
import type { Group, RouteControls } from "./useRoutes";

export interface RouteMenuProps
  extends Pick<ConnectionsProps, "onConfigure" | "status" | "onAdvanced"> {
  onUsage: (target: UsageTarget) => void;
  routes: RouteControls;
}

export function useRouteMenu(
  group: Group,
  { routes, status, onAdvanced, onConfigure, onUsage }: RouteMenuProps,
) {
  const c = useCopy();
  const { app, mode, lines } = group;
  const label = APP_DISPLAY_NAME[app];
  const { checkProvider, isChecking } = useStreamCheck(app);
  const storageKey = "cr-switch.pinned-route." + app;
  const [pinned, setPinned] = useState<string | null>(() => {
    try {
      return localStorage.getItem(storageKey);
    } catch {
      return null;
    }
  });
  function pin(id: string) {
    const next = pinned === id ? null : id;
    setPinned(next);
    try {
      if (next) localStorage.setItem(storageKey, next);
      else localStorage.removeItem(storageKey);
    } catch {
      /* In private mode the selection lasts for the current view. */
    }
  }
  async function copy(text: string) {
    try {
      await copyText(text);
      toast.success(c("已复制线路信息", "Route information copied"));
    } catch {
      toast.error(
        c("复制失败，请检查剪贴板权限。", "Could not access the clipboard."),
      );
    }
  }
  const advanced: MenuAction = {
    label: c("管理线路", "Manage routes"),
    icon: Settings2,
    run: () => onAdvanced(undefined, app),
  };
  const sync: MenuAction = {
    label: status?.account
      ? c("同步线路", "Sync routes")
      : c("刷新线路", "Refresh routes"),
    icon: RefreshCw,
    run: () => void routes.sync(),
  };
  const add: MenuAction = {
    label: c("添加线路", "Add route"),
    icon: Plus,
    run: () => onConfigure(app),
  };
  const direct: MenuAction = {
    label: c("切回直连", "Switch to direct"),
    icon: ArrowRightToLine,
    run: () => void routes.apply([group], { kind: "direct" }),
  };
  const auto: MenuAction = {
    label: c("自动配置并使用", "Set up and connect"),
    icon: Wifi,
    run: () => void routes.apply([group], { kind: "auto" }),
  };
  const previous = mode && preferredLine(lines, mode);
  const restore = previous && {
    label: c("使用 ", "Use ") + previous.title,
    icon: Wifi,
    run: () => void routes.apply([group], { kind: "line", line: previous }),
  };
  const switchMode = mode?.mode === "direct" ? restore : direct;
  return {
    pinned,
    headerActions: (collapsed: boolean, toggle: () => void) => [
      {
        label: collapsed
          ? c("展开分组", "Expand group")
          : c("收起分组", "Collapse group"),
        icon: collapsed ? ChevronDown : ChevronUp,
        run: toggle,
      },
      !group.locked && switchMode,
      { ...sync, separate: true },
      !group.locked && add,
      advanced,
    ],
    emptyActions: [add, sync, advanced],
    directActions: [
      switchMode,
      {
        label: c("复制线路信息", "Copy route info"),
        icon: Copy,
        run: () =>
          void copy(
            [label, c("直连", "Direct"), group.directName]
              .filter(Boolean)
              .join(" · "),
          ),
      },
      advanced,
    ],
    setupActions: [auto, sync, advanced],
    lineActions: (line: Line, metrics: Metrics) => {
      const row = group.providerFor(line.id);
      const active = group.current?.id === line.id;
      const selected = pinned === line.id;
      const key = line.key;
      const testing = isChecking(line.id);
      const cloud = key && hasConsole(status) && cloudId(key.id) !== undefined;
      const info = [
        label + " · " + line.title,
        key ? "CloudRelay" : c("本地配置", "Local"),
        c("近 24 小时", "Last 24h"),
        displaySpeed(metrics.tps) + " TPS",
        (metrics.localRate || !key
          ? c("成功率 ", "Success ")
          : c("可用率 ", "Availability ")) + displayRate(metrics.availability),
        c("首字 P50 ", "TTFT P50 ") + displayTtft(metrics.ttft),
      ].join(" · ");
      return [
        active
          ? direct
          : {
              label: c("使用此线路", "Use this route"),
              icon: Check,
              run: () => void routes.apply([group], { kind: "line", line }),
            },
        {
          label: selected
            ? c("取消置顶", "Unpin route")
            : c("置顶线路", "Pin route"),
          icon: selected ? PinOff : Pin,
          run: () => pin(line.id),
        },
        !key &&
          !!row &&
          supportsConnectivityCheck(app, row) && {
            label: testing
              ? c("检测中…", "Checking…")
              : c("检测连通性", "Check connectivity"),
            icon: Gauge,
            disabled: testing,
            run: () => void checkProvider(line.id, line.title),
          },
        !!row && {
          label: cloud
            ? c("查看线路账单", "View route bill")
            : c("查看本机用量", "View local usage"),
          icon: Activity,
          separate: true,
          run: () =>
            onUsage(
              cloud
                ? { kind: "cloud", accountId: status.account.id, keyId: key.id }
                : { kind: "local", app, providerName: row.name },
            ),
        },
        {
          label: c("复制线路信息", "Copy route info"),
          icon: Copy,
          run: () => void copy(info),
        },
        !!row && {
          label: c("编辑线路", "Edit route"),
          icon: Pencil,
          run: () => onConfigure(app, row),
        },
      ];
    },
  };
}
