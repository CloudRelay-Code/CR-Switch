# CloudRelay API Key 推荐与平台徽章 Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在 CR-Switch 的 CloudRelay API 列表突出显示适合指定客户端的 Key，并通过品牌图标、文字和配色区分 Key 所属平台。

**Architecture:** React 以同步返回的 `group.platform` 和每个客户端的 `compatible` 计算推荐，在原有 Key 卡片和客户端入口上显示结果。CloudRelay API 页和已导入的供应商卡片共用 `CloudRelayKeyBadges`，用本地品牌资产复现参考页的辨识度。进入全局页时重读本地兼容性，页面保持打开时在最近的 Key 到期点更新状态。

**Tech Stack:** React 18、TypeScript、Tailwind CSS、i18next、Tauri IPC、TanStack Query、Vitest、Testing Library、Playwright。

---

## 基线和验收规则

在 `.worktrees/cloudrelay-key-recommendations` 的 `feat/cloudrelay-key-recommendations` 执行。分支从 CR-Switch `e5f16016` 创建。执行时使用 @superpowers:test-driven-development、@frontend-design、@webapp-testing 和 @superpowers:verification-before-completion。

| 客户端         | `AppId`          | CloudRelay 分组平台 |
| -------------- | ---------------- | ------------------- |
| Claude Code    | `claude`         | `anthropic`         |
| Claude Desktop | `claude-desktop` | `anthropic`         |
| Codex          | `codex`          | `openai`            |
| Gemini CLI     | `gemini`         | `gemini`            |
| Grok Build     | `grokbuild`      | `grok`              |
| Kimi Code      | `kimi`           | `kimi`              |
| DSH            | `dsh`            | `deepseek`          |
| Z Code         | `zcode`          | `zhipu`             |

- 全局 **CloudRelay API** 列表中，Key 状态为 `active`、未到期、分组平台精确匹配且对应客户端 `compatible === true` 时才显示推荐。整卡使用应用强调色，各匹配的客户端入口都显示「推荐」。其他兼容入口继续显示，`requiresRouting` 继续显示路由提示。
- 同平台符合条件的 Key 全部高亮，沿用原列表顺序和搜索。继续显示名称、分组、平台和基础倍率，包括 `0×`。复制和客户端跳转沿用现有显式操作，启用仍由用户在客户端页完成。
- 页面依赖已有兼容性结果。`composite` 是独立平台。缺少分组或对应客户端兼容记录时照常显示 Key，推荐集合为空。
- 品牌配色参照 `sub2api_cloudrelay` 的 `1957b4993`。桌面表格和窄屏卡片共用 `GroupBadge`，普通分组用 14 px 平台标识、品牌色文字及浅底。CR-Switch 使用原有圆角和组件间距，保留可见平台名，在深色主题里采用相应高对比文字。[参考页面](/home/dev/code/sub2api_cloudrelay/frontend/src/views/user/KeysView.vue:170) · [参考配色](/home/dev/code/sub2api_cloudrelay/frontend/src/components/common/GroupBadge.vue:192) · [图标尺寸](/home/dev/code/sub2api_cloudrelay/frontend/src/components/common/PlatformIcon.vue:102)
- 平台由已同步的 Key 分组给出，Tauri 根据分组限制、本地路由模式、凭据状态和模型目录返回 `clients`。推荐直接读取这些公开元数据。[数据解析](../../src-tauri/src/services/cloudrelay/catalog.rs) · [兼容结果](../../src-tauri/src/services/cloudrelay/providers.rs) · [状态命令](../../src-tauri/src/commands/cloudrelay.rs)

## 任务 1　给 Key 的平台徽章增加品牌图标和配色

- 修改 `src/components/cloudrelay/CloudRelayKeyBadges.tsx:1`、`src/components/cloudrelay/CloudRelayPage.tsx:49`。
- 修改 `src/i18n/locales/{de,en,ja,ko,ru,tr,zh,zh-TW}.json` 的 `cloudrelay` 对象。文件逐个列在下表。
- 测试 `tests/components/CloudRelayKeyBadges.test.tsx`、`tests/components/CloudRelayPage.test.tsx`，并运行 `tests/components/ProviderCard.cloudRelay.test.tsx`、`tests/config/localeParity.test.ts` 和 `tests/config/localeCoverage.test.ts`。

### 1.1　添加品牌徽章和搜索的回归用例

在 `CloudRelayKeyBadges.test.tsx` 的现有 `describe` 内增加用例。将现有的 OpenAI 名称断言改为 `screen.getByText("OpenAI", { selector: "span" })`，使断言针对可见的徽章文字。其余名称、分组、`0×` 和缺省值断言继续运行。

```tsx
it.each([
  ["anthropic", "Anthropic", "bg-amber-50", "dark:bg-amber-950/50"],
  ["openai", "OpenAI", "bg-green-50", "dark:bg-green-950/50"],
  ["gemini", "Gemini", "bg-sky-50", "dark:bg-sky-950/50"],
  ["grok", "Grok", "bg-zinc-100", "dark:bg-zinc-800"],
  ["kimi", "Kimi", "bg-pink-50", "dark:bg-pink-950/50"],
  ["deepseek", "DeepSeek", "bg-teal-50", "dark:bg-teal-950/50"],
  [
    "zhipu",
    "cloudrelay.platforms.zhipu",
    "bg-indigo-50",
    "dark:bg-indigo-950/50",
  ],
])("gives %s a recognizable platform badge", (platform, label, light, dark) => {
  render(<CloudRelayKeyBadges metadata={{ name: "Team", platform }} />);
  const badge = screen
    .getByText(label, { selector: "span" })
    .closest('[data-cloudrelay-badge="platform"]');
  expect(badge).toHaveClass(light, dark);
  expect(
    badge?.querySelector('span[aria-hidden="true"] svg'),
  ).toBeInTheDocument();
});

it.each(["future_platform", "constructor", "__proto__"])(
  "shows an unrecognized platform %s with the neutral badge",
  (platform) => {
    render(<CloudRelayKeyBadges metadata={{ name: "Team", platform }} />);
    expect(
      screen.getByText(platform).closest('[data-cloudrelay-badge="platform"]'),
    ).toHaveClass("border-border", "bg-subtle");
  },
);
```

在 `CloudRelayPage.test.tsx` 的 `describe` 内添加搜索用例。测试环境的 i18next 用键名作缺省显示值，浏览器验收覆盖实际译名。

```tsx
it("searches platform IDs as well as the displayed platform name", () => {
  render(
    <CloudRelayPage
      status={{
        ...status,
        keys: [
          ...status.keys,
          { ...status.keys[0], id: "7", name: "Coding key", platform: "zhipu" },
        ],
      }}
      onLogin={vi.fn()}
      onSync={vi.fn()}
      onLogout={vi.fn()}
      onCopy={vi.fn()}
      onOpenClient={vi.fn()}
      onManageKeys={vi.fn()}
    />,
  );
  for (const value of ["zhipu", "cloudrelay.platforms.zhipu"]) {
    fireEvent.change(screen.getByRole("searchbox"), { target: { value } });
    expect(screen.getByText("Coding key")).toBeInTheDocument();
    expect(screen.queryByText("Team key")).not.toBeInTheDocument();
  }
});
```

### 1.2　确认旧页面缺少新徽章和显示名搜索

```bash
pnpm test:unit tests/components/CloudRelayKeyBadges.test.tsx tests/components/CloudRelayPage.test.tsx
```

预期新增用例失败。旧徽章共用 teal 色，缺少 Zhipu 的翻译标签，也无法按该标签搜索。

### 1.3　增加平台样式并复用本地图标

在 `CloudRelayKeyBadges.tsx` 增加 `TFunction`、`ProviderIcon`、`ShieldCheck`、`type LucideIcon` 导入。使用下列代码替换现有 `platforms` 和 `cloudRelayPlatformName`。

```ts
interface PlatformBadgeStyle {
  name: string;
  icon: string | LucideIcon;
  color: string;
}

const platforms = new Map<string, PlatformBadgeStyle>([
  [
    "anthropic",
    {
      name: "Anthropic",
      icon: "claude",
      color:
        "border-amber-200 bg-amber-50 text-amber-800 dark:border-amber-800 dark:bg-amber-950/50 dark:text-amber-200",
    },
  ],
  [
    "antigravity",
    {
      name: "Antigravity",
      icon: "antigravity",
      color:
        "border-purple-200 bg-purple-50 text-purple-800 dark:border-purple-800 dark:bg-purple-950/50 dark:text-purple-200",
    },
  ],
  [
    "cline",
    {
      name: "Cline",
      icon: "cline",
      color:
        "border-violet-200 bg-violet-50 text-violet-800 dark:border-violet-800 dark:bg-violet-950/50 dark:text-violet-200",
    },
  ],
  [
    "command_code",
    {
      name: "Command Code",
      icon: "commandcode",
      color:
        "border-neutral-200 bg-neutral-100 text-neutral-800 dark:border-neutral-700 dark:bg-neutral-800 dark:text-neutral-200",
    },
  ],
  [
    "composite",
    {
      name: "Composite",
      icon: Layers,
      color:
        "border-cyan-200 bg-cyan-50 text-cyan-800 dark:border-cyan-800 dark:bg-cyan-950/50 dark:text-cyan-200",
    },
  ],
  [
    "deepseek",
    {
      name: "DeepSeek",
      icon: "deepseek",
      color:
        "border-teal-200 bg-teal-50 text-teal-800 dark:border-teal-800 dark:bg-teal-950/50 dark:text-teal-200",
    },
  ],
  [
    "gemini",
    {
      name: "Gemini",
      icon: "gemini",
      color:
        "border-sky-200 bg-sky-50 text-sky-800 dark:border-sky-800 dark:bg-sky-950/50 dark:text-sky-200",
    },
  ],
  [
    "grok",
    {
      name: "Grok",
      icon: "grok",
      color:
        "border-zinc-200 bg-zinc-100 text-zinc-800 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200",
    },
  ],
  [
    "kimi",
    {
      name: "Kimi",
      icon: "kimi",
      color:
        "border-pink-200 bg-pink-50 text-pink-800 dark:border-pink-800 dark:bg-pink-950/50 dark:text-pink-200",
    },
  ],
  [
    "minimax",
    {
      name: "MiniMax",
      icon: "minimax",
      color:
        "border-rose-200 bg-rose-50 text-rose-800 dark:border-rose-800 dark:bg-rose-950/50 dark:text-rose-200",
    },
  ],
  [
    "openai",
    {
      name: "OpenAI",
      icon: "openai",
      color:
        "border-green-200 bg-green-50 text-green-800 dark:border-green-800 dark:bg-green-950/50 dark:text-green-200",
    },
  ],
  [
    "opencode_go",
    {
      name: "OpenCode Go",
      icon: "opencode",
      color:
        "border-yellow-200 bg-yellow-50 text-yellow-800 dark:border-yellow-800 dark:bg-yellow-950/50 dark:text-yellow-200",
    },
  ],
  [
    "typesafe",
    {
      name: "TypeSafe",
      icon: ShieldCheck,
      color:
        "border-slate-200 bg-slate-100 text-slate-800 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200",
    },
  ],
  [
    "zhipu",
    {
      name: "Zhipu GLM",
      icon: "zhipu",
      color:
        "border-indigo-200 bg-indigo-50 text-indigo-800 dark:border-indigo-800 dark:bg-indigo-950/50 dark:text-indigo-200",
    },
  ],
]);

export function cloudRelayPlatformName(
  platform: CloudRelayKeyMetadata["platform"],
  t: TFunction,
) {
  if (!platform) return undefined;
  if (platform === "zhipu") return t("cloudrelay.platforms.zhipu");
  return platforms.get(platform)?.name ?? platform;
}
```

在 `const { t } = useTranslation()` 后加 `const platform = metadata.platform ? platforms.get(metadata.platform) : undefined`。只替换 `badges` 中的 `platform` 项。

```ts
{
  field: "platform",
  label: t("cloudrelay.badges.platform"),
  icon: platform?.icon ?? LayoutGrid,
  value: cloudRelayPlatformName(metadata.platform, t) ?? "—",
  color: platform?.color ?? "border-border bg-subtle text-fg-2",
},
```

在 `badges.map` 中使用以下 `Badge`。

```tsx
<Badge
  key={field}
  data-cloudrelay-badge={field}
  variant="outline"
  className={cn(
    "min-w-0 max-w-full gap-1.5 rounded-control py-1 font-medium",
    color,
  )}
>
  {typeof Icon === "string" ? (
    <span aria-hidden="true" className="inline-flex shrink-0">
      <ProviderIcon icon={Icon} name={value} size={14} showFallback={false} />
    </span>
  ) : (
    <Icon
      aria-hidden="true"
      className={cn("shrink-0", field === "platform" ? "size-3.5" : "size-3")}
    />
  )}
  <span className="shrink-0 text-current/80">{label}</span>
  <span aria-hidden="true">·</span>
  <span className="min-w-0 truncate font-semibold" title={value}>
    {value}
  </span>
</Badge>
```

在 `CloudRelayPage.tsx` 的搜索字段中使用 `cloudRelayPlatformName(item.platform, t)`，同时保留 `item.platform`。已导入的 `ProviderCard` 使用同一个徽章组件。

### 1.4　补齐智谱平台名和推荐文案

在每个文件的 `cloudrelay` 对象内、`compatibleClients` 后添加 `"platforms": { "zhipu": "…" }`。任务 2 添加同级的 `recommended`。

| 文件                          | `platforms.zhipu` | `recommended` |
| ----------------------------- | ----------------- | ------------- |
| `src/i18n/locales/de.json`    | Zhipu GLM         | Empfohlen     |
| `src/i18n/locales/en.json`    | Zhipu GLM         | Recommended   |
| `src/i18n/locales/ja.json`    | 智譜 GLM          | おすすめ      |
| `src/i18n/locales/ko.json`    | Zhipu GLM         | 추천          |
| `src/i18n/locales/ru.json`    | Zhipu GLM         | Рекомендуется |
| `src/i18n/locales/tr.json`    | Zhipu GLM         | Önerilen      |
| `src/i18n/locales/zh.json`    | 智谱 GLM          | 推荐          |
| `src/i18n/locales/zh-TW.json` | 智譜 GLM          | 推薦          |

### 1.5　验证徽章、搜索和语言覆盖

```bash
pnpm test:unit tests/components/CloudRelayKeyBadges.test.tsx tests/components/CloudRelayPage.test.tsx tests/components/ProviderCard.cloudRelay.test.tsx tests/config/localeParity.test.ts tests/config/localeCoverage.test.ts
pnpm typecheck
```

预期五个文件的测试通过，类型检查退出码为 0，七个平台按品牌色显示，其余已有平台及未知值有可读标识。

### 1.6　提交徽章和翻译

```bash
git add src/components/cloudrelay/CloudRelayKeyBadges.tsx src/components/cloudrelay/CloudRelayPage.tsx src/i18n/locales/{de,en,ja,ko,ru,tr,zh,zh-TW}.json tests/components/CloudRelayKeyBadges.test.tsx tests/components/CloudRelayPage.test.tsx
git commit -m "style(cloudrelay): distinguish key platforms with branded badges"
```

## 任务 2　在全局 Key 列表高亮推荐

- 修改 `src/components/cloudrelay/CloudRelayPage.tsx:221` 和任务 1 表格中的 8 个语言文件。
- 测试 `tests/components/CloudRelayPage.test.tsx`。

### 2.1　覆盖全部八条映射、同平台多 Key 和不合格状态

在 `CloudRelayPage.test.tsx` 导入 Testing Library 的 `within`、`@/components/shell/AppGlyph` 的 `APP_DISPLAY_NAME`、`AppId` 和 `CloudRelayKey`，并在 `describe` 前加以下测试夹具。

```tsx
function fixtureKey(
  name: string,
  platform: CloudRelayKey["platform"],
  clients: CloudRelayKey["clients"],
  overrides: Partial<CloudRelayKey> = {},
): CloudRelayKey {
  return {
    id: name,
    name,
    maskedKey: "••••",
    status: "active",
    platform,
    clients,
    ...overrides,
  };
}

function renderKeys(keys: CloudRelayKey[]) {
  return render(
    <CloudRelayPage
      status={{ ...status, keys }}
      onLogin={vi.fn()}
      onSync={vi.fn()}
      onLogout={vi.fn()}
      onCopy={vi.fn()}
      onOpenClient={vi.fn()}
      onManageKeys={vi.fn()}
    />,
  );
}

function keyRow(name: string) {
  return screen.getByText(name).closest("li")!;
}
```

在原有导航测试中用 `/^Codex\b/` 匹配新增标记的按钮名，用 `/^Claude(?: Code)? cloudrelay\.reasons\.requiresRouting$/` 匹配带路由提示的入口。然后增加以下用例。

```tsx
const recommendationPairs: [AppId, string][] = [
  ["claude", "anthropic"],
  ["claude-desktop", "anthropic"],
  ["codex", "openai"],
  ["gemini", "gemini"],
  ["grokbuild", "grok"],
  ["kimi", "kimi"],
  ["dsh", "deepseek"],
  ["zcode", "zhipu"],
];

it.each(recommendationPairs)(
  "recommends %s for a usable %s Key",
  (appId, platform) => {
    renderKeys([
      fixtureKey("Matching key", platform, [{ appId, compatible: true }]),
    ]);
    const row = keyRow("Matching key");
    expect(row).toHaveClass("border-action", "bg-action-soft");
    expect(
      within(row).getByRole("button", {
        name: `${APP_DISPLAY_NAME[appId]} cloudrelay.recommended`,
      }),
    ).toBeInTheDocument();
  },
);

it("highlights all eligible rows in catalog order and labels both Claude clients", () => {
  const claude: AppId = "claude";
  const desktop: AppId = "claude-desktop";
  renderKeys([
    fixtureKey("Cross-platform key", "openai", [
      { appId: claude, compatible: true },
    ]),
    fixtureKey("First Anthropic key", "anthropic", [
      { appId: claude, compatible: true },
      { appId: desktop, compatible: true },
      { appId: "hermes", compatible: true },
    ]),
    fixtureKey("Second Anthropic key", "anthropic", [
      { appId: claude, compatible: true },
      { appId: desktop, compatible: false, reason: "claudeCodeOnly" },
    ]),
  ]);

  const ordinary = keyRow("Cross-platform key");
  const first = keyRow("First Anthropic key");
  const second = keyRow("Second Anthropic key");
  expect(Array.from(ordinary.parentElement!.children)).toEqual([
    ordinary,
    first,
    second,
  ]);
  expect(ordinary).toHaveClass("border-border");
  expect(
    within(ordinary).queryByText("cloudrelay.recommended"),
  ).not.toBeInTheDocument();
  expect(first).toHaveClass("border-action");
  expect(within(first).getAllByText("cloudrelay.recommended")).toHaveLength(2);
  expect(
    within(first).getByRole("button", { name: "Hermes" }),
  ).toBeInTheDocument();
  expect(second).toHaveClass("border-action");
  expect(within(second).getAllByText("cloudrelay.recommended")).toHaveLength(1);
});

it("keeps inactive, expired, routing-only and unevaluated Keys out of the recommendations", () => {
  const codex = { appId: "codex", compatible: true } as const;
  renderKeys([
    fixtureKey("Inactive key", "openai", [codex], { status: "inactive" }),
    fixtureKey("Expired key", "openai", [codex], {
      expiresAt: "2000-01-01T00:00:00Z",
    }),
    fixtureKey("Routing key", "anthropic", [
      { appId: "claude", compatible: false, reason: "requiresRouting" },
    ]),
    fixtureKey("Unverified key", "openai", undefined),
    fixtureKey("Composite key", "composite", [codex]),
    fixtureKey("Ungrouped key", undefined, [codex]),
  ]);
  expect(screen.queryByText("cloudrelay.recommended")).not.toBeInTheDocument();
  expect(
    screen.getByRole("button", {
      name: /^Claude(?: Code)? cloudrelay\.reasons\.requiresRouting$/,
    }),
  ).toBeInTheDocument();
});
```

### 2.2　确认旧页面只有兼容入口

```bash
pnpm test:unit tests/components/CloudRelayPage.test.tsx
```

预期推荐映射和同平台多 Key 用例因缺少高亮和「推荐」失败。已有导航、搜索和不可用状态用例继续通过。

### 2.3　把推荐渲染到 Key 卡片和客户端入口

在 `CloudRelayPage.tsx` 的模块作用域加以下映射，并导入 `cn`、lucide 的 `Star` 和侧栏使用的 `APP_DISPLAY_NAME`。移除页面对 `getAppLabel` 的导入，将折叠的不可用客户端列表里的 `getAppLabel(appId)` 也换成 `APP_DISPLAY_NAME[appId] ?? appId`。全局页和侧栏一致使用 Claude Code、Claude Desktop 和 Gemini CLI 等名称。

```ts
const recommendedPlatforms: Partial<Record<AppId, string>> = {
  claude: "anthropic",
  "claude-desktop": "anthropic",
  codex: "openai",
  gemini: "gemini",
  grokbuild: "grok",
  kimi: "kimi",
  dsh: "deepseek",
  zcode: "zhipu",
};
```

在 `KeyRow` 的 `available` 和 `unavailable` 后计算每个客户端是否推荐。保留现有的可跳转条件。

```ts
const recommendedClients = new Set(
  state === "active" && item.platform
    ? available
        .filter(
          ({ appId, compatible }) =>
            compatible === true &&
            recommendedPlatforms[appId] === item.platform,
        )
        .map(({ appId }) => appId)
    : [],
);
```

替换 `KeyRow` 卡片的 `<li>` 起始标签。

```tsx
<li
  className={cn(
    "space-y-2.5 rounded-control border p-3.5",
    recommendedClients.size > 0 ? "border-action bg-action-soft" : "border-border bg-surface",
  )}
>
```

在 `available.map` 中使用以下按钮。推荐与原路由提示各自有可见文字，按钮继续使用原来的键盘焦点和 `onOpenClient`。

```tsx
<Button
  key={appId}
  variant="ghost"
  size="sm"
  onClick={() => onOpenClient(appId)}
>
  {APP_DISPLAY_NAME[appId] ?? appId}
  {recommendedClients.has(appId) && (
    <span className="inline-flex shrink-0 items-center gap-1 text-caption font-semibold text-action-text">
      <Star aria-hidden="true" className="size-3" />
      {t("cloudrelay.recommended")}
    </span>
  )}
  {reason === "requiresRouting" && (
    <span className="text-xs text-fg-2">
      {t("cloudrelay.reasons.requiresRouting")}
    </span>
  )}
</Button>
```

按任务 1 表格添加各语言的 `cloudrelay.recommended`。高亮由每张卡片自身的兼容性决定，`filtered.map` 继续按原顺序渲染。

### 2.4　运行推荐规则和翻译测试

```bash
pnpm test:unit tests/components/CloudRelayPage.test.tsx tests/config/localeParity.test.ts tests/config/localeCoverage.test.ts
```

预期三份测试全部通过，八个客户端只推荐各自平台，同时覆盖普通入口、兼容性限制和列表顺序。

### 2.5　提交推荐高亮

```bash
git add src/components/cloudrelay/CloudRelayPage.tsx src/i18n/locales/{de,en,ja,ko,ru,tr,zh,zh-TW}.json tests/components/CloudRelayPage.test.tsx
git commit -m "feat(cloudrelay): highlight recommended keys by client"
```

## 任务 3　在本地状态变化时重算推荐

- 修改 `src/components/cloudrelay/CloudRelayPage.tsx:34`、`src/App.tsx:247`。
- 测试 `tests/components/CloudRelayPage.test.tsx`、`tests/integration/App.test.tsx`。

### 3.1　为到期和返回页面分别增加回归用例

在 `CloudRelayPage.test.tsx` 导入 `act`，增加以下用例。

```tsx
it("removes the recommendation when a visible Key reaches its expiration", () => {
  vi.useFakeTimers();
  try {
    const now = new Date("2026-12-01T08:00:00Z");
    vi.setSystemTime(now);
    const client = { appId: "codex", compatible: true } as const;
    renderKeys([
      fixtureKey("Expiring key", "openai", [client], {
        expiresAt: new Date(now.getTime() + 3_000).toISOString(),
      }),
      fixtureKey("Long-lived key", "openai", [client]),
    ]);
    const expiring = keyRow("Expiring key");
    expect(expiring).toHaveClass("border-action");
    act(() => {
      vi.advanceTimersByTime(3_000);
    });
    expect(expiring).toHaveClass("border-border");
    expect(
      within(expiring).queryByText("cloudrelay.recommended"),
    ).not.toBeInTheDocument();
    expect(
      within(expiring).getByText("cloudrelay.keyStatus.expired"),
    ).toBeInTheDocument();
    expect(keyRow("Long-lived key")).toHaveClass("border-action");
  } finally {
    vi.useRealTimers();
  }
});
```

在 `tests/integration/App.test.tsx` 中导入包版本，将下列用例放在现有的基础供应商流程用例后。通过 MSW 挂住路由切换前的状态请求，验证重新进页会读取同一目录版本下的最新兼容性。

```tsx
import { version as appVersion } from "../../package.json";

it("reads CloudRelay client compatibility again after reopening the page", async () => {
  const { default: App } = await import("@/App");
  setSettings({
    firstRunNoticeConfirmed: true,
    newLayoutNoticeConfirmed: true,
    whatsNewSeenVersion: appVersion,
  });
  const statusQueryKey = ["cloudrelay", "status"] as const;
  let compatible = false;
  let staleResponseBarrier: Promise<void> | undefined;
  let capturedStaleStatus = false;
  server.use(
    http.post("http://tauri.local/cloudrelay_get_status", async () => {
      const compatibleAtDispatch = compatible;
      if (staleResponseBarrier) {
        const barrier = staleResponseBarrier;
        staleResponseBarrier = undefined;
        capturedStaleStatus = true;
        await barrier;
      }

      return HttpResponse.json({
        phase: "signedIn",
        account: { id: "42", email: "fixture@example.invalid" },
        keys: [
          {
            id: "12",
            name: "Claude route fixture",
            maskedKey: "••••",
            status: "active",
            platform: "anthropic",
            clients: [
              {
                appId: "claude",
                compatible: compatibleAtDispatch,
                reason: compatibleAtDispatch ? undefined : "requiresRouting",
              },
            ],
          },
        ],
        browserAvailable: false,
        passwordAvailable: true,
        noticePending: false,
        generation: 7,
        persistent: true,
        syncing: false,
      });
    }),
  );
  const { client } = renderApp(App);
  fireEvent.click(sidebarApp("CloudRelay"));
  expect(
    await screen.findByRole("button", {
      name: "Claude Code cloudrelay.reasons.requiresRouting",
    }),
  ).toBeInTheDocument();
  await waitFor(() =>
    expect(client.isFetching({ queryKey: statusQueryKey })).toBe(0),
  );

  fireEvent.click(sidebarApp("Codex"));
  await screen.findByTestId("provider-list");

  let releaseStaleStatus!: () => void;
  staleResponseBarrier = new Promise<void>((resolve) => {
    releaseStaleStatus = resolve;
  });
  const pendingStatus = client.refetchQueries({ queryKey: statusQueryKey });
  try {
    await waitFor(() => expect(capturedStaleStatus).toBe(true));
    compatible = true;
    fireEvent.click(sidebarApp("CloudRelay"));
    expect(
      await screen.findByRole("button", {
        name: "Claude Code cloudrelay.recommended",
      }),
    ).toBeInTheDocument();
    expect(
      screen.queryByText("cloudrelay.reasons.requiresRouting"),
    ).not.toBeInTheDocument();
  } finally {
    releaseStaleStatus();
    await pendingStatus;
  }
});
```

### 3.2　确认旧页面需要用户主动刷新

```bash
pnpm test:unit tests/components/CloudRelayPage.test.tsx tests/integration/App.test.tsx -t 'reaches its expiration|reopening the page'
```

预期到期用例和重新进页用例均失败，故障表现分别为持续高亮、继续显示旧路由提示。

### 3.3　在最近的过期时间触发一次 UI 更新

给 `CloudRelayPage.tsx` 的 React 导入加入 `useEffect` 和 `useReducer`。在 `const keys = status?.keys ?? [];` 后插入以下代码。从渲染中的 `Date.now()` 计算绝对截止时间，超长等待使用浏览器支持的最大间隔分段。

```ts
const [, refreshExpiry] = useReducer((version: number) => version + 1, 0);
const now = Date.now();
const nextExpiry = keys.reduce((earliest, key) => {
  const expiresAt = key.expiresAt ? Date.parse(key.expiresAt) : Number.NaN;
  return expiresAt > now ? Math.min(earliest, expiresAt) : earliest;
}, Number.POSITIVE_INFINITY);

useEffect(() => {
  if (!Number.isFinite(nextExpiry)) return;

  let timer: number | undefined;
  const schedule = () => {
    const remaining = nextExpiry - Date.now();
    if (remaining <= 0) {
      refreshExpiry();
      return;
    }
    timer = window.setTimeout(schedule, Math.min(remaining, 2_147_483_647));
  };

  schedule();
  return () => window.clearTimeout(timer);
}, [nextExpiry]);
```

给 `<KeyRow item={key} … />` 增加 `now={now}`，给 `KeyRow` 解构和参数类型对应加入 `now` 和 `now: number`，用 `item.expiresAt && Date.parse(item.expiresAt) <= now` 判断到期。所有行用同一个时间快照。

### 3.4　在进入全局页时刷新本地兼容性

在 `src/App.tsx` 的 `const cloudRelay = useCloudRelay();` 后添加下列代码。沿用 React Query 的默认 refetch 行为。已有状态缓存时，重进页面从新的读取获取兼容性，路由切换前尚未完成的查询结果会被取消。

```ts
const refreshCloudRelayStatus = cloudRelay.refreshStatus;
useEffect(() => {
  if (currentView === "cloudrelay") {
    // 取消返回页面前已发出的刷新，避免沿用旧路由模式的兼容状态。
    void refreshCloudRelayStatus();
  }
}, [currentView, refreshCloudRelayStatus]);
```

### 3.5　验证到期更新、返回导航和既有同步

```bash
pnpm test:unit tests/components/CloudRelayPage.test.tsx tests/integration/App.test.tsx tests/hooks/useCloudRelay.test.tsx
```

预期三份测试全部通过，已打开页面在 Key 到期时撤掉高亮，重新进页时使用最新兼容性。

### 3.6　提交推荐的状态更新

```bash
git add src/components/cloudrelay/CloudRelayPage.tsx src/App.tsx tests/components/CloudRelayPage.test.tsx tests/integration/App.test.tsx
git commit -m "fix(cloudrelay): keep key recommendations current"
```

## 任务 4　用合成 Key 验收样式和交互

### 4.1　运行前端检查和打包

```bash
pnpm typecheck
pnpm test:unit tests/components/CloudRelayKeyBadges.test.tsx tests/components/CloudRelayPage.test.tsx tests/components/CloudRelayLoginDialog.test.tsx tests/components/ProviderCard.cloudRelay.test.tsx tests/hooks/useCloudRelay.test.tsx tests/integration/App.test.tsx tests/config/localeParity.test.ts tests/config/localeCoverage.test.ts
pnpm build:renderer
git diff --check e5f16016...HEAD
```

预期四条命令退出码均为 0。需要合入分支时，补跑 `pnpm test:unit`。

### 4.2　在明暗主题和最小窗口宽度验收

从工作树根目录运行以下脚本。脚本用 Vite renderer 挂载真实组件，命令结束时清除临时页面。夹具只包含合成 Key 和记录浏览器内动作的回调。

```bash
(
  set -e
  preview_dir=$(mktemp -d "$PWD/src/cloudrelay-preview.XXXXXX")
  trap 'rm -f -- "$preview_dir/index.html" "$preview_dir/fixture.tsx"; rmdir -- "$preview_dir"' EXIT
  cat > "$preview_dir/index.html" <<'HTML'
<!doctype html>
<html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"></head>
<body><div id="root"></div><script type="module" src="./fixture.tsx"></script></body></html>
HTML
  cat > "$preview_dir/fixture.tsx" <<'TSX'
import { createRoot } from "react-dom/client";
import { CloudRelayPage } from "@/components/cloudrelay/CloudRelayPage";
import { syncLanguageFromSettings } from "@/i18n";
import type { CloudRelayKey, CloudRelayStatus } from "@/lib/api/cloudrelay";
import type { AppId } from "@/lib/api/types";
import "@/index.css";

const query = new URLSearchParams(window.location.search);
const language = query.get("lang") ?? "zh";
document.documentElement.classList.toggle("dark", query.get("theme") === "dark");
await syncLanguageFromSettings(language);

function key(
  name: string,
  platform: string,
  apps: AppId[],
  overrides: Partial<CloudRelayKey> = {},
): CloudRelayKey {
  return {
    id: name, name, platform, groupName: "Fixture group", groupRateMultiplier: "0",
    maskedKey: "••••", status: "active",
    clients: apps.map((appId) => ({ appId, compatible: true })),
    ...overrides,
  };
}
const status: CloudRelayStatus = {
  phase: "signedIn", account: { id: "fixture", email: "fixture@example.invalid" },
  browserAvailable: true, passwordAvailable: true, noticePending: false,
  generation: 1, persistent: true, syncing: false,
  keys: [
    key("Claude team", "anthropic", ["claude", "claude-desktop", "codex"]),
    key("Combined platform", "composite", ["codex"]),
    key("OpenAI team", "openai", ["codex"]),
    key("Gemini team", "gemini", ["gemini"]),
    key("Grok team", "grok", ["grokbuild"]),
    key("Kimi team", "kimi", ["kimi"]),
    key("DeepSeek team", "deepseek", ["dsh"]),
    key("Coding team", "zhipu", ["zcode"]),
    key("OpenAI spare", "openai", ["codex"]),
    key("Expired Claude", "anthropic", [], { expiresAt: "2000-01-01T00:00:00Z" }),
    key("Claude route", "anthropic", [], {
      clients: [{ appId: "claude", compatible: false, reason: "requiresRouting" }],
    }),
  ],
};
const noop = () => {};
const root = document.querySelector<HTMLElement>("#root")!;
createRoot(root).render(
  <main className="flex min-h-screen bg-app text-fg-1">
    <CloudRelayPage
      status={status}
      onLogin={noop}
      onSync={noop}
      onLogout={noop}
      onManageKeys={noop}
      onCopy={(id) => { root.dataset.lastCopy = id; }}
      onOpenClient={(app) => { root.dataset.lastClient = app; }}
    />
  </main>,
);
TSX
  printf 'Preview URL: http://127.0.0.1:43183/%s/\n' "${preview_dir##*/}"
  pnpm dev:renderer --host 127.0.0.1 --port 43183
)
```

在另一终端把脚本打印的地址设为 `preview_url`，使用 Playwright 截取 1000 px 亮色和 900 px 深色。900 px 是桌面应用的最小窗口宽度。可在 DevTools 再用约 380 px 验证组件折行。

```bash
python3 -m playwright screenshot --viewport-size="1000,900" --full-page --wait-for-selector='[data-cloudrelay-badge="platform"]' "${preview_url}?theme=light&lang=zh" /tmp/cloudrelay-keys-light.png
python3 -m playwright screenshot --viewport-size="900,900" --full-page --wait-for-selector='[data-cloudrelay-badge="platform"]' "${preview_url}?theme=dark&lang=en" /tmp/cloudrelay-keys-dark.png
```

- 检查每个平台都有清晰的图标和文字，推荐卡片使用主题强调色。两条 Anthropic 入口各自显示「推荐」，同卡其他客户端按钮可辨认，卡片原序正确。
- 浅色与深色各截一张图，使用中文搜索 `智谱`，用英文搜索 `GLM`，用平台 ID 搜索 `zhipu`。检查 Key 名称、分组、平台和 `0×` 能在卡片内正常换行或截断，较窄窗口无横向溢出。
- 用键盘 Tab 到有推荐标记的客户端入口，确认可见焦点和可访问名称。Enter 更新 `#root[data-last-client]`，按复制按钮后检查 `#root[data-last-copy]`。用失效 Key 和需要路由的 Key 验证它们各自的状态提示。完成后在 Vite 终端按 `Ctrl+C`。

记录测试计数、构建结果和脱敏截图的位置。对照验收规则审查变更，准备交付分支。
