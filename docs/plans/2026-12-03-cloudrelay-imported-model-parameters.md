# CloudRelay 导入模型参数 Implementation Plan

> **For Claude** 必用技能 @superpowers:executing-plans，按任务逐项实施。

**Goal** 用 2026-12-02 参数表填充从 CloudRelay 导入的供应商模型配置，并在同步、编辑和重新应用时保留同一 Key 在各客户端的手动修改。

**Architecture** 在 Rust 后端内置一份按模型 ID 查找的参数表。现有 CloudRelay 导入流程先决定 Key 可用的模型和协议，再生成各客户端的配置，最后重放已有的字段级用户覆盖。原生配置继续通过现有启用和重新应用入口写入。

**Tech Stack** Tauri 2、Rust、Serde、serde_json、toml_edit、SQLite、React 18、Vitest、cargo-nextest。

---

## 已确认的行为

1. 采用「配置上下文」列。46 项填 500,000，11 项填 272,000。包括配置值高于表内原始窗口的 6 项。
2. `kimi-k3`、`kimi-k3.1-pro`、`kimi-k3.1-pro-highspeed` 的原表最大输出为 1,048,576。对客户端写入 131,072，为配置的 500,000 共享窗口留出输入空间。其余已确认的输出值取「常规最大输出」。
3. 新导入和已有 CloudRelay 卡片在正常目录同步后都能取得参数。已经启用的客户端文件和下发目录在重新应用时更新。代理运行时仍读取现有数据库行，目录数据可能在文件重新应用前可见。
4. 按各客户端已有字段填写。输入模态、工具、思考及速度档使用表格所列的适用条件和原生协议语义。

参数优先级为用户按 Key 和客户端保存的字段覆盖、命中的表格参数、客户端现有默认。手动删除、显式 `false` 和现有手填模型都作为用户编辑保留。Key、地址、协议资格和目录成员继续由账号及站点决定。

## 数据来源与边界

- 原文为 `C:\Users\Administrator\Documents\模型参数汇总_2026-12-02.md`。当前 WSL 路径为 `/mnt/c/Users/Administrator/Documents/模型参数汇总_2026-12-02.md`。原始字节的 SHA-256 为 `3d267c53612f2a5ed924a80b7e5618a57e3301f8131e319898d4dfa9e68f0b4b`。
- 三个分表各有 57 个对应 ID。以 `compatibility::parse_models` 解析后的站点 ID 精确、区分大小写查表。原表的请求名、历史别名和分渠道说明用于评估字段的适用条件。保留站点提供给客户端的请求 ID、显示名和顺序。缺席模型由站点发布后才进入导入列表。
- 11 项缺常规输出。原投影已有上限时保留原值。OpenCode 写出 `limit` 时用已有的 8,192 补齐兄弟字段。其余可选字段沿用原生默认。批处理、长续写和特定托管渠道的限制留在原表。
- `未确认` 及仅预览、历史、特定套餐或未标明实际上游渠道的能力沿用适配器现有行为。工具调用、并行工具、内置工具搜索和动态工具加载各有独立语义。
- 签入的 JSON 随 CR-Switch 版本分发。工作区、构建和客户端运行时都可以脱离原 Windows 文件。将这份数据限定在 CloudRelay 受管供应商的后端投影。手动供应商的预设、models.dev 补全和手填模型流程沿用现有入口。

## 工作区和验证入口

- 基础提交 `92b000ebf1ee3f0abdbd78054b54368ea20b2d57`。
- 实施分支 `cr/cloudrelay-imported-model-parameters`。
- 工作区 `/home/dev/code/CR-Switch/.worktrees/cloudrelay-imported-model-parameters`。
- Rust 命令从该工作区的 `src-tauri` 运行，以加载 `.config/nextest.toml`。前端和 Git 命令从工作区根目录运行。
- 基础提交上的四组相关表单测试已经运行，113 项通过。
- 使用 @superpowers:test-driven-development 和 @superpowers:verification-before-completion。每项任务先观察预期失败，再应用对应改动并执行相关测试。

## Task 1 内置可复核的型号参数

**Files**

- Create `src-tauri/src/services/cloudrelay/model_parameters_2026_12_02.json`
- Create `src-tauri/src/services/cloudrelay/model_parameters.rs`
- Modify `src-tauri/src/services/cloudrelay/mod.rs` 的子模块声明

**Step 1 写数据约束测试**

先把以下脚本从计划中的工作区根目录运行。将它用于数据落盘前后的校验。

```bash
python3 - <<'PY'
import collections
import json
from pathlib import Path

path = Path("src-tauri/src/services/cloudrelay/model_parameters_2026_12_02.json")

def unique_pairs(pairs):
    result = {}
    for name, value in pairs:
        assert name not in result, f"duplicate key: {name}"
        result[name] = value
    return result

rows = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_pairs)
assert len(rows) == 57
assert collections.Counter(row["contextWindow"] for row in rows.values()) == {
    500_000: 46, 272_000: 11,
}
assert sum("maxOutputTokens" not in row for row in rows.values()) == 11
assert {
    name: (row["maxOutputTokens"], row["configuredOutputTokens"])
    for name, row in rows.items() if "configuredOutputTokens" in row
} == {
    "kimi-k3": (1_048_576, 131_072),
    "kimi-k3.1-pro": (1_048_576, 131_072),
    "kimi-k3.1-pro-highspeed": (1_048_576, 131_072),
}
assert all(row.get("lite") is not True for row in rows.values())
assert "gpt-5.4-2026-03-05" not in rows
print(f"{len(rows)} model parameter rows verified")
PY
```

**Step 2 确认失败**

运行 Step 1。预期 `FileNotFoundError`，缺少内置参数文件。

**Step 3 签入数据和查找逻辑**

将本计划附录的 JSON 原样保存到 `model_parameters_2026_12_02.json`。在 `mod.rs` 加上 `mod model_parameters;`。在 `model_parameters.rs` 写入以下代码。

```rust
use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use super::compatibility::Protocol;

const SOURCE: &str = include_str!("model_parameters_2026_12_02.json");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ModelParameters {
    pub(super) context_window: u64,
    pub(super) max_output_tokens: Option<u64>,
    configured_output_tokens: Option<u64>,
    pub(super) input_modalities: Option<Vec<String>>,
    pub(super) reasoning: Option<bool>,
    #[serde(default)]
    pub(super) reasoning_efforts: Vec<String>,
    #[serde(default)]
    effort_protocols: Vec<Protocol>,
    pub(super) default_reasoning_effort: Option<String>,
    pub(super) can_disable_thinking: Option<bool>,
    pub(super) adaptive_thinking: Option<bool>,
    pub(super) always_thinking: Option<bool>,
    pub(super) tool_call: Option<bool>,
    pub(super) fast: Option<bool>,
    pub(super) lite: Option<bool>,
}

impl ModelParameters {
    pub(super) fn output_limit(&self) -> Option<u64> {
        self.configured_output_tokens.or(self.max_output_tokens)
    }

    pub(super) fn efforts(&self, protocol: Protocol) -> &[String] {
        if self.effort_protocols.contains(&protocol) {
            &self.reasoning_efforts
        } else {
            &[]
        }
    }

    pub(super) fn image_input(&self) -> Option<bool> {
        self.input_modalities.as_ref().map(|input| input.iter().any(|v| v == "image"))
    }
}

pub(super) fn lookup(model_id: &str) -> Option<&'static ModelParameters> {
    static ROWS: OnceLock<BTreeMap<String, ModelParameters>> = OnceLock::new();
    ROWS.get_or_init(|| {
        serde_json::from_str(SOURCE).unwrap_or_else(|error| {
            log::error!("Invalid bundled CloudRelay model parameters: {error}");
            BTreeMap::new()
        })
    })
    .get(model_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloudrelay_parameter_rows_have_valid_configured_limits() {
        let rows: BTreeMap<String, ModelParameters> = serde_json::from_str(SOURCE).unwrap();
        assert_eq!(rows.len(), 57);
        assert_eq!(rows.values().filter(|row| row.context_window == 500_000).count(), 46);
        assert_eq!(rows.values().filter(|row| row.context_window == 272_000).count(), 11);
        assert_eq!(rows.values().filter(|row| row.output_limit().is_none()).count(), 11);
        assert!(rows.values().all(|row| {
            row.output_limit().is_none_or(|output| output > 0 && output < row.context_window)
                && row.default_reasoning_effort.as_deref().is_none_or(|effort| {
                    row.reasoning_efforts.iter().any(|level| level == effort)
                })
        }));
        assert_eq!(lookup("claude-sonnet-4-5").unwrap().context_window, 272_000);
        assert_eq!(lookup("deepseek-v4-pro").unwrap().output_limit(), Some(393_216));
        assert_eq!(lookup("kimi-k3.1-pro-highspeed").unwrap().output_limit(), Some(131_072));
        assert_eq!(lookup("glm-5.3-prime").unwrap().output_limit(), None);
        assert!(lookup("gpt-5.4-2026-03-05").is_none());
        assert!(lookup("GPT-5.4").is_none());
    }
}
```

**Step 4 验证数据和查表**

运行 Step 1。预期输出 `57 model parameter rows verified`。在 `src-tauri` 运行以下命令。

```bash
cargo nextest run --locked --profile ci -E 'test(cloudrelay_parameter_rows_have_valid_configured_limits)'
```

预期 1 项通过。

**Step 5 提交数据文件**

```bash
git add src-tauri/src/services/cloudrelay/model_parameters{.rs,_2026_12_02.json} src-tauri/src/services/cloudrelay/mod.rs
git commit -m "feat(cloudrelay): bundle imported model parameters"
```

## Task 2 按客户端生成原生模型字段

**Files**

- Create `src-tauri/src/services/cloudrelay/model_projection.rs`
- Modify `src-tauri/src/services/cloudrelay/providers.rs` 的 `project`
- Test `src-tauri/src/services/cloudrelay/provider_tests.rs`

**Step 1 写投影回归测试**

将以下测试放在 `cloudrelay_sync_backfills_codex_and_claude_model_catalogs` 之前。

```rust
#[test]
fn cloudrelay_projects_model_parameters_without_replacing_site_ids() {
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id": "1", "name": "Fixture", "platform": "openai",
        "maskedKey": "••••", "status": "active"
    })).unwrap();
    let models = compatibility::parse_models(&json!({"data": [
        {"id": "gpt-5.4-mini", "displayName": "Site Mini"},
        {"id": "kimi-k3.1-pro"},
        {"id": "grok-4.7"},
        {"id": "gpt-5.4-2026-03-05"}
    ]}));
    let projected = |app, protocol| {
        project(&app, "fixture", &key, "https://relay.example", protocol, &models).settings_config
    };

    let codex = projected(AppType::Codex, Protocol::Responses);
    assert_eq!(codex["modelCatalog"]["models"][0]["contextWindow"], 272_000);
    assert_eq!(codex["modelCatalog"]["models"][0]["displayName"], "Site Mini");
    assert_eq!(codex["modelCatalog"]["models"][0]["defaultReasoningLevel"], "none");
    assert_eq!(codex["modelCatalog"]["models"][0]["fast"], true);
    assert_eq!(codex["modelCatalog"]["models"][0]["lite"], false);
    assert!(codex["modelCatalog"]["models"][0].get("supportsParallelToolCalls").is_none());
    assert!(!codex["config"].as_str().unwrap().contains("service_tier"));
    assert_eq!(codex["modelCatalog"]["models"][3]["model"], "gpt-5.4-2026-03-05");
    assert!(codex["modelCatalog"]["models"][3].get("contextWindow").is_none());

    let oc = projected(AppType::OpenCode, Protocol::Responses);
    assert_eq!(oc["models"]["grok-4.7"]["limit"], json!({"context": 272_000, "output": 8192}));
    assert_eq!(oc["models"]["gpt-5.4-mini"]["tool_call"], true);
    assert!(oc["models"]["gpt-5.4-2026-03-05"].get("limit").is_none());

    let pi = projected(AppType::Pi, Protocol::Responses);
    assert_eq!(pi["models"][1]["id"], "kimi-k3.1-pro");
    assert_eq!(pi["models"][1]["contextWindow"], 500_000);
    assert_eq!(pi["models"][1]["maxTokens"], 131_072);
    assert_eq!(pi["models"][3]["contextWindow"], 65_536);
    assert_eq!(pi["models"][3]["maxTokens"], 8192);

    let copilot = projected(AppType::Copilot, Protocol::Chat);
    assert_eq!(copilot["models"][1]["maxContextWindowTokens"], 500_000);
    assert_eq!(copilot["models"][1]["maxOutputTokens"], 131_072);
    crate::copilot_config::validate_provider("fixture", &copilot).unwrap();

    let hermes = projected(AppType::Hermes, Protocol::Responses);
    assert_eq!(hermes["models"][0]["context_length"], 272_000);
    assert_eq!(hermes["models"][0]["supports_vision"], true);
    assert!(hermes["models"][0].get("max_tokens").is_none());

    let kimi = projected(AppType::Kimi, Protocol::Messages);
    let kimi_key = format!("fixture-{}", &digest(b"kimi-k3.1-pro")[..12]);
    assert_eq!(kimi["models"][kimi_key.as_str()]["max_output_size"], 131_072);
}
```

**Step 2 确认失败**

```bash
cargo nextest run --locked --profile ci -E 'test(cloudrelay_projects_model_parameters_without_replacing_site_ids)'
```

预期 Codex 第一行的 `contextWindow` 缺失，断言失败。

**Step 3 增加客户端投影函数**

在 `providers.rs` 的子模块声明中加入 `#[path = "model_projection.rs"] mod model_projection;`。新文件加入以下函数。函数的入参为站点模型 ID 或现有模型配置，输出沿用当前原生 schema。

```rust
use serde_json::{json, Map, Value};

use crate::app_config::AppType;
use crate::services::cloudrelay::model_parameters::{lookup, ModelParameters};

use super::{CloudRelayKey, Protocol};

pub(super) const DEFAULT_CONTEXT: u64 = 65_536;
const DEFAULT_OUTPUT: u64 = 8_192;
const EFFORT_LEVELS: &[&str] = &["minimal", "low", "medium", "high", "xhigh", "max"];
const TEXT_IMAGE: &[&str] = &["text", "image"];
const OPENCODE_GEMINI_INPUT: &[&str] = &["text", "image", "audio", "video", "pdf"];

fn input(p: &ModelParameters, accepted: &[&str]) -> Option<Vec<String>> {
    let items: Vec<_> = p.input_modalities.as_ref()?.iter()
        .filter(|value| accepted.contains(&value.as_str())).cloned().collect();
    (!items.is_empty()).then_some(items)
}

fn write_optional(target: &mut Value, name: &str, value: Option<impl serde::Serialize>) {
    if let Some(value) = value {
        target[name] = json!(value);
    }
}

fn reasoning_map(p: &ModelParameters, protocol: Protocol, null_disables: bool) -> Option<Value> {
    let levels = p.efforts(protocol);
    if !levels.iter().any(|value| EFFORT_LEVELS.contains(&value.as_str())) {
        return None;
    }
    let mut map = Map::new();
    for &level in EFFORT_LEVELS {
        if levels.iter().any(|value| value == level) {
            map.insert(level.into(), json!(level));
        } else if null_disables {
            map.insert(level.into(), Value::Null);
        }
    }
    if p.can_disable_thinking == Some(true) && levels.iter().any(|level| level == "none") {
        map.insert("off".into(), json!("none"));
    } else if null_disables {
        map.insert("off".into(), Value::Null);
    }
    Some(Value::Object(map))
}

pub(super) fn codex_model(platform: Option<&str>, protocol: Protocol, id: &str, label: &str) -> Value {
    let mut row = json!({"model": id, "displayName": label});
    let Some(p) = lookup(id) else { return row };
    row["contextWindow"] = json!(p.context_window);
    write_optional(&mut row, "inputModalities", input(p, TEXT_IMAGE));
    let mut levels: Vec<_> = p.efforts(protocol).iter().map(String::as_str).collect();
    let default_off = protocol == Protocol::Messages
        && p.adaptive_thinking == Some(true)
        && p.can_disable_thinking == Some(true)
        && p.default_reasoning_effort.is_none()
        && !levels.is_empty();
    if default_off {
        levels.insert(0, "none");
    }
    if !levels.is_empty() {
        row["reasoningLevels"] = json!(levels);
        let default = if default_off { Some("none") } else { p.default_reasoning_effort.as_deref() };
        write_optional(&mut row, "defaultReasoningLevel", default.filter(|level| levels.contains(level)));
    }
    if protocol == Protocol::Responses && platform == Some("openai") && id.starts_with("gpt-") {
        write_optional(&mut row, "fast", p.fast);
        write_optional(&mut row, "lite", p.lite);
    }
    row
}

pub(super) fn keyed_model(app: &AppType, protocol: Protocol, id: &str, label: &str) -> Value {
    let mut row = json!({"name": label});
    let Some(p) = lookup(id) else { return row };
    row["limit"] = json!({"context": p.context_window});
    let output = if *app == AppType::OpenCode {
        Some(p.output_limit().unwrap_or(DEFAULT_OUTPUT))
    } else {
        p.output_limit()
    };
    write_optional(&mut row["limit"], "output", output);
    let accepted = if *app == AppType::OpenCode && protocol == Protocol::Gemini {
        OPENCODE_GEMINI_INPUT
    } else {
        TEXT_IMAGE
    };
    if let Some(input) = input(p, accepted) {
        if *app == AppType::OpenCode {
            row["attachment"] = json!(input.iter().any(|value| value != "text"));
        }
        row["modalities"] = json!({"input": input, "output": ["text"]});
    }
    match app {
        AppType::OpenCode => {
            write_optional(&mut row, "reasoning", p.reasoning);
            write_optional(&mut row, "tool_call", p.tool_call);
            let levels = p.efforts(protocol);
            if !levels.is_empty() {
                row["reasoning_options"] = json!([{"type": "effort", "values": levels}]);
            }
        }
        AppType::ZCode => {
            if let Some(enabled) = p.reasoning {
                row["reasoning"] = json!({"enabled": enabled});
            }
        }
        AppType::Dsh => {
            if let Some(map) = (protocol == Protocol::Responses)
                .then(|| reasoning_map(p, protocol, false)).flatten()
            {
                row["reasoning"] = json!(true);
                row["reasoningEfforts"] = map;
            } else if p.reasoning == Some(false) {
                row["reasoning"] = json!(false);
            }
        }
        _ => write_optional(&mut row, "reasoning", p.reasoning),
    }
    row
}

pub(super) fn list_model(app: &AppType, protocol: Protocol, id: &str, label: &str) -> Value {
    let mut row = json!({
        "id": id, "name": label, "input": ["text"],
        "contextWindow": DEFAULT_CONTEXT, "maxTokens": DEFAULT_OUTPUT, "reasoning": false,
        "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0}
    });
    let Some(p) = lookup(id) else { return row };
    row["contextWindow"] = json!(p.context_window);
    write_optional(&mut row, "maxTokens", p.output_limit());
    write_optional(&mut row, "input", input(p, TEXT_IMAGE));
    write_optional(&mut row, "reasoning", p.reasoning);
    if *app == AppType::OpenClaw {
        if let Some(tool_call) = p.tool_call {
            row["compat"] = json!({"supportsTools": tool_call});
        }
    }
    if *app == AppType::Pi && protocol == Protocol::Responses {
        write_optional(&mut row, "thinkingLevelMap", reasoning_map(p, protocol, true));
    }
    row
}

pub(super) fn hermes_model(id: &str, label: &str) -> Value {
    let Some(p) = lookup(id) else {
        return list_model(&AppType::Hermes, Protocol::Chat, id, label);
    };
    let mut row = json!({"id": id, "name": label, "context_length": p.context_window});
    write_optional(&mut row, "supports_vision", p.image_input());
    row
}

pub(super) fn kimi_model(protocol: Protocol, id: &str, label: &str) -> Value {
    let mut row = json!({"model": id, "display_name": label, "max_context_size": DEFAULT_CONTEXT});
    let Some(p) = lookup(id) else { return row };
    row["max_context_size"] = json!(p.context_window);
    let mut capabilities = Vec::new();
    if let Some(input) = &p.input_modalities {
        for (modality, capability) in [("image", "image_in"), ("video", "video_in"), ("audio", "audio_in")] {
            if input.iter().any(|value| value == modality)
                && (modality == "image" || protocol == Protocol::Gemini || id.starts_with("kimi-k3"))
            {
                capabilities.push(capability);
            }
        }
    }
    if p.reasoning == Some(true) {
        capabilities.push("thinking");
        if p.always_thinking == Some(true) {
            capabilities.push("always_thinking");
        }
    }
    if p.tool_call == Some(true) {
        capabilities.push("tool_use");
    }
    if !capabilities.is_empty() || p.reasoning.is_some() || p.tool_call.is_some() || p.input_modalities.is_some() {
        row["capabilities"] = json!(capabilities);
    }
    let levels: Vec<_> = p.efforts(protocol).iter().filter(|level| level.as_str() != "none").collect();
    if !levels.is_empty() {
        row["support_efforts"] = json!(levels);
        write_optional(&mut row, "default_effort",
            p.default_reasoning_effort.as_ref().filter(|level| levels.contains(level)));
    }
    if p.can_disable_thinking == Some(true) && p.efforts(protocol).iter().any(|level| level == "none") {
        row["off_effort"] = json!("none");
    }
    if protocol == Protocol::Messages {
        write_optional(&mut row, "max_output_size", p.output_limit());
        write_optional(&mut row, "adaptive_thinking", p.adaptive_thinking);
    }
    row
}

pub(super) fn buddy_model_fields(row: &mut Value, id: &str) {
    let Some(p) = lookup(id) else { return };
    row["maxInputTokens"] = json!(p.context_window);
    write_optional(row, "maxOutputTokens", p.output_limit());
    write_optional(row, "supportsImages", p.image_input());
    write_optional(row, "supportsReasoning", p.reasoning);
    write_optional(row, "supportsToolCall", p.tool_call);
}

pub(super) fn workbuddy_reasoning(row: &mut Value, key: &CloudRelayKey, id: &str) {
    // WorkBuddy writes raw Chat reasoning_effort values for these Moonshot models.
    if key.platform.as_deref() != Some("kimi") || !id.starts_with("kimi-k3") {
        return;
    }
    let Some(p) = lookup(id) else { return };
    let levels = p.efforts(Protocol::Chat);
    let Some(default) = p.default_reasoning_effort.as_ref().filter(|value| levels.contains(value)) else { return };
    if let Some(map) = reasoning_map(p, Protocol::Chat, true) {
        row["thinkingLevelMap"] = map;
        row["reasoning"] = json!({
            "supportedEfforts": levels, "defaultEffort": default,
            "canDisableThinking": p.can_disable_thinking == Some(true)
        });
    }
}

pub(super) fn copilot_model(id: &str, label: &str) -> Value {
    let p = lookup(id);
    json!({
        "id": id, "name": label,
        "maxContextWindowTokens": p.map_or(DEFAULT_CONTEXT, |p| p.context_window),
        "maxOutputTokens": p.and_then(ModelParameters::output_limit).unwrap_or(DEFAULT_OUTPUT)
    })
}
```

**Step 4 在现有导入分支使用这些字段**

在 `providers.rs::project` 调整以下位置。模型数组沿用原顺序，按 ID 键控的模型对象继续采用原键。

| 分支                        | 改动                                                                                                                                                                                                                                                                      |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Codex                       | 将 `catalog` 的迭代改为 `models.iter().map(\|m\| model_projection::codex_model(key.platform.as_deref(), protocol, &m.id, &m.label)).collect()`                                                                                                                            |
| OpenCode、DSH、MCode、ZCode | 将共享 `model_map` 改为闭包 `let model_map = \|\| models.iter().map(\|m\| (m.id.clone(), model_projection::keyed_model(app, protocol, &m.id, &m.label))).collect::<Map<_, _>>();`，四个客户端的结构中以 `model_map()` 取值                                                |
| OpenClaw、Pi、OMP           | 移除原共享 `model_list`，在本分支内使用 `models.iter().map(\|m\| model_projection::list_model(app, protocol, &m.id, &m.label)).collect::<Vec<_>>()`                                                                                                                       |
| Hermes                      | 本分支的 `models` 改为 `models.iter().map(\|m\| model_projection::hermes_model(&m.id, &m.label)).collect::<Vec<_>>()`                                                                                                                                                     |
| Kimi                        | 保留 `format!("{id}-{}", &digest(m.id.as_bytes())[..12])`，对应值改为 `model_projection::kimi_model(protocol, &m.id, &m.label)`                                                                                                                                           |
| Copilot                     | `models` 改为 `models.iter().map(\|m\| model_projection::copilot_model(&m.id, &m.label)).collect::<Vec<_>>()`                                                                                                                                                             |
| Grok Build                  | 先取 `let window = super::model_parameters::lookup(&primary.id).map_or(model_projection::DEFAULT_CONTEXT, \|p\| p.context_window);`，以 `toml_edit::value(window as i64)` 写现有 `context_window` 字段                                                                    |
| WorkBuddy                   | 用 `let mut model = json!({"id": primary.id, "name": primary.label});` 构造现有的单模型项，依次调用 `model_projection::buddy_model_fields(&mut model, &primary.id)` 和 `model_projection::workbuddy_reasoning(&mut model, key, &primary.id)`，以 `"models": [model]` 写回 |
| CodeBuddy                   | 将当前分支的扁平 JSON 绑定到 `let mut row`，调用 `model_projection::buddy_model_fields(&mut row, &primary.id)` 后返回 `row`                                                                                                                                               |

Claude Code 可使用全局 `CLAUDE_CODE_MAX_CONTEXT_TOKENS`。在 Claude／Claude Desktop 分支构造当前 `env` 后，令该分支返回下列 `settings`。目录模型都命中时，用这些模型可以共用的最小窗口。仍由 `mode/controller.rs::with_stack_models` 算跨供应商 Stack 的最小值。

```rust
let mut settings = json!({"env": {
    "ANTHROPIC_BASE_URL": endpoint, "ANTHROPIC_MODEL": primary.id,
    "ANTHROPIC_DEFAULT_OPUS_MODEL": primary.id,
    "ANTHROPIC_DEFAULT_SONNET_MODEL": primary.id,
    "ANTHROPIC_DEFAULT_HAIKU_MODEL": primary.id
}});
if *app == AppType::Claude {
    let windows = models.iter()
        .map(|model| super::model_parameters::lookup(&model.id).map(|p| p.context_window))
        .collect::<Option<Vec<_>>>();
    if let Some(window) = windows.and_then(|windows| windows.into_iter().min()) {
        settings["env"]["CLAUDE_CODE_MAX_CONTEXT_TOKENS"] = json!(window.to_string());
    }
}
settings
```

Claude Desktop 的 `supports1m` 会启用 1M。Claude Code 的全局输出和工具配置还会覆盖 Stack 中别家的模型。这些客户端保留已有效的策略。Gemini CLI 和 Antigravity 当前供应商格式保存模型选择，按现有字段提供列表。

**Step 5 验证并提交客户端投影**

运行 Step 2。预期 1 项通过。补充校验器与配置生成测试，覆盖已支持的字段、条件和原生格式。

| 用例                                            | 预期                                                                                                        |
| ----------------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| `gemini-4-hydrogen`，OpenCode Gemini            | 输入为 text、image、video、audio、pdf。原生思考档包括 xhigh                                                 |
| `deepseek-v4-pro`，普通 CloudRelay 分组         | 文本输入。只有 Flash 路由被实际证实时才附加图片能力                                                         |
| `grok-4.5` 和 `grok-4.7-build-fast`             | 272,000 上下文，独立 Build ID 保留。产品内工具与非独立请求模式沿用原生行为                                  |
| `kimi-k3.1-pro`，WorkBuddy 的 Kimi Chat         | 一个原生模型槽，500,000 和 131,072。low、high、max，可用默认 max                                            |
| `kimi-k3.1-pro`，Kimi Messages 与 Chat          | 两种协议有相同窗口。现有 Messages schema 读取 `max_output_size`                                             |
| `claude-sonnet-4-5` 与 `claude-sonnet-4-6` 同卡 | Claude Code 全局 272,000。Claude Desktop 继续通过已支持的映射字段发布                                       |
| ZCode                                           | `limit.context` 和 `limit.output` 通过 `sync_model_limit_rules` 下发，其他能力仍由 ZCode 的模型发现规则识别 |

```bash
git add src-tauri/src/services/cloudrelay/model_projection.rs src-tauri/src/services/cloudrelay/providers.rs
git add -p src-tauri/src/services/cloudrelay/provider_tests.rs
git commit -m "feat(cloudrelay): project imported model parameters to clients"
```

## Task 3 让协议变更和本地覆盖继续生效

**Files**

- Modify `src-tauri/src/services/cloudrelay/provider_edit_save.rs::apply_projection`
- Modify `src-tauri/src/services/cloudrelay/model_projection.rs`
- Modify `src-tauri/src/codex_config.rs::codex_catalog_from_specs_for_row` 的官方模型镜像分支
- Test `src-tauri/src/services/cloudrelay/provider_tests.rs`、`src-tauri/src/codex_config/tests.rs`

**Step 1 写当前覆盖和已生成目录的回归测试**

在 `provider_tests.rs` 添加以下测试。

```rust
#[test]
fn cloudrelay_table_defaults_follow_edited_transport_and_keep_user_limits() {
    let app = AppType::OpenCode;
    let base = "https://relay.example";
    let scope = crate::provider::CloudRelayEditScope::Direct;
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id": "1", "name": "Fixture", "platform": "openai",
        "maskedKey": "••••", "status": "active"
    })).unwrap();
    let models = compatibility::parse_models(&json!({"data":[{"id":"gpt-5.4"}]}));
    let source = project(&app, "fixture", &key, base, Protocol::Responses, &models);
    let mut edited = source.clone();
    edited.settings_config["npm"] = json!("@ai-sdk/openai-compatible");
    edited.settings_config["models"]["gpt-5.4"]["limit"]["context"] = json!(200_000);
    let edits = edits::diff_provider(&app, &source, &edited, scope).unwrap();
    edited.meta.as_mut().unwrap().cloudrelay.as_mut().unwrap().local_edits = Some(edits);
    let effective = save::apply_projection(&app, source, &edited, scope, Some(base)).unwrap();

    assert_eq!(managed_meta(&effective).unwrap().protocol, Some(Protocol::Chat));
    let model = &effective.settings_config["models"]["gpt-5.4"];
    assert_eq!(model["limit"], json!({"context":200_000, "output":128_000}));
    assert!(model.get("reasoning_options").is_none());
    assert_eq!(model["tool_call"], true);
}

#[test]
fn cloudrelay_table_defaults_follow_codebuddy_model_id_edits() {
    let app = AppType::Codebuddy;
    let base = "https://relay.example";
    let scope = crate::provider::CloudRelayEditScope::Direct;
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id": "1", "name": "Fixture", "platform": "openai",
        "maskedKey": "••••", "status": "active"
    })).unwrap();
    let models = compatibility::parse_models(&json!({"data": [{"id":"gpt-5.4"}]}));
    let source = project(&app, "fixture", &key, base, Protocol::Chat, &models);
    let mut edited = source.clone();
    edited.meta.as_mut().unwrap().cloudrelay.as_mut().unwrap().native_model =
        Some("unlisted-model".into());
    edited.settings_config["maxInputTokens"] = json!(180_000);
    let edits = edits::diff_provider(&app, &source, &edited, scope).unwrap();
    edited.meta.as_mut().unwrap().cloudrelay.as_mut().unwrap().local_edits = Some(edits);
    let effective = save::apply_projection(&app, source, &edited, scope, Some(base)).unwrap();
    assert_eq!(managed_meta(&effective).unwrap().native_model.as_deref(), Some("unlisted-model"));
    assert_eq!(effective.settings_config["maxInputTokens"], 180_000);
    assert!(effective.settings_config.get("maxOutputTokens").is_none());
}
```

在 `codex_config/tests.rs` 放在 `official_gpt_rows_honor_explicit_context_windows` 旁边。

```rust
#[test]
fn official_gpt_rows_honor_explicit_input_modalities() {
    with_official_models(official_gpt_rows(), || {
        let models = catalog_for(
            json!([{ "model": "gpt-6-sol", "inputModalities": ["text"] }]),
            "",
            CodexCatalogToolProfile::NativeResponses,
        );
        assert_eq!(models[0]["input_modalities"], json!(["text"]));
        assert_eq!(models[0]["model_messages"]["instructions_template"], "GPT-6 Sol prompt");
    });
}
```

**Step 2 确认失败**

```bash
cargo nextest run --locked --profile ci -E 'test(cloudrelay_table_defaults_follow_) | test(official_gpt_rows_honor_explicit_input_modalities)'
```

预期 OpenCode 仍有 Responses 档位，CodeBuddy 的表外模型仍有旧 ID 的输出上限，Codex 官方镜像仍有默认图片模态。

**Step 3 在字段覆盖之前根据有效协议刷新表格默认**

在 `model_projection.rs` 增加以下函数。通过对比旧协议和新协议的生成值，只调整原投影中的默认字段。模型 ID、OpenCode SDK 和各客户端的连接字段仍由现有合并逻辑处理。

```rust
fn replace_generated(row: &mut Value, before: &Value, after: &Value) -> bool {
    let Some(row) = row.as_object_mut() else { return false };
    let before = before.as_object().expect("model row is an object");
    let after = after.as_object().expect("model row is an object");
    let mut changed = false;
    for name in before.keys().chain(after.keys()) {
        if before.get(name) == after.get(name) || row.get(name) != before.get(name) {
            continue;
        }
        match after.get(name) {
            Some(value) => { row.insert(name.clone(), value.clone()); }
            None => { row.remove(name); }
        }
        changed = true;
    }
    changed
}

pub(super) fn refresh_protocol_defaults(
    app: &AppType,
    settings: &mut Value,
    platform: Option<&str>,
    from: Protocol,
    to: Protocol,
) -> bool {
    let mut changed = false;
    match app {
        AppType::OpenCode | AppType::Dsh | AppType::Mcode | AppType::ZCode => {
            if let Some(models) = settings.get_mut("models").and_then(Value::as_object_mut) {
                for (id, row) in models {
                    changed |= replace_generated(
                        row, &keyed_model(app, from, id, ""), &keyed_model(app, to, id, ""),
                    );
                }
            }
        }
        AppType::Kimi => {
            if let Some(models) = settings.get_mut("models").and_then(Value::as_object_mut) {
                for row in models.values_mut() {
                    if let Some(id) = row.get("model").and_then(Value::as_str) {
                        let before = kimi_model(from, id, "");
                        let after = kimi_model(to, id, "");
                        changed |= replace_generated(row, &before, &after);
                    }
                }
            }
        }
        AppType::Pi | AppType::Codex => {
            let (path, id_field) = if *app == AppType::Codex {
                ("/modelCatalog/models", "model")
            } else {
                ("/models", "id")
            };
            if let Some(models) = settings.pointer_mut(path).and_then(Value::as_array_mut) {
                for row in models {
                    let Some(id) = row.get(id_field).and_then(Value::as_str) else { continue };
                    let generate = |protocol| {
                        if *app == AppType::Codex {
                            codex_model(platform, protocol, id, "")
                        } else {
                            list_model(app, protocol, id, "")
                        }
                    };
                    let before = generate(from);
                    let after = generate(to);
                    changed |= replace_generated(row, &before, &after);
                }
            }
        }
        _ => {}
    }
    changed
}

pub(super) fn refresh_codebuddy_defaults(settings: &mut Value, previous: &str, next: &str) -> bool {
    let mut before = json!({});
    let mut after = json!({});
    buddy_model_fields(&mut before, previous);
    buddy_model_fields(&mut after, next);
    replace_generated(settings, &before, &after)
}
```

在 `provider_edit_save.rs::apply_projection` 中，保留 `include_claude_role_models` 调用，将它之后直到读取有效 `protocol` 的三行替换为以下代码。后续既有的 URL 及 TOML 连接处理沿用同一个有效 `protocol`。

```rust
let mut provider = edits::apply_provider(app, source.clone(), saved, scope)?;
derive_model(app, &mut provider)?;
let protocol = managed_meta(&provider).and_then(|meta| meta.protocol);
let platform = managed_meta(&source).and_then(|meta| meta.platform.clone());
let mut defaults_changed = false;
if let Some((from, to)) = original.zip(protocol).filter(|(from, to)| from != to) {
    defaults_changed = model_projection::refresh_protocol_defaults(
        app, &mut source.settings_config, platform.as_deref(), from, to,
    );
}
if *app == AppType::Codebuddy {
    let previous = managed_meta(&source).and_then(|meta| meta.native_model.clone());
    let next = managed_meta(&provider).and_then(|meta| meta.native_model.as_deref());
    if let Some((previous, next)) = previous.as_deref().zip(next).filter(|(a, b)| a != b) {
        defaults_changed |= model_projection::refresh_codebuddy_defaults(
            &mut source.settings_config, previous, next,
        );
    }
}
if defaults_changed {
    provider = edits::apply_provider(app, source, saved, scope)?;
    derive_model(app, &mut provider)?;
}
```

CodeBuddy 的原生模型字段位于顶层，`nativeModelId` 是现有的虚拟编辑路径。修改到其他模型时先换其默认，再重放用户覆盖。加一组测试验证表外 ID 从原生默认起步，用户显式写入的新上限留在原生模型上。

保留 Claude Code 的全局窗口语义。如果角色映射或 Stack 模型由用户调整，窗口通过已有的整卡字段编辑覆盖。原生只有 1M 标记的条目继续按当前处理。

**Step 4 让 Codex 官方镜像使用显式模态**

在 `codex_catalog_from_specs_for_row` 函数中，找到 `find_codex_official_model` 命中的分支。在其 `if let Some(obj) = entry.as_object_mut()` 内，紧随 `apply_codex_reasoning_level_override` 加入此块。

```rust
if let Some(modalities) = spec.input_modalities.as_deref() {
    obj.insert("input_modalities".to_string(), json!(modalities));
}
```

该分支遵守和厂商专用目录相同的逐模型显式字段约定。无显式模态的目录继续继承官方条目。Codex 原生 Responses 的 Fast 通过 `apply_codex_per_model_tiers` 声明可用档位，全局档由用户选择。已有的全局 Fast 选择可能在重新应用后生效。Lite 为明确否时写 `false`，未确认时由原生缺省决定。

**Step 5 验证并提交覆盖逻辑**

```bash
cargo nextest run --locked --profile ci -E 'test(services::cloudrelay::) | test(official_gpt_rows_honor_explicit_input_modalities)'
```

预期新回归与现有逐字段编辑、协议、目录缩减测试通过。确认代码没有把普通 tools 字段变成 Codex 并行工具或 hosted search，保留 DeepSeek 工具的现有兼容性测试。

```bash
git add src-tauri/src/services/cloudrelay/{model_projection,provider_edit_save}.rs src-tauri/src/codex_config.rs src-tauri/src/codex_config/tests.rs
git add -p src-tauri/src/services/cloudrelay/provider_tests.rs
git commit -m "fix(cloudrelay): preserve model defaults across transport changes"
```

## Task 4 通过真实同步和重新应用验收

**Files**

- Test `src-tauri/src/services/cloudrelay/provider_tests.rs`
- 复用 `check_cloudrelay_activation_and_edits` 的本地 HTTP、`TestHome`、内存 SQLite、凭据 Vault 及原生配置读取器

**Step 1 扩展现有同步回归**

在 `check_cloudrelay_activation_and_edits` 建立 Router 前定义以下测试状态和处理器。只将 Router 的 `/v1/models` 路径改为 `get(models_for_v1)`。

```rust
let alternate_models = Arc::new(Mutex::new(None::<Value>));
let models_for_v1 = {
    let alternate = Arc::clone(&alternate_models);
    move |headers: HeaderMap| {
        let alternate = alternate.lock_recover().clone();
        async move {
            let is_second_key = headers.get("authorization")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.strip_prefix("Bearer ")) == Some(OPENAI_B);
            if let Some(value) = alternate.filter(|_| is_second_key) {
                return Ok(Json(value));
            }
            models(headers).await
        }
    }
};
```

在该函数尾部的注销场景之前调用
`check_table_sync_and_reapply(&state, &origin, &alternate_models).await;`。新增如下辅助测试。使用第二个 Key，模拟模型目录缓存到期，和手动同步命令一样依次调用账号同步和供应商发布。

```rust
async fn check_table_sync_and_reapply(
    state: &AppState,
    origin: &str,
    alternate_models: &Mutex<Option<Value>>,
) {
    let id = card_id(origin, "1", "2");
    let app = AppType::Pi;
    ProviderService::switch(state, app.clone(), &id).unwrap();
    let before = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    let native_before = additive_native_provider(&app, &id, &before);
    let placements_before = std::fs::read(placements_path()).unwrap();
    let cache = &state.cloudrelay.model_cache.entries;
    *alternate_models.lock_recover() = Some(json!({
        "data":[
            {"id":"gpt-5.4", "supported_endpoint_types":["openai-responses"]},
            {"id":"gpt-fixture", "supported_endpoint_types":["openai-responses"]}
        ]
    }));
    cache.lock_recover().remove(&id);

    state.cloudrelay.sync_keys().await.unwrap();
    reconcile(state).await.unwrap();
    let synced = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert_eq!(synced.settings_config["models"][0]["contextWindow"], 500_000);
    assert_eq!(synced.settings_config["models"][0]["maxTokens"], 128_000);
    assert_eq!(synced.settings_config["models"][1]["id"], "gpt-fixture");
    assert_eq!(synced.settings_config["models"][1]["contextWindow"], 65_536);
    assert_eq!(additive_native_provider(&app, &id, &synced), native_before);
    assert_eq!(std::fs::read(placements_path()).unwrap(), placements_before);

    ProviderService::switch(state, app.clone(), &id).unwrap();
    let native = additive_native_provider(&app, &id, &synced);
    assert_eq!(native["models"][0]["contextWindow"], 500_000);
    assert_eq!(native["models"][0]["maxTokens"], 128_000);
    let mut edited = synced.clone();
    edited.settings_config["models"][0]["contextWindow"] = json!(300_000);
    save_additive_edit(state, &app, &synced, edited, None);
    reconcile(state).await.unwrap();
    let after_edit = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert_eq!(after_edit.settings_config["models"][0]["contextWindow"], 300_000);
    assert_eq!(after_edit.settings_config["models"][0]["maxTokens"], 128_000);
    let codex = state.db.get_provider_by_id(&id, &AppType::Codex).unwrap().unwrap();
    assert_eq!(codex.settings_config["modelCatalog"]["models"][0]["contextWindow"], 500_000);

    save_additive_edit(state, &app, &after_edit, synced, None);
    ProviderService::remove_from_live_config(state, app, &id).unwrap();
    *alternate_models.lock_recover() = None;
    cache.lock_recover().remove(&id);
    reconcile(state).await.unwrap();
}
```

**Step 2 验证回归能捕获旧行为**

执行 Task 2 Step 1 时一并写入本任务的 Step 1，并在改动投影前运行下列单项命令。预期旧投影在第一个窗口断言返回 65,536。在 Task 2 和 Task 3 用 `git add -p` 只暂存各自的单元测试，将本任务的测试留到本任务提交。

```bash
cargo nextest run --locked --profile ci -E 'test(cloudrelay_activation_switches_native_clients_without_persisting_keys)'
```

**Step 3 完成验收**

应用 Task 1 至 Task 3 后运行 Step 2。预期 1 项通过。检查以下边界。

- 首次导入和正常同步均生成配置。已启用原生客户端配置在再次应用后读取到新的 500,000 和 128,000。
- 重新登录、目录为空、Provider 解绑及凭据或协议变化，仍按既有发布和已应用连接保留规则处理。复跑现有目录回退与协议测试。
- 模型 ID、非表格项、手填模型、每个客户端的本地覆盖、手动供应商和账号 Key 隔离由现有回归覆盖。
- Copilot 的 Kimi K3 fixture 通过原生校验，输入可由 500,000 − 131,072 推导为 368,928。保留 Copilot 当前推导逻辑。
- OpenCode 原生写入现有的 `opencode.jsonc` 或 `opencode.json`，逐模型字段经表单无改动保存后继续存在。CloudRelay 使用 V1 的 `provider.<id>.models`。本机 OpenCode 1.19.6 的 V1 解析器支持 `tool_call`、`attachment`、`reasoning_options` 和完整 `limit`。

在 `src-tauri` 执行。

```bash
cargo fmt --all -- --check
cargo nextest run --locked --profile ci -E 'test(services::cloudrelay::) | test(codex_config::) | test(copilot_config::)'
```

在工作区根目录执行。

```bash
pnpm install --offline --frozen-lockfile
pnpm test:unit --maxWorkers=2 --minWorkers=1 tests/components/ProviderForm.codexCatalog.test.ts tests/components/ClaudeDesktopProviderForm.test.tsx tests/components/OpenCodeFormFields.test.tsx tests/components/modelMetadataFill.test.ts
git diff --check
```

预期格式检查退出 0，Rust 目标测试通过，前端基线 4 个文件、113 项通过。准备集成时在同一提交追加运行完整的 Rust 和前端测试套件，记录实际通过、失败和跳过数。

**Step 4 提交集成验收**

```bash
git add src-tauri/src/services/cloudrelay/provider_tests.rs
git commit -m "test(cloudrelay): verify model parameter sync and reapply"
```

## 实施中的兼容处理

- 保存时以编辑生效后的协议为基准比较模型参数，避免用户显式设置的值恰好等于旧协议默认而被当作重置。CodeBuddy 手填模型从手填配置恢复，站点目录为空或不可用时同样保留显式参数。
- Copilot 手动缩小窗口时，只适配自动生成的输出上限。8,192 能给输入留空间时沿用此默认，否则让原生客户端决定输出上限。用户显式填写的输出继续保存，改回大窗口也会保留。
- 正常同步以站点目录为准。离线从历史配置恢复模型时，表内 ID 可以用于补齐恢复行的空缺字段，已有用户覆盖继续优先。
- 托管 OpenCode 表单回归核对了 `limit`、`modalities`、`tool_call` 和 `reasoning_options` 在保存后仍存在。

## 验收记录

- 源表 SHA-256、57 个 ID 的窗口与常规最大输出、11 个空输出和三个 131,072 覆盖均已逐行核对。
- Rust 全量 nextest 在 Linux 通过 5,520 项、跳过 14 项。同步回归使用本地 HTTP 桩，覆盖卡片更新、原生文件重新应用及逐 Key、逐客户端的覆盖隔离。
- 前端 Vitest 通过 369 个文件、4,921 项。TypeScript 类型检查、Rust 格式检查和差异检查通过。

## 附录 2026-12-02 内置数据

三张原表按 ID 合并。容量列和原表常规最大输出逐项对应。`configuredOutputTokens` 记录三个经过确认的 Kimi 输出配置。`effortProtocols` 是有对应请求参数口径的协议，原生适配器仍需能表达该档位。

表内条件影响了以下配置。

- DeepSeek Pro、Pro 0813 和旧 Flash 的图片能力依赖实际上游，使用三者已确认的文本能力。0731 的思考和工具描述限原表所列阿里云路径。
- Haiku 5.5 和 Spark 的未确认能力留空。旧 Sonnet 4.5 的历史工具、Grok Build 的产品内工具和 Kimi K2.7 的渠道不确定字段也留空。Kimi K2.6 视频保留在源表说明中。
- `gpt-6-astra` 的建议默认档留给原生模板。Claude 部分档能关、仅能限制工具间思考及传统 `budget_tokens` 各沿用真实接口语义。
- Gemini 音频、视频、PDF 经原生适配器枚举筛选。Office、OpenDocument 和 GLM 文件能力保留在数据中，只有支持同一原生值的适配器才可使用。
- 工具检索、动态工具加载、独立高速型号及 Ultrafast 条件以现有客户端和 CloudRelay 实际接口为准。导入保持独立模型 ID。CloudRelay 模型列表当前没有返回实际上游渠道或原生动态工具协议。OpenAI 分组的原生 Responses 映射已确认的 Fast。Lite 没有确认为支持的条目。

将此代码块保存为 `src-tauri/src/services/cloudrelay/model_parameters_2026_12_02.json`。

```json
{
  "claude-fable-5": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "high", "canDisableThinking": false, "adaptiveThinking": true, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["messages"], "fast": false, "lite": false},
  "claude-fable-5-1": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "high", "canDisableThinking": false, "adaptiveThinking": true, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["messages"], "fast": false, "lite": false},
  "claude-fable-5-2": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "high", "canDisableThinking": false, "adaptiveThinking": true, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["messages"], "fast": true, "lite": false},
  "claude-opus-4-6": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "max"], "canDisableThinking": true, "adaptiveThinking": true, "toolCall": true, "effortProtocols": ["messages"], "fast": false, "lite": false},
  "claude-opus-4-7": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "canDisableThinking": true, "adaptiveThinking": true, "toolCall": true, "effortProtocols": ["messages"], "fast": false, "lite": false},
  "claude-opus-4-8": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "canDisableThinking": true, "adaptiveThinking": true, "toolCall": true, "effortProtocols": ["messages"], "fast": false, "lite": false},
  "claude-opus-5": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "high", "adaptiveThinking": true, "toolCall": true, "effortProtocols": ["messages"], "lite": false},
  "claude-opus-5-5": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "medium", "canDisableThinking": false, "adaptiveThinking": true, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["messages"], "fast": true, "lite": false},
  "claude-sonnet-4-5": {"contextWindow": 272000, "maxOutputTokens": 64000, "inputModalities": ["text", "image"], "reasoning": true, "canDisableThinking": true, "fast": false, "lite": false},
  "claude-sonnet-4-6": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "max"], "canDisableThinking": true, "adaptiveThinking": true, "toolCall": true, "effortProtocols": ["messages"], "fast": false, "lite": false},
  "claude-sonnet-5": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "high", "canDisableThinking": true, "adaptiveThinking": true, "toolCall": true, "effortProtocols": ["messages"], "fast": false, "lite": false},
  "claude-sonnet-5-5": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "high", "adaptiveThinking": true, "toolCall": true, "effortProtocols": ["messages"], "fast": false, "lite": false},
  "claude-haiku-4-5-20251001": {"contextWindow": 272000, "maxOutputTokens": 64000, "inputModalities": ["text", "image"], "reasoning": true, "canDisableThinking": true, "toolCall": true, "fast": false, "lite": false},
  "claude-haiku-5-5": {"contextWindow": 500000},
  "deepseek-flash": {"contextWindow": 500000, "maxOutputTokens": 393216, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["none", "low", "high", "max"], "defaultReasoningEffort": "high", "canDisableThinking": true, "toolCall": true, "effortProtocols": ["responses"], "fast": false, "lite": false},
  "deepseek-v4-flash": {"contextWindow": 500000, "maxOutputTokens": 393216, "inputModalities": ["text"], "reasoning": true, "reasoningEfforts": ["none", "low", "high", "max"], "defaultReasoningEffort": "high", "toolCall": true, "fast": false, "lite": false},
  "deepseek-v4-flash-0731": {"contextWindow": 500000, "inputModalities": ["text"], "reasoningEfforts": ["low", "high", "max"], "fast": false, "lite": false},
  "deepseek-v4-pro": {"contextWindow": 500000, "maxOutputTokens": 393216, "inputModalities": ["text"], "reasoning": true, "reasoningEfforts": ["none", "low", "high", "max"], "defaultReasoningEffort": "high", "canDisableThinking": true, "toolCall": true, "fast": false, "lite": false},
  "deepseek-v4-pro-0813": {"contextWindow": 500000, "maxOutputTokens": 393216, "inputModalities": ["text"], "reasoning": true, "reasoningEfforts": ["none", "low", "high", "max"], "defaultReasoningEffort": "high", "toolCall": true, "fast": false, "lite": false},
  "deepseek-v4.1-flash": {"contextWindow": 500000, "maxOutputTokens": 393216, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["none", "low", "high", "max"], "defaultReasoningEffort": "high", "canDisableThinking": true, "toolCall": true, "fast": false, "lite": false},
  "deepseek-v4.1-flash-1017": {"contextWindow": 500000, "maxOutputTokens": 393216, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["none", "low", "high", "max"], "defaultReasoningEffort": "high", "toolCall": true, "fast": false, "lite": false},
  "gemini-3.1-pro-preview": {"contextWindow": 500000, "maxOutputTokens": 65536, "inputModalities": ["text", "image", "video", "audio", "pdf"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high"], "defaultReasoningEffort": "high", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["gemini"], "fast": false, "lite": false},
  "gemini-3.5-flash": {"contextWindow": 500000, "maxOutputTokens": 65536, "inputModalities": ["text", "image", "video", "audio", "pdf"], "reasoning": true, "reasoningEfforts": ["minimal", "low", "medium", "high"], "defaultReasoningEffort": "medium", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["gemini"], "fast": false, "lite": false},
  "gemini-3.7-flash": {"contextWindow": 500000, "maxOutputTokens": 65536, "inputModalities": ["text", "image", "video", "audio", "pdf"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high"], "defaultReasoningEffort": "medium", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["gemini"], "fast": false, "lite": false},
  "gemini-3.8-flash": {"contextWindow": 500000, "maxOutputTokens": 65536, "inputModalities": ["text", "image", "video", "audio", "pdf"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high"], "defaultReasoningEffort": "medium", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["gemini"], "fast": false, "lite": false},
  "gemini-4-argon": {"contextWindow": 500000, "maxOutputTokens": 65536, "inputModalities": ["text", "image", "video", "audio", "pdf"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high"], "defaultReasoningEffort": "medium", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["gemini"], "fast": false, "lite": false},
  "gemini-4-carbon": {"contextWindow": 500000, "maxOutputTokens": 65536, "inputModalities": ["text", "image", "video", "audio", "pdf"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high"], "defaultReasoningEffort": "medium", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["gemini"], "fast": false, "lite": false},
  "gemini-4-hydrogen": {"contextWindow": 500000, "maxOutputTokens": 65536, "inputModalities": ["text", "image", "video", "audio", "pdf", "office", "opendocument"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh"], "defaultReasoningEffort": "high", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["gemini"], "fast": false, "lite": false},
  "gemini-4-neon": {"contextWindow": 500000, "maxOutputTokens": 65536, "inputModalities": ["text", "image", "video", "audio", "pdf"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh"], "defaultReasoningEffort": "high", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["gemini"], "fast": false, "lite": false},
  "grok-4.5": {"contextWindow": 272000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high"], "defaultReasoningEffort": "high", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["responses", "chat"], "fast": false, "lite": false},
  "grok-4.6": {"contextWindow": 272000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh"], "defaultReasoningEffort": "high", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["responses", "chat"], "fast": false, "lite": false},
  "grok-4.7": {"contextWindow": 272000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh"], "defaultReasoningEffort": "high", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["responses", "chat"], "fast": false, "lite": false},
  "grok-4.7-build-fast": {"contextWindow": 272000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh"], "defaultReasoningEffort": "high", "canDisableThinking": false, "fast": false, "lite": false},
  "kimi-k2.6": {"contextWindow": 272000, "inputModalities": ["text", "image"], "reasoning": true, "canDisableThinking": true, "toolCall": true, "fast": false, "lite": false},
  "kimi-k2.7-code": {"contextWindow": 272000, "inputModalities": ["text"], "reasoning": true, "fast": false, "lite": false},
  "kimi-k2.7-code-highspeed": {"contextWindow": 272000, "inputModalities": ["text"], "reasoning": true, "fast": false, "lite": false},
  "kimi-k3": {"contextWindow": 500000, "maxOutputTokens": 1048576, "configuredOutputTokens": 131072, "inputModalities": ["text", "image", "video"], "reasoning": true, "reasoningEfforts": ["low", "high", "max"], "defaultReasoningEffort": "max", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["chat"], "fast": false, "lite": false},
  "kimi-k3.1-pro": {"contextWindow": 500000, "maxOutputTokens": 1048576, "configuredOutputTokens": 131072, "inputModalities": ["text", "image", "video"], "reasoning": true, "reasoningEfforts": ["low", "high", "max"], "defaultReasoningEffort": "max", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["chat"], "fast": false, "lite": false},
  "kimi-k3.1-pro-highspeed": {"contextWindow": 500000, "maxOutputTokens": 1048576, "configuredOutputTokens": 131072, "inputModalities": ["text", "image", "video"], "reasoning": true, "reasoningEfforts": ["low", "high", "max"], "defaultReasoningEffort": "max", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["chat"], "fast": false, "lite": false},
  "gpt-5.3-codex-spark": {"contextWindow": 272000, "inputModalities": ["text"]},
  "gpt-5.4": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["none", "low", "medium", "high", "xhigh"], "defaultReasoningEffort": "none", "canDisableThinking": true, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "gpt-5.4-mini": {"contextWindow": 272000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["none", "low", "medium", "high", "xhigh"], "defaultReasoningEffort": "none", "canDisableThinking": true, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "gpt-5.5": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["none", "low", "medium", "high", "xhigh"], "defaultReasoningEffort": "medium", "canDisableThinking": true, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "gpt-5.6-luna": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["none", "low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "medium", "canDisableThinking": true, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "gpt-5.6-sol": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["none", "low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "medium", "canDisableThinking": true, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "gpt-5.6-terra": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["none", "low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "medium", "canDisableThinking": true, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "gpt-6-astra": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "canDisableThinking": false, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "gpt-6-luna": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["none", "low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "medium", "canDisableThinking": true, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "gpt-6-sol": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["none", "low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "medium", "canDisableThinking": true, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "gpt-6.1-sol": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "medium", "canDisableThinking": false, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "gpt-6.1-terra": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["none", "low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "medium", "canDisableThinking": true, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "gpt-6.2-astra": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "medium", "canDisableThinking": false, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "gpt-6.2-sol": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image"], "reasoning": true, "reasoningEfforts": ["low", "medium", "high", "xhigh", "max"], "defaultReasoningEffort": "medium", "canDisableThinking": false, "toolCall": true, "effortProtocols": ["responses"], "fast": true, "lite": false},
  "glm-5.3": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text"], "reasoning": true, "reasoningEfforts": ["low", "high", "max"], "defaultReasoningEffort": "max", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["chat"], "fast": false, "lite": false},
  "glm-5.3-flash": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image", "video", "file"], "reasoning": true, "reasoningEfforts": ["low", "high", "max"], "defaultReasoningEffort": "max", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["chat"], "fast": false, "lite": false},
  "glm-5.3-flashx": {"contextWindow": 500000, "maxOutputTokens": 128000, "inputModalities": ["text", "image", "video", "file"], "reasoning": true, "reasoningEfforts": ["low", "high", "max"], "defaultReasoningEffort": "max", "canDisableThinking": false, "alwaysThinking": true, "toolCall": true, "effortProtocols": ["chat"], "fast": false, "lite": false},
  "glm-5.3-prime": {"contextWindow": 500000, "inputModalities": ["text"], "reasoning": true, "reasoningEfforts": ["low", "high", "max"], "fast": false}
}
```
