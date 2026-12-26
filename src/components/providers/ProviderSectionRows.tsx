import { useId, useState, type ReactNode } from "react";
import {
  SortableContext,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { ChevronRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { AppId } from "@/lib/api";
import {
  preferredFamily,
  type ProviderFamily,
} from "@/lib/cloudrelay/providerFamilies";
import type { ProviderSection } from "./presentation";

type Items = ProviderSection["items"];
type DisplaySection = ProviderSection & {
  groups?: {
    family?: ProviderFamily;
    pinned: Items;
    recommended: Items;
    others: Items;
    preview: ProviderFamily[];
  };
};

/** 只分展示组。队列、聚合成员和默认项有自己的业务顺序。 */
export function groupProviderSections(
  sections: ProviderSection[],
  app: AppId,
  families: ReadonlyMap<string, ProviderFamily | undefined>,
  currentId: string | null,
  recommendedIds?: ReadonlySet<string>,
) {
  const family = preferredFamily(app);
  const dragGroups = new Map<string, ReadonlySet<string>>();
  const displaySections = sections.map((section): DisplaySection => {
    if (
      (!family && !section.readyTitle) ||
      ["queue", "default", "members"].includes(section.key)
    ) {
      return section;
    }
    const pinned: Items = [];
    const recommended: Items = [];
    const others: Items = [];
    const preview = new Set<ProviderFamily>();
    for (const item of section.items) {
      const { provider, presentation } = item;
      const relay = provider.meta?.cloudrelay;
      const model = families.get(provider.id);
      // 托管供应商还必须通过 Key 的有效期、启用和客户端兼容性检查。
      const matches =
        relay && !relay.detached && recommendedIds
          ? recommendedIds.has(provider.id) && (!model || model === family)
          : model === family;
      if (
        (section.readyTitle || matches) &&
        !relay?.activationDisabledReason &&
        !presentation.dim
      ) {
        recommended.push(item);
      } else if (presentation.tone || provider.id === currentId) {
        pinned.push(item);
      } else {
        others.push(item);
        if (model) preview.add(model);
      }
    }
    if (!recommended.length && !pinned.length) return section;

    // 仅允许在同一展示组里交换原始排序槽位，避免拖动越过折叠行。
    for (const group of [pinned, recommended, others]) {
      const ids = new Set(group.map(({ provider }) => provider.id));
      for (const id of ids) dragGroups.set(id, ids);
    }
    if (!recommended.length)
      return { ...section, items: [...pinned, ...others] };
    return {
      ...section,
      groups: { family, pinned, recommended, others, preview: [...preview] },
    };
  });
  return { displaySections, dragGroups };
}

export function ProviderSectionRows({
  section,
  app,
  searching,
  renderItem,
}: {
  section: DisplaySection;
  app: AppId;
  searching: boolean;
  renderItem: (item: Items[number]) => ReactNode;
}) {
  const { t, i18n } = useTranslation();
  const regionId = useId();
  const storageKey = `cc-switch.providers.showOthers.${app}.${section.key}`;
  // 父组件按应用和分区提供 key，切换应用时不会短暂沿用上一页的展开状态。
  const [expanded, setExpanded] = useState(() => {
    try {
      return localStorage.getItem(storageKey) === "1";
    } catch {
      return false;
    }
  });
  const toggle = () => {
    setExpanded(!expanded);
    try {
      if (expanded) localStorage.removeItem(storageKey);
      else localStorage.setItem(storageKey, "1");
    } catch {
      // 禁用本地存储时仍可在当前列表展开。
    }
  };
  const listLabel = section.title ?? t("usage.provider");
  const rows = (items: Items, label = listLabel) =>
    items.length > 0 && (
      <SortableContext
        items={items.map(({ provider }) => provider.id)}
        strategy={verticalListSortingStrategy}
      >
        <div role="list" aria-label={label} className="divide-y divide-border">
          {items.map(renderItem)}
        </div>
      </SortableContext>
    );
  if (!section.groups) return rows(section.items);
  const { family, pinned, recommended, others, preview } = section.groups;
  if (searching) return rows([...pinned, ...recommended, ...others]);
  const recommendation =
    section.readyTitle ?? t("provider.recommendedFamily", { family });
  const otherLabel = t("provider.otherProviders");
  const count = (total: number) => (
    <span className="shrink-0 text-caption font-normal tabular-nums text-fg-2">
      {t("provider.providerCount", { total })}
    </span>
  );
  return (
    <>
      {rows(pinned)}
      <div className={pinned.length ? "border-t border-border" : undefined}>
        <h3 className="m-0 flex items-center gap-2 border-b border-border px-3 py-2 text-caption font-medium text-fg-2">
          {recommendation}
          {count(recommended.length)}
        </h3>
        {rows(recommended, recommendation)}
      </div>
      {others.length > 0 && (
        <>
          <button
            type="button"
            aria-expanded={expanded}
            aria-controls={regionId}
            onClick={toggle}
            className="group flex min-h-10 w-full items-center gap-2 border-t border-border px-3 py-2 text-start text-caption font-medium text-fg-1 hover:bg-subtle focus-visible:outline focus-visible:-outline-offset-2 focus-visible:outline-ring motion-safe:transition-colors"
          >
            <ChevronRight
              aria-hidden
              className="size-4 shrink-0 text-fg-2 group-aria-expanded:rotate-90 motion-safe:transition-transform motion-safe:duration-150"
            />
            <span className="shrink-0">{otherLabel}</span>
            {count(others.length)}
            {!expanded && preview.length > 0 && (
              <span className="ms-1 truncate font-normal text-fg-2">
                {preview.join(
                  i18n.language.startsWith("zh") || i18n.language === "ja"
                    ? "、"
                    : ", ",
                )}
              </span>
            )}
          </button>
          <div
            id={regionId}
            hidden={!expanded}
            className="border-t border-border"
          >
            {expanded && rows(others, otherLabel)}
          </div>
        </>
      )}
    </>
  );
}
