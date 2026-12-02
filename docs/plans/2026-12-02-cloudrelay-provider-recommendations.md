# CloudRelay 供应商卡片推荐 Implementation Plan

> **For Claude**
> REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal**

在客户端供应商列表中标记 CloudRelay 推荐 Key，并在两个页面的分组基础倍率勋章中显示金币图标。

**Architecture**

CloudRelay 状态为每个 Key 提供与供应商投影一致的 `providerId`。React 共享现有的客户端推荐判断和到期计时，根据客户端当前生效模式的兼容结果计算推荐集合，再将结果传入两条供应商列表入口。推荐星标和外描边与供应商卡片原有模式色并存。

**Tech Stack**

React 18、TypeScript、TanStack Query、Tailwind CSS、lucide-react、Rust、Tauri、Vitest、Testing Library、Playwright。

---

## 已确认的验收条件

- `claude`、`claude-desktop` 推荐 `anthropic` 分组，`codex` 推荐 `openai`，`gemini` 推荐 `gemini`，`grokbuild` 推荐 `grok`，`kimi` 推荐 `kimi`，`dsh` 推荐 `deepseek`，`zcode` 推荐 `zhipu`。
- Key 为 `active`、未到期、平台精确匹配且该客户端的 `compatible` 为 `true` 时，该客户端的供应商卡片显示星形「推荐」文字和外描边。所有符合条件的 Key 都显示，原列表顺序照常使用。
- `requiresRouting`、停用、过期、缺少兼容结果、未分组以及 `composite` 等不匹配平台沿用 CloudRelay 页现有判断。未知客户端和缺少 `providerId` 的状态不会关联到供应商卡片。
- 兼容性使用客户端当前生效的模式。浏览另一个模式页签时，推荐仍使用已生效模式的结果。实际模式变化、重新进入供应商页、同步以及到期时，卡片推荐要随状态更新。
- `credentialChanged` 和 `protocolChanged` 的卡片仍按最新 Key 状态计算推荐，原有重新启用提示和交互继续显示。直连、路由和聚合卡片原有背景及边框色继续可见。
- CloudRelay 页和供应商卡片共用的基础倍率勋章使用 `Coins` 图标，沿用原数值、`0×`、缺省值和翻译。
- 按供应商 ID 关联。该 ID 由 CloudRelay 来源、账号 ID 和 Key ID 共同生成，同一 Key ID 在两个账号之间不会串用。

## 工作位置与基线

实施在 `/home/dev/code/CR-Switch/.worktrees/cloudrelay-provider-recommendations` 的 `cr/cloudrelay-provider-recommendations` 分支进行。原计划以 `ed110f13` 为基线，实施前快进到已合入 CloudRelay 供应商编辑功能的 `8014ece4`。

当前工作树已用 `pnpm install --offline --frozen-lockfile` 安装依赖。现有 CloudRelay、模式面板、供应商卡片、列表和 App 相关测试在该基线上合计 135 项通过，`pnpm typecheck` 通过。执行过程中使用 @superpowers:test-driven-development、@frontend-design、@webapp-testing 和 @superpowers:verification-before-completion。

## 任务 1　用供应商 ID 关联当前账号的 Key

**文件**

- 修改 `src-tauri/src/services/cloudrelay/catalog.rs` 和 `src-tauri/src/commands/cloudrelay.rs`。
- 修改 `src/lib/api/cloudrelay.ts`。
- 测试 `src-tauri/src/services/cloudrelay/provider_tests.rs`。

### 1.1　编写旧快照与实际投影的回归测试

在 `provider_tests.rs` 增加以下测试，确认历史快照缺少新字段时仍能读取。

```rust
#[test]
fn cloudrelay_legacy_snapshot_has_no_provider_id() {
    let snapshot: crate::services::cloudrelay::catalog::Snapshot =
        serde_json::from_value(json!({
            "accountId": "1",
            "modelBaseUrl": "https://relay.invalid",
            "synchronizedAt": "2026-12-01T00:00:00Z",
            "keys": [{
                "metadata": {
                    "id": "42",
                    "name": "Fixture",
                    "platform": "openai",
                    "maskedKey": "••••",
                    "status": "active"
                },
                "reference": "fixture-reference"
            }]
        })).unwrap();
    assert!(snapshot.keys[0].metadata.provider_id.is_none());
    let encoded = serde_json::to_value(snapshot).unwrap();
    assert!(encoded["keys"][0]["metadata"].get("providerId").is_none());
}
```

在 `cloudrelay_activation_switches_native_clients_without_persisting_keys` 的首次 `reconcile(&state).await.unwrap()` 后加入以下断言。

```rust
let status = crate::commands::public_status(&state);
let account = status.account.as_ref().unwrap();
assert_eq!(account.id, "1");
let encoded = serde_json::to_value(&status).unwrap();
let encoded_keys = encoded["keys"].as_array().unwrap();
for key in &status.keys {
    let expected = card_id(&origin, &account.id, &key.id);
    assert_eq!(key.provider_id.as_deref(), Some(expected.as_str()));
    let encoded_key = encoded_keys
        .iter()
        .find(|item| item["id"].as_str() == Some(key.id.as_str()))
        .unwrap();
    assert_eq!(encoded_key["providerId"], expected);
}
let expected = card_id(&origin, "1", "1");
assert!(ProviderService::list(&state, AppType::Codex)
    .unwrap()
    .contains_key(&expected));
assert_ne!(expected, card_id(&origin, "2", "1"));
assert_ne!(expected, card_id("https://other.example", "1", "1"));
```

### 1.2　确认测试先失败

```bash
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_
```

预期编译因 `provider_id` 或 `public_status` 的可见性失败。测试使用合成凭据和隔离的测试目录。

### 1.3　增加状态字段

在 `catalog.rs` 的 `CloudRelayKey` 增加字段，并在 `WireKey::into_metadata` 的结构体初始化中设置 `provider_id: None`。

```rust
#[serde(default, skip_serializing_if = "Option::is_none")]
pub(crate) provider_id: Option<String>,
```

将 `commands/cloudrelay.rs` 的 `public_status` 设为 `pub(crate)`，在代次一致的分支中计算关联 ID。

```rust
pub(crate) fn public_status(state: &AppState) -> CloudRelayStatus {
    let mut status = state.cloudrelay.status();
    let catalog = state.cloudrelay.catalog();
    for key in &mut status.keys {
        key.provider_id = None;
    }
    if status.generation == catalog.generation {
        for key in &mut status.keys {
            key.provider_id = catalog.account.as_ref().map(|account| {
                providers::card_id(state.cloudrelay.account_origin(), &account.id, &key.id)
            });
            key.clients = providers::key_compatibility(state, &catalog, key);
        }
    }
    status
}
```

在 `CloudRelayKey` 接口中加入 `providerId?: string | null`。该值只用于状态响应关联，快照中的缺省值继续省略。

### 1.4　运行测试并提交

再次运行 1.2 的命令，预期所有匹配的 `cloudrelay_` 测试通过。核对无账号或代次不一致时状态不会提供可用于错误关联的 `providerId`。然后提交本任务。

```bash
git add src-tauri/src/services/cloudrelay/catalog.rs src-tauri/src/commands/cloudrelay.rs src-tauri/src/services/cloudrelay/provider_tests.rs src/lib/api/cloudrelay.ts
git commit -m "feat(cloudrelay): expose provider identity in key status"
```

## 任务 2　共享推荐判断和到期计时

**文件**

- 创建 `src/lib/cloudrelay/recommendations.ts` 和 `src/hooks/useCloudRelayExpiry.ts`。
- 修改 `src/components/cloudrelay/CloudRelayPage.tsx`。
- 创建 `tests/lib/cloudrelayRecommendations.test.ts` 和 `tests/hooks/useCloudRelayExpiry.test.tsx`，修改 `tests/components/CloudRelayPage.test.tsx`。

### 2.1　编写推荐规则测试

创建 `tests/lib/cloudrelayRecommendations.test.ts`。

```ts
import { describe, expect, it } from "vitest";
import type { CloudRelayKey } from "@/lib/api/cloudrelay";
import type { AppId } from "@/lib/api/types";
import { isCloudRelayKeyRecommended } from "@/lib/cloudrelay/recommendations";

const now = Date.parse("2026-12-02T00:00:00Z");
const pairs: [AppId, string][] = [
  ["claude", "anthropic"],
  ["claude-desktop", "anthropic"],
  ["codex", "openai"],
  ["gemini", "gemini"],
  ["grokbuild", "grok"],
  ["kimi", "kimi"],
  ["dsh", "deepseek"],
  ["zcode", "zhipu"],
];

function fixture(appId: AppId, platform: string): CloudRelayKey {
  return {
    id: "1",
    name: "Fixture",
    maskedKey: "••••",
    status: "active",
    platform,
    clients: [{ appId, compatible: true }],
  };
}

describe("CloudRelay recommendations", () => {
  it.each(pairs)("recommends %s for %s", (appId, platform) => {
    expect(
      isCloudRelayKeyRecommended(fixture(appId, platform), appId, now),
    ).toBe(true);
  });

  it("requires the existing platform, status, expiry and compatibility rules", () => {
    const key = fixture("codex", "openai");
    expect(
      isCloudRelayKeyRecommended(
        { ...key, platform: "composite" },
        "codex",
        now,
      ),
    ).toBe(false);
    expect(
      isCloudRelayKeyRecommended({ ...key, platform: null }, "codex", now),
    ).toBe(false);
    expect(
      isCloudRelayKeyRecommended({ ...key, status: "inactive" }, "codex", now),
    ).toBe(false);
    expect(
      isCloudRelayKeyRecommended(
        { ...key, expiresAt: new Date(now).toISOString() },
        "codex",
        now,
      ),
    ).toBe(false);
    expect(
      isCloudRelayKeyRecommended({ ...key, clients: [] }, "codex", now),
    ).toBe(false);
    expect(
      isCloudRelayKeyRecommended(
        {
          ...key,
          clients: [
            { appId: "codex", compatible: false, reason: "requiresRouting" },
          ],
        },
        "codex",
        now,
      ),
    ).toBe(false);
    expect(isCloudRelayKeyRecommended(key, "hermes", now)).toBe(false);
    expect(
      isCloudRelayKeyRecommended(
        { ...key, expiresAt: "invalid" },
        "codex",
        now,
      ),
    ).toBe(true);
  });
});
```

```bash
pnpm test:unit tests/lib/cloudrelayRecommendations.test.ts tests/components/CloudRelayPage.test.tsx
```

预期新测试因模块缺失失败。

### 2.2　提取推荐判断

创建 `src/lib/cloudrelay/recommendations.ts`。

```ts
import type { CloudRelayKey } from "@/lib/api/cloudrelay";
import type { AppId } from "@/lib/api/types";

const recommendedPlatforms: Partial<Record<AppId, string>> = Object.freeze({
  claude: "anthropic",
  "claude-desktop": "anthropic",
  codex: "openai",
  gemini: "gemini",
  grokbuild: "grok",
  kimi: "kimi",
  dsh: "deepseek",
  zcode: "zhipu",
});

export function isCloudRelayKeyRecommended(
  key: CloudRelayKey,
  appId: AppId,
  now: number,
): boolean {
  if (key.status !== "active" || !key.platform) return false;
  if (key.expiresAt && Date.parse(key.expiresAt) <= now) return false;
  return (
    recommendedPlatforms[appId] === key.platform &&
    (key.clients ?? []).some(
      (client) => client.appId === appId && client.compatible === true,
    )
  );
}
```

将 `CloudRelayPage.tsx` 中的本地 `recommendedPlatforms` 删除，导入该函数。`KeyRow` 继续从现有 `available` 列表生成集合。

```ts
const recommendedClients = new Set(
  available
    .filter(({ appId }) => isCloudRelayKeyRecommended(item, appId, now))
    .map(({ appId }) => appId),
);
```

保留 `state`、现有按钮和文案的计算。已有页面测试覆盖八组映射、多个推荐、路由受限和到期。

### 2.3　提取最近到期计时

创建 `src/hooks/useCloudRelayExpiry.ts`，从 CloudRelay 页迁移现有计时逻辑。

```ts
import { useEffect, useReducer } from "react";
import type { CloudRelayKey } from "@/lib/api/cloudrelay";

const MAX_TIMEOUT_DELAY_MS = 2_147_483_647;

export function useCloudRelayExpiry(keys: CloudRelayKey[]): number {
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
      timer = window.setTimeout(
        schedule,
        Math.min(remaining, MAX_TIMEOUT_DELAY_MS),
      );
    };

    schedule();
    return () => window.clearTimeout(timer);
  }, [nextExpiry]);

  return now;
}
```

在 `CloudRelayPage` 中以 `const now = useCloudRelayExpiry(keys)` 替换原有 `useReducer`、`nextExpiry` 和对应 effect。继续向每个 `KeyRow` 传入该时间。创建 `tests/hooks/useCloudRelayExpiry.test.tsx`，验证最近到期后剩余 Key 仍推荐。

```tsx
import { act, renderHook } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { useCloudRelayExpiry } from "@/hooks/useCloudRelayExpiry";
import type { CloudRelayKey } from "@/lib/api/cloudrelay";
import { isCloudRelayKeyRecommended } from "@/lib/cloudrelay/recommendations";

it("removes each recommendation at its expiry while later keys remain", () => {
  vi.useFakeTimers();
  try {
    const start = Date.parse("2026-12-02T00:00:00Z");
    vi.setSystemTime(start);
    const keys: CloudRelayKey[] = [1_000, 3_000].map((delay, index) => ({
      id: String(index + 1),
      providerId: `cr-${index + 1}`,
      name: `Key ${index + 1}`,
      maskedKey: "••••",
      status: "active",
      platform: "openai",
      expiresAt: new Date(start + delay).toISOString(),
      clients: [{ appId: "codex", compatible: true }],
    }));
    const { result } = renderHook(() => {
      const now = useCloudRelayExpiry(keys);
      return keys
        .filter((key) => isCloudRelayKeyRecommended(key, "codex", now))
        .map((key) => key.providerId);
    });
    expect(result.current).toEqual(["cr-1", "cr-2"]);
    act(() => {
      vi.advanceTimersByTime(1_000);
    });
    expect(result.current).toEqual(["cr-2"]);
    act(() => {
      vi.advanceTimersByTime(2_000);
    });
    expect(result.current).toEqual([]);
  } finally {
    vi.useRealTimers();
  }
});
```

### 2.4　验证并提交

再次运行 2.1 的命令，并运行 `pnpm test:unit tests/hooks/useCloudRelayExpiry.test.tsx` 和 `pnpm typecheck`，预期退出码均为 0。

```bash
git add src/lib/cloudrelay/recommendations.ts src/hooks/useCloudRelayExpiry.ts src/components/cloudrelay/CloudRelayPage.tsx tests/lib/cloudrelayRecommendations.test.ts tests/hooks/useCloudRelayExpiry.test.tsx tests/components/CloudRelayPage.test.tsx
git commit -m "refactor(cloudrelay): share recommendation and expiry rules"
```

## 任务 3　刷新当前模式的兼容性并处理并发

**文件**

- 修改 `src/hooks/useCloudRelay.ts`、`src/App.tsx` 和 `src/components/providers/mode/SwitchModePanel.tsx`。
- 测试 `tests/hooks/useCloudRelay.test.tsx`、`tests/components/SwitchModePanel.test.tsx` 和 `tests/integration/App.test.tsx`。

### 3.1　编写状态竞态回归测试

在 `useCloudRelay.test.tsx` 的 `cloudRelayApi` mock 中加入 `password`、`verifyTotp`、`browser`、`cancel`、`logout` 和 `acknowledgeStartupPrompt` 的 `vi.fn()`，从 `tests/msw/tauriMocks.ts` 导入 `emitTauriEvent`。使用可控 Promise 和同一个 `generation` 构造以下测试。

1. 初始状态读取尚未返回且 Query 缓存为空时，调用 `refreshStatus`。验证后续 API 调用等待首次真实读取结束，再让新读取返回 `compatible: true`，最终 hook 状态和 Query 缓存均为 `true`。
2. 完成初始读取及事件监听注册后，发送 `cloudrelay-status-changed` 并挂起该次旧读取。随后调用 `refreshStatus`，先返回新兼容结果，再释放事件旧结果，最终仍显示新结果。
3. 分别暂停同步、密码登录、TOTP、浏览器登录、取消登录和退出登录。先让模式刷新返回同代新兼容结果，再让 mutation 返回同代旧结果，并令 mutation 后的读取失败。最终保留已获得的新兼容结果。
4. 缓存已有 `generation: 8` 时，让状态读取和 mutation 各自返回 `generation: 7`，目录不能回退。
5. mutation 返回 `error: "syncFailed"` 而同代后续状态没有 error 时，普通刷新和事件补读后仍显示该错误。成功完成新的 reconcile、代次增加或出现新的真实错误时，显示新结果。
6. 缓存为空时在同一 tick 连续调用两次 `refreshStatus`。验证调用合并为最新一次读取，并使用该读取的结果更新缓存。
7. 同时代次下先启动密码登录，再启动 TOTP。TOTP 成功后让密码登录带旧兼容结果和 `syncFailed` 返回，并使其补读失败。新状态和成功结果仍需保留。
8. 同一 tick 先完成新状态读取、再完成旧 mutation，令补读失败，验证已完成读取中的新兼容结果继续生效。重复该测试，让新读取的 generation 高于缓存和旧 mutation，验证新代次、兼容结果及错误均保留。
9. 旧查询 Promise 完成后只推进一个 microtask，再发布新的 mutation，令补读失败。验证旧查询后续提交时，新代次与错误状态仍保留。分别覆盖同代和不同代的返回值。
10. 先启动旧状态读取，再启动 mutation。旧读取在 mutation 开始后完成，mutation 随后返回更新的兼容结果，补读失败。验证保留 mutation 的结果。
11. 读取已取得更高代次但尚未写入 Query 缓存，再发布较低代次的 mutation。补读失败时保留更高代次，包括兼容性和错误。
12. 已有同代 `network` 错误，reconcile 成功并返回空错误。令后续状态读取失败，验证旧错误已清除。
13. 启动提示确认完成时，一条旧状态读取仍在进行。放行旧读取后，验证 `noticePending` 保持为 `false`。
14. 首次状态命令仍在恢复账号并发现模型时，进入供应商页触发刷新。虽然 Query 被取消，原始 Tauri 调用仍在运行。验证第二次状态命令等待首次命令实际完成后才发起，并最终显示完成模型发现后的兼容结果。另让首次命令失败，验证后续读取仍可重试。
15. 较高代次读取已返回但尚未写入 Query 缓存时，确认启动提示。再发布较低代次 mutation 并令补读失败，验证较高代次快照中的 `noticePending` 也保持为 `false`。
16. 一次普通刷新已取得新的兼容结果但尚未写入 Query 缓存，第二次刷新随即取消它并失败。验证缓存保留第一次刷新已取得的兼容结果，同时保留命令更新的登录阶段和错误。
17. 首次恢复的真实状态调用返回包含目录和合成 `syncFailed` 的状态，但它对应的 Query 已被取消。后续读取失败时，仍保留该目录及错误。再验证真实错误、成功 reconcile 或新代次出现后，旧 `syncFailed` 不会重新出现。
18. 首次状态读取尚未结束且缓存为空时确认启动提示，再放行首次旧结果并令补读失败。验证旧结果不会重新显示提示；随后服务端进入新代次并返回新的提示时，允许显示该提示。

第 10 项可使用下列完整测试。在该测试文件增加 `import * as tauriEvent from "@tauri-apps/api/event"`，每个竞态测试开始前重置使用到的 mock。

```tsx
it("keeps mutation compatibility when an earlier read completes after it starts", async () => {
  const statusKey = ["cloudrelay", "status"] as const;
  const compatibleClients: NonNullable<
    CloudRelayStatus["keys"][number]["clients"]
  > = [{ appId: "codex", compatible: true }];
  const oldClients: NonNullable<CloudRelayStatus["keys"][number]["clients"]> = [
    { appId: "codex", compatible: false, reason: "requiresRouting" },
  ];
  const initial: CloudRelayStatus = {
    phase: "signedIn",
    account: { id: "1", email: "test@example.invalid" },
    keys: [
      {
        id: "1",
        name: "Fixture",
        maskedKey: "••••",
        status: "active",
        platform: "openai",
        clients: compatibleClients,
      },
    ],
    generation: 1,
    syncing: false,
    persistent: true,
    noticePending: false,
    browserAvailable: true,
    passwordAvailable: true,
  };
  const oldReadResult: CloudRelayStatus = {
    ...initial,
    keys: [{ ...initial.keys[0], clients: oldClients }],
  };
  let finishOldRead!: (status: CloudRelayStatus) => void;
  const oldRead = new Promise<CloudRelayStatus>((resolve) => {
    finishOldRead = resolve;
  });
  let finishMutation!: (status: CloudRelayStatus) => void;
  const mutationResult = new Promise<CloudRelayStatus>((resolve) => {
    finishMutation = resolve;
  });
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  const listen = vi.spyOn(tauriEvent, "listen");
  vi.mocked(cloudRelayApi.status).mockReset().mockResolvedValue(initial);
  vi.mocked(cloudRelayApi.sync).mockReset().mockReturnValue(mutationResult);

  try {
    const { result } = renderHook(useCloudRelay, { wrapper });
    await waitFor(() => {
      expect(listen).toHaveBeenCalled();
      expect(result.current.status?.keys[0].clients).toEqual(compatibleClients);
    });
    await act(async () => {
      await listen.mock.results[0].value;
      await result.current.refreshStatus();
    });
    await waitFor(() =>
      expect(client.isFetching({ queryKey: statusKey })).toBe(0),
    );

    vi.mocked(cloudRelayApi.status)
      .mockReset()
      .mockReturnValueOnce(oldRead)
      .mockRejectedValue(new Error("status refresh failed"));

    let refresh!: ReturnType<typeof result.current.refreshStatus>;
    act(() => {
      refresh = result.current.refreshStatus();
    });
    await waitFor(() => expect(cloudRelayApi.status).toHaveBeenCalledTimes(1));

    let mutation!: ReturnType<typeof result.current.synchronize>;
    act(() => {
      mutation = result.current.synchronize();
    });
    await waitFor(() => expect(cloudRelayApi.sync).toHaveBeenCalledTimes(1));
    expect(client.isFetching({ queryKey: statusKey })).toBe(1);

    await act(async () => {
      finishOldRead(oldReadResult);
      await refresh;
    });
    expect(
      client.getQueryData<CloudRelayStatus>(statusKey)?.keys[0].clients,
    ).toEqual(oldClients);

    await act(async () => {
      finishMutation(initial);
      await mutation;
    });
    expect(cloudRelayApi.status).toHaveBeenCalledTimes(2);
    expect(client.getQueryState(statusKey)?.status).toBe("error");
    expect(
      client.getQueryData<CloudRelayStatus>(statusKey)?.keys[0].clients,
    ).toEqual(compatibleClients);
    await waitFor(() => {
      expect(result.current.status?.keys[0].clients).toEqual(compatibleClients);
    });
  } finally {
    listen.mockRestore();
  }
});

it("waits for an unfinished status invocation before starting a refresh", async () => {
  const statusKey = ["cloudrelay", "status"] as const;
  const initial: CloudRelayStatus = {
    phase: "signedIn",
    account: { id: "1", email: "test@example.invalid" },
    keys: [
      {
        id: "1",
        name: "Fixture",
        maskedKey: "••••",
        status: "active",
        platform: "openai",
        clients: [{ appId: "codex", compatible: false }],
      },
    ],
    generation: 1,
    syncing: false,
    persistent: true,
    noticePending: false,
    browserAvailable: true,
    passwordAvailable: true,
  };
  const updated: CloudRelayStatus = {
    ...initial,
    keys: [
      {
        ...initial.keys[0],
        clients: [{ appId: "codex", compatible: true }],
      },
    ],
  };
  let finishInitial!: (status: CloudRelayStatus) => void;
  const firstStatus = new Promise<CloudRelayStatus>((resolve) => {
    finishInitial = resolve;
  });
  let finishRefresh!: (status: CloudRelayStatus) => void;
  const nextStatus = new Promise<CloudRelayStatus>((resolve) => {
    finishRefresh = resolve;
  });
  let finishRegistration!: (unlisten: () => void) => void;
  const registration = new Promise<() => void>((resolve) => {
    finishRegistration = resolve;
  });
  const listen = vi.spyOn(tauriEvent, "listen").mockReturnValue(registration);
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const cancelQueries = vi.spyOn(client, "cancelQueries");
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  vi.mocked(cloudRelayApi.status)
    .mockReset()
    .mockReturnValueOnce(firstStatus)
    .mockReturnValueOnce(nextStatus);

  const { result, unmount } = renderHook(useCloudRelay, { wrapper });
  try {
    await waitFor(() => {
      expect(listen).toHaveBeenCalled();
      expect(cloudRelayApi.status).toHaveBeenCalledTimes(1);
    });

    let refresh!: ReturnType<typeof result.current.refreshStatus>;
    act(() => {
      refresh = result.current.refreshStatus();
    });
    await act(async () => {
      const cancellation = cancelQueries.mock.results.at(-1)?.value;
      if (cancellation) await cancellation;
      await Promise.resolve();
    });
    expect(cloudRelayApi.status).toHaveBeenCalledTimes(1);

    await act(async () => {
      finishInitial(initial);
      await firstStatus;
    });
    await waitFor(() => expect(cloudRelayApi.status).toHaveBeenCalledTimes(2));
    await act(async () => {
      finishRefresh(updated);
      await refresh;
    });
    expect(
      client.getQueryData<CloudRelayStatus>(statusKey)?.keys[0].clients,
    ).toEqual([{ appId: "codex", compatible: true }]);
  } finally {
    unmount();
    finishInitial(initial);
    finishRefresh(updated);
    finishRegistration(() => {});
    listen.mockRestore();
    cancelQueries.mockRestore();
  }
});
```

在 `SwitchModePanel.test.tsx` 的 `renderPanel` 中增加第四个可选参数 `onCloudRelayModeChange?: () => Promise<unknown>`，并向 `<SwitchModePanel>` 传入该回调。追加以下测试。MSW 根据 takeover 请求更新 `mode`，使失效后的 `get_app_mode` 返回实际生效模式。

```tsx
it("refreshes CloudRelay only when the effective mode changes", async () => {
  const user = userEvent.setup();
  const onCloudRelayModeChange = vi.fn(async () => undefined);
  const takeoverCalls: unknown[] = [];
  let mode: AppMode = "direct";
  server.use(
    http.post(`${TAURI_ENDPOINT}/get_app_mode`, () =>
      HttpResponse.json({
        mode,
        attached: mode !== "direct",
        routeProviderId: "a",
        directProviderId: "a",
      }),
    ),
    http.post(`${TAURI_ENDPOINT}/get_proxy_status`, () =>
      HttpResponse.json({ running: true }),
    ),
    http.post(
      `${TAURI_ENDPOINT}/set_proxy_takeover_for_app`,
      async ({ request }) => {
        const body = (await request.json()) as {
          appType: string;
          enabled: boolean;
          stack: boolean;
          route: string | null;
        };
        takeoverCalls.push(body);
        mode = body.enabled ? (body.stack ? "stack" : "route") : "direct";
        return HttpResponse.json(null);
      },
    ),
  );
  renderPanel("claude", { a: provider("a") }, vi.fn(), onCloudRelayModeChange);
  await waitFor(() => expect(onCloudRelayModeChange).toHaveBeenCalledTimes(1));

  await user.click(screen.getByRole("button", { name: /mode\.names\.route/ }));
  expect(onCloudRelayModeChange).toHaveBeenCalledTimes(1);
  await user.click(screen.getByRole("button", { name: "mode.activate.route" }));
  await user.click(
    await screen.findByRole("button", { name: "mode.dialog.confirmRoute" }),
  );
  await waitFor(() => {
    expect(takeoverCalls).toEqual([
      { appType: "claude", enabled: true, stack: false, route: "a" },
    ]);
    expect(onCloudRelayModeChange).toHaveBeenCalledTimes(2);
  });
  await waitFor(() =>
    expect(
      screen.queryByText("mode.dialog.routeTitle"),
    ).not.toBeInTheDocument(),
  );

  await user.click(screen.getByRole("button", { name: "mode.names.direct" }));
  expect(onCloudRelayModeChange).toHaveBeenCalledTimes(2);
  await user.click(
    screen.getByRole("button", { name: "mode.activate.direct" }),
  );
  await user.click(
    await screen.findByRole("button", { name: "mode.dialog.confirmDirect" }),
  );
  await waitFor(() => {
    expect(takeoverCalls).toEqual([
      { appType: "claude", enabled: true, stack: false, route: "a" },
      { appType: "claude", enabled: false, stack: false, route: null },
    ]);
    expect(onCloudRelayModeChange).toHaveBeenCalledTimes(3);
  });
});
```

使用 `App.test.tsx` 现有的延迟响应屏障，分别验证进入 Codex 及普通供应商列表时会重读状态。

```bash
pnpm test:unit tests/hooks/useCloudRelay.test.tsx tests/components/SwitchModePanel.test.tsx tests/integration/App.test.tsx
```

预期涉及新增刷新行为的用例在当前基线失败。第 10 项也可能在当前基线通过，它用于防止后续状态合并引入回归。测试需等待事件监听安装和指定请求发出，再释放对应 Promise，避免依赖固定延时。

### 3.2　统一状态读取通道

状态命令的 `generation` 标识目录版本，同一代内的兼容结果仍可能随生效模式变化。保留现有 TanStack Query 作为唯一的状态查询通道，并记录读取和命令开始的顺序。使用 `await cancelQueries` 等待正在提交的查询，再同步比较和发布缓存。

在 `useCloudRelay.ts` 的 hook 外增加以下类型和函数。`mergeClients` 只合并客户端兼容性，命令返回的阶段、错误和 Key 元数据由命令结果决定。

```ts
interface StatusMutationTicket {
  id: number;
  reads: number;
}

interface StatusRead {
  started: number;
  status: CloudRelayStatus;
}

function preserveSyncFailure(
  next: CloudRelayStatus,
  previous?: CloudRelayStatus,
): CloudRelayStatus {
  if (
    previous?.generation === next.generation &&
    previous.account?.id === next.account?.id &&
    previous.error === "syncFailed" &&
    !next.error
  ) {
    return { ...next, error: previous.error };
  }
  return next;
}

function mergeClients(
  target: CloudRelayStatus,
  snapshot: CloudRelayStatus,
): CloudRelayStatus {
  const keysById = new Map(snapshot.keys.map((key) => [key.id, key]));
  return {
    ...target,
    keys: target.keys.map((key) => {
      const latest = keysById.get(key.id);
      return latest ? { ...key, clients: latest.clients } : key;
    }),
  };
}
```

在 `useCloudRelay` 中、`useQuery` 之前添加以下 ref 和读取函数。`readStarted` 在 API 调用前递增，因此先发起、后完成的旧读取不会被误判为 mutation 开始后的读取。若读取已取得高代次但 Query 尚未提交，后续低代次响应也不会替换该快照。首次真实状态命令包含账号恢复及模型发现，后续读取等待该 Promise 结束，即使 TanStack Query 已取消对首次读取的等待。

```ts
const readStarted = useRef(0);
const lastRead = useRef<StatusRead>();
const initialStatus = useRef<Promise<CloudRelayStatus>>();
const acknowledgedWithoutStatus = useRef(false);
const mutationStarted = useRef(0);
const lastMutation = useRef<StatusMutationTicket & { generation: number }>();
const refreshRevision = useRef(0);

const beginMutation = useCallback(
  (): StatusMutationTicket => ({
    id: ++mutationStarted.current,
    reads: readStarted.current,
  }),
  [],
);

const readStatus = useCallback(
  async ({ signal }: { signal: AbortSignal }) => {
    const started = ++readStarted.current;
    let next: CloudRelayStatus;
    if (!initialStatus.current) {
      initialStatus.current = cloudRelayApi.status();
      next = await initialStatus.current;
      if (signal.aborted) {
        const cached = queryClient.getQueryData<CloudRelayStatus>(statusKey);
        const applied = lastMutation.current;
        if (
          !acknowledgedWithoutStatus.current &&
          ((cached && next.generation > cached.generation) ||
            (!cached && (!applied || applied.reads < started)))
        ) {
          queryClient.setQueryData(statusKey, next);
          lastRead.current = { started, status: next };
        }
        return next;
      }
    } else {
      try {
        await initialStatus.current;
      } catch {
        // 首次恢复失败后，后续读取仍可重试。
      }
      if (signal.aborted) throw new DOMException("Aborted", "AbortError");
      next = await cloudRelayApi.status();
    }
    const cached = queryClient.getQueryData<CloudRelayStatus>(statusKey);
    const snapshot = lastRead.current?.status;
    const previous =
      snapshot && (!cached || snapshot.generation > cached.generation)
        ? snapshot
        : cached;
    if (previous && next.generation < previous.generation) return previous;
    const selected = preserveSyncFailure(next, previous);
    if (!signal.aborted) lastRead.current = { started, status: selected };
    return selected;
  },
  [queryClient],
);
```

将 `useQuery` 的 `queryFn` 改为 `readStatus`。保留现有 `retry` 和窗口聚焦刷新配置。在查询定义之后加入以下刷新函数，等待取消完成后才重新读取。同一 tick 的多次刷新合并为最后一次。取消查询可能发生在读取已取得结果、但 Query 尚未写入缓存的间隙，因此重读前先保留符合代次和顺序的已完成快照。

```ts
const refreshStatus = useCallback(async () => {
  const revision = ++refreshRevision.current;
  await queryClient.cancelQueries({ queryKey: statusKey });
  if (revision !== refreshRevision.current) return;

  const cached = queryClient.getQueryData<CloudRelayStatus>(statusKey);
  const snapshot = lastRead.current;
  const applied = lastMutation.current;
  if (snapshot && (!cached || snapshot.status.generation > cached.generation)) {
    queryClient.setQueryData(statusKey, snapshot.status);
  } else if (
    snapshot &&
    cached &&
    snapshot.status.generation === cached.generation &&
    snapshot.status.account?.id === cached.account?.id &&
    (!applied ||
      applied.generation !== cached.generation ||
      snapshot.started > applied.reads)
  ) {
    queryClient.setQueryData(statusKey, mergeClients(cached, snapshot.status));
  }
  return refetch();
}, [queryClient, refetch]);
```

将 `publish` 放在 `refreshStatus` 和 `refreshProviders` 定义之后。循环处理取消期间新启动的读取，最后一次 `await` 结束后连续读取和写入缓存。对于同代较旧 mutation，保留已应用的命令结果，并在读取确实晚于该命令开始时合并兼容性。

```ts
const publish = useCallback(
  async (
    next: CloudRelayStatus,
    ticket: StatusMutationTicket,
    reconciled: boolean,
  ) => {
    for (;;) {
      const started = readStarted.current;
      await queryClient.cancelQueries({ queryKey: statusKey });
      if (started === readStarted.current) break;
    }

    let previous = queryClient.getQueryData<CloudRelayStatus>(statusKey);
    const snapshot = lastRead.current;
    let refreshTarget: CloudRelayStatus | undefined;
    if (
      snapshot &&
      (!previous || snapshot.status.generation > previous.generation)
    ) {
      previous = snapshot.status;
      queryClient.setQueryData(statusKey, previous);
      refreshTarget = previous;
    }

    const applied = lastMutation.current;
    const stale =
      previous &&
      (next.generation < previous.generation ||
        (next.generation === previous.generation &&
          applied?.generation === next.generation &&
          applied.id > ticket.id));

    if (!stale) {
      let published = next;
      if (
        snapshot &&
        snapshot.started > ticket.reads &&
        snapshot.status.generation === next.generation &&
        snapshot.status.account?.id === next.account?.id
      ) {
        published = mergeClients(published, snapshot.status);
      }
      if (!reconciled) published = preserveSyncFailure(published, previous);
      queryClient.setQueryData(statusKey, published);
      lastMutation.current = { ...ticket, generation: next.generation };
      refreshTarget = published;
    } else if (
      snapshot &&
      previous &&
      snapshot.status.generation === previous.generation &&
      snapshot.status.account?.id === previous.account?.id &&
      (!applied ||
        applied.generation !== previous.generation ||
        snapshot.started > applied.reads)
    ) {
      const published = mergeClients(previous, snapshot.status);
      queryClient.setQueryData(statusKey, published);
      refreshTarget = published;
    }

    if (refreshTarget) await refreshProviders(refreshTarget);
    await refreshStatus();
  },
  [queryClient, refreshProviders, refreshStatus],
);
```

将 `sync` 与 `run` 接入 ticket。同步入口在调用 `mutateAsync` 前生成 ticket。

```ts
const sync = useMutation({
  mutationFn: (_ticket: StatusMutationTicket) => cloudRelayApi.sync(),
  onSuccess: (next, ticket) => publish(next, ticket, true),
});

const run = async (
  command: () => Promise<CloudRelayStatus>,
  reconciled: (next: CloudRelayStatus) => boolean = () => false,
) => {
  const ticket = beginMutation();
  const next = await command();
  await publish(next, ticket, reconciled(next));
};
```

在返回对象中使用以下调用。密码登录只有返回 account 时完成 reconcile，TOTP 与退出登录完成 reconcile，浏览器开始登录与取消登录使用默认值。

```ts
loginPassword: (email: string, password: string) =>
  run(() => cloudRelayApi.password(email, password), (next) => Boolean(next.account)),
verifyTotp: (code: string) => run(() => cloudRelayApi.verifyTotp(code), () => true),
loginBrowser: async () => {
  try {
    await run(cloudRelayApi.browser);
  } catch (error) {
    void refreshStatus();
    throw error;
  }
},
cancelLogin: () => run(cloudRelayApi.cancel),
synchronize: () => sync.mutateAsync(beginMutation()),
logout: () => run(cloudRelayApi.logout, () => true),
```

事件监听回调改为 `void refreshStatus().catch(() => {})`。监听注册完成后的补读也调用同一函数。hook 返回对象中的 `refreshStatus` 使用新的稳定函数，原有 `refreshProviders` 对账号切换的缓存清理继续执行。执行时按 3.1 的屏障测试验证这一协调方式，包括读取已完成但尚未提交缓存的微任务窗口。

首次读取即使被取消，真实 Tauri 命令仍可能完成恢复并返回仅存在于该响应的 `syncFailed`。上面的首次读取分支在尚无更新的命令结果或出现更高代次时，保留该响应。后续读取只从缓存沿用合成错误，因此成功 reconcile、真实错误或新代次能替换它。

`acknowledge` 在后端确认提示之后，也需要等待旧状态读取停止，再同步更新缓存。缓存为空时记录这一事实，避免尚在运行的首次读取将旧提示写入缓存。将原函数替换为以下代码。

```ts
acknowledge: async () => {
  await cloudRelayApi.acknowledgeStartupPrompt();
  for (;;) {
    const started = readStarted.current;
    await queryClient.cancelQueries({ queryKey: statusKey });
    if (started === readStarted.current) break;
  }
  if (!queryClient.getQueryData<CloudRelayStatus>(statusKey) && !lastRead.current) {
    acknowledgedWithoutStatus.current = true;
  }
  if (lastRead.current) {
    lastRead.current = {
      ...lastRead.current,
      status: { ...lastRead.current.status, noticePending: false },
    };
  }
  queryClient.setQueryData<CloudRelayStatus>(
    statusKey,
    (current) => current && { ...current, noticePending: false },
  );
},
```

同代状态响应没有服务端修订号。读取与 mutation 并发时，以命令结果处理登录阶段和错误，以 mutation 开始后发出的同代读取处理兼容性，并在命令结束后重读。如果并发读取含有更新的真实错误而后续重读失败，页面可能暂时显示命令返回的较早错误，直到再次成功刷新。首次恢复结果与已应用的同代命令重叠时，也以已应用命令的错误为准。此顺序约定和失败路径必须通过 3.1 的实际 hook 测试验证。

### 3.3　在供应商页和生效模式变化后刷新

将 `App.tsx` 中只针对 CloudRelay 页的 effect 改为下面的实现。

```ts
useEffect(() => {
  if (currentView === "cloudrelay" || currentView === "providers") {
    void refreshCloudRelayStatus().catch(() => {});
  }
}, [activeApp, currentView, refreshCloudRelayStatus]);
```

给 `SwitchModePanelProps` 增加 `onCloudRelayModeChange?: () => Promise<unknown>`，在参数解构中取出该属性，在 `useAppMode(app)` 之后加入以下 effect。

```ts
useEffect(() => {
  if (modeView?.mode && onCloudRelayModeChange) {
    void onCloudRelayModeChange().catch(() => {});
  }
}, [modeView?.mode, onCloudRelayModeChange]);
```

在 `App.tsx` 的 `<SwitchModePanel>` 传入 `onCloudRelayModeChange={refreshCloudRelayStatus}`。已有 `onViewChange` 继续负责正在浏览的页签。

### 3.4　验证并提交

再次运行 3.1 的命令并运行 `pnpm typecheck`，预期退出码均为 0。检查同步失败提示与账号切换后的供应商缓存清理仍被测试覆盖。

```bash
git add src/hooks/useCloudRelay.ts src/App.tsx src/components/providers/mode/SwitchModePanel.tsx tests/hooks/useCloudRelay.test.tsx tests/components/SwitchModePanel.test.tsx tests/integration/App.test.tsx
git commit -m "fix(cloudrelay): refresh compatibility for provider views"
```

## 任务 4　在供应商卡片显示推荐

**文件**

- 修改 `src/App.tsx`、`src/components/providers/mode/SwitchModePanel.tsx`、`src/components/providers/ProviderList.tsx` 和 `src/components/providers/ProviderCard.tsx`。
- 修改 `tests/components/ProviderList.test.tsx`、`tests/components/ProviderCard.cloudRelay.test.tsx` 和 `tests/integration/App.test.tsx`。

### 4.1　编写列表和卡片测试

在 `ProviderList.test.tsx` 的 `describe` 中增加以下测试。该文件已有 `baseProps`、`createProvider`、`useDragSortMock` 和 `lastProps`。

```tsx
it("passes recommendations only to matching attached CloudRelay cards", () => {
  const providers = [
    createProvider({ id: "ordinary" }),
    createProvider({ id: "cr-a", meta: { cloudrelay: {} } }),
    createProvider({ id: "cr-b", meta: { cloudrelay: {} } }),
    createProvider({
      id: "cr-detached",
      meta: { cloudrelay: { detached: true } },
    }),
    createProvider({ id: "cr-unmatched", meta: { cloudrelay: {} } }),
  ];
  useDragSortMock.mockReturnValue({
    sortedProviders: providers,
    sensors: [],
    handleDragEnd: vi.fn(),
  });
  renderWithQueryClient(
    <ProviderList
      {...baseProps}
      appId="codex"
      switchMode={switchMode({ active: "direct", view: "direct" })}
      providers={Object.fromEntries(
        providers.map((provider) => [provider.id, provider]),
      )}
      recommendedProviderIds={
        new Set(["cr-a", "cr-b", "cr-detached", "ordinary"])
      }
    />,
  );
  for (const id of ["cr-a", "cr-b"])
    expect(lastProps(id)?.recommended).toBe(true);
  for (const id of ["ordinary", "cr-detached", "cr-unmatched"]) {
    expect(lastProps(id)?.recommended).toBe(false);
  }
  expect(
    screen.getAllByTestId(/^provider-card-/).map((node) => node.dataset.testid),
  ).toEqual(providers.map((provider) => `provider-card-${provider.id}`));
});
```

在 `ProviderCard.cloudRelay.test.tsx` 的 Testing Library 导入中加入 `within`，增加 `import type { CardTone } from "@/components/providers/presentation"`，然后追加以下测试。

```tsx
it.each([
  ["direct", "border-direct-border", "bg-direct-soft"],
  ["route", "border-route-border", "bg-route-soft"],
  ["stack", "border-stack-border", "bg-stack-soft"],
  [undefined, "border-border", "bg-surface"],
] as [CardTone | undefined, string, string][])(
  "preserves %s tone and updates recommendation for re-enable reasons",
  async (tone, border, background) => {
    const i18n = createInstance();
    await i18n.init({
      lng: "zh",
      resources: { zh: { translation: { cloudrelay: zh.cloudrelay } } },
    });
    const queryClient = createTestQueryClient();
    const onSwitch = vi.fn();
    const view = (
      recommended: boolean,
      reason: "protocolChanged" | "credentialChanged",
    ) => (
      <I18nextProvider i18n={i18n}>
        <QueryClientProvider client={queryClient}>
          <ProviderCard
            provider={{
              id: "cloudrelay-fixture",
              name: "Fixture",
              settingsConfig: {},
              meta: { cloudrelay: { activationDisabledReason: reason } },
            }}
            appId="claude"
            isCurrent
            recommended={recommended}
            presentation={{
              tone,
              chips: [],
              buttons: [
                { key: "switch", label: "Switch fixture", onClick: onSwitch },
              ],
            }}
            onEdit={vi.fn()}
            onDelete={vi.fn()}
            onConfigureUsage={vi.fn()}
            onOpenWebsite={vi.fn()}
          />
        </QueryClientProvider>
      </I18nextProvider>
    );
    const { rerender } = render(view(true, "protocolChanged"));
    const card = screen
      .getByRole("heading", { name: "CloudRelay" })
      .closest("div.group")!;
    expect(card).toHaveClass(border, background, "ring-2", "ring-action");
    expect(
      within(card).getByText("推荐").querySelector("svg.lucide-star"),
    ).toHaveAttribute("aria-hidden", "true");
    expect(
      within(card).getByText(zh.cloudrelay.reasons.protocolChanged),
    ).toBeVisible();
    fireEvent.click(
      within(card).getByRole("button", { name: "Switch fixture" }),
    );
    expect(onSwitch).toHaveBeenCalledTimes(1);

    rerender(view(true, "credentialChanged"));
    expect(
      within(card).getByText(zh.cloudrelay.reasons.credentialChanged),
    ).toBeVisible();
    expect(
      within(card).getByText("推荐").querySelector("svg.lucide-star"),
    ).toHaveAttribute("aria-hidden", "true");
    fireEvent.click(
      within(card).getByRole("button", { name: "Switch fixture" }),
    );
    expect(onSwitch).toHaveBeenCalledTimes(2);

    rerender(view(false, "credentialChanged"));
    expect(within(card).queryByText("推荐")).not.toBeInTheDocument();
    expect(card).not.toHaveClass("ring-2");
    expect(card).not.toHaveClass("ring-action");
    expect(card).toHaveClass(border, background);
    expect(
      within(card).getByText(zh.cloudrelay.reasons.credentialChanged),
    ).toBeVisible();
  },
);
```

在 `App.test.tsx` 的 `ProviderList` mock 参数解构中加入 `appId` 和 `recommendedProviderIds`，在现有 mock 的根 `<div>` 内加入两个测试节点。

```tsx
<div data-testid="recommendation-app">{appId}</div>
<div data-testid="recommended-provider-ids">
  {JSON.stringify(Array.from(recommendedProviderIds ?? []).sort())}
</div>
```

导入 `CloudRelayStatus` 类型，并在 App 集成测试的 `describe` 内追加以下测试。

```tsx
it("passes current-account recommendation ids through both provider entry points", async () => {
  setSettings({
    firstRunNoticeConfirmed: true,
    newLayoutNoticeConfirmed: true,
    whatsNewSeenVersion: appVersion,
  });
  setProviders("codex", {
    "cr-account-a": {
      id: "cr-account-a",
      name: "Current account",
      settingsConfig: {},
      meta: { cloudrelay: {} },
    },
    "cr-account-b": {
      id: "cr-account-b",
      name: "Old account",
      settingsConfig: {},
      meta: { cloudrelay: {} },
    },
  });
  setProviders("kimi", {
    "cr-kimi": {
      id: "cr-kimi",
      name: "Kimi",
      settingsConfig: {},
      meta: { cloudrelay: {} },
    },
  });
  let status: CloudRelayStatus = {
    phase: "signedIn",
    account: { id: "a", email: "fixture@example.invalid" },
    browserAvailable: false,
    passwordAvailable: true,
    noticePending: false,
    generation: 1,
    persistent: true,
    syncing: false,
    keys: [
      {
        id: "1",
        providerId: "cr-account-a",
        name: "OpenAI",
        maskedKey: "••••",
        status: "active",
        platform: "openai",
        clients: [{ appId: "codex", compatible: true }],
      },
      {
        id: "2",
        providerId: "cr-kimi",
        name: "Kimi",
        maskedKey: "••••",
        status: "active",
        platform: "kimi",
        clients: [{ appId: "kimi", compatible: true }],
      },
    ],
  };
  server.use(
    http.post("http://tauri.local/cloudrelay_get_status", () =>
      HttpResponse.json(status),
    ),
  );
  const { default: App } = await import("@/App");
  const { client } = renderApp(App);
  fireEvent.click(sidebarApp("Codex"));
  await waitFor(() => {
    expect(screen.getByTestId("recommendation-app")).toHaveTextContent("codex");
    expect(screen.getByTestId("provider-list")).toHaveTextContent(
      "cr-account-a",
    );
    expect(screen.getByTestId("provider-list")).toHaveTextContent(
      "cr-account-b",
    );
    expect(screen.getByTestId("recommended-provider-ids")).toHaveTextContent(
      '["cr-account-a"]',
    );
  });
  status = {
    ...status,
    keys: status.keys.map((key) =>
      key.id === "1"
        ? {
            ...key,
            clients: [
              { appId: "codex", compatible: false, reason: "requiresRouting" },
            ],
          }
        : key,
    ),
  };
  act(() => client.setQueryData(["cloudrelay", "status"], status));
  await waitFor(() =>
    expect(screen.getByTestId("recommended-provider-ids")).toHaveTextContent(
      "[]",
    ),
  );
  fireEvent.click(sidebarApp("Kimi Code"));
  await waitFor(() => {
    expect(screen.getByTestId("recommendation-app")).toHaveTextContent("kimi");
    expect(screen.getByTestId("recommended-provider-ids")).toHaveTextContent(
      '["cr-kimi"]',
    );
  });
});
```

另用 fake timers 验证停留在供应商页时到期的 Key 从集合中消失，另一个未到期 Key 保持推荐。使用任务 2 的 hook 测试控制多个到期时间，并在该 App 测试中断言传给列表的集合发生变化。

```bash
pnpm test:unit tests/components/ProviderList.test.tsx tests/components/ProviderCard.cloudRelay.test.tsx tests/integration/App.test.tsx
```

预期新增测试失败。

### 4.2　计算推荐供应商 ID

在 `App.tsx` 导入 `useCloudRelayExpiry` 与 `isCloudRelayKeyRecommended`。在 `const cloudRelay = useCloudRelay()` 后计算。

```ts
const cloudRelayKeys = cloudRelay.status?.keys ?? [];
const cloudRelayNow = useCloudRelayExpiry(cloudRelayKeys);
const recommendedProviderIds = new Set(
  cloudRelayKeys.flatMap((key) =>
    key.providerId && isCloudRelayKeyRecommended(key, activeApp, cloudRelayNow)
      ? [key.providerId]
      : [],
  ),
);
```

给 `SwitchModePanelProps` 和 `ProviderListProps` 分别增加可选的 `recommendedProviderIds?: ReadonlySet<string>`，在两层参数中解构并传递。`App.tsx` 同时向 `<SwitchModePanel>` 和普通 `<ProviderList>` 传入该集合。`SwitchModePanel` 的内部 `<ProviderList>` 也传入该集合。

### 4.3　给卡片传递并展示推荐

`ProviderList` 的 `SortableProviderCardProps` 增加 `recommended: boolean`。在 `renderCard` 中传入。

```tsx
recommended={
  Boolean(provider.meta?.cloudrelay && !provider.meta.cloudrelay.detached) &&
  Boolean(recommendedProviderIds?.has(provider.id))
}
```

`ProviderCardProps` 增加可选 `recommended?: boolean`，解构该参数，导入 `Star`。在最外层现有 `cn(...)` 中增加 `recommended && "ring-2 ring-action"`。标题后的现有 `presentation.chips` 之前增加。

```tsx
<>
  {recommended && (
    <span className="inline-flex shrink-0 items-center gap-1 text-caption font-semibold text-action-text">
      <Star aria-hidden="true" className="size-3" />
      {t("cloudrelay.recommended")}
    </span>
  )}
</>
```

卡片现有 `presentation.tone`、按钮、菜单和重新启用提示照常参与渲染。

### 4.4　验证并提交

再次运行 4.1 的命令，并运行 `pnpm typecheck`。预期退出码均为 0。

```bash
git add src/App.tsx src/components/providers/mode/SwitchModePanel.tsx src/components/providers/ProviderList.tsx src/components/providers/ProviderCard.tsx tests/components/ProviderList.test.tsx tests/components/ProviderCard.cloudRelay.test.tsx tests/integration/App.test.tsx
git commit -m "feat(cloudrelay): highlight recommended provider cards"
```

## 任务 5　给倍率勋章换用金币图标

**文件**

- 修改 `src/components/cloudrelay/CloudRelayKeyBadges.tsx`。
- 修改 `tests/components/CloudRelayKeyBadges.test.tsx`。

### 5.1　编写图标回归测试

在现有 `0×` 测试中追加。

```ts
const rate = container.querySelector('[data-cloudrelay-badge="rate"]');
expect(rate).toHaveTextContent("0×");
expect(rate?.querySelector("svg.lucide-coins")).toHaveAttribute(
  "aria-hidden",
  "true",
);
```

```bash
pnpm test:unit tests/components/CloudRelayKeyBadges.test.tsx
```

预期新增图标断言失败。

### 5.2　替换图标

在 `CloudRelayKeyBadges.tsx` 的 lucide-react 导入中将 `Calculator` 换成 `Coins`，并将倍率勋章的 `icon: Calculator` 换成 `icon: Coins`。

### 5.3　验证并提交

再次运行 5.1 的测试命令，预期所有测试通过，包括 `0×` 和缺省倍率用例。再运行两个页面相关的测试。

```bash
pnpm test:unit tests/components/CloudRelayPage.test.tsx tests/components/ProviderCard.cloudRelay.test.tsx
git add src/components/cloudrelay/CloudRelayKeyBadges.tsx tests/components/CloudRelayKeyBadges.test.tsx
git commit -m "style(cloudrelay): use coins for group multiplier"
```

## 任务 6　完整验证和视觉验收

### 6.1　运行前端和后端检查

```bash
pnpm typecheck
pnpm test:unit
pnpm build:renderer
pnpm knip
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --lib -E 'test(cloudrelay_)'
git diff --check 8014ece4...HEAD
```

预期命令退出码均为 0。记录各测试套件的数量和跳过项。若依赖或测试失败，定位失败后再继续，不用其他命令替代失败的验证。

### 6.2　验收真实组件的明暗主题

使用 `docs/plans/2026-12-01-cloudrelay-key-recommendations.md` 中任务 4.2 的临时 Vite 预览夹具作为起点。保留其中的合成 `status`、`noop` 和主题切换代码，增加以下导入。

```tsx
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { ProviderCard } from "@/components/providers/ProviderCard";
import type { CardTone } from "@/components/providers/presentation";
```

将夹具末尾的 `createRoot(root).render(...)` 替换为以下代码，渲染真实 CloudRelay 页面和真实供应商卡片。

```tsx
const queryClient = new QueryClient({
  defaultOptions: { queries: { retry: false } },
});
const cards: {
  label: string;
  tone?: CardTone;
  recommended: boolean;
  reason?: string;
}[] = [
  { label: "Ordinary", recommended: false },
  { label: "Direct", tone: "direct", recommended: true },
  { label: "Route", tone: "route", recommended: true },
  {
    label: "Stack",
    tone: "stack",
    recommended: true,
    reason: "protocolChanged",
  },
];
createRoot(root).render(
  <QueryClientProvider client={queryClient}>
    <main className="min-h-screen space-y-5 bg-app p-5 text-fg-1">
      <div className="space-y-3">
        {cards.map((card) => (
          <ProviderCard
            key={card.label}
            provider={{
              id: card.label,
              name: card.label,
              settingsConfig: {},
              meta: {
                cloudrelay: {
                  name: card.label,
                  groupName: "Fixture group",
                  platform: "openai",
                  groupRateMultiplier: card.label === "Ordinary" ? null : "0",
                  activationDisabledReason: card.reason,
                },
              },
            }}
            appId="codex"
            isCurrent={Boolean(card.tone)}
            recommended={card.recommended}
            presentation={{ tone: card.tone, chips: [], buttons: [] }}
            onEdit={noop}
            onDelete={noop}
            onConfigureUsage={noop}
            onOpenWebsite={noop}
          />
        ))}
      </div>
      <CloudRelayPage
        status={status}
        onLogin={noop}
        onSync={noop}
        onLogout={noop}
        onManageKeys={noop}
        onCopy={noop}
        onOpenClient={noop}
      />
    </main>
  </QueryClientProvider>,
);
```

将原夹具中至少一条 Key 的 `groupRateMultiplier` 设为 `null`，以便两个页面都覆盖缺省倍率。使用前一计划中的 Vite 和 Playwright 命令，在 1000 px 浅色和 900 px 深色视口截图。再用约 380 px 的组件视口检查勋章换行。使用 @webapp-testing 检查星形文字、外描边、原模式色、重新启用提示、两类页面的金币图标、`0×`、未知倍率和横向溢出，并保留脱敏截图。

列表搜索、原序、模式切换、同步、到期和账号切换由任务 2 至 4 的自动化测试检查。重新启用按钮和菜单由 `ProviderList.test.tsx` 的实际列表测试验证。

### 6.3　审查交付范围

检查 `git status --short --branch`、`git diff --stat 8014ece4...HEAD` 和任务测试结果。确认每个验收条件都有对应证据后，再决定分支集成方式。

## 实施记录

- 公开状态从站点、账号和 Key ID 计算 `providerId`。Serde 从快照读取时忽略此字段。每次状态响应只读取一次各客户端的生效模式，响应内的所有 Key 使用同一份模式结果。
- 状态刷新等待首次账号恢复完成。同步推进目录代次时，采用完成模型发现及供应商投影后的命令结果，并重新读取供应商列表。浏览器登录完成以及保存受管供应商编辑后也会刷新状态。
- 同代响应依靠客户端观察到的请求顺序处理旧兼容结果。目录更新与模式切换重叠时，命令完成后重新读取当前模式的兼容结果。
- Chromium 使用合成 Key 验证了 1000 px 浅色和 900 px 深色界面。两个页面显示金币、`0×` 和缺省值。供应商卡片的星标、外描边和模式配色同时显示，两种重新启用提示的操作均通过。补充的 380 px 试验中，开启和关闭推荐时倍率值都会裁切。桌面窗口最小宽度为 900 px。

| 验证                                                                                                   | 结果                     |
| ------------------------------------------------------------------------------------------------------ | ------------------------ |
| `pnpm test:unit`                                                                                       | 367 个文件，4,890 项通过 |
| `cargo nextest run --offline --locked --manifest-path src-tauri/Cargo.toml --profile ci`               | 5,478 项通过，12 项跳过  |
| `pnpm typecheck`、`pnpm build:renderer`、`pnpm knip`                                                   | 通过                     |
| `cargo fmt --check --manifest-path src-tauri/Cargo.toml`、修改文件的 Prettier 检查、`git diff --check` | 通过                     |
