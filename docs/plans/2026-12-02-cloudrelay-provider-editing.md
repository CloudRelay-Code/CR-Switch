# CloudRelay 导入供应商参数编辑 Implementation Plan

> **For Claude** REQUIRED SUB-SKILL 使用 @superpowers:executing-plans，按任务逐项实施。

**Goal** 让用户编辑 CloudRelay 导入条目的模型与客户端参数，在同步、重启和重新启用后保留逐字段修改，并将已启用条目的修改应用到客户端或路由。

**Architecture** 在现有 `CloudRelayProviderMeta` 中保存版本化的本地字段覆盖，使用同一套合并逻辑生成列表、编辑器和启用配置。保存流程复用现有应用切换锁、配置写入引擎和冲突处理，同时协调数据库、Direct/Route placement 与客户端文件。前端复用现有供应商编辑表单，补齐受管连接展示和已有原生模型能力的手动控件。

**Tech Stack** Tauri 2、Rust、Serde、SQLite、toml_edit、React 18、TypeScript、React Query、Vitest、Testing Library、cargo-nextest。

---

## 已确认的交付行为

2026-12-02，用户通过 grill-me 问答确认以下行为。

1. 修改保存到本地配置，并应用到对应客户端。
2. 开放普通供应商编辑器的模型与客户端参数，包括高级配置。
3. 重点支持模型 ID、模型显示名称、上下文、推理能力和图片输入能力。
4. 允许手填站点模型目录之外的模型 ID 和能力。
5. 按字段保留用户修改，其他字段跟随站点更新。
6. 同步、重启、显式重新启用都合成本地覆盖。
7. API Key 和服务地址由账号同步提供。
8. 已启用条目保存后更新对应客户端配置或 CR-Switch 路由，其他条目在启用时应用。
9. 同一个 Key 在不同客户端中分别保存配置。
10. 复用已有控件，并为客户端原生支持的常用模型能力补齐缺少的控件。

## 工作区和验证基线

- 基础提交为 `ed110f13`。
- 实施分支为 `cr/cloudrelay-provider-editing`。
- 工作区为 `/home/dev/code/CR-Switch/.worktrees/cloudrelay-provider-editing`。
- 工作区已完成 `pnpm install --offline --frozen-lockfile`。
- 基线命令 `pnpm test:unit tests/components/ProviderCard.cloudRelay.test.tsx tests/components/ProviderList.test.tsx tests/components/EditProviderDialog.test.tsx tests/components/ProviderForm.codexCatalog.test.ts` 已通过，4 个文件共 82 项测试。
- Rust 验证安排在下面的任务中执行。

## 当前代码定位

| 入口             | 基础提交中的位置                                                       | 当前行为                                             |
| ---------------- | ---------------------------------------------------------------------- | ---------------------------------------------------- |
| 卡片编辑         | `src/components/providers/ProviderCard.tsx`，约 268–292 行             | CloudRelay 条目设置 `editDisabledReason`             |
| 表单提交         | `src/components/providers/EditProviderDialog.tsx`，约 313–353 行       | 提交完整配置和元数据，部分客户端会采用 `providerKey` |
| 后端编辑         | `src-tauri/src/services/provider/mod.rs`，约 5823、6616、6900 行       | 受管 ID 与 CloudRelay 元数据触发管理限制             |
| Antigravity 编辑 | `src-tauri/src/commands/provider.rs`，约 113 行                        | 提前分派到 `agy_direct::save_from_editor`            |
| 同步投影         | `src-tauri/src/services/cloudrelay/providers.rs`，约 954–1069 行       | `project` 重建条目，仅继承创建时间和排序             |
| 显式启用         | 同文件约 713–813 行                                                    | 重建配置、创建凭据 pin 和 placement                  |
| 路由认证         | 同文件约 540–583 行                                                    | `same_transport` 比较完整配置后解析 pin              |
| 全局配置编辑     | `src-tauri/src/services/provider/{claude,codex,gemini,grok}_editor.rs` | 已有配置拆分、三方比较和 live 写回                   |
| 模型位置更新     | `src-tauri/src/{workbuddy,codebuddy}_config.rs`                        | 已启用模型改 ID 会触发位置冲突                       |

## 合并和持久化约定

### 本地覆盖保存在现有供应商行

`CloudRelayProviderMeta.localEdits` 保存可选的版本化覆盖。SQLite 的 `(app_type, id)` 提供客户端与 Key 的隔离，覆盖随现有供应商导出和配置同步保存。旧数据缺少该字段时按空覆盖读取。

覆盖内容包含用户修改的展示字段、配置字段和允许编辑的普通元数据。后端从已保存的行读取账号身份、Key 关联和受管连接信息。配置差异输入通过显式投影得到，投影包括 `name`、`notes`、`websiteUrl`、`icon`、`iconColor`、`settingsConfig` 和可编辑的 `meta` 字段。

账号关联、内部 `nativeModel`、`detached`、`liveConfigManaged` 和 `localEdits` 自身由后端构造。凭据、服务地址及各适配器的认证别名在受管连接校验中核对，原始编辑器修改这些位置时返回具体字段错误，保留用户草稿。

### 本次编辑以打开时的快照为基准

保存时计算 `打开快照 → 草稿` 的差异，在锁内与最新有效配置做三方比较，再合并到累计覆盖。用户未触及的字段从最新配置获取。显式 `false`、`0`、空数组、`null` 与删除分别表达。

用户把某字段改回当前站点默认值时，可以移除该字段的本地覆盖。普通数组以整值表达修改。模型数组按 `id` 或 Codex 的 `model` 定位，模型改 ID 表达为删除旧模型并添加新模型。删除模型保存删除操作，手动调整模型顺序保存 ID 顺序，新发现模型追加到其后。

被用户调整过的模型保存脱敏的完整模型对象作为回退数据。当站点目录移除该模型或暂时返回空列表时，先恢复该对象，再应用字段覆盖。新增模型保存完整对象。启用资格继续检查 Key 状态、有效期、分组限制和协议兼容性。

Codex/Grok 的 TOML 先按语义解析成字段树进行比较，写回时复用 `toml_edit` 的字段操作。只修改 `model` 时，后续同步仍可更新其他 TOML 字段。

### 已应用连接与本地参数一起协调

同一客户端的一张卡可以同时存在 Direct 和 Route placement，两者可能采用不同协议。保存时分别在每个 placement 自己的已应用协议和地址上合成覆盖，数据库仍按现有 Route 优先规则选择行。

模型、能力、展示字段与客户端普通参数保存在共同覆盖中。协议、SDK 和 `wire_api` 等连接格式字段按 Direct/Route 编辑上下文保存，聚合与故障转移视图使用 Route 上下文。打开表单时捕获这个上下文，重放时应用对应作用域的字段。

模型或客户端参数编辑沿用已有 placement 的凭据 pin。账号同步提供 Key 和地址，凭据及地址变化通过现有显式重新启用流程应用。普通协议字段在客户端和 Key 的兼容集合内校验，适配器据此派生连接字段。

代理认证使用凭据身份、受管连接字段和目标 URL 校验。目录变更提示继续比较有效投影，模型编辑后的在途请求可以使用既有 pin 完成。

### 保存与恢复使用现有写入设施

锁顺序为应用切换锁、CloudRelay publication 锁、短时 placements/state 读写，随后使用客户端写入引擎。保存期间采用内存中的完整目录快照和已有 pin。同步的网络发现阶段在 publication 锁外进行。

一次保存先构造完整目标及客户端补丁，在首次可见状态变更前通过现有 `mode::operation` 写入持久化 pending。提交目标包含有效供应商行和该卡的 placement 更新。客户端全部文件在同一操作中发布，随后幂等落定数据库与 placements。文件发布前失败丢弃操作，已经进入 published 阶段时按照 pending 前滚。重试使用相同有效覆盖，避免重复追加模型。

## 实施任务

各任务按测试失败、最小实现、测试通过的顺序执行。使用 @superpowers:test-driven-development 和 @superpowers:verification-before-completion。每个步骤只推进一个可检查的动作，提交只暂存该任务文件。

### Task 1 为本地覆盖定义兼容旧数据的类型

**Files**

- Modify `src-tauri/src/provider.rs`
- Modify `src-tauri/src/services/cloudrelay/providers.rs`
- Create `src-tauri/src/services/cloudrelay/provider_edits.rs`
- Create `src-tauri/src/services/cloudrelay/provider_edit_tests.rs`

**Step 1 写类型回归测试**

在新测试文件中验证显式 null 与删除的序列化区分。

```rust
#[test]
fn cloudrelay_edit_null_and_remove_round_trip() {
    let edits = CloudRelayLocalEdits {
        version: 1,
        fields: vec![
            CloudRelayFieldEdit::Set {
                path: vec![CloudRelayEditSegment::Key { key: "nullable".into() }],
                value: serde_json::Value::Null,
            },
            CloudRelayFieldEdit::Remove {
                path: vec![CloudRelayEditSegment::Key { key: "removed".into() }],
            },
        ],
        model_seeds: vec![],
        scoped_fields: BTreeMap::new(),
    };
    let encoded = serde_json::to_vec(&edits).unwrap();
    let decoded: CloudRelayLocalEdits = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded, edits);
    let legacy: CloudRelayProviderMeta = serde_json::from_value(json!({})).unwrap();
    assert!(legacy.local_edits.is_none());
}
```

**Step 2 运行测试确认缺少类型**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(cloudrelay_edit_null_and_remove_round_trip)'
```

预期编译错误指出 `CloudRelayLocalEdits` 等类型尚未定义。

**Step 3 增加版本化数据结构**

在 `provider.rs` 增加以下类型，`CloudRelayProviderMeta` 增加 `local_edits` 可选字段。

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CloudRelayEditSegment {
    Key { key: String },
    Model { key: String, id: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum CloudRelayFieldEdit {
    Set { path: Vec<CloudRelayEditSegment>, value: Value },
    Remove { path: Vec<CloudRelayEditSegment> },
    ModelOrder { path: Vec<CloudRelayEditSegment>, key: String, ids: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRelayModelSeed {
    pub path: Vec<CloudRelayEditSegment>,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRelayLocalEdits {
    pub version: u8,
    #[serde(default)]
    pub fields: Vec<CloudRelayFieldEdit>,
    #[serde(default)]
    pub model_seeds: Vec<CloudRelayModelSeed>,
    #[serde(default)]
    pub scoped_fields: std::collections::BTreeMap<CloudRelayEditScope, Vec<CloudRelayFieldEdit>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CloudRelayEditScope {
    Direct,
    Route,
}
```

`local_edits` 使用 `#[serde(default, skip_serializing_if = "Option::is_none")]`。在 `providers.rs` 按现有 `#[path]` 风格声明 `pub(crate) mod edits`，模块文件为 `provider_edits.rs`，其测试模块引用 `provider_edit_tests.rs`。类型中的 `Value` 复用文件已有的 `serde_json::Value` 引入。

测试模块引入 `crate::provider` 中上述类型、`serde_json::json` 和 `std::collections::BTreeMap`。共同字段放入 `fields`，协议及 SDK 等格式字段放入编辑上下文对应的 `scoped_fields`。

**Step 4 重跑类型回归测试**

使用 Step 2 命令，预期目标测试通过。

**Step 5 提交类型和测试**

```bash
git add src-tauri/src/provider.rs src-tauri/src/services/cloudrelay/providers.rs src-tauri/src/services/cloudrelay/provider_edits.rs src-tauri/src/services/cloudrelay/provider_edit_tests.rs
git commit -m "feat(cloudrelay): model persistent local provider edits"
```

### Task 2 实现 JSON 字段与稳定模型 ID 合并

**Files**

- Modify `src-tauri/src/services/cloudrelay/provider_edits.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_edit_tests.rs`
- Modify `src-tauri/src/services/provider/mod.rs`
- Reuse `src-tauri/src/services/provider/gemini_editor.rs` 中的 `diff_objects`
- Reuse `src-tauri/src/live/patch/json.rs` 中的 `JsonPatch`

**Step 1 写字段与模型数组测试**

增加 `cloudrelay_edit_keeps_only_changed_model_fields`，输入和期望如下。

```rust
let before = json!({"models":[
    {"id":"model-a","contextWindow":65536,"reasoning":false,"input":["text"]},
    {"id":"model-b","contextWindow":32768}
]});
let edited = json!({"models":[
    {"id":"model-a","contextWindow":200000,"reasoning":true,"input":["text","image"]},
    {"id":"model-b","contextWindow":32768}
]});
let source = json!({"models":[
    {"id":"model-b","contextWindow":64000},
    {"id":"model-a","contextWindow":96000,"reasoning":false,"input":["text"]},
    {"id":"model-c","contextWindow":128000}
]});
let edits = diff_config(&AppType::Pi, &before, &edited).unwrap();
let actual = apply_config(&AppType::Pi, &source, &edits).unwrap();
assert_eq!(actual, json!({"models":[
    {"id":"model-b","contextWindow":64000},
    {"id":"model-a","contextWindow":200000,"reasoning":true,"input":["text","image"]},
    {"id":"model-c","contextWindow":128000}
]}));
```

为 `false`、`0`、空数组、显式 null、字段删除、模型删除、模型新增、改 ID、用户重排、目录重排和目录移除已编辑模型分别增加表驱动断言。

**Step 2 运行 JSON 回归**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(cloudrelay_edit_keeps_only_changed_model_fields)'
```

预期 `diff_config` 和 `apply_config` 尚未实现。

**Step 3 实现差异与应用函数**

在 `provider_edits.rs` 实现 `diff_config(app, before, edited)` 和 `apply_config(app, source, edits)`。对象叶节点差异复用现有 `diff_objects`，通过服务内部重导出访问现有帮助函数。模型集合边界使用下表，其余数组保持单字段差异。

| 配置位置                                            | 身份键  |
| --------------------------------------------------- | ------- |
| Codex `modelCatalog.models[]`                       | `model` |
| OpenClaw、Pi、OMP、WorkBuddy、Copilot 的 `models[]` | `id`    |
| Hermes 的 `models[]` 形状                           | `id`    |
| OpenCode、Mcode、DSH、ZCode、Kimi 的模型对象        | 对象键  |

字段编辑指向模型时使用 `Model { key, id }` 段。新增模型记录完整对象，修改已有模型同时记录完整 seed。应用模型叶字段前按 ID 查找，目录缺项时从 seed 恢复。重复 ID 返回模型字段校验错误。重排按保存的 ID 顺序排列仍存在的模型，再追加新目录项。保持未修改字段的源值与源顺序。

为累计覆盖增加 `merge_edit_delta`，只替换本次触及路径上的旧操作，并移除已经恢复为当前源默认值的覆盖。保存冲突调用现有 `ConflictPolicy`，用打开快照、本次草稿和最新有效值决定接受的字段。

`diff_config` 与 `apply_config` 负责共同配置树，`diff_provider` 与 `apply_provider` 接受 `CloudRelayEditScope`，处理普通元数据和格式字段。增加同卡 Direct Responses 与 Route Chat 的作用域回归，编辑 Route 格式后再修改共同模型能力，验证两个上下文分别读取相应协议和相同用户能力。

**Step 4 运行全部纯合并回归**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(cloudrelay_edit_)'
```

预期纯合并测试全部通过。

**Step 5 提交合并逻辑**

```bash
git add src-tauri/src/services/cloudrelay/provider_edits.rs src-tauri/src/services/cloudrelay/provider_edit_tests.rs src-tauri/src/services/provider/mod.rs
git commit -m "feat(cloudrelay): merge local edits by field and model identity"
```

### Task 3 为 TOML 使用字段级语义差异

**Files**

- Modify `src-tauri/src/services/cloudrelay/provider_edits.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_edit_tests.rs`
- Modify `src-tauri/src/services/provider/mod.rs`
- Reuse `src-tauri/src/services/provider/editor_toml.rs`

**Step 1 写 TOML 回归**

增加 `cloudrelay_edit_toml_keeps_unedited_source_fields`，使用以下完整场景。

```rust
let before = json!({"config": "model = 'old'\nmodel_reasoning_effort = 'high'\n"});
let edited = json!({"config": "# local comment\nmodel = 'custom-model'\nmodel_reasoning_effort = 'high'\n"});
let source = json!({"config": "model = 'server-model'\nmodel_reasoning_effort = 'medium'\n"});
let edits = diff_config(&AppType::Codex, &before, &edited).unwrap();
let merged = apply_config(&AppType::Codex, &source, &edits).unwrap();
let doc: toml::Value = merged["config"].as_str().unwrap().parse().unwrap();
assert_eq!(doc["model"].as_str(), Some("custom-model"));
assert_eq!(doc["model_reasoning_effort"].as_str(), Some("medium"));
```

补充 inline table、多层模型表、带点号的模型 ID、字段删除和注释/空白变化回归。

**Step 2 运行目标测试**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(cloudrelay_edit_toml_)'
```

预期整字符串差异导致源字段更新断言失败。

**Step 3 实现 TOML 路径展开与重放**

Codex、Grok 的 `settingsConfig.config` 用 `toml::Value` 比较语义。递归展开普通表和 inline table，以真实键段构成路径。将修改值保存为 JSON 语义值，写回时转换为合法 TOML Item，调用现有 `editor_toml::{item_at, insert_at, remove_at}`。重放从当前源文档开始，只处理持久化路径。

配置解析错误使用现有本地化 TOML 错误处理。处理模型表时同步更新派生的 `nativeModel`，供后续 hydrate 定位认证字段。

**Step 4 验证 TOML 与 JSON 合并**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(cloudrelay_edit_)'
```

预期全部纯合并回归通过。

**Step 5 提交 TOML 支持**

```bash
git add src-tauri/src/services/cloudrelay/provider_edits.rs src-tauri/src/services/cloudrelay/provider_edit_tests.rs src-tauri/src/services/provider/mod.rs
git commit -m "feat(cloudrelay): preserve TOML edits at field granularity"
```

### Task 4 让同步和显式启用应用同一套覆盖

**Files**

- Modify `src-tauri/src/services/cloudrelay/providers.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_edits.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_tests.rs`

**Step 1 扩展现有合成站点测试**

复用 `cloudrelay_activation_switches_native_clients_without_persisting_keys` 的隔离环境和 mock 站点。在该文件增加 `check_local_edit_reconciliation`，覆盖以下顺序。

本任务用已实现的 `diff_config` 构造 `localEdits`，直接 seed 数据库中的合成供应商行。正常编辑入口在 Task 5 接通。将这组检查放到原有全客户端激活检查之前，结束时恢复夹具中的模型目录和条目，供后续既有断言使用。

1. 同步导入后修改未启用 Pi 条目的模型上下文、推理和图片输入。
2. 将模型改为 `custom-user-model`，保留正常 Key 与协议。
3. 站点更新另一个模型并新增模型，执行 `reconcile`。
4. 验证用户字段保留，另一个模型跟随站点更新。
5. 启用、再次同步、重建 service、恢复、显式重新启用。
6. 将目录改为空列表，再同步和启用已有自定义模型。
7. 同一个 Key 的 OpenCode 配置拥有独立覆盖。

**Step 2 运行 CloudRelay 激活回归**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(cloudrelay_activation_switches_native_clients_without_persisting_keys)'
```

预期同步或重新启用阶段丢失本地模型字段。

**Step 3 在生成配置后统一应用覆盖**

在 `project` 结果、`publish_catalog` 的普通分支、`retain_projection` 分支和显式 `prepare` 中调用同一 `edits::apply_provider`。优先从最新数据库行读取累计覆盖，placement 作为已有激活状态的恢复来源。

```rust
let mut projection = project(app, &provider.id, key, base, protocol, &models);
projection.created_at = provider.created_at;
projection.sort_index = provider.sort_index;
projection = edits::apply_provider(app, projection, provider, scope)?;
```

`apply_provider` 在覆盖前保存受管身份和连接来源，覆盖后校验并重算派生字段。Key 和地址取相应账号源或 placement 已应用值。兼容协议字段按应用、模式和 Key 的候选集合校验。

站点模型目录暂空时，从已有有效本地模型构造模型集合，协议资格继续使用 `key_protocols`。新旧模型目录合成后再生成同步提示。旧条目缺少 `localEdits` 按空覆盖处理。

**Step 4 验证 CloudRelay 全部现有回归**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(services::cloudrelay::)'
```

预期同步、Direct/Route 共存、协议变化和凭据回归全部通过。

**Step 5 提交覆盖接入**

```bash
git add src-tauri/src/services/cloudrelay/providers.rs src-tauri/src/services/cloudrelay/provider_edits.rs src-tauri/src/services/cloudrelay/provider_tests.rs
git commit -m "feat(cloudrelay): retain local edits through sync and activation"
```

### Task 5 接通实际编辑入口并验证受管连接

**Files**

- Modify `src-tauri/src/commands/provider.rs`
- Modify `src-tauri/src/services/provider/mod.rs`
- Modify `src-tauri/src/services/provider/claude_editor.rs`
- Modify `src-tauri/src/mode/controller/mode_tests.rs`
- Modify `src-tauri/tests/integration/provider_service.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_edits.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_tests.rs`
- Modify `src/lib/api/providers.ts`

**Step 1 写正常保存与连接校验回归**

在现有隔离测试中调用 `ProviderService::update_from_editor`。覆盖未启用 Claude、Codex、Pi、OpenCode、Agy 保存模型参数，以及以下受管字段输入。

| 提交内容                                   | 预期                         |
| ------------------------------------------ | ---------------------------- |
| 模型、上下文、能力、备注                   | 保存成功                     |
| 修改 provider ID 或账号/Key 关联           | 返回身份字段错误             |
| 修改标准 Key、Authorization 或服务地址路径 | 返回连接字段错误             |
| 修改普通 API 格式                          | 按 Key、客户端和当前模式校验 |
| 提交过时表单，同时后台同步更新其他字段     | 只保存用户触及字段           |
| 同字段被其他编辑器修改                     | 使用现有冲突选择流程         |

增加命令层可调用的分派测试，让 CloudRelay Agy 经统一受管编辑流程到达上述实现。

**Step 2 运行受管保存回归**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(cloudrelay_edit_) or test(cloudrelay_activation_switches_native_clients_without_persisting_keys)'
```

预期普通管理限制或 Agy 提前分流使保存失败。

**Step 3 增加受管保存分支**

在 `update_from_editor` 的普通管理检查前，根据数据库中 `original_id` 对应的受管行进入 `update_cloudrelay_from_editor`。`update` 的正常服务入口也使用相同受管处理。`commands::update_provider` 先判定已有 CloudRelay 行，再进入 Agy 的账号编辑分流。

为现有 `EditorSave` 增加兼容字段，前端对应类型同步扩展。

```rust
#[serde(default)]
pub cloudrelay_base: Option<Provider>,
#[serde(default)]
pub cloudrelay_scope: Option<CloudRelayEditScope>,
```

`cloudrelay_base` 只用于确定编辑器打开时的可编辑字段值，账号关联与连接来源仍从锁内数据库及 placements 获取。专用保存投影排除 `meta.cloudrelay` 自身，保存后重新生成该元数据。前端提交的派生字段只用于比对输入，累计覆盖由后端计算。

`cloudrelay_scope` 来自打开表单时捕获的视图，上下文和当前保存资格在后端验证。同步更新 `mode_tests.rs`、`provider_service.rs` 及 `claude_editor.rs` 中现有 `EditorSave` 字面量，普通保存将两个字段初始化为 `None`。

为所有 18 个适配器列出 Key、认证头、服务地址和认证别名，使用与 hydrate/原生适配器一致的路径。普通高级参数继续交给现有校验。未启用条目只更新数据库和覆盖数据。

同步与启用的回归在 Task 4 使用直接 seed 的覆盖数据，Task 5 再用正常保存入口重复这些断言。命令分派回归放在 `src-tauri/src/commands/provider.rs` 的测试模块，通过相同分派函数验证 Agy。

**Step 4 验证保存、旧数据和常规编辑**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(services::cloudrelay::) or test(services::provider::tests::update_)'
pnpm typecheck
```

预期受管保存和普通供应商编辑回归通过。

**Step 5 提交保存入口**

```bash
git add src-tauri/src/commands/provider.rs src-tauri/src/services/provider/mod.rs src-tauri/src/services/provider/claude_editor.rs src-tauri/src/mode/controller/mode_tests.rs src-tauri/tests/integration/provider_service.rs src-tauri/src/services/cloudrelay/provider_edits.rs src-tauri/src/services/cloudrelay/provider_tests.rs src/lib/api/providers.ts
git commit -m "feat(cloudrelay): accept managed provider parameter edits"
```

### Task 6 将已启用条目的编辑协调写入客户端

**Files**

- Modify `src-tauri/src/services/provider/mod.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_edits.rs`
- Modify `src-tauri/src/services/cloudrelay/providers.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_tests.rs`
- Modify `src-tauri/src/mode/state.rs`
- Modify `src-tauri/src/mode/operation.rs`
- Modify `src-tauri/src/mode/controller.rs`
- Modify `src-tauri/src/services/provider/claude_editor.rs`
- Modify `src-tauri/src/services/provider/codex_editor.rs`
- Modify `src-tauri/src/services/provider/gemini_editor.rs`
- Modify `src-tauri/src/services/provider/grok_editor.rs`
- Modify `src-tauri/src/mode/controller/mode_tests.rs`
- Reuse `src-tauri/src/mode/controller.rs` 的 `resync_saved_row_locked`

**Step 1 写 active 保存与失败回归**

扩展现有测试夹具，覆盖以下具体状态。

- Direct 当前条目保存后，原生配置中的模型和上下文更新，pin 引用一致。
- Route 当前条目保存后，路由及模型目录更新。
- Stack 成员保存后，客户端发布的模型能力更新。
- 同 ID 的 Direct Responses 与 Route Chat 同时存在时，两份 projection 各自合成。
- 编辑高级 JSON/TOML 全局字段后，active 保存和后续启用均应用该字段。
- 客户端写入失败、数据库提交失败、placement 文件写入失败时验证恢复。
- published pending 模拟恢复后验证数据库、placement 和客户端一致。
- pending 持久化、每个文件发布、DB 提交和 placement 提交边界模拟进程重建，恢复同一提交目标。
- 非当前条目保存与同步并发时，其配置在后续启用时应用。

**Step 2 运行 active 保存回归**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(cloudrelay_activation_switches_native_clients_without_persisting_keys)'
```

预期当前实现只更新数据库或遗漏完整配置写回。

**Step 3 实现保存协调与恢复**

使用应用切换锁后再取得 publication 锁。读取最新数据库行与该 `(app, id)` 的全部 placements，构造新的有效行、placement 目标与客户端文件补丁。

在 `mode/state.rs` 的 `PendingTarget` 增加兼容的可选 `cloudrelay_edit` 提交目标，包含供应商行、该卡的目标 placements、目标版本和必要的旧状态校验值。payload 使用脱敏投影。`mode/operation.rs::commit_target` 幂等提交这些目标，进程重建后的 `recover` 使用同一逻辑补齐。数据库提交和 placement 发布之间中断时，下一次恢复重复完成相同版本。

复用 `operation::run` 的计划、暂存、pending 和发布阶段，把全部客户端文件收进一个操作。对于客户端文件无变化但需要同时提交数据库和 placement 的保存，为 CloudRelay 提交目标补充持久化 pending，随后落定目标。只有单个数据库行变化的未启用编辑使用既有数据库事务。

对每个已启用 placement 合成新 projection，保留其 pin 与已应用地址。更新同一累计覆盖。数据库选择 Route projection，Direct 写回读取自己的 placement。

Claude 使用 `claude_editor::plan_save` 与旧、新 hydrated provider 的 `KeyFieldWrite` 生成补丁。Codex 使用 `codex_editor::plan_save` 与 `KeyFields::Direct`，Gemini、Grok 使用各自现有计划逻辑。将现有 `write_live` 内部计划构造的必要部分复用给本次操作，让普通编辑继续使用相同计划。完整覆盖保存到 `localEdits`。

代理模式组合高级配置差异与路由/Stack 契约补丁，复用 `resync_saved_row_locked` 内部的契约计划，在同一 pending 操作中发布。additive 应用复用现有配置补丁和提交能力。Agy 使用对应 live 计划，受管身份检查由专用保存层处理。

提交目标按该卡及 app 更新，发布 placements 时在其短时锁内合并，其他客户端的 placement 仍取最新值。同步和代理快照读取需识别并协调这次待完成提交，在应用锁和 publication 锁约定下完成恢复。

显式启用时把已保存的高级字段覆盖一并交给应用编辑器写入，使未启用时编辑的字段在启用操作中应用。

**Step 4 验证 active、恢复和锁顺序**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(services::cloudrelay::) or test(services::provider::tests::update_)'
```

预期上述 active 与失败注入断言通过。同步发布阶段使用已有 publication 协调，应用写入在既定锁顺序中进行。

**Step 5 提交 active 保存**

```bash
git add src-tauri/src/services/provider/mod.rs src-tauri/src/services/cloudrelay/provider_edits.rs src-tauri/src/services/cloudrelay/providers.rs src-tauri/src/services/cloudrelay/provider_tests.rs src-tauri/src/mode/state.rs src-tauri/src/mode/operation.rs src-tauri/src/mode/controller.rs src-tauri/src/mode/controller/mode_tests.rs src-tauri/src/services/provider/claude_editor.rs src-tauri/src/services/provider/codex_editor.rs src-tauri/src/services/provider/gemini_editor.rs src-tauri/src/services/provider/grok_editor.rs
git commit -m "feat(cloudrelay): apply active parameter edits transactionally"
```

### Task 7 让代理请求在模型参数保存期间继续认证

**Files**

- Modify `src-tauri/src/services/cloudrelay/providers.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_tests.rs`

**Step 1 写旧请求快照回归**

取出编辑前 provider 快照，保存新模型参数，再通过旧快照调用 `proxy_credential`。验证相同受管连接仍解析到已绑定凭据。增加恶意 origin、认证字段、伪造身份和旧 Key/pin 关联输入的拒绝断言。

**Step 2 运行凭据回归**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(cloudrelay_activation_switches_native_clients_without_persisting_keys)'
```

预期旧快照被完整 `settings_config` 相等检查拒绝。

**Step 3 使用受管连接专用校验**

增加 `matches_pinned_connection`，按 app、provider ID、受管身份、认证字段约束和该 placement 的地址校验候选 provider。`proxy_credential` 使用该校验及既有 `request_url` HTTPS/origin 检查。

`same_transport` 的目录变化比较用途继续保留。目录变化比较前先合成累计覆盖，用户自定义模型能力本身会同时出现在候选与已应用 projection 中。

**Step 4 验证认证与同步提示**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(services::cloudrelay::)'
```

预期旧请求快照、错误目标、凭据隔离和协议变化提示回归通过。

**Step 5 提交认证调整**

```bash
git add src-tauri/src/services/cloudrelay/providers.rs src-tauri/src/services/cloudrelay/provider_tests.rs
git commit -m "fix(cloudrelay): retain pinned authentication during model edits"
```

### Task 8 支持 WorkBuddy 和 CodeBuddy 已启用模型改 ID

**Files**

- Modify `src-tauri/src/workbuddy_config.rs`
- Modify `src-tauri/src/codebuddy_config.rs`
- Modify `src-tauri/src/services/cloudrelay/providers.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_edits.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_tests.rs`

**Step 1 写模型位置迁移回归**

分别在两份适配器已有测试模块中增加以下输入。

- 旧条目归 CR-Switch 管理，目标 ID 空闲，迁移成功。
- 目标 ID 已被用户条目占用，返回占用冲突。
- 旧条目被外部修改，返回配置冲突。
- 当前默认模型引用旧 ID，迁移后引用新 ID。
- 提交失败，旧条目、默认引用与 placement 恢复。
- 同一次迁移重试，模型列表只包含一条目标模型。

**Step 2 运行适配器回归**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(workbuddy_config::) or test(codebuddy_config::)'
```

预期当前实现因新旧 ID 不同返回冲突。

**Step 3 在单次文件提交中迁移模型位置**

`update_cloudrelay_model` 读取旧 ID 与新 ID，在同一 `MODELS_LOCK` 和原文件快照上核验旧对象，检查目标位置，再删除旧对象、写入新对象并更新模型选择引用。复用各自 `commit_private_config` 和 CodeBuddy 的 JSONC 编辑能力。

编辑路径获得旧、新 hydrated provider，更新 `nativeModel` 与归属数据。显式启用路径的 `previous_live` 根据具体操作决定模型位置迁移，复用同一校验与提交逻辑。

**Step 4 验证两种客户端与 CloudRelay 集成**

```bash
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(workbuddy_config::) or test(codebuddy_config::) or test(services::cloudrelay::)'
```

预期模型位置、引用、重试和恢复回归通过。

**Step 5 提交模型迁移**

```bash
git add src-tauri/src/workbuddy_config.rs src-tauri/src/codebuddy_config.rs src-tauri/src/services/cloudrelay/providers.rs src-tauri/src/services/cloudrelay/provider_edits.rs src-tauri/src/services/cloudrelay/provider_tests.rs
git commit -m "feat(cloudrelay): migrate active native model identities"
```

### Task 9 开放编辑入口并提交稳定的表单快照

**Files**

- Modify `src/components/providers/ProviderCard.tsx`
- Modify `src/components/providers/EditProviderDialog.tsx`
- Modify `src/components/providers/forms/ProviderForm.tsx`
- Modify `src/lib/api/providers.ts`
- Modify `tests/components/ProviderCard.cloudRelay.test.tsx`
- Modify `tests/components/EditProviderDialog.test.tsx`
- Create `tests/components/ProviderForm.cloudRelay.test.tsx`

**Step 1 写点击与提交回归**

在现有卡片测试中传入 `onEdit`，点击实际编辑按钮并验证收到当前 provider。弹窗提交测试复用现有 mocked ProviderForm，先验证会话快照与载荷，完整受管表单验证放到 Task 10。测试使用已有合成 CloudRelay 数据，验证以下行为。

- 编辑按钮可以打开完整表单。
- 打开时捕获 `cloudrelayBase`，后台同步后提交仍引用打开快照。
- 保存失败后保留草稿，冲突重试继续使用同一快照。
- 同步触发 props 更新时保留用户正在修改的输入。
- 未启用条目的 provider ID 固定。
- 编辑名称、备注、模型和高级配置会提交对应值。

**Step 2 运行表单回归**

```bash
pnpm test:unit tests/components/ProviderCard.cloudRelay.test.tsx tests/components/EditProviderDialog.test.tsx tests/components/ProviderForm.cloudRelay.test.tsx
```

预期按钮禁用或提交缺少快照。

**Step 3 接入现有编辑器**

移除 CloudRelay 卡片统一设置的 `editDisabledReason`。在编辑弹窗的表单会话 token 中捕获初始 provider 和编辑器配置，在 CloudRelay 提交时构造以下载荷。

```tsx
const editorSave = {
  base: editorView?.settings ?? openedProvider.settingsConfig,
  onConflict,
  cloudrelayBase: openedProvider,
  cloudrelayScope: openedScope,
};
```

为 `ProviderEditorSave` 添加可选 `cloudrelayBase?: Provider` 和 `cloudrelayScope?: "direct" | "route"`。`openedScope` 根据打开时 `modeView` 捕获，`route`、`stack` 映射到 Route，故障转移功能使用所属 Route 上下文，additive 应用映射到 Direct。受管 provider 的提交 ID 使用打开时 ID。表单初始值按编辑会话初始化，后台 metadata 更新参与后端三方比较。

**Step 4 验证卡片与普通编辑**

```bash
pnpm test:unit tests/components/ProviderCard.cloudRelay.test.tsx tests/components/ProviderList.test.tsx tests/components/EditProviderDialog.test.tsx tests/components/EditProviderDialog.nativeSession.test.tsx tests/components/ProviderForm.cloudRelay.test.tsx
pnpm typecheck
```

预期受管和普通编辑回归通过。

**Step 5 提交编辑入口**

```bash
git add src/components/providers/ProviderCard.tsx src/components/providers/EditProviderDialog.tsx src/components/providers/forms/ProviderForm.tsx src/lib/api/providers.ts tests/components/ProviderCard.cloudRelay.test.tsx tests/components/EditProviderDialog.test.tsx tests/components/ProviderForm.cloudRelay.test.tsx
git commit -m "feat(cloudrelay): open managed provider parameter editor"
```

### Task 10 为全部表单显示受管 Key 和服务地址

**Files**

- Modify `src/components/providers/forms/ProviderForm.tsx`
- Modify `src/components/providers/forms/ClaudeFormFields.tsx`
- Modify `src/components/providers/forms/CodexFormFields.tsx`
- Modify `src/components/providers/forms/GeminiFormFields.tsx`
- Modify `src/components/providers/forms/AgyGatewayFields.tsx`
- Modify `src/components/providers/forms/OpenCodeFormFields.tsx`
- Modify `src/components/providers/forms/OpenClawFormFields.tsx`
- Modify `src/components/providers/forms/HermesFormFields.tsx`
- Modify `src/components/providers/forms/ZCodeFormFields.tsx`
- Modify `src/components/providers/forms/ClaudeDesktopProviderForm.tsx`
- Modify `src/components/providers/forms/GrokBuildProviderForm.tsx`
- Modify `src/components/providers/forms/KimiProviderForm.tsx`
- Modify `src/components/providers/forms/PiProviderForm.tsx`
- Modify `src/components/providers/forms/WorkBuddyProviderForm.tsx`
- Modify `src/components/providers/forms/CodebuddyProviderForm.tsx`
- Modify `src/components/providers/forms/CopilotProviderForm.tsx`
- Modify `src/components/providers/forms/McodeProviderForm.tsx`
- Modify `tests/components/ProviderForm.cloudRelay.test.tsx`
- Modify `tests/components/ClaudeDesktopProviderForm.test.tsx`
- Modify `tests/components/GrokBuildProviderForm.test.tsx`
- Modify `tests/components/KimiProviderForm.test.tsx`
- Modify `tests/components/PiProviderForm.test.tsx`
- Modify `tests/components/WorkBuddyProviderForm.test.tsx`
- Modify `tests/components/CodebuddyProviderForm.test.tsx`
- Modify `tests/components/CopilotProviderForm.test.tsx`
- Modify `tests/components/McodeProviderForm.test.tsx`
- Modify `src/i18n/locales/zh.json`
- Modify `src/i18n/locales/en.json`
- Modify `src/i18n/locales/zh-TW.json`
- Modify `src/i18n/locales/ja.json`
- Modify `src/i18n/locales/ko.json`
- Modify `src/i18n/locales/ru.json`
- Modify `src/i18n/locales/de.json`
- Modify `src/i18n/locales/tr.json`

**Step 1 写受管连接表单测试**

按现有表单分派列出 18 个 app 的合成输入，验证受管连接区域显示“由 CloudRelay 账号同步管理”。Key 使用脱敏标识，地址从当前 provider 展示，模型与高级参数保持可编辑。Claude/Codex/Gemini 保存模型时通过受管凭据验证，专用表单的 ready 状态识别受管凭据。

共享表单使用以下 app 矩阵验证标识传递和实际提交。

| 实际 app         | 表单入口                                     |
| ---------------- | -------------------------------------------- |
| `claude`         | `ClaudeFormFields`                           |
| `codex`          | `CodexFormFields`                            |
| `gemini`         | `GeminiFormFields`                           |
| `agy`            | `GeminiFormFields` 与 `AgyGatewayFields`     |
| `grokbuild`      | `GrokBuildProviderForm` 与 `CodexFormFields` |
| `claude-desktop` | `ClaudeDesktopProviderForm`                  |
| `opencode`       | `OpenCodeFormFields`                         |
| `mcode`、`dsh`   | `McodeProviderForm` 与 `OpenCodeFormFields`  |
| `openclaw`       | `OpenClawFormFields`                         |
| `pi`、`omp`      | `PiProviderForm`                             |
| `kimi`           | `KimiProviderForm`                           |
| `hermes`         | `HermesFormFields`                           |
| `zcode`          | `ZCodeFormFields`                            |
| `workbuddy`      | `WorkBuddyProviderForm`                      |
| `codebuddy`      | `CodebuddyProviderForm`                      |
| `copilot`        | `CopilotProviderForm`                        |

**Step 2 运行受管表单测试**

```bash
pnpm test:unit tests/components/ProviderForm.cloudRelay.test.tsx
```

预期现有空 Key 确认或专用表单校验影响提交。

**Step 3 传递受管编辑状态并接入现有控件**

从 `initialData.meta.cloudrelay` 和编辑模式计算受管状态。通过现有表单 props 传入连接管理状态，标准 Key/地址输入使用只读展示，provider key 依据该状态固定。普通表单的 Key 校验接受受管凭据，专用表单的 ready 判定使用相同状态。

受管状态携带真实 `appId` 和 `providerId`，共享 Fields 保留调用方的 app 标识。逐项处理解析/schema、ready 和 submit 三处。WorkBuddy 对缺失 `apiKey` 使用安全的字符串读取，受管 schema 接受账号提供的凭据引用，提交时处理 `undefined`。Mcode、Kimi、Grok Build、Claude Desktop 的现有凭据硬性校验增加受管分支。Pi/OMP、CodeBuddy、Copilot 按其现有提交流程接入。

原始 JSON/TOML 编辑器保留完整参数编辑能力。API 格式等普通参数使用后端兼容校验。表单提示仅解释连接字段的来源。

增加以下文案，按仓库语言文件结构落位。

```json
{
  "managedConnection": "API Key 和服务地址由 CloudRelay 账号同步管理",
  "localParameters": "模型和客户端参数保存在此客户端的本地配置中"
}
```

**Step 4 验证所有涉及的表单**

```bash
pnpm test:unit tests/components/ProviderForm.cloudRelay.test.tsx tests/components/ProviderForm.opencodeNative.test.tsx tests/components/PiProviderForm.thinkingAndModels.test.tsx tests/components/KimiProviderForm.test.tsx tests/components/WorkBuddyProviderForm.test.tsx tests/components/CodebuddyProviderForm.test.tsx tests/components/CopilotProviderForm.test.tsx tests/components/McodeProviderForm.test.tsx tests/components/ClaudeDesktopProviderForm.test.tsx tests/components/GrokBuildProviderForm.test.tsx
pnpm typecheck
```

预期受管凭据、只读连接与普通供应商输入回归通过。

**Step 5 提交受管表单接入**

```bash
git add src/components/providers/forms/ProviderForm.tsx src/components/providers/forms/ClaudeFormFields.tsx src/components/providers/forms/CodexFormFields.tsx src/components/providers/forms/GeminiFormFields.tsx src/components/providers/forms/AgyGatewayFields.tsx src/components/providers/forms/OpenCodeFormFields.tsx src/components/providers/forms/OpenClawFormFields.tsx src/components/providers/forms/HermesFormFields.tsx src/components/providers/forms/ZCodeFormFields.tsx src/components/providers/forms/ClaudeDesktopProviderForm.tsx src/components/providers/forms/GrokBuildProviderForm.tsx src/components/providers/forms/KimiProviderForm.tsx src/components/providers/forms/PiProviderForm.tsx src/components/providers/forms/WorkBuddyProviderForm.tsx src/components/providers/forms/CodebuddyProviderForm.tsx src/components/providers/forms/CopilotProviderForm.tsx src/components/providers/forms/McodeProviderForm.tsx tests/components/ProviderForm.cloudRelay.test.tsx tests/components/ClaudeDesktopProviderForm.test.tsx tests/components/GrokBuildProviderForm.test.tsx tests/components/KimiProviderForm.test.tsx tests/components/PiProviderForm.test.tsx tests/components/WorkBuddyProviderForm.test.tsx tests/components/CodebuddyProviderForm.test.tsx tests/components/CopilotProviderForm.test.tsx tests/components/McodeProviderForm.test.tsx src/i18n/locales/zh.json src/i18n/locales/en.json src/i18n/locales/zh-TW.json src/i18n/locales/ja.json src/i18n/locales/ko.json src/i18n/locales/ru.json src/i18n/locales/de.json src/i18n/locales/tr.json
git diff --cached --stat
git commit -m "feat(cloudrelay): retain managed connections in editable forms"
```

### Task 11 使用后端凭据获取表单模型目录

**Files**

- Modify `src-tauri/src/services/cloudrelay/providers.rs`
- Modify `src-tauri/src/commands/cloudrelay.rs`
- Modify `src-tauri/src/lib.rs`
- Modify `src/lib/api/cloudrelay.ts`
- Modify `src/lib/api/model-fetch.ts`
- Modify `src/components/providers/forms/ClaudeFormFields.tsx`
- Modify `src/components/providers/forms/CodexFormFields.tsx`
- Modify `src/components/providers/forms/GeminiFormFields.tsx`
- Modify `src/components/providers/forms/AgyGatewayFields.tsx`
- Modify `src/components/providers/forms/OpenCodeFormFields.tsx`
- Modify `src/components/providers/forms/OpenClawFormFields.tsx`
- Modify `src/components/providers/forms/HermesFormFields.tsx`
- Modify `src/components/providers/forms/ZCodeFormFields.tsx`
- Modify `src/components/providers/forms/ClaudeDesktopProviderForm.tsx`
- Modify `src/components/providers/forms/KimiProviderForm.tsx`
- Modify `src/components/providers/forms/PiProviderForm.tsx`
- Modify `src/components/providers/forms/WorkBuddyProviderForm.tsx`
- Modify `src/components/providers/forms/CodebuddyProviderForm.tsx`
- Modify `src/components/providers/forms/CopilotProviderForm.tsx`
- Modify `src-tauri/src/services/cloudrelay/provider_tests.rs`
- Modify `tests/components/ProviderForm.cloudRelay.test.tsx`
- Modify `tests/lib/registeredCommands.test.ts`

**Step 1 写模型目录获取回归**

验证编辑器请求只携带 `appId` 和 `providerId`，后端使用账号关联、模型缓存和既有安全发现流程返回 `FetchedModel[]`。覆盖缓存命中、缓存更新、网络失败、退出登录、表单切换后旧请求返回，以及手填模型仍保留。

**Step 2 运行相关回归**

```bash
pnpm test:unit tests/components/ProviderForm.cloudRelay.test.tsx tests/lib/registeredCommands.test.ts
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(services::cloudrelay::)'
```

预期获取模型操作仍要求前端提供 Key。

**Step 3 增加后端模型目录入口**

增加 Tauri 命令 `cloudrelay_get_provider_models(app, providerId)`。在后端校验当前账号与 provider 关联，复用 `providers` 已有发现缓存，按当前应用和协议返回模型列表。缓存需要更新时走既有 CloudRelay 发现逻辑，网络操作在 publication 锁外执行。

TypeScript 增加以下调用，返回类型复用 `FetchedModel`。

```ts
models: (app: AppId, providerId: string) =>
  invoke<FetchedModel[]>("cloudrelay_get_provider_models", {
    app,
    providerId,
  }),
```

表单获取模型的受管分支调用该 API，普通分支复用 `fetchModelsForConfig`。已有请求 generation/token 的表单复用该机制。Claude、Gemini、AgyGateway、OpenClaw、Hermes 和 Claude Desktop 的受管请求分支补充会话失效判断，provider/app 切换、关闭表单或退出账号后忽略旧响应。模型目录刷新更新选择候选，用户已填入的模型和能力按当前草稿保留。

**Step 4 验证目录与命令注册**

使用 Step 2 的命令并执行 `pnpm typecheck`。预期模型获取、失败提示、命令注册和类型检查通过。

**Step 5 提交目录获取**

```bash
git add src-tauri/src/services/cloudrelay/providers.rs src-tauri/src/commands/cloudrelay.rs src-tauri/src/lib.rs src/lib/api/cloudrelay.ts src/lib/api/model-fetch.ts src/components/providers/forms/ClaudeFormFields.tsx src/components/providers/forms/CodexFormFields.tsx src/components/providers/forms/GeminiFormFields.tsx src/components/providers/forms/AgyGatewayFields.tsx src/components/providers/forms/OpenCodeFormFields.tsx src/components/providers/forms/OpenClawFormFields.tsx src/components/providers/forms/HermesFormFields.tsx src/components/providers/forms/ZCodeFormFields.tsx src/components/providers/forms/ClaudeDesktopProviderForm.tsx src/components/providers/forms/KimiProviderForm.tsx src/components/providers/forms/PiProviderForm.tsx src/components/providers/forms/WorkBuddyProviderForm.tsx src/components/providers/forms/CodebuddyProviderForm.tsx src/components/providers/forms/CopilotProviderForm.tsx src-tauri/src/services/cloudrelay/provider_tests.rs tests/components/ProviderForm.cloudRelay.test.tsx tests/lib/registeredCommands.test.ts
git diff --cached --stat
git commit -m "feat(cloudrelay): fetch editor models with managed credentials"
```

### Task 12 补齐常用模型能力和 CodeBuddy 模型 ID 编辑

**Files**

- Modify `src/components/providers/forms/CodexFormFields.tsx`
- Modify `src/components/providers/forms/ZCodeFormFields.tsx`
- Modify `src/components/providers/forms/CodebuddyProviderForm.tsx`
- Modify `src/components/providers/forms/ProviderForm.tsx`
- Modify `src/components/providers/EditProviderDialog.tsx`
- Modify `src/components/providers/forms/hooks/useCodexConfigState.ts`
- Modify `src/lib/api/providers.ts`
- Modify `src/lib/api/cloudrelay.ts`
- Modify `src/types.ts`
- Modify `src-tauri/src/services/provider/claude_editor.rs`
- Modify `src-tauri/src/mode/controller/mode_tests.rs`
- Modify `src-tauri/tests/integration/provider_service.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_edits.rs`
- Modify `src-tauri/src/services/cloudrelay/provider_tests.rs`
- Modify `tests/components/ProviderForm.cloudRelay.test.tsx`
- Modify `tests/components/ProviderForm.codexCatalog.test.ts`
- Modify `tests/components/CodexFormFields.test.tsx`
- Modify `tests/components/ZCodeFormFields.test.tsx`
- Modify `tests/components/CodebuddyProviderForm.test.tsx`
- Modify `src/i18n/locales/zh.json`
- Modify `src/i18n/locales/en.json`
- Modify `src/i18n/locales/zh-TW.json`
- Modify `src/i18n/locales/ja.json`
- Modify `src/i18n/locales/ko.json`
- Modify `src/i18n/locales/ru.json`
- Modify `src/i18n/locales/de.json`
- Modify `src/i18n/locales/tr.json`

**Step 1 写能力控件和往返测试**

- Codex 可编辑图片输入声明，保存后的 `modelCatalog.models[].inputModalities` 进入生成目录。
- Codex 推理档位可显式选择仅 `none`，生成目录中的支持档位和默认档位与输入一致。
- ZCode 的图片输入与 `reasoning.enabled` 可直接编辑，高级字段经过往返保存。
- CodeBuddy 的 CloudRelay 卡片显示真实模型 ID，编辑后 provider ID 固定，native 模型 ID 更新。
- CodeBuddy 模型 ID 保存后经过同步、重启和显式重新启用仍为用户值。
- 模型 ID、上下文、推理、图片能力在 OpenCode/OpenClaw/Pi/Kimi/WorkBuddy 等已有控件中直接可用。

**Step 2 运行目标前端测试**

```bash
pnpm test:unit tests/components/ProviderForm.cloudRelay.test.tsx tests/components/ProviderForm.codexCatalog.test.ts tests/components/CodexFormFields.test.tsx tests/components/ZCodeFormFields.test.tsx tests/components/CodebuddyProviderForm.test.tsx
```

预期 Codex/ZCode 的能力控件缺失，CodeBuddy 显示稳定卡 ID 或锁住模型 ID。

**Step 3 增加原生字段控件**

Codex 图片能力使用三态选择，值为 `auto`、`supported`、`unsupported`，分别映射 `undefined`、`["text", "image"]`、`["text"]`。事件处理更新当前目录行。

```tsx
onValueChange={(mode) =>
  handleUpdateCatalogRow(index, {
    inputModalities:
      mode === "auto"
        ? undefined
        : mode === "supported"
          ? ["text", "image"]
          : ["text"],
  })
}
```

Codex 继续使用已有推理档位编辑器，允许 `reasoningLevels: ["none"]` 与 `defaultReasoningLevel: "none"`。更新 `CodexCatalogModel` 和 load/save 映射中的图片字段注释与保留逻辑。

ZCode 使用既有 `modalities.input/output` 和 `reasoning.enabled/variants/defaultVariant` 字段，复用已有 Switch/档位控件。能力关闭时保存显式 `false` 或文本输入声明。

CodeBuddy 使用虚拟可编辑字段 `nativeModelId` 保存真实模型 ID。它作为共同覆盖树的一个字段持久化到 `localEdits`，`apply_provider` 每次从这个有效值派生内部 `nativeModel`。

完整提交链为 `ProviderFormValues.nativeModelId → EditProviderDialog → ProviderEditorSave.nativeModelId → EditorSave.native_model_id`。TypeScript 的 `CloudRelayKeyMetadata` 声明已有 Rust 输出 `nativeModel?: string | null`，用于表单初始化与打开快照。后端将表单输入转换为虚拟字段差异，继续从已保存来源推导身份。

扩展 `EditorSave` 的普通 Rust 字面量，为 `native_model_id` 填 `None`。CloudRelay provider ID 固定，实际模型位置从虚拟模型字段获取。更新接口沿用 `boolean` 返回，成功后通过现有 query invalidation/refetch 读取最新 provider。

各客户端的能力编辑使用其已支持的原生字段。Claude 的模型映射/1M、Gemini 的模型名、Grok 的原生上下文与高级参数继续通过现有控件保存。高级编辑器中的有效额外字段进入字段合并逻辑。

**Step 4 验证 UI 到生成配置的往返**

```bash
pnpm test:unit tests/components/ProviderForm.cloudRelay.test.tsx tests/components/ProviderForm.codexCatalog.test.ts tests/components/CodexFormFields.test.tsx tests/components/ZCodeFormFields.test.tsx tests/components/CodebuddyProviderForm.test.tsx tests/components/PiProviderForm.thinkingAndModels.test.tsx tests/components/ProviderForm.opencodeNative.test.tsx
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci -E 'test(codex_config::) or test(services::cloudrelay::)'
pnpm typecheck
```

预期表单、配置目录和实际 native 模型 ID 一致。

**Step 5 提交能力编辑**

```bash
git add src/components/providers/forms/CodexFormFields.tsx src/components/providers/forms/ZCodeFormFields.tsx src/components/providers/forms/CodebuddyProviderForm.tsx src/components/providers/forms/ProviderForm.tsx src/components/providers/EditProviderDialog.tsx src/components/providers/forms/hooks/useCodexConfigState.ts src/lib/api/providers.ts src/lib/api/cloudrelay.ts src/types.ts src-tauri/src/services/provider/claude_editor.rs src-tauri/src/mode/controller/mode_tests.rs src-tauri/tests/integration/provider_service.rs src-tauri/src/services/cloudrelay/provider_edits.rs src-tauri/src/services/cloudrelay/provider_tests.rs tests/components/ProviderForm.cloudRelay.test.tsx tests/components/ProviderForm.codexCatalog.test.ts tests/components/CodexFormFields.test.tsx tests/components/ZCodeFormFields.test.tsx tests/components/CodebuddyProviderForm.test.tsx src/i18n/locales/zh.json src/i18n/locales/en.json src/i18n/locales/zh-TW.json src/i18n/locales/ja.json src/i18n/locales/ko.json src/i18n/locales/ru.json src/i18n/locales/de.json src/i18n/locales/tr.json
git diff --cached --stat
git commit -m "feat(cloudrelay): expose editable model capabilities"
```

### Task 13 完成全量回归与隔离客户端验收

**Files**

- Modify this plan with actual verification results
- Reuse existing CloudRelay and client test fixtures

**Step 1 执行静态检查和全量前端测试**

```bash
pnpm typecheck
pnpm knip
pnpm test:unit
pnpm exec prettier --check docs/plans/2026-12-02-cloudrelay-provider-editing.md
git diff --check
```

预期各命令退出码为 0。对实际修改的前端文件执行 Prettier 检查。

**Step 2 执行 Rust 验证**

```bash
cargo fmt --check --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci
```

预期检查通过，记录实际通过数、跳过数和已有环境限制。

**Step 3 在隔离配置目录运行实际 UI 与模型请求**

使用现有测试站、合成 Key 和临时客户端目录。客户端隔离复用仓库已有 test hooks 和 `CC_SWITCH_TEST_HOME`，使用 @webapp-testing 验证本地 UI。

| 场景                          | 验收证据                                                 |
| ----------------------------- | -------------------------------------------------------- |
| 导入后编辑未启用条目          | 原生配置在启用后获得修改值                               |
| 已启用条目保存                | 保存后客户端配置或路由契约获得修改值                     |
| OpenCode/Pi 模型能力          | 模型 ID、上下文、推理和图片输入声明一致                  |
| Codex 自定义目录              | 自定义模型、上下文、reasoning 和 `input_modalities` 一致 |
| WorkBuddy/CodeBuddy 改模型 ID | 原生模型位置和当前选择引用一致                           |
| 再同步、重启、显式重新启用    | 用户修改字段保留，其他模型继续更新                       |
| 目录外手填模型及目录暂空      | 已配置模型可保存并发起模拟网关请求                       |
| 两客户端共用同一 Key          | 分别读取到各自本地模型能力                               |
| Direct/Route/Stack            | 对应模型请求使用编辑后的模型与目录                       |
| 并发保存和同步                | 数据库、placements 与客户端最终状态一致                  |
| 写回失败与恢复重试            | 保存结果与恢复后的实际配置一致                           |
| 凭据路径                      | 合成 Key 仅出现在允许的凭据存储和必要的客户端原生配置    |

使用模拟网关记录模型请求的实际 `model` 字段与认证结果。UI 或文件已更新和已有客户端进程加载新配置分别记录，按实际客户端行为报告重新读取配置或重启需求。

**Step 4 独立审查需求与实现**

使用 @superpowers:requesting-code-review 检查以下项目。

- 普通编辑和 Agy 专用命令入口均可保存。
- JSON、模型数组、TOML 均按字段保留修改。
- 用户模型在目录刷新和重新启用后保持有效。
- 本地展示字段在 `retain_projection` 分支中合成。
- 旧数据按空覆盖读取。
- 高级字段从编辑到实际启用均有验证。
- 保存失败、同步并发和在途请求有针对性回归。
- 18 个适配器的受管凭据与模型编辑入口有覆盖。
- 新增命令、翻译和类型声明通过仓库检查。

**Step 5 记录验证并提交**

把执行命令、测试通过数、实际客户端版本、成功请求数和待验证平台写入本文件。使用 @superpowers:verification-before-completion 核对用户目标，再按 @superpowers:finishing-a-development-branch 处理已授权的集成步骤。

```bash
git add docs/plans/2026-12-02-cloudrelay-provider-editing.md
git commit -m "docs(cloudrelay): record editable provider verification"
```

## 实施与验证记录

2026 年 12 月 2 日在 `cr/cloudrelay-provider-editing` 完成实现，功能提交为 `3817167d`。

| 检查                                                                                                                                                                    | 结果                              |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------- |
| `pnpm test:unit`                                                                                                                                                        | 365 个文件，4,844 项通过          |
| `cargo nextest run --locked --manifest-path src-tauri/Cargo.toml --profile ci`                                                                                          | 5,477 项通过，12 项按仓库配置跳过 |
| `pnpm typecheck`、`pnpm knip`、修改文件的 Prettier 检查                                                                                                                 | 通过                              |
| `cargo fmt --check --manifest-path src-tauri/Cargo.toml`、`cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`、`git diff --check` | 通过                              |

自动化覆盖 18 个客户端的受管编辑入口和原生配置投影。Codex 直连注入文件发布、数据库保存和启用记录写入失败，恢复后核对原生配置、本地覆盖和原凭据引用。Route 和 Stack 回归核对保存后的模型目录发布。

### 配置行为

- 逐字段覆盖由客户端和 CloudRelay 条目共同定位。同步刷新条目中的站点字段，重新启用时应用最新有效配置。账号连接与协议更新继续沿用已有启用规则。
- WorkBuddy 的 CloudRelay 条目对应一个原生模型槽位，模型选择和手填都会更新该槽位。
- OpenCode 只填写一项模型上限且另一项为空时补齐缺失字段。上下文默认 65,536，输出默认 8,192。

### Linux 隔离桌面验收

使用回环 HTTPS 模拟网关、临时系统凭据存储和客户端配置目录。通过实际桌面界面打开 OpenCode 卡片，修改模型 ID、显示名称、上下文、推理和图片输入。保存未启用条目后，首次启用写入修改值，再次保存立即更新原生配置。随后的重启、同步和重新启用保留本地修改，并在重新启用时写入站点新增的模型。目录暂空时，手填模型仍能发出请求。

| 验收对象                           | 请求来源和结果                                                                         |
| ---------------------------------- | -------------------------------------------------------------------------------------- |
| OpenCode 1.19.6、Codex CLI 0.159.2 | 客户端进程读取修改后的配置，通过 `/v1/responses` 收到 HTTP 200                         |
| Pi、CodeBuddy                      | 使用生成的原生配置分别通过 `/v1/responses`、`/v1/chat/completions` 收到 HTTP 200       |
| WorkBuddy 内嵌引擎 2.176.0         | 内嵌引擎使用修改后的模型 ID，通过 `/v1/chat/completions` 收到 HTTP 200                 |
| Claude Route 和 Stack              | CR-Switch 本机代理将修改后的模型转发到 `/v1/chat/completions`，两种模式均收到 HTTP 200 |

共 20 项桌面检查通过，包含 9 次 HTTP 200。WorkBuddy 和 CodeBuddy 更新模型选择引用，并在重启和重新启用后保留新模型 ID。原生配置回读、SQL 导出、SQLite 及其 WAL 和 16 个应用数据文件中均未检出合成 Key。

验收构建使用 `pnpm tauri build --debug --no-bundle --features test-hooks`，编译时将 `CR_SWITCH_CLOUDRELAY_TEST_ORIGIN` 指向回环夹具。验收二进制的 SHA-256 为 `8af16645502eefd2d43e9849a7b1b782b569920b9ac0e54af4fff74767485db7`。本机记录位于 `/tmp/cr-switch-edit-desktop-smoke-final.log`。桌面运行验证在 Linux x86_64 上完成。
