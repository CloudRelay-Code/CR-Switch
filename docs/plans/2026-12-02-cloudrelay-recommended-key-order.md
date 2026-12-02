# CloudRelay 推荐 API Key 排序 Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在各客户端的供应商列表中，让推荐的 CloudRelay API Key 排在同一分区内未获推荐的 CloudRelay Key 前面。

**Architecture:** `ProviderList` 按现有推荐集合重新排列各分区内由 CloudRelay 托管的卡片位置。排序只影响渲染，同组拖拽仍使用 `useDragSort` 保存手动顺序。故障转移队列继续使用实际队列的优先级。

**Tech Stack:** React 18、TypeScript、dnd-kit、Vitest、React Testing Library、pnpm。

---

## 已确认行为

- 调整各客户端的供应商列表。切换式入口和共存式入口共用 `ProviderList`。
- 按现有「推荐」星标决定顺序。兼容性使用客户端实际生效模式的结果。已有导入卡片会随同步、切换生效模式和到期更新。
- 保留现有分区。推荐和未推荐的 CloudRelay 托管 Key 各自沿用原相对顺序，并占用该分区原有的 CloudRelay 托管卡片位置。官方账号、自建供应商和脱管卡片的位置由原列表决定。
- 故障转移分区按实际队列顺序显示 `P1`、`P2`，聚合默认供应商仍在默认分区。CloudRelay API 总览沿用目录顺序。
- 搜索先筛选卡片，再排列各分区内可见的 CloudRelay 托管卡片。匹配范围和分区计数沿用现有逻辑。
- 同一可见分区同时包含推荐和未推荐的托管 Key 时，推荐 Key、未推荐托管 Key、其他卡片分别支持组内拖拽。涉及该分区的跨组或跨分区放置回到原位。其他分区及队列的手动排序继续走现有路径。
- 同步、到期和切换视图触发的自动排序只读取现有状态。手动排序由现有 `updateSortOrder` 保存，切换或启用供应商仍由用户操作。

以本地 `main@eb060d1f` 为基线。在 `.worktrees/cloudrelay-recommended-key-order` 的 `cr/cloudrelay-recommended-key-order` 分支执行。执行时使用 @superpowers:test-driven-development 和 @superpowers:verification-before-completion。

两类列表都已有 `recommendedProviderIds` 数据。`App` 负责推荐和到期更新，`ProviderList` 负责过滤、分区和卡片。`sortIndex` 同时用于手动排序和故障转移。 [App.tsx](../../src/App.tsx) · [ProviderList.tsx](../../src/components/providers/ProviderList.tsx) · [failover.rs](../../src-tauri/src/database/dao/failover.rs)

基线的七个测试文件共 155 项通过。已在临时副本按下文验证，加入回归测试后旧代码有 4 项失败，套用计划中的改动后 158 项通过，`pnpm typecheck` 通过。

## 任务 1　让一次组内拖拽只移动该组占用的原位置

**文件**

- 修改 `src/hooks/useDragSort.ts` 的 `handleDragEnd`。
- 测试 `tests/hooks/useDragSort.test.tsx`。

### 1.1　添加拖拽保存回归测试

在 `useDragSort.test.tsx` 导入 `import type { DragEndEvent } from "@dnd-kit/core";`。在成功拖拽的现有测试之后添加。

```tsx
it("reorders only the saved slots of the supplied group", async () => {
  updateSortOrderMock.mockResolvedValue(true);
  const { wrapper } = createWrapper();
  const { result } = renderHook(() => useDragSort(mockProviders, "claude"), {
    wrapper,
  });
  const group = new Set(["b", "c"]);

  await act(async () => {
    await result.current.handleDragEnd(
      { active: { id: "c" }, over: { id: "b" } } as DragEndEvent,
      group,
    );
  });

  expect(updateSortOrderMock).toHaveBeenCalledWith(
    [
      { id: "c", sortIndex: 0 },
      { id: "a", sortIndex: 1 },
      { id: "b", sortIndex: 2 },
    ],
    "claude",
  );

  updateSortOrderMock.mockClear();
  await act(async () => {
    await result.current.handleDragEnd(
      { active: { id: "b" }, over: { id: "a" } } as DragEndEvent,
      group,
    );
  });
  expect(updateSortOrderMock).not.toHaveBeenCalled();
});
```

### 1.2　确认回归测试失败

```bash
pnpm test:unit tests/hooks/useDragSort.test.tsx -t "saved slots"
```

预期失败。现有拖拽对整个列表使用 `arrayMove`，提交 `c, b, a`，测试期望 `c, a, b`。

### 1.3　用原排序计算可移动的位置

在 `useDragSort.ts` 中把 `handleDragEnd` 回调的参数和开头替换为以下内容。`const updates = reordered.map(...)` 及其之后的保存逻辑继续使用。

```ts
async (event: DragEndEvent, groupIds?: ReadonlySet<string>) => {
  const { active, over } = event;
  if (!over || active.id === over.id) {
    return;
  }

  const group = groupIds
    ? sortedProviders.filter((provider) => groupIds.has(provider.id))
    : sortedProviders;
  const oldIndex = group.findIndex((provider) => provider.id === active.id);
  const newIndex = group.findIndex((provider) => provider.id === over.id);
  if (oldIndex === -1 || newIndex === -1) {
    return;
  }

  const moved = arrayMove(group, oldIndex, newIndex);
  let groupIndex = 0;
  const reordered = groupIds
    ? sortedProviders.map((provider) => {
        if (!groupIds.has(provider.id)) return provider;
        return moved[groupIndex++];
      })
    : moved;
```

### 1.4　运行拖拽测试

```bash
pnpm test:unit tests/hooks/useDragSort.test.tsx
```

预期全部通过。现有全列表排序、无效目标和保存失败用例继续通过。

### 1.5　格式化拖拽改动

```bash
pnpm exec prettier --write src/hooks/useDragSort.ts tests/hooks/useDragSort.test.tsx
```

### 1.6　提交组内拖拽能力

```bash
git add src/hooks/useDragSort.ts tests/hooks/useDragSort.test.tsx
git commit -m "refactor(providers): support scoped drag sorting"
```

## 任务 2　在供应商分区内呈现推荐优先

**文件**

- 修改 `src/components/providers/ProviderList.tsx` 中的分区呈现、推荐星标和拖拽派发。
- 测试 `tests/components/ProviderList.test.tsx`。调用方和推荐来源的回归测试在 `tests/components/SwitchModePanel.test.tsx`、`tests/integration/App.test.tsx` 和 `tests/hooks/useCloudRelayExpiry.test.tsx`。

### 2.1　添加列表顺序和拖放测试

在 `ProviderList.test.tsx` 增加 `DragEndEvent` 和 `ComponentProps` 类型导入。与现有 dnd-kit 模拟一起增加下面的代码，让测试调用实际传给 `DndContext` 的回调。在 `beforeEach` 中清除 `dragEndSpy`。

```tsx
import type { DragEndEvent } from "@dnd-kit/core";
import { useState, type ComponentProps, type ReactElement } from "react";

const dragEndSpy =
  vi.fn<(handler: ((event: DragEndEvent) => void) | undefined) => void>();

vi.mock("@dnd-kit/core", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@dnd-kit/core")>();
  return {
    ...actual,
    DndContext: (props: ComponentProps<typeof actual.DndContext>) => {
      dragEndSpy(props.onDragEnd);
      return <actual.DndContext {...props} />;
    },
  };
});

const cardOrder = () =>
  screen
    .getAllByTestId(/^provider-card-/)
    .map((card) => card.dataset.testid?.slice("provider-card-".length));

function dropProvider(activeId: string, targetId: string) {
  const handler = dragEndSpy.mock.lastCall?.[0];
  expect(handler).toBeTypeOf("function");
  handler?.({
    active: { id: activeId },
    over: { id: targetId },
  } as DragEndEvent);
}
```

将现有 `recommends every matching attached CloudRelay card in the existing order` 用例替换为以下测试。

```tsx
it("prioritizes only attached CloudRelay cards and updates their order", () => {
  const providers = [
    createProvider({ id: "ordinary" }),
    createProvider({
      id: "cr-unmatched-1",
      name: "Search Relay Standard",
      meta: { cloudrelay: {} },
    }),
    createProvider({
      id: "cr-a",
      name: "Search Relay Recommended",
      meta: { cloudrelay: {} },
    }),
    createProvider({
      id: "cr-detached",
      meta: { cloudrelay: { detached: true } },
    }),
    createProvider({ id: "cr-unmatched-2", meta: { cloudrelay: {} } }),
    createProvider({ id: "cr-b", meta: { cloudrelay: {} } }),
  ];
  const handleDragEnd = vi.fn();
  useDragSortMock.mockReturnValue({
    sortedProviders: providers,
    sensors: [],
    handleDragEnd,
  });
  const ui = (recommendedProviderIds: ReadonlySet<string>) => (
    <ProviderList
      {...baseProps}
      appId="codex"
      switchMode={switchMode()}
      providers={Object.fromEntries(
        providers.map((provider) => [provider.id, provider]),
      )}
      recommendedProviderIds={recommendedProviderIds}
    />
  );
  const { queryClient, rerender } = renderWithQueryClient(
    ui(new Set(["cr-a", "cr-b", "cr-detached", "ordinary"])),
  );
  const refreshRecommendations = (ids: ReadonlySet<string>) => {
    rerender(
      <QueryClientProvider client={queryClient}>{ui(ids)}</QueryClientProvider>,
    );
  };

  expect(cardOrder()).toEqual([
    "ordinary",
    "cr-a",
    "cr-b",
    "cr-detached",
    "cr-unmatched-1",
    "cr-unmatched-2",
  ]);
  expect(lastProps("cr-a")?.recommended).toBe(true);
  expect(lastProps("cr-b")?.recommended).toBe(true);
  for (const id of ["ordinary", "cr-detached", "cr-unmatched-1"]) {
    expect(lastProps(id)?.recommended).toBe(false);
  }
  expect(handleDragEnd).not.toHaveBeenCalled();

  dropProvider("cr-a", "cr-unmatched-1");
  dropProvider("cr-a", "ordinary");
  expect(handleDragEnd).not.toHaveBeenCalled();
  dropProvider("cr-b", "cr-a");
  expect(handleDragEnd).toHaveBeenCalledTimes(1);
  expect(handleDragEnd).toHaveBeenCalledWith(
    expect.objectContaining({ active: { id: "cr-b" }, over: { id: "cr-a" } }),
    new Set(["cr-a", "cr-b"]),
  );
  handleDragEnd.mockClear();

  refreshRecommendations(new Set(["cr-b"]));
  expect(cardOrder()).toEqual([
    "ordinary",
    "cr-b",
    "cr-unmatched-1",
    "cr-detached",
    "cr-a",
    "cr-unmatched-2",
  ]);
  expect(lastProps("cr-a")?.recommended).toBe(false);
  refreshRecommendations(new Set());
  expect(cardOrder()).toEqual(providers.map(({ id }) => id));

  refreshRecommendations(new Set(["cr-a", "cr-b"]));
  fireEvent.keyDown(window, { key: "f", ctrlKey: true });
  fireEvent.change(screen.getByRole("textbox", { name: "Search providers" }), {
    target: { value: "search relay" },
  });
  expect(cardOrder()).toEqual(["cr-a", "cr-unmatched-1"]);
  expect(handleDragEnd).not.toHaveBeenCalled();
});
```

### 2.2　覆盖真实队列和共存式分区

在 `ProviderList.test.tsx` 的 `describe("ProviderList Component", ...)` 中添加以下两条用例。它们沿用该文件现有的 `baseProps` 和 `switchMode`。

```tsx
it("keeps failover priority and sorts only the candidates outside the queue", () => {
  const providers = [
    "queue-ordinary",
    "queue-rec",
    "rest-ordinary",
    "rest-rec",
  ].map((id) => createProvider({ id, meta: { cloudrelay: {} } }));
  const handleDragEnd = vi.fn();
  useDragSortMock.mockReturnValue({
    sortedProviders: providers,
    sensors: [],
    handleDragEnd,
  });
  renderWithQueryClient(
    <ProviderList
      {...baseProps}
      appId="codex"
      providers={Object.fromEntries(providers.map((item) => [item.id, item]))}
      recommendedProviderIds={new Set(["queue-rec", "rest-rec"])}
      switchMode={switchMode({
        active: "route",
        view: "route",
        routeId: "queue-ordinary",
        failoverOn: true,
        queue: ["queue-ordinary", "queue-rec"],
      })}
    />,
  );

  expect(cardOrder()).toEqual([
    "queue-ordinary",
    "queue-rec",
    "rest-rec",
    "rest-ordinary",
  ]);
  expect(lastProps("queue-ordinary")?.presentation.chips).toContainEqual(
    expect.objectContaining({ key: "priority", label: "P1" }),
  );
  expect(lastProps("queue-rec")?.presentation.chips).toContainEqual(
    expect.objectContaining({ key: "priority", label: "P2" }),
  );
  expect(lastProps("queue-rec")?.recommended).toBe(true);
  expect(handleDragEnd).not.toHaveBeenCalled();
  dropProvider("rest-rec", "queue-rec");
  expect(handleDragEnd).not.toHaveBeenCalled();
  dropProvider("queue-rec", "queue-ordinary");
  expect(handleDragEnd).toHaveBeenCalledWith(
    expect.objectContaining({
      active: { id: "queue-rec" },
      over: { id: "queue-ordinary" },
    }),
    undefined,
  );
});

it("keeps installed and available Kimi providers in their own sections", () => {
  const providers = [
    createProvider({ id: "available-ordinary", meta: { cloudrelay: {} } }),
    createProvider({
      id: "installed-ordinary",
      meta: { cloudrelay: {}, liveConfigManaged: true },
    }),
    createProvider({ id: "available-rec", meta: { cloudrelay: {} } }),
    createProvider({
      id: "installed-rec",
      meta: { cloudrelay: {}, liveConfigManaged: true },
    }),
  ];
  useDragSortMock.mockReturnValue({
    sortedProviders: providers,
    sensors: [],
    handleDragEnd: vi.fn(),
  });
  renderWithQueryClient(
    <ProviderList
      {...baseProps}
      appId="kimi"
      providers={Object.fromEntries(providers.map((item) => [item.id, item]))}
      recommendedProviderIds={new Set(["available-rec", "installed-rec"])}
    />,
  );

  expect(cardOrder()).toEqual([
    "installed-rec",
    "installed-ordinary",
    "available-rec",
    "available-ordinary",
  ]);
});
```

### 2.3　确认列表回归测试失败

```bash
pnpm test:unit tests/components/ProviderList.test.tsx
```

预期三条新断言因实际仍是原卡片顺序而失败。其余用例继续通过。

### 2.4　重排卡片并限制受推荐影响的拖放

把 `type DragEndEvent` 加到 `ProviderList.tsx` 中已有的 `@dnd-kit/core` 导入。紧接 `verticalDragModifiers` 添加。

```ts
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

    for (const group of Object.values(groups)) {
      const ids = new Set(group.map(({ provider }) => provider.id));
      for (const id of ids) dragGroups.set(id, ids);
    }

    const items = [...section.items];
    [...groups.recommended, ...groups.imported].forEach((item, index) => {
      items[cloudRelaySlots[index]] = item;
    });
    return { ...section, items };
  });

  return { sections: orderedSections, dragGroups };
}
```

在现有 `sections` 的 `useMemo` 后增加以下代码。

```tsx
const { sections: displaySections, dragGroups } = useMemo(
  () => orderCloudRelaySections(sections, recommendedProviderIds),
  [sections, recommendedProviderIds],
);

const handleDisplayedDragEnd = (event: DragEndEvent) => {
  const { active, over } = event;
  if (!over || active.id === over.id) return;

  const group = dragGroups.get(String(active.id));
  if (group !== dragGroups.get(String(over.id))) return;
  void handleDragEnd(event, group);
};
```

在 `renderCard` 将 `recommended` 的表达式替换为下面的共享判定。

```tsx
recommended={
  cloudRelayCardGroup(provider, recommendedProviderIds) === "recommended"
}
```

在列表 JSX 将 `sections[0]` 改为 `displaySections[0]`，将 `DndContext` 的 `onDragEnd` 改为 `handleDisplayedDragEnd`，将 `sections.map` 改为 `displaySections.map`。`SortableContext` 的 ID 和卡片渲染都继续从同一个 `section.items` 读取。

### 2.5　运行推荐、排序和分区回归测试

```bash
pnpm test:unit tests/components/ProviderList.test.tsx tests/hooks/useDragSort.test.tsx tests/components/SwitchModePanel.test.tsx tests/integration/App.test.tsx tests/components/CloudRelayPage.test.tsx tests/lib/cloudrelayRecommendations.test.ts tests/hooks/useCloudRelayExpiry.test.tsx
```

预期七个测试文件全部通过。确认推荐集合变化会重新渲染排序，空集合恢复手动顺序，队列继续按 `P1/P2` 显示。总览页原目录顺序的断言继续通过。

### 2.6　检查类型和改动格式

```bash
pnpm typecheck
pnpm exec prettier --write src/components/providers/ProviderList.tsx tests/components/ProviderList.test.tsx
git diff --check
```

预期类型检查及空白检查退出码为 `0`。检查 `git diff` 中的变化只包含客户端供应商列表、拖拽保存和测试。

### 2.7　提交列表排序

```bash
git add src/components/providers/ProviderList.tsx tests/components/ProviderList.test.tsx
git commit -m "feat(cloudrelay): prioritize recommended provider keys"
```

## 执行记录

- `2239ba15` 增加按组保存拖拽顺序的能力。回归测试复现了旧保存顺序，再通过 8 项拖拽测试。
- `b91086c3` 接入推荐优先显示。修改实现前，供应商列表的 3 项顺序断言如预期失败。实现后，计划内的 158 项关联测试通过。
- `pnpm test:unit --minWorkers=2 --maxWorkers=6 --reporter=dot` 通过 369 个文件中的 4,914 项测试。`pnpm typecheck`、`pnpm build:renderer`、变更文件的 Prettier 检查和 `git diff --check` 均通过。
- Chromium 使用真实列表、到期计时和 dnd-kit 组件，配合合成 Key 与模拟 Tauri IPC。推荐到期和鼠标跨组放置均未发起排序写入。键盘组内拖拽发起一次保存请求，其他卡片的保存位置保持原样。
