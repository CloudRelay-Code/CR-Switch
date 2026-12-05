//! Maps bundled CloudRelay model parameters into each client's native config.

use serde_json::{json, Map, Value};

use crate::app_config::AppType;
use crate::codex_config::codex_canonical_efforts;
use crate::proxy::thinking_optimizer;
use crate::services::cloudrelay::model_parameters::{lookup, ModelParameters};

use super::{CloudRelayKey, Protocol};

pub(super) const DEFAULT_CONTEXT: u64 = 65_536;
const DEFAULT_OUTPUT: u64 = 8_192;
const EFFORT_LEVELS: &[&str] = &["minimal", "low", "medium", "high", "xhigh", "max"];
const TEXT_IMAGE: &[&str] = &["text", "image"];
const OPENCODE_GEMINI_INPUT: &[&str] = &["text", "image", "audio", "video", "pdf"];

fn input(p: &ModelParameters, accepted: &[&str]) -> Option<Vec<String>> {
    let items: Vec<_> = p
        .input_modalities
        .as_ref()?
        .iter()
        .filter(|value| accepted.contains(&value.as_str()))
        .cloned()
        .collect();
    (!items.is_empty()).then_some(items)
}

fn write_optional(target: &mut Value, name: &str, value: Option<impl serde::Serialize>) {
    if let Some(value) = value {
        target[name] = json!(value);
    }
}

fn reasoning_map(p: &ModelParameters, protocol: Protocol, null_disables: bool) -> Option<Value> {
    let levels = p.efforts(protocol);
    if !levels
        .iter()
        .any(|value| EFFORT_LEVELS.contains(&value.as_str()))
    {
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

pub(super) fn codex_model(
    platform: Option<&str>,
    protocol: Protocol,
    id: &str,
    label: &str,
) -> Value {
    let mut row = json!({"model": id, "displayName": label});
    let Some(p) = lookup(id) else { return row };
    row["contextWindow"] = json!(p.context_window);
    write_optional(&mut row, "inputModalities", input(p, TEXT_IMAGE));
    let mut levels = codex_canonical_efforts(p.efforts(protocol));
    let messages_can_disable = protocol == Protocol::Messages
        && p.adaptive_thinking == Some(true)
        && p.can_disable_thinking == Some(true)
        && thinking_optimizer::uses_adaptive_thinking(id)
        && !thinking_optimizer::thinking_cannot_be_disabled(id)
        && !levels.is_empty();
    if messages_can_disable && !levels.contains(&"none") {
        levels.insert(0, "none");
    }
    if !levels.is_empty() {
        row["reasoningLevels"] = json!(levels);
        let configured = p
            .default_reasoning_effort
            .as_deref()
            .filter(|level| levels.contains(level));
        let default =
            if configured == Some("none") || (messages_can_disable && configured.is_none()) {
                levels
                    .iter()
                    .copied()
                    .find(|level| *level != "none")
                    .or(configured)
            } else {
                configured
            };
        write_optional(&mut row, "defaultReasoningLevel", default);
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
            // OpenCode V2 reads explicit variants from legacy provider declarations.
            if matches!(protocol, Protocol::Responses | Protocol::Chat)
                && p.reasoning == Some(true)
                && p.can_disable_thinking == Some(true)
                && levels.iter().any(|level| level == "none")
                && levels.iter().any(|level| level != "none")
            {
                let variants = levels
                    .iter()
                    .map(|level| (level.clone(), json!({"reasoningEffort": level})))
                    .collect::<Map<_, _>>();
                row["variants"] = Value::Object(variants);
            }
        }
        AppType::ZCode => {
            if let Some(enabled) = p.reasoning {
                row["reasoning"] = json!({"enabled": enabled});
            }
        }
        AppType::Dsh => {
            // DSH supplies generic levels when reasoning is enabled without a map.
            let efforts = if protocol == Protocol::Responses {
                reasoning_map(p, protocol, false)
            } else {
                None
            };
            if let Some(map) = efforts {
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
        write_optional(
            &mut row,
            "thinkingLevelMap",
            reasoning_map(p, protocol, true),
        );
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
        for (modality, capability) in [
            ("image", "image_in"),
            ("video", "video_in"),
            ("audio", "audio_in"),
        ] {
            if input.iter().any(|value| value == modality)
                && (modality == "image"
                    || protocol == Protocol::Gemini
                    || id.starts_with("kimi-k3"))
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
    if !capabilities.is_empty()
        || p.reasoning.is_some()
        || p.tool_call.is_some()
        || p.input_modalities.is_some()
    {
        row["capabilities"] = json!(capabilities);
    }
    let levels: Vec<_> = p
        .efforts(protocol)
        .iter()
        .filter(|level| level.as_str() != "none")
        .collect();
    if !levels.is_empty() {
        row["support_efforts"] = json!(levels);
        write_optional(
            &mut row,
            "default_effort",
            p.default_reasoning_effort
                .as_ref()
                .filter(|level| levels.contains(level)),
        );
    }
    if p.can_disable_thinking == Some(true)
        && p.efforts(protocol).iter().any(|level| level == "none")
    {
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
    let Some(default) = p
        .default_reasoning_effort
        .as_ref()
        .filter(|value| levels.contains(value))
    else {
        return;
    };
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

fn replace_generated(row: &mut Value, before: &Value, after: &Value) -> bool {
    let Some(row) = row.as_object_mut() else {
        return false;
    };
    let before = before.as_object().expect("model row is an object");
    let after = after.as_object().expect("model row is an object");
    let mut changed = false;
    for name in before
        .keys()
        .chain(after.keys().filter(|name| !before.contains_key(*name)))
    {
        if before.get(name) == after.get(name) || row.get(name) != before.get(name) {
            continue;
        }
        if let Some(value) = after.get(name) {
            row.insert(name.clone(), value.clone());
        } else {
            row.remove(name);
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
        AppType::OpenCode | AppType::Dsh => {
            if let Some(models) = settings.get_mut("models").and_then(Value::as_object_mut) {
                for (id, row) in models {
                    changed |= replace_generated(
                        row,
                        &keyed_model(app, from, id, ""),
                        &keyed_model(app, to, id, ""),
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
                    let Some(id) = row.get(id_field).and_then(Value::as_str) else {
                        continue;
                    };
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

pub(super) fn clear_codebuddy_model_defaults(settings: &mut Value, previous: &str) -> bool {
    let mut before = json!({});
    buddy_model_fields(&mut before, previous);
    // An ID typed into the editor may not have been returned by the site.
    replace_generated(settings, &before, &json!({}))
}

pub(super) fn fit_copilot_output_defaults(settings: &mut Value, effective: &Value) -> bool {
    let Some(effective_models) = effective.get("models").and_then(Value::as_array) else {
        return false;
    };
    let Some(models) = settings.get_mut("models").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut changed = false;
    for row in models {
        let Some(id) = row.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(parameters) = lookup(id) else {
            continue;
        };
        let configured_output = parameters.output_limit().unwrap_or(DEFAULT_OUTPUT);
        let Some(output) = row.get("maxOutputTokens").and_then(Value::as_u64) else {
            continue;
        };
        if output != configured_output && output != DEFAULT_OUTPUT {
            continue;
        }
        let Some(context) = effective_models
            .iter()
            .find(|model| model.get("id").and_then(Value::as_str) == Some(id))
            .and_then(|model| model.get("maxContextWindowTokens"))
            .and_then(Value::as_f64)
        else {
            continue;
        };
        if (output as f64) < context {
            continue;
        }
        // Copilot needs room for input. Explicit output edits are replayed afterward.
        if (DEFAULT_OUTPUT as f64) < context {
            row["maxOutputTokens"] = json!(DEFAULT_OUTPUT);
        } else if let Some(row) = row.as_object_mut() {
            row.remove("maxOutputTokens");
        }
        changed = true;
    }
    changed
}
