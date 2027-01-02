import { CSS } from "@dnd-kit/utilities";
import {
  DndContext,
  closestCenter,
  type DragEndEvent,
  type Modifier,
} from "@dnd-kit/core";
import { useSortable } from "@dnd-kit/sortable";
import { providerFamily } from "@/lib/cloudrelay/providerFamilies";
import {
  groupProviderSections,
  ProviderSectionRows,
} from "./ProviderSectionRows";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "framer-motion";
import { Search, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "@/lib/toast";
import type { OpenClawProviderConfig, Provider } from "@/types";
import { getOpencodeDeclaredModels } from "@/components/providers/forms/helpers/opencodeFormUtils";
import type { AppId } from "@/lib/api";
import { isCloudRelayReenableReason } from "@/lib/api/cloudrelay";
import { providersApi } from "@/lib/api/providers";
import {
  extractErrorMessage,
  translatePiProviderMutationError,
} from "@/utils/errorUtils";
import { useDragSort } from "@/hooks/useDragSort";
import {
  useOpenClawLiveProviderIds,
  useOpenClawDefaultModel,
} from "@/hooks/useOpenClaw";
import {
  useHermesLiveProviderIds,
  useHermesModelConfig,
} from "@/hooks/useHermes";
import { useZcodeLiveProviderIds } from "@/hooks/useZcode";
import { useStreamCheck } from "@/hooks/useStreamCheck";
import { ProviderCard } from "@/components/providers/ProviderCard";
import { CursorSetupDialog } from "@/components/cursor/CursorSetupDialog";
import {
  GroupAvailabilityScope,
  GroupMeterHeading,
} from "@/components/cloudrelay/console/ChannelsGroups";
import { ProviderKeyPicker } from "@/components/cloudrelay/ProviderKeyPicker";
import { useProviderKeys } from "@/components/cloudrelay/providerKeys";
import { ProviderEmptyState } from "@/components/providers/ProviderEmptyState";
import { UnreadableEntriesNotice } from "@/components/common/UnreadableEntriesNotice";
import {
  useCurrentOmoProviderId,
  useCurrentOmoSlimProviderId,
} from "@/lib/query/omo";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import { HelpTip } from "@/components/ui/help-tip";
import { Notice } from "@/components/ui/notice";
import { cn } from "@/lib/utils";
import { isTextEditableTarget } from "@/utils/domUtils";
import { extractProviderBaseUrl } from "@/utils/codexConfigUtils";
import { usePiCurrentState } from "@/lib/query/pi";
import { useCodebuddyOfficialCards } from "@/lib/query/codebuddy";
import { isOfficialAccount } from "@/utils/providerCapabilities";
import { isHermesReadOnlyProvider } from "@/config/hermesProviderMeta";
import { isWorkBuddyOfficial } from "@/components/providers/workbuddyOfficial";
import { useWorkBuddyOfficial } from "@/components/providers/useWorkBuddyOfficial";
import {
  DshAccountCard,
  accountName as dshAccountName,
  useDshAccountStatus,
} from "@/components/providers/DshAccount";
import {
  buildAdditiveSections,
  buildCursorSections,
  buildSwitchSections,
  type CardPresentation,
  type ProviderSection,
  type SwitchModeInput,
} from "@/components/providers/presentation";
import { appHas } from "@/config/appSpecs";
import "./provider-list.css";

/** 切换式应用（Claude Code / Codex / Gemini CLI / Grok Build）的模式状态和动作，由供应商页传入。 */
export type SwitchModeProps = Omit<SwitchModeInput, "app" | "t" | "providers">;

const verticalDragModifiers: Modifier[] = [
  ({ transform }) => ({ ...transform, x: 0 }),
];

type SectionItem = ProviderSection["items"][number];

function cloudRelayCardGroup(
  provider: Provider,
  recommendedProviderIds?: ReadonlySet<string>,
) {
  const cloudRelay = provider.meta?.cloudrelay;
  if (!cloudRelay || cloudRelay.detached) return "other";
  return recommendedProviderIds?.has(provider.id) ? "recommended" : "imported";
}

function orderCloudRelaySections(
  sections: ProviderSection[],
  recommendedProviderIds?: ReadonlySet<string>,
) {
  const dragGroups = new Map<string, ReadonlySet<string>>();
  if (!recommendedProviderIds?.size) return { sections, dragGroups };

  const orderedSections = sections.map((section) => {
    if (section.key === "queue") return section;

    const cloudRelaySlots: number[] = [];
    const groups = {
      recommended: [] as SectionItem[],
      imported: [] as SectionItem[],
      other: [] as SectionItem[],
    };
    section.items.forEach((item, index) => {
      const group = cloudRelayCardGroup(item.provider, recommendedProviderIds);
      groups[group].push(item);
      if (group !== "other") cloudRelaySlots.push(index);
    });
    if (!groups.recommended.length || !groups.imported.length) return section;

    // 同一分区内同组的卡片共用一组 ID。
    for (const group of Object.values(groups)) {
      const ids = new Set(group.map(({ provider }) => provider.id));
      for (const id of ids) dragGroups.set(id, ids);
    }

    // 只替换 CloudRelay 托管供应商占用的位置。
    const items = [...section.items];
    [...groups.recommended, ...groups.imported].forEach((item, index) => {
      items[cloudRelaySlots[index]] = item;
    });
    return { ...section, items };
  });

  return { sections: orderedSections, dragGroups };
}

interface ProviderListProps {
  providers: Record<string, Provider>;
  currentProviderId: string;
  appId: AppId;
  recommendedProviderIds?: ReadonlySet<string>;
  /** 直连切换 / 共存式的添加 / Pi 的启用 / Claude Desktop 的切换 */
  onSwitch: (provider: Provider) => void;
  onEdit: (provider: Provider) => void;
  onDelete: (provider: Provider) => void;
  onRemoveFromConfig?: (provider: Provider) => void;
  onDisableOmo?: () => void;
  onDisableOmoSlim?: () => void;
  onDuplicate: (provider: Provider) => void;
  onConfigureUsage?: (provider: Provider) => void;
  onOpenWebsite: (url: string) => void;
  relayStart?: React.ReactNode;
  cloudRelayGroupEditor?: {
    keyByProvider: ReadonlyMap<string, string>;
    openUsage?: (keyId: string) => void;
    open: (keyId: string) => void;
  };
  onOpenTerminal?: (provider: Provider) => void;
  onCreate?: () => void;
  /** OpenClaw 的默认模型、Hermes 的当前供应商 */
  onSetAsDefault?: (provider: Provider, modelId?: string) => void;
  /** 切换式应用必传：按模式 tab 算卡片 */
  switchMode?: SwitchModeProps;
  cursorCard?: (provider: Provider) => CardPresentation;
  isLoading?: boolean;
  /** 搜索面板开关由页头按钮控制时传入；不传则列表自己管（只能 ⌘F 打开） */
  searchOpen?: boolean;
  onSearchOpenChange?: (open: boolean) => void;
  /**
   * 模式行右端给搜索框留的位置（null＝位置还没挂上，先不画）；不传则放在列表第一行右端，
   * 与第一个分组标题同行
   */
  searchSlot?: HTMLElement | null;
}

export function ProviderList({
  providers,
  currentProviderId,
  appId,
  recommendedProviderIds,
  onSwitch,
  onEdit,
  onDelete,
  onRemoveFromConfig,
  onDisableOmo,
  onDisableOmoSlim,
  onDuplicate,
  onConfigureUsage,
  onOpenWebsite,
  cloudRelayGroupEditor,
  relayStart,
  onOpenTerminal,
  onCreate,
  onSetAsDefault,
  switchMode,
  cursorCard,
  isLoading = false,
  searchOpen,
  onSearchOpenChange,
  searchSlot,
}: ProviderListProps) {
  const { t } = useTranslation();
  const [cursorSetupId, setCursorSetupId] = useState<string | null>(null);
  const cursorSetupProvider =
    appId === "cursor" && cursorSetupId ? providers[cursorSetupId] : undefined;
  const { checkProvider, isChecking } = useStreamCheck(appId);
  const { sortedProviders, sensors, handleDragEnd } = useDragSort(
    providers,
    appId,
  );

  const {
    data: opencodeLiveIds,
    isPending: isOpencodeLiveIdsPending,
    error: opencodeLiveIdsError,
  } = useQuery({
    queryKey: ["opencodeLiveProviderIds"],
    queryFn: () => providersApi.getOpenCodeLiveProviderIds(),
    enabled: appId === "opencode",
  });
  const { data: opencodeDefaultModel } = useQuery({
    queryKey: ["opencodeDefaultModel"],
    queryFn: () => providersApi.getOpenCodeDefaultModel(),
    enabled: appId === "opencode",
  });
  const {
    data: openclawLiveIds,
    isPending: isOpenclawLiveIdsPending,
    error: openclawLiveIdsError,
  } = useOpenClawLiveProviderIds(appId === "openclaw");
  const {
    data: hermesLiveIds,
    isPending: isHermesLiveIdsPending,
    error: hermesLiveIdsError,
  } = useHermesLiveProviderIds(appId === "hermes");
  const {
    data: zcodeLiveIds,
    isPending: isZcodeLiveIdsPending,
    error: zcodeLiveIdsError,
  } = useZcodeLiveProviderIds(appId === "zcode");
  const { data: hermesModelConfig } = useHermesModelConfig(appId === "hermes");
  const { data: openclawDefaultModel } = useOpenClawDefaultModel(
    appId === "openclaw",
  );
  const isOpenCode = appId === "opencode";
  const { data: currentOmoId } = useCurrentOmoProviderId(isOpenCode);
  const { data: currentOmoSlimId } = useCurrentOmoSlimProviderId(isOpenCode);
  const {
    data: piCurrentState,
    isSuccess: isPiCurrentStateSuccess,
    isPending: isPiCurrentStatePending,
    isError: isPiCurrentStateError,
    error: piCurrentStateError,
  } = usePiCurrentState(
    appHas(appId, "piFamily"),
    appId === "omp" ? "omp" : "pi",
  );
  const isPiStateReady = !appHas(appId, "piFamily") || isPiCurrentStateSuccess;
  // WorkBuddy 官方登录卡：有这种卡时才去读账号和运行状态
  const hasWorkBuddyOfficial =
    appId === "workbuddy" &&
    Object.values(providers).some((provider) => isWorkBuddyOfficial(provider));
  const { state: workbuddyOfficial, switchTo: switchWorkBuddyAccount } =
    useWorkBuddyOfficial(hasWorkBuddyOfficial);
  // CodeBuddy 官方登录卡：绑定的账号是不是 CodeBuddy 现在登着的号（决定「已添加 / 可添加」）、卡片上的「添加」
  const hasCodebuddyOfficial =
    appId === "codebuddy" &&
    Object.values(providers).some(
      (provider) => provider.category === "official",
    );
  const { state: codebuddyAccounts, switchAccount: switchCodebuddyAccount } =
    useCodebuddyOfficialCards(hasCodebuddyOfficial);
  // 累加式应用要等 live 里有哪些供应商读回来（成功或失败）才知道卡片该进哪个分区；
  // 在那之前按加载中画骨架，不然卡片先全落进「可添加」，读回来再整体搬到「已添加」。
  // 一张卡都没有时不用等，直接出空状态
  const isLiveMembershipPending =
    (appId === "opencode" && isOpencodeLiveIdsPending) ||
    (appId === "openclaw" && isOpenclawLiveIdsPending) ||
    (appId === "hermes" && isHermesLiveIdsPending) ||
    (appId === "zcode" && isZcodeLiveIdsPending) ||
    (appHas(appId, "piFamily") && isPiCurrentStatePending);

  const isInConfig = useCallback(
    (provider: Provider): boolean => {
      switch (appId) {
        case "kimi":
        case "dsh":
        case "mcode":
        case "codebuddy":
        case "copilot":
        case "workbuddy":
          return provider.meta?.liveConfigManaged === true;
        case "opencode":
          return opencodeLiveIds?.includes(provider.id) ?? false;
        case "openclaw":
          return openclawLiveIds?.includes(provider.id) ?? false;
        case "hermes":
          return hermesLiveIds?.includes(provider.id) ?? false;
        case "zcode":
          return zcodeLiveIds?.includes(provider.id) ?? false;
        case "pi":
        case "omp":
          return isPiStateReady
            ? (piCurrentState?.enabledProviderIds.includes(provider.id) ??
                false)
            : false;
        default:
          return true;
      }
    },
    [
      appId,
      opencodeLiveIds,
      openclawLiveIds,
      hermesLiveIds,
      zcodeLiveIds,
      isPiStateReady,
      piCurrentState,
    ],
  );

  const handleTest = useCallback(
    (provider: Provider) => {
      checkProvider(provider.id, provider.name);
    },
    [checkProvider],
  );

  const queryClient = useQueryClient();
  const importMutation = useMutation({
    mutationFn: async (): Promise<boolean> => {
      if (appId === "opencode") {
        return (await providersApi.importOpenCodeFromLive()) > 0;
      }
      if (appId === "openclaw") {
        return (await providersApi.importOpenClawFromLive()) > 0;
      }
      if (appId === "hermes") {
        return (await providersApi.importHermesFromLive()) > 0;
      }
      if (appId === "zcode") {
        return (await providersApi.importZCodeFromLive()) > 0;
      }
      if (appId === "claude-desktop") {
        return (await providersApi.importClaudeDesktopFromClaude()) > 0;
      }
      return providersApi.importDefault(appId);
    },
    onSuccess: (imported) => {
      if (imported) {
        queryClient.invalidateQueries({ queryKey: ["providers", appId] });
        if (appId === "claude-desktop") {
          queryClient.invalidateQueries({ queryKey: ["claudeDesktopStatus"] });
        }
        toast.success(t("provider.importCurrentDescription"));
      } else {
        toast.info(t("provider.noProviders"));
      }
    },
    onError: (error: unknown) => {
      // Tauri invoke 的 reject 值是后端序列化出的纯字符串而非 Error 对象，
      // 取 .message 只会得到 undefined（空 toast）。
      toast.error(extractErrorMessage(error) || t("settings.importFailed"));
      // 导入失败前也可能已产生需要上屏的副作用：GrokBuild 官方登录态下点
      // 导入，命令层会先补种官方条目、随后才因 live 不可导入而报错。
      queryClient.invalidateQueries({ queryKey: ["providers", appId] });
    },
  });

  const [searchTerm, setSearchTerm] = useState("");
  const [innerSearchOpen, setInnerSearchOpen] = useState(false);
  const isSearchOpen = searchOpen ?? innerSearchOpen;
  const setIsSearchOpen = onSearchOpenChange ?? setInnerSearchOpen;
  const searchInputRef = useRef<HTMLInputElement>(null);
  const focusSearch = useCallback(() => {
    const input = searchInputRef.current;
    if (!input) return;
    input.focus({ preventScroll: true });
    input.select();
    input.scrollIntoView?.({ block: "nearest" });
  }, []);

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;

      const key = event.key.toLowerCase();
      if ((event.metaKey || event.ctrlKey) && key === "f") {
        // 正在输入框/可编辑区域中时不抢占 Ctrl+F（例如添加供应商表单里
        // ProviderPresetSelector 的搜索框），避免与其同名快捷键冲突。
        if (isTextEditableTarget(document.activeElement)) return;
        event.preventDefault();
        if (isSearchOpen) {
          // The list-row field may have scrolled out of view since it was opened.
          focusSearch();
        } else {
          setIsSearchOpen(true);
        }
        return;
      }

      if (key === "escape") {
        setIsSearchOpen(false);
      }
    };

    globalThis.addEventListener("keydown", handleKeyDown);
    return () => globalThis.removeEventListener("keydown", handleKeyDown);
  }, [setIsSearchOpen, isSearchOpen, focusSearch]);

  useEffect(() => {
    if (isSearchOpen) {
      const frame = requestAnimationFrame(focusSearch);
      return () => cancelAnimationFrame(frame);
    }
  }, [isSearchOpen, focusSearch]);

  // 每家可被搜到的文字：名称、备注、官网、请求地址（请求地址要解析配置，只随列表变化重算）
  const searchIndex = useMemo(
    () =>
      sortedProviders.map((provider) => ({
        provider,
        text: [
          provider.name,
          provider.meta?.cloudrelay?.name,
          provider.meta?.cloudrelay?.groupName,
          provider.meta?.cloudrelay?.platform,
          ...Object.keys(provider.meta?.cloudrelay?.cursorModels ?? {}),
          provider.notes,
          provider.websiteUrl,
          extractProviderBaseUrl(provider.settingsConfig),
        ]
          .filter(Boolean)
          .join("\n")
          .toLowerCase(),
      })),
    [sortedProviders],
  );

  const relayKeys = useProviderKeys();
  const searchKeyword =
    isSearchOpen && !relayKeys?.selection
      ? searchTerm.trim().toLowerCase()
      : "";

  // DSH 登录了 DeepSeek 账号时，「已添加」最前面画一张官方账号卡（不是供应商行，见 DshAccountCard）
  const { data: dshAccount } = useDshAccountStatus(appId === "dsh");
  const dshAccountCard =
    appId === "dsh" && dshAccount?.signedIn ? dshAccount : null;
  const showDshAccountCard = Boolean(
    dshAccountCard &&
      (!searchKeyword ||
        ["deepseek", dshAccountName(dshAccountCard, "")]
          .join("\n")
          .toLowerCase()
          .includes(searchKeyword)),
  );

  // 关掉面板就不再过滤：搜索词留着，下次打开还在，但列表不会悄悄少几家
  const filteredProviders = useMemo(() => {
    const keyword = searchKeyword;
    if (!keyword) return sortedProviders;
    return searchIndex
      .filter((entry) => entry.text.includes(keyword))
      .map((entry) => entry.provider);
  }, [searchKeyword, searchIndex, sortedProviders]);

  const sections = useMemo<ProviderSection[]>(() => {
    if (appHas(appId, "manualSetup")) {
      return buildCursorSections(
        filteredProviders,
        t,
        setCursorSetupId,
        cursorCard,
      );
    }
    if (switchMode) {
      // 队列按没过滤的全部供应商剔掉已不存在的 id：序号和上下移要按完整队列算，
      // 搜索只决定画哪些卡
      const known = new Set(sortedProviders.map((p) => p.id));
      return buildSwitchSections({
        ...switchMode,
        app: appId,
        t,
        providers: filteredProviders,
        queue: switchMode.queue.filter((id) => known.has(id)),
      });
    }
    if (appId === "agy") {
      // Antigravity 只有直连：经 config.json 的 Enterprise Gateway 块切换，没有路由和聚合
      const none = () => undefined;
      return buildSwitchSections({
        app: appId,
        t,
        providers: filteredProviders,
        active: "direct",
        view: "direct",
        directId: currentProviderId || null,
        routeId: null,
        failoverOn: false,
        queue: [],
        stackMembers: new Map(),
        routingReason: () => "",
        serviceRunning: false,
        actions: {
          switchDirect: onSwitch,
          needsRouteDialog: onSwitch,
          exitAndUse: onSwitch,
          routeTo: none,
          queueAdd: none,
          queueRemove: none,
          queueMove: none,
          stackAdd: none,
          stackRemove: none,
          stackSetDefault: none,
        },
      });
    }
    const defaultPrimary =
      (appId === "openclaw"
        ? openclawDefaultModel?.primary
        : appId === "opencode"
          ? opencodeDefaultModel
          : null) ?? "";
    const slash = defaultPrimary.indexOf("/");
    return buildAdditiveSections({
      app: appId,
      t,
      providers: filteredProviders,
      isInConfig,
      currentOmoId,
      currentOmoSlimId,
      defaultModel:
        slash > 0
          ? {
              providerId: defaultPrimary.slice(0, slash),
              model: defaultPrimary.slice(slash + 1),
            }
          : null,
      defaultModelOptions: (provider) => {
        if (appId === "opencode") {
          return getOpencodeDeclaredModels(
            provider.id,
            provider.settingsConfig,
          );
        }
        const config = provider.settingsConfig as OpenClawProviderConfig;
        if (!Array.isArray(config?.models)) return [];
        return config.models
          .filter((model) => typeof model.id === "string" && model.id.trim())
          .map((model) => ({ id: model.id, name: model.name }));
      },
      hermesCurrentId: hermesModelConfig?.provider ?? null,
      // Hermes 删掉的 dict 条目不再归它管（导入不会清理，只读就删不掉）；
      // 读不到 Hermes 配置时无从判断，仍按托管处理
      isHermesManaged: (provider) =>
        isHermesReadOnlyProvider(provider.settingsConfig) &&
        (!hermesLiveIds ||
          !!hermesLiveIdsError ||
          hermesLiveIds.includes(provider.id)),
      piStateUnavailable: appHas(appId, "piFamily") && !isPiStateReady,
      kimiCurrentId: currentProviderId,
      workbuddyOfficial,
      codebuddyAccounts,
      copilotDefaultId: appId === "copilot" ? currentProviderId : null,
      extraAdded: showDshAccountCard ? 1 : 0,
      actions: {
        add: onSwitch,
        remove: (provider) =>
          onRemoveFromConfig
            ? onRemoveFromConfig(provider)
            : onDelete(provider),
        disableOmo: (provider) =>
          provider.category === "omo-slim"
            ? onDisableOmoSlim?.()
            : onDisableOmo?.(),
        setDefault: (provider, modelId) => onSetAsDefault?.(provider, modelId),
        switchAccount: (provider) =>
          appId === "codebuddy"
            ? switchCodebuddyAccount(provider)
            : void switchWorkBuddyAccount(provider),
        openTerminal: (provider) => onOpenTerminal?.(provider),
      },
    });
  }, [
    switchMode,
    cursorCard,
    appId,
    t,
    sortedProviders,
    filteredProviders,
    onSwitch,
    onOpenTerminal,
    openclawDefaultModel?.primary,
    opencodeDefaultModel,
    isInConfig,
    currentOmoId,
    currentOmoSlimId,
    hermesLiveIds,
    hermesLiveIdsError,
    hermesModelConfig?.provider,
    isPiStateReady,
    currentProviderId,
    codebuddyAccounts,
    switchCodebuddyAccount,
    showDshAccountCard,
    onRemoveFromConfig,
    onDelete,
    onDisableOmo,
    onDisableOmoSlim,
    onSetAsDefault,
    workbuddyOfficial,
    switchWorkBuddyAccount,
  ]);

  const { sections: displaySections, dragGroups } = useMemo(() => {
    if (!cursorCard)
      return orderCloudRelaySections(sections, recommendedProviderIds);
    const families = new Map(
      sortedProviders.map((p) => [p.id, providerFamily(p, appId)]),
    );
    const { displaySections, dragGroups } = groupProviderSections(
      sections,
      appId,
      families,
      null,
    );
    return { sections: displaySections, dragGroups };
  }, [cursorCard, sections, appId, sortedProviders, recommendedProviderIds]);

  const handleDisplayedDragEnd = (event: DragEndEvent) => {
    const { active, over } = event;
    if (!over || active.id === over.id) return;

    const group = dragGroups.get(String(active.id));
    if (group !== dragGroups.get(String(over.id))) return;
    void handleDragEnd(event, group);
  };

  const piStateRawError =
    appHas(appId, "piFamily") && isPiCurrentStateError
      ? extractErrorMessage(piCurrentStateError)
      : "";
  const piStateError =
    translatePiProviderMutationError(piStateRawError, t) || piStateRawError;
  const piStateErrorNotice =
    appHas(appId, "piFamily") && isPiCurrentStateError ? (
      <Notice
        tone="warning"
        title={t(`${appId}.current.readFailed`, {
          defaultValue: "无法读取 Pi 当前配置",
        })}
      >
        {t(`${appId}.current.stateUnavailableHint`)}
        {piStateError ? ` ${piStateError}` : ""}
      </Notice>
    ) : null;

  // 累加式应用读不了 live 配置（如 YAML 写坏了）时，列表和空状态看起来跟没配置过一样，
  // 添加 / 移除又会报错，所以在顶部说清楚
  const liveIdsError =
    appId === "opencode"
      ? opencodeLiveIdsError
      : appId === "openclaw"
        ? openclawLiveIdsError
        : appId === "hermes"
          ? hermesLiveIdsError
          : appId === "zcode"
            ? zcodeLiveIdsError
            : null;
  const liveIdsErrorMessage = liveIdsError
    ? extractErrorMessage(liveIdsError)
    : "";
  const liveConfigErrorNotice = liveIdsError ? (
    <Notice
      tone="warning"
      title={t("provider.liveConfigReadFailed", {
        app: t(`apps.${appId}`),
        defaultValue: "无法读取 {{app}} 配置文件",
      })}
    >
      {t("provider.liveConfigReadFailedHint", {
        defaultValue: "修好配置文件之前，添加、移除供应商都会失败。",
      })}
      {liveIdsErrorMessage ? ` ${liveIdsErrorMessage}` : ""}
    </Notice>
  ) : null;

  // 库里读不出来的供应商不在 providers 里（不能编辑、切换），单独列出、只能删除
  const unreadableNotice = (
    <UnreadableEntriesNotice
      queryKey={["providers", appId, "unreadable"]}
      load={() => providersApi.getUnreadable(appId)}
      remove={(id) => providersApi.delete(id, appId)}
      invalidate={[["providers", appId]]}
    />
  );

  if (isLoading || (isLiveMembershipPending && sortedProviders.length > 0)) {
    return (
      <div role="status" aria-label={t("common.loading")}>
        <div
          aria-hidden="true"
          className="divide-y divide-border border-y border-border bg-surface"
        >
          {[0, 1, 2].map((index) => (
            <div
              key={index}
              className="flex h-[calc(var(--h-card)-10px)] items-center gap-2 ps-9"
            >
              <span className="size-8 rounded-control bg-subtle" />
              <span className="h-3 w-28 rounded bg-subtle" />
            </div>
          ))}
        </div>
      </div>
    );
  }

  const keyPicker =
    relayKeys?.selection && relayKeys.app === appId ? (
      <ProviderKeyPicker
        key={`${appId}/${relayKeys.status.account?.id}/${relayKeys.selection.keyId ?? ""}`}
        relay={relayKeys}
        sections={sections}
      />
    ) : null;

  if (sortedProviders.length === 0 && !dshAccountCard) {
    return (
      <div className="space-y-4">
        {keyPicker}
        {piStateErrorNotice}
        {liveConfigErrorNotice}
        {unreadableNotice}
        <ProviderEmptyState
          relayStart={relayStart}
          appId={appId}
          onCreate={appHas(appId, "piFamily") ? undefined : onCreate}
          onImport={
            appHas(appId, "manualSetup") ||
            appHas(appId, "piFamily") ||
            appId === "mcode" ||
            appId === "kimi" ||
            appId === "dsh" ||
            appId === "workbuddy" ||
            appId === "codebuddy"
              ? undefined
              : () => importMutation.mutate()
          }
        />
      </div>
    );
  }

  // 「当前」只用来决定官方订阅 / OAuth 额度自动刷新：Pi 没有当前项，OMO / Hermes 各看自己的当前项；
  // Copilot CLI 没有「启用」，只有官方卡有额度，额度一律照常显示
  const isCurrentFor = (provider: Provider) => {
    if (appHas(appId, "manualSetup") || appHas(appId, "piFamily")) return false;
    if (appId === "copilot") return true;
    if (provider.category === "omo") return provider.id === currentOmoId;
    if (provider.category === "omo-slim")
      return provider.id === currentOmoSlimId;
    if (appId === "hermes") return provider.id === hermesModelConfig?.provider;
    return provider.id === currentProviderId;
  };

  // onSwitch applies the provider in the active mode.
  const canReenableCloudRelay =
    !appHas(appId, "manualSetup") &&
    (!switchMode || switchMode.view === switchMode.active);

  const renderCard = (provider: Provider, presentation: CardPresentation) => {
    const keyId = cloudRelayGroupEditor?.keyByProvider.get(provider.id);
    return (
      <SortableProviderCard
        key={provider.id}
        provider={provider}
        appId={appId}
        recommended={
          cloudRelayCardGroup(provider, recommendedProviderIds) ===
          "recommended"
        }
        presentation={
          canReenableCloudRelay &&
          !provider.meta?.cloudrelay?.detached &&
          isCloudRelayReenableReason(
            provider.meta?.cloudrelay?.activationDisabledReason,
          )
            ? {
                ...presentation,
                menuItems: [
                  {
                    key: "reenableCloudRelay",
                    label: t("cloudrelay.reenable"),
                    onSelect: () => onSwitch(provider),
                  },
                  ...(presentation.menuItems ?? []),
                ],
              }
            : presentation
        }
        isCurrent={isCurrentFor(provider)}
        onEdit={onEdit}
        onDelete={onDelete}
        onDuplicate={onDuplicate}
        onConfigureUsage={
          onConfigureUsage ? (item) => onConfigureUsage(item) : () => undefined
        }
        onOpenWebsite={onOpenWebsite}
        onCloudUsage={
          keyId && cloudRelayGroupEditor?.openUsage
            ? () => cloudRelayGroupEditor.openUsage?.(keyId)
            : undefined
        }
        onSelectGroup={
          keyId && cloudRelayGroupEditor
            ? () => cloudRelayGroupEditor.open(keyId)
            : undefined
        }
        // Copilot CLI 官方卡的「打开终端」已经是主按钮，「更多」菜单里不再重复
        onOpenTerminal={
          appId === "copilot" && isOfficialAccount(appId, provider)
            ? undefined
            : onOpenTerminal
        }
        onTest={appHas(appId, "manualSetup") ? undefined : handleTest}
        isTesting={isChecking(provider.id)}
      />
    );
  };

  // 搜索框放在列表上方第一行的最右端，不盖住卡片、打开时卡片也不下移
  const searchField = (
    <AnimatePresence>
      {isSearchOpen && (
        <motion.div
          key="provider-search"
          initial={{ opacity: 0, x: 8 }}
          animate={{ opacity: 1, x: 0 }}
          exit={{ opacity: 0, x: 8 }}
          transition={{ duration: 0.15, ease: "easeOut" }}
          className="relative flex w-64 min-w-[10rem] shrink items-center"
        >
          <Search className="pointer-events-none absolute start-2.5 top-1/2 h-4 w-4 -translate-y-1/2 text-fg-3" />
          <Input
            ref={searchInputRef}
            value={searchTerm}
            onChange={(event) => setSearchTerm(event.target.value)}
            placeholder={t("provider.searchPlaceholder", {
              defaultValue: "Search name, notes, or URL...",
            })}
            aria-label={t("provider.searchAriaLabel", {
              defaultValue: "Search providers",
            })}
            title={`${t("provider.searchScopeHint", {
              defaultValue:
                "Matches provider name, notes, website, and API address.",
            })} ${t("provider.searchCloseHint", {
              defaultValue: "Press Esc to close",
            })}`}
            className={searchTerm ? "pe-[5.5rem] ps-8" : "pe-9 ps-8"}
          />
          {searchTerm && (
            <Button
              variant="quiet"
              size="compact"
              className="absolute end-8 top-1/2 h-6 -translate-y-1/2 px-1.5"
              onClick={() => setSearchTerm("")}
            >
              {t("common.clear", { defaultValue: "Clear" })}
            </Button>
          )}
          <Button
            variant="quiet"
            size="icon-compact"
            className="absolute end-1 top-1/2 h-6 w-6 -translate-y-1/2"
            onClick={() => setIsSearchOpen(false)}
            aria-label={t("provider.searchCloseAriaLabel", {
              defaultValue: "Close provider search",
            })}
          >
            <X className="h-3.5 w-3.5" />
          </Button>
        </motion.div>
      )}
    </AnimatePresence>
  );

  const showAvailability =
    relayKeys?.app === appId &&
    filteredProviders.some(
      (provider) => cloudRelayCardGroup(provider) !== "other",
    );
  const renderSectionTitle = (section: ProviderSection) => (
    <div className="flex items-center gap-1 text-caption font-semibold text-fg-2">
      <h2 className="m-0 text-caption font-semibold">{section.title}</h2>
      {section.help && (
        <HelpTip title={section.help.title}>{section.help.body}</HelpTip>
      )}
      {section.note && (
        <span className="ms-1 font-normal text-fg-3">{section.note}</span>
      )}
    </div>
  );

  // 没有模式行的应用：第一个分组标题和搜索框同一行。这一行一直在（搜不到结果时只剩搜索框），
  // 输入框在树里的位置不变，打字中途不会因为结果清空被重新挂载而丢焦点
  const hostedSearch = searchSlot !== undefined;
  const leadSection = displaySections[0];
  const liftLeadTitle =
    !hostedSearch &&
    Boolean(leadSection?.title) &&
    (filteredProviders.length > 0 || showDshAccountCard);
  const showListHeader =
    !hostedSearch && (Boolean(leadSection?.title) || isSearchOpen);

  return (
    <div className="space-y-4">
      {keyPicker}
      {piStateErrorNotice}
      {liveConfigErrorNotice}
      {unreadableNotice}
      {!searchKeyword && relayStart}
      {searchSlot && createPortal(searchField, searchSlot)}
      {cursorSetupProvider && (
        <CursorSetupDialog
          key={cursorSetupProvider.id}
          provider={cursorSetupProvider}
          onClose={() => setCursorSetupId(null)}
        />
      )}
      {showListHeader && (
        <div
          className={cn(
            "flex min-h-8 items-center gap-3",
            liftLeadTitle && "-mb-2",
          )}
        >
          <div className="min-w-0 flex-1">
            {liftLeadTitle && renderSectionTitle(leadSection)}
          </div>
          {searchField}
        </div>
      )}

      {filteredProviders.length === 0 && !showDshAccountCard ? (
        <div className="rounded-panel border border-dashed border-border px-6 py-8 text-center text-body text-fg-2">
          {t("provider.noSearchResults", {
            defaultValue: "No providers match your search.",
          })}
        </div>
      ) : (
        <GroupAvailabilityScope
          status={showAvailability ? relayKeys?.status : undefined}
        >
          <DndContext
            sensors={sensors}
            modifiers={verticalDragModifiers}
            collisionDetection={closestCenter}
            onDragEnd={handleDisplayedDragEnd}
          >
            {displaySections.map((section, index) => {
              const hasGroups = section.items.some(
                ({ provider }) => cloudRelayCardGroup(provider) !== "other",
              );
              return (
                <section key={section.key} className="space-y-2">
                  {section.title && !(index === 0 && liftLeadTitle) && (
                    <div className="pt-1">{renderSectionTitle(section)}</div>
                  )}
                  {section.key === "added" &&
                    showDshAccountCard &&
                    dshAccountCard && (
                      <DshAccountCard status={dshAccountCard} />
                    )}
                  {section.items.length === 0 &&
                    section.emptyText &&
                    !(section.key === "added" && showDshAccountCard) && (
                      <div className="rounded-panel border border-dashed border-border px-4 py-3 text-caption text-fg-3">
                        {section.emptyText}
                      </div>
                    )}
                  {section.items.length > 0 && (
                    <div className="provider-list border-y border-border bg-surface">
                      <div
                        aria-hidden="true"
                        className="provider-list-grid provider-list-heading border-b border-border bg-subtle px-3 py-2 text-caption font-medium text-fg-2"
                        data-provider-group={hasGroups || undefined}
                      >
                        <span className="provider-list-name ps-16">
                          {t("usage.provider")}
                        </span>
                        {hasGroups && (
                          <span className="provider-list-group">
                            {t("cloudrelay.badges.group")}
                            <GroupMeterHeading />
                          </span>
                        )}
                        <span className="provider-list-actions justify-self-end pe-1">
                          {t("common.actions")}
                        </span>
                      </div>
                      <ProviderSectionRows
                        key={appId}
                        app={appId}
                        section={section}
                        searching={!!searchKeyword}
                        renderItem={({ provider, presentation }) =>
                          renderCard(provider, presentation)
                        }
                      />
                    </div>
                  )}
                </section>
              );
            })}
          </DndContext>
        </GroupAvailabilityScope>
      )}
    </div>
  );
}

interface SortableProviderCardProps {
  provider: Provider;
  appId: AppId;
  presentation: CardPresentation;
  isCurrent: boolean;
  recommended: boolean;
  onEdit: (provider: Provider) => void;
  onDelete: (provider: Provider) => void;
  onDuplicate: (provider: Provider) => void;
  onConfigureUsage: (provider: Provider) => void;
  onOpenWebsite: (url: string) => void;
  onSelectGroup?: () => void;
  onCloudUsage?: () => void;
  onOpenTerminal?: (provider: Provider) => void;
  onTest?: (provider: Provider) => void;
  isTesting: boolean;
}

function SortableProviderCard(props: SortableProviderCardProps) {
  const {
    setNodeRef,
    attributes,
    listeners,
    transform,
    transition,
    isDragging,
  } = useSortable({ id: props.provider.id });

  const style: CSSProperties = {
    transform: CSS.Translate.toString(transform),
    transition,
    position: "relative",
    zIndex: isDragging ? 10 : undefined,
  };

  return (
    <div role="listitem" ref={setNodeRef} style={style}>
      <ProviderCard
        {...props}
        dragHandleProps={{ attributes, listeners, isDragging }}
      />
    </div>
  );
}
