# CloudRelay 导入默认 API 协议 Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在 CR-Switch 导入 CloudRelay Key 时，根据分组平台、目标客户端和模型目录选择默认 API 协议。

**Architecture:** Rust 后端沿用现有的导入、模型发现及启用入口，在客户端直连和已开启的路由转换两层候选内应用平台优先级。已启用的托管配置使用保存在本机的投影和凭证引用，显式重新启用时才应用新的默认协议。React 复用供应商卡片的状态提示和重新启用操作。

**Tech Stack:** Rust、Tauri、Serde、Tokio、React、TypeScript、i18next、Vitest。

---

## 实施基线

在分支 `cr/cloudrelay-import-protocol` 和工作树 `.worktrees/cloudrelay-import-protocol` 执行，桌面基线是 `88a569eb376ff3bba9d3c9a565b97d0bfb56c125`。网关行为核对自本地 `sub2api_cloudrelay` 提交 `1957b499324ab7324563fb33c1e87dae87ff615a`。本计划使用现有的 Key API 和模型目录。 [现有导入设计](2026-12-01-cloudrelay-default-provider-design.md) · [桌面验收基线](2026-12-01-cloudrelay-default-provider-verification.md)

执行用例时使用 @superpowers:test-driven-development 和 @superpowers:verification-before-completion。Rust 运行环境使用临时 `CC_SWITCH_TEST_HOME`。夹具为合成 Key，HTTP 只指向本地测试网关。前端使用 `pnpm install --frozen-lockfile` 安装锁定依赖。

## 已确认的协议规则

平台来自 Key 的 `group.platform`。使用平台 ID 精确匹配。同一把 Key 在不同客户端可以选到不同协议。先检查客户端能直接使用的候选，只有路由已开启时才检查转换候选。每一层从左到右选择第一个有兼容模型的协议。OpenCode 导入 OpenAI Key 时优先用 Responses，WorkBuddy 导入相同 Key 时可用 Chat Completions。

| `group.platform` | 首选 → 回退                                                             |
| ---------------- | ----------------------------------------------------------------------- |
| `openai`         | Responses → Chat Completions → Messages（需 `allow_messages_dispatch`） |
| `anthropic`      | Messages → Responses → Chat Completions                                 |
| `gemini`         | GenerateContent → Chat Completions                                      |
| `antigravity`    | GenerateContent → Messages → Responses → Chat Completions               |
| `grok`           | Responses → Chat Completions → Messages                                 |
| `kimi`           | Chat Completions → Responses → Messages                                 |
| `zhipu`          | Chat Completions → Messages → Responses                                 |
| `deepseek`       | Chat Completions → Responses → Messages                                 |
| `minimax`        | Messages → Chat Completions → Responses                                 |
| `opencode_go`    | Chat Completions → Responses → Messages                                 |
| `typesafe`       | 保留 Key，显示协议暂不兼容                                              |
| `command_code`   | Chat Completions → Messages → Responses                                 |
| `cline`          | Chat Completions → Responses → Messages                                 |
| `composite`      | Chat Completions → Responses → Messages → GenerateContent               |

Messages、Responses 和 Chat Completions 继续通过现有的客户端配置写入 `/v1/messages`、`/v1/responses` 或 `/v1/chat/completions`。Gemini 使用 `/v1beta/models/{model}:generateContent` 及流式对应端点。Antigravity 的 Messages 和 GenerateContent 使用 `/antigravity` 前缀，Responses 和 Chat Completions 使用主网关。Gemini Interactions 和 TypeSafe System One 是独立接入工作。 [客户端配置生成](../../src-tauri/src/services/cloudrelay/providers.rs) · [平台与专用前缀](../../src-tauri/src/services/cloudrelay/compatibility.rs)

模型目录提供 `supported_endpoint_types` 时，以受支持的交集筛选模型。缺失和 `null` 视为未声明，使用平台规则和现有模型过滤。空数组、只有未知协议或格式无效的声明没有可用协议。Composite 缺少声明时沿用现有的已知模型家族判断。目录加载失败、没有兼容模型、未知平台、未分组和仅 Claude Code 分组继续提供对应状态。 [模型匹配及原因码](../../src-tauri/src/services/cloudrelay/compatibility.rs)

## 任务 1　按平台优先级排列各层候选

- `src-tauri/src/services/cloudrelay/compatibility.rs:66` 中的 `native_protocols`、`routing_protocols`、`group_protocols` 和 `candidates`
- `src-tauri/src/services/cloudrelay/compatibility_tests.rs`

### 1.1　添加各平台排序回归用例

将以下用例加入 `compatibility_tests.rs`。OpenCode 能直连四种协议，使用它核对平台顺序。专用客户端用例验证候选层级。

```rust
#[test]
fn cloudrelay_compat_default_uses_platform_order() {
    use Protocol::*;

    let table: &[(&str, &[Protocol])] = &[
        ("openai", &[Responses, Chat, Messages]),
        ("anthropic", &[Messages, Responses, Chat]),
        ("gemini", &[Gemini, Chat]),
        ("antigravity", &[Gemini, Messages, Responses, Chat]),
        ("grok", &[Responses, Chat, Messages]),
        ("kimi", &[Chat, Responses, Messages]),
        ("zhipu", &[Chat, Messages, Responses]),
        ("deepseek", &[Chat, Responses, Messages]),
        ("minimax", &[Messages, Chat, Responses]),
        ("opencode_go", &[Chat, Responses, Messages]),
        ("command_code", &[Chat, Messages, Responses]),
        ("cline", &[Chat, Responses, Messages]),
        ("composite", &[Chat, Responses, Messages, Gemini]),
    ];
    for &(platform, expected) in table {
        assert_eq!(
            candidates(&AppType::OpenCode, true, Some(platform), false, false, true, false)
                .unwrap(),
            expected,
            "{platform}"
        );
    }
    assert_eq!(
        candidates(&AppType::OpenCode, true, Some("typesafe"), false, false, false, true),
        Err(Reason::UnsupportedProtocol)
    );
    assert_eq!(
        candidates(&AppType::OpenCode, true, Some("openai"), false, false, false, false)
            .unwrap(),
        [Responses, Chat]
    );
}

#[test]
fn cloudrelay_compat_default_keeps_native_before_conversion() {
    use Protocol::*;

    assert_eq!(
        candidates(&AppType::Codex, true, Some("anthropic"), false, false, false, true)
            .unwrap(),
        [Responses, Messages, Chat]
    );
    assert_eq!(
        candidates(&AppType::Claude, true, Some("antigravity"), false, false, false, true)
            .unwrap(),
        [Messages, Gemini, Responses, Chat]
    );
    assert_eq!(
        candidates(&AppType::WorkBuddy, true, Some("openai"), false, false, false, false)
            .unwrap(),
        [Chat]
    );
    assert_eq!(
        candidates(&AppType::Codex, true, Some("gemini"), false, false, false, false),
        Err(Reason::RequiresRouting)
    );
    assert_eq!(
        candidates(&AppType::Codex, true, Some("gemini"), false, false, false, true)
            .unwrap(),
        [Chat]
    );
}
```

### 1.2　验证旧逻辑下当场失败

```bash
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_compat_default_
```

旧代码排序为 OpenCode OpenAI 先 Chat Completions，Codex 路由 Anthropic 则把 Chat Completions 排在 Messages 前。预期两项用例均因协议顺序断言失败。

### 1.3　按平台顺序过滤客户端能力

替换 `group_protocols` 及 `candidates` 里的 `pick` 闭包。保留 Key 和分组限制、直连与转换的分层及原因枚举。

```rust
fn group_protocols(platform: &str, allow_messages: bool) -> Option<&'static [Protocol]> {
    use Protocol::*;

    match platform {
        "openai" if allow_messages => Some(&[Responses, Chat, Messages]),
        "openai" => Some(&[Responses, Chat]),
        "anthropic" => Some(&[Messages, Responses, Chat]),
        "gemini" => Some(&[Gemini, Chat]),
        "antigravity" => Some(&[Gemini, Messages, Responses, Chat]),
        "grok" => Some(&[Responses, Chat, Messages]),
        "kimi" | "deepseek" | "opencode_go" | "cline" => Some(&[Chat, Responses, Messages]),
        "zhipu" | "command_code" => Some(&[Chat, Messages, Responses]),
        "minimax" => Some(&[Messages, Chat, Responses]),
        "composite" => Some(&[Chat, Responses, Messages, Gemini]),
        // System One uses a protocol that the desktop adapters do not implement.
        "typesafe" => Some(&[]),
        _ => None,
    }
}
```

```rust
let pick = |protocols: &[Protocol]| -> Vec<Protocol> {
    offered
        .iter()
        .copied()
        .filter(|protocol| protocols.contains(protocol))
        .collect()
};
```

### 1.4　跑排序、分组限制和专用前缀用例

```bash
cargo fmt --manifest-path src-tauri/Cargo.toml
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_compat_
```

预期 `cloudrelay_compat_default_` 新用例和现有 `cloudrelay_compat_` 用例全部通过。

### 1.5　提交排序和测试

```bash
git add src-tauri/src/services/cloudrelay/{compatibility.rs,compatibility_tests.rs}
git commit -m "feat(cloudrelay): apply platform protocol defaults"
```

## 任务 2　用模型目录筛选可用协议

- `src-tauri/src/services/cloudrelay/compatibility.rs:158` 中的 `Model`、`parse_models` 和 `match_model`
- `src-tauri/src/services/cloudrelay/compatibility_tests.rs`
- `src-tauri/src/services/cloudrelay/provider_tests.rs`

### 2.1　覆盖目录未声明、明确声明和模型回退

在 `compatibility_tests.rs` 加入以下测试，重复使用现有的模型解析器和匹配器。

```rust
#[test]
fn cloudrelay_compat_endpoint_metadata_constrains_models() {
    let models = parse_models(&serde_json::json!({"data": [
        {"id": "gpt-unlisted"},
        {"id": "gpt-null", "supported_endpoint_types": null},
        {"id": "gpt-empty", "supported_endpoint_types": []},
        {"id": "gpt-unknown", "supported_endpoint_types": ["interactions"]},
        {"id": "gpt-malformed", "supported_endpoint_types": "openai-responses"},
        {"id": "gpt-chat", "supported_endpoint_types": ["openai-chat", "future-api"]},
        {"id": "public-alias"},
        {"id": "public-responses", "supported_endpoint_types": ["openai-responses"]}
    ]}));
    let supports = |platform: &str, protocol, index: usize| {
        match_model(&AppType::OpenCode, platform, protocol, &models[index])
    };
    assert!(supports("openai", Protocol::Responses, 0));
    assert!(supports("openai", Protocol::Responses, 1));
    for index in [2, 3, 4] {
        assert!(!supports("openai", Protocol::Responses, index));
        assert!(!supports("openai", Protocol::Chat, index));
    }
    assert!(supports("openai", Protocol::Chat, 5));
    assert!(!supports("openai", Protocol::Responses, 5));
    assert!(!supports("composite", Protocol::Chat, 6));
    assert!(supports("composite", Protocol::Responses, 7));
}
```

在 `provider_tests.rs` 加入模型与候选交集的集成用例，直接调用生产代码使用的 `compatible_models`。

```rust
#[test]
fn cloudrelay_compat_model_selection_falls_back_to_chat() {
    let catalog = CloudRelayCatalog {
        account: None,
        keys: Vec::new(),
        model_base_url: None,
        generation: 0,
        persistent: true,
    };
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id": "1", "name": "Fixture", "platform": "openai",
        "maskedKey": "••••", "status": "active"
    }))
    .unwrap();
    let models = HashMap::from([(
        "/v1/models".to_string(),
        compatibility::parse_models(&json!({"data": [
            {"id": "gpt-chat", "supported_endpoint_types": ["openai-chat"]},
            {"id": "gpt-unknown", "supported_endpoint_types": ["future-api"]}
        ]})),
    )]);

    let (protocol, selected) =
        compatible_models(&AppType::OpenCode, &catalog, &key, Some(&models), false).unwrap();
    assert_eq!(protocol, Protocol::Chat);
    assert_eq!(
        selected.iter().map(|model| model.id.as_str()).collect::<Vec<_>>(),
        ["gpt-chat"]
    );
    let empty = HashMap::from([("/v1/models".to_string(), Vec::new())]);
    assert_eq!(
        compatible_models(&AppType::OpenCode, &catalog, &key, Some(&empty), false).unwrap_err(),
        Reason::NoCompatibleModel
    );
    assert_eq!(
        compatible_models(&AppType::OpenCode, &catalog, &key, None, false).unwrap_err(),
        Reason::ModelCatalogUnavailable
    );
}
```

### 2.2　验证旧解析器忽略了不可用声明

```bash
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_compat_
```

预期两项新增用例失败。旧解析器把没有可识别协议的声明当成缺失，导致空数组、未知协议或无效类型放行。

### 2.3　保留字段是否声明的信息

将 `Model.advertised_protocols` 改成 `Option<Vec<Protocol>>`。在 `parse_models` 中用下面两行替换现有 `capabilities` 定义。保留 `capabilities` 现有的媒体过滤逻辑和其余过滤条件。

```rust
let endpoint_types = entry.get("supported_endpoint_types").filter(|value| !value.is_null());
let capabilities = endpoint_types.and_then(Value::as_array);
```

在创建 `Model` 时替换该字段。`Some(Vec::new())` 表示声明中没有可识别协议。

```rust
advertised_protocols: endpoint_types.map(|_| {
    capabilities
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(advertised_protocol)
        .collect()
}),
```

在 `match_model` 中保留 Claude Desktop 的模型 ID 校验，然后按以下代码检查明确声明。未声明时沿用现有 Composite 和其他平台的分支。

```rust
if let Some(protocols) = &model.advertised_protocols {
    return protocols.contains(&protocol);
}
```

### 2.4　验证明确声明、目录回退和不可用状态

```bash
cargo fmt --manifest-path src-tauri/Cargo.toml
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_compat_
```

预期两项新增用例和任务 1 用例均通过。

### 2.5　提交目录筛选

```bash
git add src-tauri/src/services/cloudrelay/{compatibility.rs,compatibility_tests.rs,provider_tests.rs}
git commit -m "fix(cloudrelay): honor declared model protocols"
```

## 任务 3　同步时保留已启用的协议

- `src-tauri/src/services/cloudrelay/providers.rs:899` 中的 `publish_catalog`
- `src-tauri/src/services/cloudrelay/provider_tests.rs:152` 中的 `cloudrelay_activation_switches_native_clients_without_persisting_keys`

### 3.1　构造已有 Chat Completions 配置的升级场景

在现有 18 客户端启用用例中，在 `assert!(failures.is_empty(), ...)` 后、退出 CloudRelay 账号前调用 `check_protocol_default_changes(&state, &origin).await;`。用同一个夹具将模型目录从仅 Chat Completions 更新到同时支持 Responses。OpenCode 检查原生配置，Claude Code 检查路由配置中只有协议变化的场景。

```rust
async fn check_protocol_default_changes(state: &AppState, origin: &str) {
    use crate::mode::controller;

    let open_code = AppType::OpenCode;
    let claude = AppType::Claude;
    let id = card_id(origin, "1", "1");
    let with_responses = {
        let mut entries = state.cloudrelay.model_cache.entries.lock_recover();
        let entry = entries.get_mut(&id).unwrap();
        let original = entry.clone();
        entry.models.insert(
            "/v1/models".to_string(),
            compatibility::parse_models(&json!({"data": [
                {"id": "gpt-fixture", "supported_endpoint_types": ["openai-chat"]}
            ]})),
        );
        original
    };

    reconcile(state).await.unwrap();
    ProviderService::switch(state, open_code.clone(), &id).unwrap();
    let native_path = crate::opencode_config::get_opencode_config_path().unwrap();
    let before_native = std::fs::read(&native_path).unwrap();
    assert_eq!(
        crate::opencode_config::get_providers().unwrap()[&id]["npm"],
        "@ai-sdk/openai-compatible"
    );

    let mut proxy = state.db.get_global_proxy_config().await.unwrap();
    proxy.listen_port = 0;
    state.db.update_global_proxy_config(proxy).await.unwrap();
    controller::enter_with_route(state, &claude, false, Some(&id))
        .await
        .unwrap();
    let before_placements = std::fs::read(placements_path()).unwrap();
    let before_route = state.db.get_provider_by_id(&id, &claude).unwrap().unwrap();

    state.cloudrelay.model_cache.entries.lock_recover().insert(id.clone(), with_responses);
    state.cloudrelay.sync_keys().await.unwrap();
    reconcile(state).await.unwrap();

    assert_eq!(std::fs::read(&native_path).unwrap(), before_native);
    assert_eq!(std::fs::read(placements_path()).unwrap(), before_placements);
    for app in [&open_code, &claude] {
        let saved = state.db.get_provider_by_id(&id, app).unwrap().unwrap();
        let meta = managed_meta(&saved).unwrap();
        assert_eq!(meta.protocol, Some(Protocol::Chat));
        assert_eq!(meta.activation_disabled_reason.as_deref(), Some("protocolChanged"));
    }
    let saved_route = state.db.get_provider_by_id(&id, &claude).unwrap().unwrap();
    assert!(same_transport(&saved_route, &before_route));
    assert!(proxy_credential(&state.cloudrelay, &claude, &saved_route, None)
        .unwrap()
        .is_some());

    // A database import can omit a managed row while its local placement survives.
    state.db.delete_provider(&claude, &id).unwrap();
    reconcile(state).await.unwrap();
    let restored = state.db.get_provider_by_id(&id, &claude).unwrap().unwrap();
    assert!(same_transport(&restored, &before_route));
    assert_eq!(
        managed_meta(&restored).unwrap().activation_disabled_reason.as_deref(),
        Some("protocolChanged")
    );

    controller::exit(state, &claude).await.unwrap();
}
```

### 3.2　验证旧目录发布会替换协议或用错提示

```bash
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_activation_switches_native_clients_without_persisting_keys
```

预期旧实现至少在 `protocolChanged` 断言处失败。Claude Code 的 Chat Completions 和 Responses 使用同一模型及 `/v1` 地址，单独比较 `settings_config` 无法识别协议变化。即使数据库中的卡片被备份导入省略，也要先检查本机有没有已启用的投影。

### 3.3　用实际传输配置决定是否保留投影

在 `same_transport` 后加上以下函数。用现有 `api_format` 比较真实运行协议，兼容缺少 `cloudrelay.protocol` 的已保存数据。

```rust
fn applied_format(provider: &Provider) -> Option<&str> {
    provider.meta.as_ref()?.api_format.as_deref()
}
```

在 `publish_catalog` 的成功候选分支中，用下面代码替换创建 `provider` 到 `updates.push` 之间的逻辑。保留 `updates.push((app.clone(), provider));`。`same_transport` 同时是请求时的凭证校验依据，因此保留时使用同一个比较函数。凭证引用确有变化时沿用原提示。旧直连当前只剩路由候选时显示需要路由。

```rust
let mut provider = project(&app, id, key, base, *protocol, discovered);
let requires_routing = !compatibility::native_protocols(&app).contains(protocol);
if requires_routing {
    if let Some(meta) = provider.meta.as_mut().and_then(|meta| meta.cloudrelay.as_mut()) {
        meta.activation_disabled_reason = Some(reason_code(Reason::RequiresRouting));
    }
}

let previous = saved.shift_remove(id);
let placement = active_placement(&placements, &app, id);
if let Some(placement) = placement {
    let applied = &placement.projection;
    let reference_changed = state
        .cloudrelay
        .placement_reference(&placement.pin_id)
        .as_deref()
        != models.get(id).map(|entry| entry.reference.as_str());
    let needs_routing = placement.kind == PlacementKind::Direct && requires_routing;
    let protocol_changed = applied_format(applied)
        .zip(applied_format(&provider))
        .is_some_and(|(current, candidate)| current != candidate);
    let reason = if needs_routing {
        Some(reason_code(Reason::RequiresRouting))
    } else if reference_changed {
        Some("credentialChanged".to_string())
    } else if protocol_changed {
        Some("protocolChanged".to_string())
    } else if !same_transport(applied, &provider) {
        Some("credentialChanged".to_string())
    } else {
        None
    };
    if let Some(reason) = reason {
        provider = retain_projection(applied, Some(key), &reason);
    }
    if app.spec().additive {
        provider.meta.get_or_insert_with(Default::default).live_config_managed = Some(true);
    }
}
if let Some(previous) = previous.as_ref().or(placement.map(|row| &row.projection)) {
    provider.sort_index = previous.sort_index;
    provider.created_at = previous.created_at;
}
```

同步沿用现有目录代次、发布锁和批量供应商事务。保留投影时使用原凭证引用、协议、模型及端点。目录错误和退出账号沿用当前的保留或分离流程。

### 3.4　验证目录更新和已启用状态

```bash
cargo fmt --manifest-path src-tauri/Cargo.toml
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_activation_
```

预期原生配置与本机启用记录在同步前后逐字节相同。Claude Code 的旧路由仍通过同一传输校验。重新生成被省略的卡片时保留相同的路由和变更提示。

### 3.5　提交同步保护

```bash
git add src-tauri/src/services/cloudrelay/{providers.rs,provider_tests.rs}
git commit -m "fix(cloudrelay): keep active protocols during key sync"
```

## 任务 4　将新默认协议应用到显式重新启用

- `src-tauri/src/services/cloudrelay/providers.rs:812` 中的 `prepare_route`
- `src-tauri/src/services/provider/mod.rs:7854` 中的 `activate_cloudrelay_direct`
- `src-tauri/src/mode/controller.rs:811` 中的 `enter_locked`、`switch_route_locked`、`switch_route_for_failover_locked`、`set_stack_member_locked`、`resync_route_locked` 和 `resync_saved_row_locked`
- `src-tauri/src/commands/failover.rs:133` 中的 `add_to_failover_queue`
- `src-tauri/src/services/cloudrelay/provider_tests.rs`

### 4.1　覆盖模式刷新和显式启用

在 `check_protocol_default_changes` 的 `controller::exit` 前加入以下断言。先通过正常路由刷新和队列启用入口检查已应用协议，再通过普通客户端切换入口应用新默认。加入 Codex 的直连和已记住路由同时存在的覆盖。

在第一次 `enter_with_route` 后、读取 `before_placements` 前加入 Codex 夹具路由。Codex 在此前的 18 客户端用例中已启用了同一个 Key 的直连。

```rust
let codex = AppType::Codex;
controller::enter_with_route(state, &codex, false, Some(&id))
    .await
    .unwrap();
controller::exit(state, &codex).await.unwrap();
```

将以下断言插入 Claude Code 退出前。

```rust
controller::resync_route(state, &claude).await.unwrap();
assert_eq!(std::fs::read(placements_path()).unwrap(), before_placements);
{
    let _guard = controller::lock_settled(state, &claude).await.unwrap();
    controller::switch_route_for_failover_locked(state, &claude, &id)
        .await
        .unwrap();
}
assert_eq!(std::fs::read(placements_path()).unwrap(), before_placements);
assert!(prepare_route_for_membership(state, &claude, &restored).unwrap().is_none());
assert_eq!(std::fs::read(placements_path()).unwrap(), before_placements);

ProviderService::switch(state, codex.clone(), &id).unwrap();
let codex_route = state.db.get_provider_by_id(&id, &codex).unwrap().unwrap();
assert_eq!(managed_meta(&codex_route).unwrap().protocol, Some(Protocol::Chat));
let codex_direct = placed_native_provider(state, &codex, &id).unwrap().unwrap();
assert_eq!(managed_meta(&codex_direct).unwrap().protocol, Some(Protocol::Responses));
assert!(proxy_credential(&state.cloudrelay, &codex, &codex_route, None)
    .unwrap()
    .is_some());

ProviderService::switch(state, open_code.clone(), &id).unwrap();
assert_eq!(
    crate::opencode_config::get_providers().unwrap()[&id]["npm"],
    "@ai-sdk/openai"
);
controller::set_route(state, &claude, &id).await.unwrap();
for app in [&open_code, &claude] {
    let saved = state.db.get_provider_by_id(&id, app).unwrap().unwrap();
    let meta = managed_meta(&saved).unwrap();
    assert_eq!(meta.protocol, Some(Protocol::Responses));
    assert_eq!(meta.activation_disabled_reason, None);
}
```

### 4.2　验证当前普通刷新会重新计算路由

先加入除 `prepare_route_for_membership` 单行断言以外的用例，再运行定向测试。

```bash
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_activation_switches_native_clients_without_persisting_keys
```

预期旧函数委托手动路由切换，尝试用新的默认协议更新已启用记录，导致第一次 `resync_route` 后的启用记录比较失败。

### 4.3　普通刷新使用已应用的路由

在 `controller.rs` 中保留 `switch_route_locked` 的公共签名，把现有函数体移到 `apply_route_locked`。将原函数开头替换为下列内容，从 `let route = activation...` 起保留现有函数体。

```rust
pub async fn switch_route_locked(
    state: &AppState,
    app: &AppType,
    target: &Provider,
) -> Result<RouteSwitchResult, String> {
    apply_route_locked(state, app, target, RouteUpdate::Select).await
}

enum RouteUpdate {
    Select,
    Failover,
    Refresh,
}

async fn apply_route_locked(
    state: &AppState,
    app: &AppType,
    target: &Provider,
    update: RouteUpdate,
) -> Result<RouteSwitchResult, String> {
    let mode = current::mode_state(app);
    if !mode.is_proxy() {
        return Err(format!("{} 不在代理模式", app.as_str()));
    }
    let activation = match update {
        RouteUpdate::Select => cloudrelay_providers::prepare_route(state, app, target),
        RouteUpdate::Failover => {
            cloudrelay_providers::prepare_route_for_membership(state, app, target)
        }
        RouteUpdate::Refresh => {
            cloudrelay_providers::proxy_credential(&state.cloudrelay, app, target, None)
                .map(|_| None)
        }
    }
    .map_err(err)?;
```

将 `resync_route_locked`、`resync_saved_row_locked` 和 `switch_route_for_failover_locked` 的最终应用调用分别替换成以下各自对应的一行。模式、队列校验、代理运行状态及普通供应商继续沿用原函数体。

```rust
apply_route_locked(state, app, &route, RouteUpdate::Refresh).await.map(|_| ())
apply_route_locked(state, app, provider, RouteUpdate::Refresh).await.map(|_| ())
apply_route_locked(state, app, &target, RouteUpdate::Failover).await.map(|_| ())
```

### 4.4　复用队列和聚合成员的路由记录

在 `providers.rs` 中让 `prepare_route` 和 `prepare_route_for_membership` 共用已有的路由准备流程。添加队列和聚合成员时，已有附着记录由 `proxy_credential` 验证并复用。首次添加按新规则建立记录。

```rust
pub(crate) fn has_route_placement(app: &AppType, id: &str) -> Result<bool, AppError> {
    Ok(placements()?.contains_key(&placement_slot(app, id, PlacementKind::Route)))
}

pub(crate) fn prepare_route_for_membership(
    state: &AppState,
    app: &AppType,
    provider: &Provider,
) -> Result<Option<Activation>, AppError> {
    prepare_route_inner(state, app, provider, RoutePreparation::Membership)
}
```

在 `prepare_route_inner` 中获取发布锁并重读数据库行后检查是否复用。手动进入模式的 `RoutePreparation::Enter` 可重新建立已失效的凭证绑定。校验失败后若未生成新的 `Activation`，返回原绑定错误。

```rust
let saved_pin_error = if !matches!(preparation, RoutePreparation::Reenable)
    && has_route_placement(app, &provider.id)?
{
    match proxy_credential(&state.cloudrelay, app, &provider, None) {
        Ok(_) => return Ok(None),
        Err(error) if matches!(preparation, RoutePreparation::Enter) => Some(error),
        Err(error) => return Err(error),
    }
} else {
    None
};
```

将 `commands/failover.rs` 的 `add_to_failover_queue` 以及 `controller.rs` 的 `set_stack_member_locked` 改用 `prepare_route_for_membership`。路由模式确认框会提交预选 ID。进入模式时在应用切换锁内读取目标，用保存的 `mode.proxy_route` 判断是否沿用同一条路由。有效路由直接复用。手动选另一家或需要恢复绑定时使用 `prepare_route_for_entry`。卡片的显式切换或重新启用调用 `prepare_route`。

### 4.5　直连启用时保护同一个 Key 已保存的路由

在 `activate_cloudrelay_direct` 中，仅在同一 Key 没有独立路由记录时保存本次直连的投影到共享供应商行。直连仍从自己的 `activation.live()` 写入原生配置。

```rust
if !cloudrelay::has_route_placement(&app, &saved.id)? {
    state.db.save_provider(&app, &activation.projection)?;
}
```

### 4.6　应用新默认时清理过时状态

在 `prepare_route` 中将 `needs_update` 改成以下表达式。即使重新启用时目录已回到旧协议，也会清理过时的提醒。

```rust
let needs_update = !same_transport(&provider, &activation.projection)
    || matches!(
        managed_meta(&provider).and_then(|meta| meta.activation_disabled_reason.as_deref()),
        Some("credentialChanged" | "protocolChanged")
    );
```

### 4.7　验证重新启用和快照恢复

加入步骤 4.1 中的 `prepare_route_for_membership` 断言，再跑定向测试。

```bash
cargo fmt --manifest-path src-tauri/Cargo.toml
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_activation_
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib enabling_failover_cannot_move_the_default_in_stack_mode
```

预期现有协议在路由刷新、加入队列和直连重新启用另一个位置后继续可用。显式重新启用 OpenCode 和 Claude Code 路由后，只有所选位置采用 Responses。失败的原生写入或路由提交沿用 `Activation::Drop` 回滚和凭证回收逻辑。

### 4.8　提交显式启用和路由复用

```bash
git add src-tauri/src/services/cloudrelay/{providers.rs,provider_tests.rs} src-tauri/src/services/provider/mod.rs src-tauri/src/mode/controller.rs src-tauri/src/commands/failover.rs
git commit -m "fix(cloudrelay): apply updated protocols on re-enable"
```

## 任务 5　在现有卡片上提示并提供重新启用

- `src/lib/api/cloudrelay.ts:4`
- `src/components/providers/ProviderList.tsx:640` 和 `src/components/providers/ProviderCard.tsx:263`
- `src/i18n/locales/{de,en,ja,ko,ru,tr,zh-TW,zh}.json` 的 `cloudrelay.reasons`
- `tests/components/ProviderList.test.tsx:167`
- 新增 `tests/components/ProviderCard.cloudRelay.test.tsx`

### 5.1　覆盖变更提示和重新启用入口

在 `ProviderList.test.tsx` 的 `ProviderList Component` 测试组加入以下用例。

```tsx
it.each(["credentialChanged", "protocolChanged"])(
  "offers explicit re-enable for a CloudRelay %s notice",
  (reason) => {
    const saved = createProvider({
      id: "cloudrelay-fixture",
      meta: { cloudrelay: { activationDisabledReason: reason } },
    });
    useDragSortMock.mockReturnValue({
      sortedProviders: [saved],
      sensors: [],
      handleDragEnd: vi.fn(),
    });
    const onSwitch = vi.fn();
    renderWithQueryClient(
      <ProviderList
        {...baseProps}
        currentProviderId={saved.id}
        providers={{ [saved.id]: saved }}
        appId="claude"
        onSwitch={onSwitch}
      />,
    );

    const item = lastProps(saved.id)?.presentation.menuItems?.find(
      (entry: { key: string }) => entry.key === "reenableCloudRelay",
    );
    expect(item?.label).toBe("cloudrelay.reenable");
    item.onSelect();
    expect(onSwitch).toHaveBeenCalledTimes(1);
    expect(onSwitch).toHaveBeenCalledWith(saved);
  },
);
```

创建 `tests/components/ProviderCard.cloudRelay.test.tsx`，检查真实卡片显示状态并保留正常操作。

```tsx
import { QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { ProviderCard } from "@/components/providers/ProviderCard";
import { createTestQueryClient } from "../utils/testQueryClient";

it("shows the CloudRelay protocol notice without disabling the current card actions", () => {
  const onSwitch = vi.fn();
  render(
    <QueryClientProvider client={createTestQueryClient()}>
      <ProviderCard
        provider={{
          id: "cloudrelay-fixture",
          name: "Fixture",
          settingsConfig: {},
          meta: { cloudrelay: { activationDisabledReason: "protocolChanged" } },
        }}
        appId="claude"
        isCurrent
        presentation={{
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
    </QueryClientProvider>,
  );

  expect(
    screen.getByText("cloudrelay.reasons.protocolChanged"),
  ).toBeInTheDocument();
  const switchButton = screen.getByRole("button", { name: "Switch fixture" });
  expect(switchButton).toBeEnabled();
  fireEvent.click(switchButton);
  expect(onSwitch).toHaveBeenCalledTimes(1);
});
```

### 5.2　验证现有卡片未处理协议变更状态

```bash
pnpm test:unit tests/components/ProviderList.test.tsx tests/components/ProviderCard.cloudRelay.test.tsx
```

预期旧的凭证变更用例通过。协议变更用例分别因没有重新启用菜单和切换按钮被禁用而失败。

### 5.3　复用重新启用动作和状态渲染

在 `src/lib/api/cloudrelay.ts` 的 `CloudRelayKeyMetadata` 后增加函数。

```ts
export function isCloudRelayReenableReason(
  reason: CloudRelayKeyMetadata["activationDisabledReason"],
) {
  return reason === "credentialChanged" || reason === "protocolChanged";
}
```

在 `ProviderList.tsx` 和 `ProviderCard.tsx` 加入 `import { isCloudRelayReenableReason } from "@/lib/api/cloudrelay";`。在 `ProviderList` 用下面的条件替换原有凭证原因比较。保留 `reenableCloudRelay` 菜单、原有翻译和 `onSwitch(provider)`。

```tsx
(!switchMode || switchMode.view === switchMode.active) &&
  isCloudRelayReenableReason(
    provider.meta?.cloudrelay?.activationDisabledReason,
  );
```

预览其他模式时卡片仍显示提示。用户切回当前生效的模式后，可用同一入口重新启用。

在 `ProviderCard` 用下列定义替换 `disabledReason`。已有卡片会通过 `cloudrelay.reasons.` 显示原因，并保留既有的编辑限制。

```tsx
const disabledReason = cloudRelay.detached
  ? t("cloudrelay.detached")
  : isCloudRelayReenableReason(cloudRelay.activationDisabledReason) ||
      cloudRelay.activationDisabledReason === "requiresRouting"
    ? undefined
    : cloudRelay.activationDisabledReason
      ? t(`cloudrelay.reasons.${cloudRelay.activationDisabledReason}`, {
          defaultValue: t("cloudrelay.reasons.unsupportedProtocol"),
        })
      : undefined;
```

在各语言的 `cloudrelay.reasons` 中加入 `protocolChanged`。

| 文件                          | 提示文案                                                                                        |
| ----------------------------- | ----------------------------------------------------------------------------------------------- |
| `src/i18n/locales/de.json`    | Das Standardprotokoll hat sich geändert. Aktiviere diesen Schlüssel erneut, um es zu verwenden. |
| `src/i18n/locales/en.json`    | The default protocol has changed. Re-enable this key to apply it.                               |
| `src/i18n/locales/ja.json`    | 既定のプロトコルが変わりました。適用するには、このキーを再度有効にしてください。                |
| `src/i18n/locales/ko.json`    | 기본 프로토콜이 변경되었습니다. 적용하려면 이 키를 다시 활성화하세요.                           |
| `src/i18n/locales/ru.json`    | Протокол по умолчанию изменился. Чтобы применить его, активируйте ключ снова.                   |
| `src/i18n/locales/tr.json`    | Varsayılan protokol değişti. Uygulamak için bu anahtarı yeniden etkinleştir.                    |
| `src/i18n/locales/zh-TW.json` | 預設協定已變更。重新啟用此 Key 即可套用。                                                       |
| `src/i18n/locales/zh.json`    | 默认协议已变更。重新启用此 Key 即可应用。                                                       |

### 5.4　验证卡片、翻译和类型

```bash
pnpm exec prettier --write src/lib/api/cloudrelay.ts src/components/providers/{ProviderCard,ProviderList}.tsx src/i18n/locales/{de,en,ja,ko,ru,tr,zh-TW,zh}.json tests/components/{ProviderList,ProviderCard.cloudRelay}.test.tsx
pnpm test:unit tests/components/{ProviderList,ProviderCard.cloudRelay,CloudRelayPage,CloudRelayKeyBadges}.test.tsx tests/config/localeParity.test.ts
pnpm typecheck
```

预期卡片、兼容状态和翻译用例全部通过，TypeScript 返回 0。托管卡继续通过既有的重新启用动作应用协议变更。

### 5.5　提交卡片提示

```bash
git add src/lib/api/cloudrelay.ts src/components/providers/{ProviderList,ProviderCard}.tsx src/i18n/locales/{de,en,ja,ko,ru,tr,zh-TW,zh}.json tests/components/{ProviderList,ProviderCard.cloudRelay}.test.tsx
git commit -m "feat(cloudrelay): show protocol changes on active keys"
```

## 任务 6　从正常导入和启用入口验收

### 6.1　运行现有 CloudRelay 和路由回归

```bash
cargo fmt --manifest-path src-tauri/Cargo.toml --check
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci
pnpm test:unit tests/components/{ProviderList,ProviderCard.cloudRelay,CloudRelayPage,CloudRelayLoginDialog,CloudRelayKeyBadges}.test.tsx tests/hooks/useCloudRelay.test.tsx tests/config/localeParity.test.ts
pnpm typecheck
git diff --check 88a569eb
```

预期为零失败。记录实际运行数量和跳过用例，沿用现有测试配置中的有意跳过项。

### 6.2　检查导入后的配置和真实请求路径

使用隔离账号、测试网关和临时客户端配置，从 **CloudRelay → 重新同步** 和客户端卡片的启用入口验收下表。复用 [现有隔离验收方式](2026-12-01-cloudrelay-default-provider-verification.md)。

| 场景                                                               | 预期                                                                                                                                                     |
| ------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 同一把 OpenAI Key 可用 Responses 和 Chat Completions               | OpenCode 写入 `@ai-sdk/openai` 并发 `POST /v1/responses`。WorkBuddy 发 `POST /v1/chat/completions`。Codex 维持 `wire_api = "responses"`。                |
| OpenAI Key 的模型仅声明 Chat Completions                           | OpenCode 启用后写入 `@ai-sdk/openai-compatible`，请求走 `/v1/chat/completions`。关闭路由的 Codex 显示需要路由。                                          |
| MiniMax Key 在测试网关支持三种协议                                 | 兼容客户端默认发 `POST /v1/messages`。只有 Chat Completions 可用的客户端选择 Chat Completions。                                                          |
| Gemini 和 Antigravity                                              | Gemini CLI 发 `/v1beta/models/{model}:streamGenerateContent`。Antigravity Gemini 须加 `/antigravity` 前缀，Claude Code 使用 `/antigravity/v1/messages`。 |
| 已启用的 OpenCode 直连和 Claude Code 路由此前使用 Chat Completions | 同步本身只添加已启用卡片的协议变更提示。检查原生文件、已启用记录和请求协议，主动重新启用后才切到 Responses。                                             |
| TypeSafe 或无法确认兼容协议的 Composite 别名                       | Key 仍可在 CloudRelay 页面找到，显示现有不兼容或无兼容模型的原因。                                                                                       |
| 已保存的普通供应商、停用或过期的 Key、非托管原生配置               | 走各自的既有入口和限制。同步无原生写入，退出和重启能继续恢复已启用的托管配置。                                                                           |

测试记录只保留平台、客户端、协议、路径、结果和状态码。沿用 SQLite、SQL 导出及本机持久化文件的合成凭证泄漏断言。

## 实施验收

2026 年 12 月 1 日在 Linux x86_64（WSL2）完成桌面验收。测试版源码为 `8475e24ec934285bb076ca11355f6471b1afcff8`，使用 `--debug --no-bundle --features test-hooks` 构建，二进制 SHA-256 为 `ba571660723b3ea02a7e103aa3ab09509f53ed35ae6d4c6335b326b54f6015b5`。验收使用回环 HTTPS 夹具、独立系统凭证存储和 9 条合成 Key。

Rust CI 配置共 5,440 项通过、12 项按现有标记跳过。前端 363 个测试文件共 4,784 项通过，TypeScript、Knip 和格式检查通过。

| 平台        | 实际客户端                   | 通过的模型请求                                                                                  |
| ----------- | ---------------------------- | ----------------------------------------------------------------------------------------------- |
| OpenAI      | OpenCode                     | 两种协议均可用时请求 `/v1/responses`，模型仅声明 Chat 时请求 `/v1/chat/completions`             |
| OpenAI      | Codex、WorkBuddy 内嵌引擎    | Codex 请求 `/v1/responses`，WorkBuddy 请求 `/v1/chat/completions`                               |
| MiniMax     | OpenCode、WorkBuddy 内嵌引擎 | OpenCode 请求 `/v1/messages`，WorkBuddy 请求 `/v1/chat/completions`                             |
| Gemini      | Gemini CLI                   | `/v1beta/models/gemini-2.5-pro:streamGenerateContent`                                           |
| Antigravity | Gemini CLI、Claude Code      | `/antigravity/v1beta/models/gemini-2.5-pro:streamGenerateContent` 和 `/antigravity/v1/messages` |

桌面验收共 24 项通过，包含 15 次返回 HTTP 200 的模型请求。桌面界面从 CloudRelay 账号同步 Key，显示 TypeSafe 和无法识别的 Composite 模型对应的不兼容状态。停用、过期状态也通过验收。

重启并同步后，已启用的 OpenCode 直连和 Claude Code 路由继续使用 Chat Completions。Route、Stack 和直连切换后回到同一条已保存路由，Claude Code 仍经本机代理转发 Chat Completions。非当前模式的卡片省略重新启用动作。通过两张卡片的实际菜单重新启用后，OpenCode 直连请求 Responses，Claude Code 的本机代理也通过 Responses 转发，两条请求均成功。

原有手动 OpenCode 配置通过保留检查。合成 Key 在原生回读 IPC、SQL 导出、SQLite 及其 WAL 和 18 个 CR-Switch 应用数据文件的扫描结果均为零匹配。
