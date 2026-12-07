//! CloudRelay 用户覆盖的语义差异和重放，所有路径都使用真实键或稳定模型 ID。

use serde_json::{Map, Value};

use crate::app_config::AppType;
use crate::error::AppError;
use crate::provider::{
    CloudRelayEditScope, CloudRelayEditSegment, CloudRelayFieldEdit, CloudRelayLocalEdits,
    CloudRelayModelSeed, Provider,
};
use crate::services::provider::editor_toml;

#[cfg(test)]
#[path = "provider_edit_tests.rs"]
mod tests;

fn invalid(message: impl Into<String>) -> AppError {
    AppError::InvalidInput(message.into())
}

fn key_segment(key: &str) -> CloudRelayEditSegment {
    CloudRelayEditSegment::Key { key: key.into() }
}

pub(crate) fn field_path(edit: &CloudRelayFieldEdit) -> &[CloudRelayEditSegment] {
    match edit {
        CloudRelayFieldEdit::Set { path, .. }
        | CloudRelayFieldEdit::Remove { path }
        | CloudRelayFieldEdit::ModelOrder { path, .. } => path,
    }
}

pub(crate) fn field_value<'a>(
    root: &'a Value,
    path: &[CloudRelayEditSegment],
) -> Option<&'a Value> {
    path.iter().try_fold(root, |value, segment| match segment {
        CloudRelayEditSegment::Key { key } => value.get(key),
        CloudRelayEditSegment::Model { key, id } => value
            .as_array()?
            .iter()
            .find(|model| model.get(key).and_then(Value::as_str) == Some(id.as_str())),
    })
}

fn semantic_settings(app: &AppType, settings: &Value) -> Result<Value, AppError> {
    if !settings.is_object() {
        return Err(invalid("CloudRelay 客户端配置必须为对象"));
    }
    let mut value = settings.clone();
    // 旧 CloudRelay 投影将 Hermes 目录保存为模型对象，原生表单使用带 id 的数组。
    if app == &AppType::Hermes {
        if let Some(models) = settings.get("models").and_then(Value::as_object) {
            value["models"] = Value::Array(
                models
                    .iter()
                    .map(|(id, model)| {
                        let mut model = model.clone();
                        if let Some(object) = model.as_object_mut() {
                            object.insert("id".into(), Value::String(id.clone()));
                        }
                        model
                    })
                    .collect(),
            );
        }
    }
    if matches!(app, AppType::Codex | AppType::GrokBuild) {
        if let Some(text) = settings.get("config") {
            let text = text
                .as_str()
                .ok_or_else(|| invalid("CloudRelay TOML 配置必须为文本"))?;
            let parsed: toml::Value = text
                .parse()
                .map_err(|error| invalid(format!("CloudRelay TOML 配置无效 {error}")))?;
            value["config"] = serde_json::to_value(parsed)
                .map_err(|source| AppError::JsonSerialize { source })?;
        }
    }
    Ok(value)
}

pub(crate) fn editable_provider_value(
    app: &AppType,
    provider: &Provider,
) -> Result<Value, AppError> {
    let mut value =
        serde_json::to_value(provider).map_err(|source| AppError::JsonSerialize { source })?;
    value
        .as_object_mut()
        .expect("provider object")
        .retain(|key, _| {
            matches!(
                key.as_str(),
                "name" | "notes" | "websiteUrl" | "icon" | "iconColor" | "settingsConfig" | "meta"
            )
        });
    value["settingsConfig"] = semantic_settings(app, &provider.settings_config)?;
    super::save::strip_managed_connection(app, &mut value["settingsConfig"]);
    if app.spec().manual_setup || !value.get("meta").is_some_and(Value::is_object) {
        // Manual CloudRelay cards only expose their display fields and model.
        // Protocol, account metadata, credentials and live flags come from the catalog.
        value["meta"] = Value::Object(Map::new());
    }
    if let Some(meta) = value.get_mut("meta").and_then(Value::as_object_mut) {
        for key in [
            "cloudrelay",
            "liveConfigManaged",
            "authKind",
            "providerType",
            "githubAccountId",
            "custom_endpoints",
            "authBinding",
            "apiKeyField",
            "endpointAutoSelect",
            "isFullUrl",
        ] {
            meta.remove(key);
        }
    }
    if app == &AppType::Codebuddy {
        if let Some(id) = provider
            .meta
            .as_ref()
            .and_then(|meta| meta.cloudrelay.as_ref())
            .and_then(|meta| meta.native_model.as_ref())
        {
            value["nativeModelId"] = Value::String(id.clone());
        }
    }
    Ok(value)
}

fn model_key(app: &AppType, path: &[CloudRelayEditSegment]) -> Option<&'static str> {
    let mut keys: Vec<_> = path
        .iter()
        .filter_map(|segment| match segment {
            CloudRelayEditSegment::Key { key } => Some(key.as_str()),
            _ => None,
        })
        .collect();
    if keys.first() == Some(&"settingsConfig") {
        keys.remove(0);
    }
    if (app == &AppType::Codex && keys == ["modelCatalog", "models"])
        || (app == &AppType::Claude && keys == ["meta", "stackModels"])
    {
        return Some("model");
    }
    (keys == ["models"]
        && matches!(
            app,
            AppType::OpenClaw
                | AppType::Pi
                | AppType::Omp
                | AppType::WorkBuddy
                | AppType::Copilot
                | AppType::Hermes
        ))
    .then_some("id")
}

fn model_ids(models: &[Value], key: &str) -> Result<Vec<String>, AppError> {
    let mut ids = Vec::with_capacity(models.len());
    for model in models {
        let id = model
            .get(key)
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| invalid(format!("CloudRelay 模型缺少 {key}")))?;
        if ids.iter().any(|existing| existing == id) {
            return Err(invalid(format!("CloudRelay 模型 ID 重复 {id}")));
        }
        ids.push(id.to_owned());
    }
    Ok(ids)
}

fn diff_tree(
    app: &AppType,
    path: &mut Vec<CloudRelayEditSegment>,
    before: Option<&Value>,
    edited: Option<&Value>,
    edits: &mut CloudRelayLocalEdits,
) -> Result<(), AppError> {
    let empty_object = Value::Object(Map::new());
    let empty_models = Value::Array(Vec::new());
    let before = match (before, edited) {
        (None, Some(Value::Object(new))) if !new.is_empty() => Some(&empty_object),
        (None, Some(Value::Array(new))) if !new.is_empty() && model_key(app, path).is_some() => {
            Some(&empty_models)
        }
        _ => before,
    };
    match (before, edited) {
        (Some(Value::Object(old)), Some(Value::Object(new))) => {
            let model_collection = matches!(path.last(), Some(CloudRelayEditSegment::Key { key }) if key == "models"
                || app == &AppType::GrokBuild && key == "model"
                || app == &AppType::ClaudeDesktop && key == "claudeDesktopModelRoutes");
            for key in old
                .keys()
                .chain(new.keys().filter(|key| !old.contains_key(*key)))
            {
                path.push(key_segment(key));
                let start = edits.fields.len();
                diff_tree(app, path, old.get(key), new.get(key), edits)?;
                if model_collection && edits.fields.len() != start {
                    if let Some(model) = new.get(key) {
                        edits.model_seeds.push(CloudRelayModelSeed {
                            path: path.clone(),
                            value: model.clone(),
                        });
                    }
                }
                path.pop();
            }
        }
        // Claude Stack 显式清空时，停止发布整个目录，包括后来同步到的模型。
        (Some(Value::Array(old)), Some(Value::Array(new)))
            if model_key(app, path).is_some()
                && (app != &AppType::Claude || !new.is_empty())
                && old.iter().chain(new).all(Value::is_object) =>
        {
            let key = model_key(app, path).expect("model collection");
            let old_ids = model_ids(old, key)?;
            let new_ids = model_ids(new, key)?;
            for (id, model) in old_ids.iter().zip(old) {
                path.push(CloudRelayEditSegment::Model {
                    key: key.into(),
                    id: id.clone(),
                });
                let new = new_ids
                    .iter()
                    .position(|candidate| candidate == id)
                    .map(|index| &new[index]);
                let start = edits.fields.len();
                diff_tree(app, path, Some(model), new, edits)?;
                if let Some(new) = new.filter(|_| edits.fields.len() != start) {
                    edits.model_seeds.push(CloudRelayModelSeed {
                        path: path.clone(),
                        value: new.clone(),
                    });
                }
                path.pop();
            }
            for (id, model) in new_ids
                .iter()
                .zip(new)
                .filter(|(id, _)| !old_ids.contains(id))
            {
                let mut model_path = path.clone();
                model_path.push(CloudRelayEditSegment::Model {
                    key: key.into(),
                    id: id.clone(),
                });
                edits.fields.push(CloudRelayFieldEdit::Set {
                    path: model_path,
                    value: model.clone(),
                });
            }
            let expected: Vec<_> = old_ids
                .iter()
                .filter(|id| new_ids.contains(id))
                .chain(new_ids.iter().filter(|id| !old_ids.contains(id)))
                .cloned()
                .collect();
            if new_ids != expected {
                edits.fields.push(CloudRelayFieldEdit::ModelOrder {
                    path: path.clone(),
                    key: key.into(),
                    ids: new_ids,
                });
            }
        }
        (old, new) if old != new => {
            edits.fields.push(match new {
                Some(value) => CloudRelayFieldEdit::Set {
                    path: path.clone(),
                    value: value.clone(),
                },
                None => CloudRelayFieldEdit::Remove { path: path.clone() },
            });
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn diff_config(
    app: &AppType,
    before: &Value,
    edited: &Value,
) -> Result<CloudRelayLocalEdits, AppError> {
    let mut before = semantic_settings(app, before)?;
    let mut edited = semantic_settings(app, edited)?;
    super::save::strip_managed_connection(app, &mut before);
    super::save::strip_managed_connection(app, &mut edited);
    let mut edits = CloudRelayLocalEdits::default();
    diff_tree(
        app,
        &mut Vec::new(),
        Some(&before),
        Some(&edited),
        &mut edits,
    )?;
    Ok(edits)
}

fn scoped_path(path: &[CloudRelayEditSegment]) -> bool {
    let keys: Vec<_> = path
        .iter()
        .filter_map(|part| match part {
            CloudRelayEditSegment::Key { key } => Some(key.as_str()),
            _ => None,
        })
        .collect();
    matches!(
        keys.as_slice(),
        ["meta", "apiFormat"]
            | ["settingsConfig", "npm" | "api" | "api_mode" | "kind"]
            | ["settingsConfig", "gateway", "wireProtocol"]
            | ["settingsConfig", "provider", "type" | "wireApi"]
            | ["settingsConfig", "config", "model_providers", _, "wire_api"]
            | ["settingsConfig", "config", "model", _, "api_backend"]
    )
}

pub(crate) fn diff_provider(
    app: &AppType,
    before: &Provider,
    edited: &Provider,
    scope: CloudRelayEditScope,
) -> Result<CloudRelayLocalEdits, AppError> {
    let before = editable_provider_value(app, before)?;
    let edited = editable_provider_value(app, edited)?;
    let mut edits = CloudRelayLocalEdits::default();
    diff_tree(
        app,
        &mut Vec::new(),
        Some(&before),
        Some(&edited),
        &mut edits,
    )?;
    let (scoped, common) = edits
        .fields
        .into_iter()
        .partition(|edit| scoped_path(field_path(edit)));
    edits.fields = common;
    if !scoped.is_empty() {
        edits.scoped_fields.insert(scope, scoped);
    }
    Ok(edits)
}

fn write_value(
    root: &mut Value,
    path: &[CloudRelayEditSegment],
    value: Option<Value>,
) -> Result<(), AppError> {
    let Some((segment, rest)) = path.split_first() else {
        *root = value.unwrap_or(Value::Null);
        return Ok(());
    };
    match segment {
        CloudRelayEditSegment::Key { key } => {
            if !root.is_object() {
                if value.is_none() {
                    return Ok(());
                }
                *root = Value::Object(Map::new());
            }
            let object = root.as_object_mut().expect("object ensured");
            if rest.is_empty() {
                match value {
                    Some(value) => {
                        object.insert(key.clone(), value);
                    }
                    None => {
                        object.remove(key);
                    }
                }
            } else if value.is_some() || object.contains_key(key) {
                write_value(
                    object.entry(key.clone()).or_insert(Value::Null),
                    rest,
                    value,
                )?;
            }
        }
        CloudRelayEditSegment::Model { key, id } => {
            if !root.is_array() {
                if value.is_none() {
                    return Ok(());
                }
                *root = Value::Array(Vec::new());
            }
            let models = root.as_array_mut().expect("array ensured");
            let index = models
                .iter()
                .position(|model| model.get(key).and_then(Value::as_str) == Some(id.as_str()));
            if rest.is_empty() {
                match (index, value) {
                    (Some(index), Some(value)) => models[index] = value,
                    (None, Some(value)) => models.push(value),
                    (Some(index), None) => {
                        models.remove(index);
                    }
                    (None, None) => {}
                }
            } else {
                let index = match index {
                    Some(index) => index,
                    None if value.is_some() => {
                        models.push(serde_json::json!({key: id}));
                        models.len() - 1
                    }
                    None => return Ok(()),
                };
                write_value(&mut models[index], rest, value)?;
            }
        }
    }
    Ok(())
}

pub(super) fn apply_field(root: &mut Value, edit: &CloudRelayFieldEdit) -> Result<(), AppError> {
    match edit {
        CloudRelayFieldEdit::Set { path, value } => write_value(root, path, Some(value.clone())),
        CloudRelayFieldEdit::Remove { path } => write_value(root, path, None),
        CloudRelayFieldEdit::ModelOrder { path, key, ids } => {
            let Some(Value::Array(models)) = field_value(root, path) else {
                return Ok(());
            };
            model_ids(models, key)?;
            let mut remaining = models.clone();
            let mut sorted = Vec::with_capacity(remaining.len());
            for id in ids {
                if let Some(index) = remaining
                    .iter()
                    .position(|model| model.get(key).and_then(Value::as_str) == Some(id.as_str()))
                {
                    sorted.push(remaining.remove(index));
                }
            }
            sorted.extend(remaining);
            write_value(root, path, Some(Value::Array(sorted)))
        }
    }
}

fn replay(
    root: &mut Value,
    edits: &CloudRelayLocalEdits,
    scope: CloudRelayEditScope,
) -> Result<(), AppError> {
    if edits.version != 1 {
        return Err(invalid(format!(
            "CloudRelay 本地覆盖版本不受支持 {}",
            edits.version
        )));
    }
    for seed in &edits.model_seeds {
        if field_value(root, &seed.path).is_none() {
            write_value(root, &seed.path, Some(seed.value.clone()))?;
        }
    }
    for edit in edits
        .fields
        .iter()
        .chain(edits.scoped_fields.get(&scope).into_iter().flatten())
    {
        apply_field(root, edit)?;
    }
    Ok(())
}

fn json_item(value: &Value) -> Result<toml_edit::Item, AppError> {
    let wrapper = serde_json::json!({"value": value});
    let text = toml::to_string(&wrapper)
        .map_err(|error| invalid(format!("CloudRelay TOML 字段无效 {error}")))?;
    let document: toml_edit::DocumentMut = text
        .parse()
        .map_err(|error| invalid(format!("CloudRelay TOML 字段无效 {error}")))?;
    Ok(document["value"].clone())
}

fn write_toml_tree(
    doc: &mut toml_edit::DocumentMut,
    path: &mut Vec<String>,
    before: Option<&Value>,
    after: Option<&Value>,
) -> Result<(), AppError> {
    match (before, after) {
        (Some(Value::Object(old)), Some(Value::Object(new))) => {
            for key in old
                .keys()
                .chain(new.keys().filter(|key| !old.contains_key(*key)))
            {
                path.push(key.clone());
                write_toml_tree(doc, path, old.get(key), new.get(key))?;
                path.pop();
            }
        }
        (old, new) if old != new => match new {
            Some(value) => editor_toml::insert_at(doc, path, json_item(value)?),
            None => editor_toml::remove_at(doc, path),
        },
        _ => {}
    }
    Ok(())
}

fn restore_settings(app: &AppType, source: &Value, mut semantic: Value) -> Result<Value, AppError> {
    super::save::restore_managed_connection(app, source, &mut semantic)?;
    if matches!(app, AppType::Codex | AppType::GrokBuild) {
        if let Some(after) = semantic.get("config") {
            let source_text = source.get("config").and_then(Value::as_str).unwrap_or("");
            let mut document: toml_edit::DocumentMut = source_text
                .parse()
                .map_err(|error| invalid(format!("CloudRelay TOML 配置无效 {error}")))?;
            let before: toml::Value = source_text
                .parse()
                .map_err(|error| invalid(format!("CloudRelay TOML 配置无效 {error}")))?;
            let before = serde_json::to_value(before)
                .map_err(|source| AppError::JsonSerialize { source })?;
            write_toml_tree(&mut document, &mut Vec::new(), Some(&before), Some(after))?;
            semantic["config"] = Value::String(document.to_string());
        }
    }
    Ok(semantic)
}

#[cfg(test)]
pub(crate) fn apply_config(
    app: &AppType,
    source: &Value,
    edits: &CloudRelayLocalEdits,
) -> Result<Value, AppError> {
    let mut semantic = semantic_settings(app, source)?;
    replay(&mut semantic, edits, CloudRelayEditScope::Direct)?;
    restore_settings(app, source, semantic)
}

pub(crate) fn apply_delta(
    app: &AppType,
    source: &Provider,
    edits: &CloudRelayLocalEdits,
    scope: CloudRelayEditScope,
) -> Result<Provider, AppError> {
    let mut value =
        serde_json::to_value(source).map_err(|source| AppError::JsonSerialize { source })?;
    value["settingsConfig"] = semantic_settings(app, &source.settings_config)?;
    if app == &AppType::Codebuddy {
        value["nativeModelId"] = editable_provider_value(app, source)?["nativeModelId"].clone();
    }
    replay(&mut value, edits, scope)?;
    value["settingsConfig"] = restore_settings(
        app,
        &source.settings_config,
        value["settingsConfig"].clone(),
    )?;
    let native_model_id = value
        .get("nativeModelId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let mut provider: Provider = serde_json::from_value(value)
        .map_err(|error| invalid(format!("CloudRelay 编辑后的供应商无效 {error}")))?;
    if app == &AppType::Codebuddy {
        if let Some(meta) = provider
            .meta
            .as_mut()
            .and_then(|meta| meta.cloudrelay.as_mut())
        {
            meta.native_model = native_model_id;
        }
    }
    Ok(provider)
}

pub(crate) fn apply_provider(
    app: &AppType,
    mut source: Provider,
    saved: &Provider,
    scope: CloudRelayEditScope,
) -> Result<Provider, AppError> {
    let edits = saved
        .meta
        .as_ref()
        .and_then(|meta| meta.cloudrelay.as_ref())
        .and_then(|meta| meta.local_edits.as_ref());
    let Some(edits) = edits else {
        return Ok(source);
    };
    let desktop_replay =
        (app == &AppType::ClaudeDesktop).then(|| desktop_route_replay(&mut source, saved, edits));
    let mut provider = apply_delta(
        app,
        &source,
        desktop_replay.as_ref().unwrap_or(edits),
        scope,
    )?;
    if let Some(meta) = provider
        .meta
        .as_mut()
        .and_then(|meta| meta.cloudrelay.as_mut())
    {
        meta.local_edits = Some(edits.clone());
    }
    Ok(provider)
}

fn desktop_route_key(path: &[CloudRelayEditSegment]) -> Option<&str> {
    match path {
        [CloudRelayEditSegment::Key { key: meta }, CloudRelayEditSegment::Key { key: routes }, CloudRelayEditSegment::Key { key: route }, ..]
            if meta == "meta" && routes == "claudeDesktopModelRoutes" =>
        {
            Some(route)
        }
        _ => None,
    }
}

fn desktop_route_replay(
    source: &mut Provider,
    saved: &Provider,
    edits: &CloudRelayLocalEdits,
) -> CloudRelayLocalEdits {
    let mut replay = edits.clone();
    let (Some(source_meta), Some(saved_meta)) = (source.meta.as_mut(), saved.meta.as_ref()) else {
        return replay;
    };
    let source_protocol = source_meta
        .cloudrelay
        .as_ref()
        .and_then(|meta| meta.protocol);
    let saved_protocol = saved_meta
        .cloudrelay
        .as_ref()
        .and_then(|meta| meta.protocol);
    let same_transport = source.id == saved.id
        && source_protocol.is_some()
        && source_protocol == saved_protocol
        && source_meta.api_format == saved_meta.api_format
        && source_meta.claude_desktop_mode.is_some()
        && source_meta.claude_desktop_mode == saved_meta.claude_desktop_mode;
    let routes = &mut source_meta.claude_desktop_model_routes;

    if !same_transport {
        replay.model_seeds.retain(|seed| {
            desktop_route_key(&seed.path).is_none_or(|route| routes.contains_key(route))
        });
    }
    replay.fields.retain(|edit| {
        let path = field_path(edit);
        let Some(route) = desktop_route_key(path).filter(|_| path.len() > 3) else {
            return true;
        };
        if routes.contains_key(route) {
            return true;
        }
        let route_path = &path[..3];
        if !same_transport
            || edits.fields.iter().any(|field| {
                matches!(field, CloudRelayFieldEdit::Remove { path } if route_path.starts_with(path))
            })
        {
            return false;
        }
        if replay
            .model_seeds
            .iter()
            .any(|seed| seed.path.as_slice() == route_path)
        {
            return true;
        }
        // Older saves recorded a field edit without the full route needed for replay.
        if let Some(saved_route) = saved_meta.claude_desktop_model_routes.get(route) {
            routes.insert(route.to_owned(), saved_route.clone());
            true
        } else {
            false
        }
    });
    replay
}

fn merge_fields(
    source: &Value,
    existing: &mut Vec<CloudRelayFieldEdit>,
    delta: &[CloudRelayFieldEdit],
) -> Result<(), AppError> {
    for edit in delta {
        let path = field_path(edit);
        if matches!(edit, CloudRelayFieldEdit::ModelOrder { .. }) {
            existing.retain(|old| {
                !matches!(old, CloudRelayFieldEdit::ModelOrder { .. }) || field_path(old) != path
            });
            let CloudRelayFieldEdit::ModelOrder { key, ids, .. } = edit else {
                unreachable!()
            };
            let source_order = field_value(source, path)
                .and_then(Value::as_array)
                .map(|models| model_ids(models, key))
                .transpose()?;
            if source_order.as_ref() != Some(ids) {
                existing.push(edit.clone());
            }
            continue;
        }
        if matches!(edit, CloudRelayFieldEdit::Set { .. }) {
            // Restoring fields under a deleted node restores the node itself.
            existing.retain(|old| {
                let old_path = field_path(old);
                !(matches!(old, CloudRelayFieldEdit::Remove { .. })
                    && old_path.len() < path.len()
                    && path.starts_with(old_path))
            });
        }
        let parent = existing.iter().position(|old| {
            matches!(old, CloudRelayFieldEdit::Set { .. })
                && path.starts_with(field_path(old))
                && path != field_path(old)
        });
        if let Some(index) = parent {
            let CloudRelayFieldEdit::Set {
                path: parent_path,
                value,
            } = &mut existing[index]
            else {
                unreachable!()
            };
            let relative = &path[parent_path.len()..];
            let value_to_write = match edit {
                CloudRelayFieldEdit::Set { value, .. } => Some(value.clone()),
                CloudRelayFieldEdit::Remove { .. } => None,
                CloudRelayFieldEdit::ModelOrder { .. } => unreachable!(),
            };
            write_value(value, relative, value_to_write)?;
            if field_value(source, parent_path) == Some(value) {
                existing.remove(index);
            }
            continue;
        }
        existing.retain(|old| !field_path(old).starts_with(path));
        let reset = match edit {
            CloudRelayFieldEdit::Set { value, .. } => field_value(source, path) == Some(value),
            CloudRelayFieldEdit::Remove { .. } => {
                !matches!(path.last(), Some(CloudRelayEditSegment::Model { .. }))
                    && field_value(source, path).is_none()
            }
            CloudRelayFieldEdit::ModelOrder { .. } => false,
        };
        if !reset {
            existing.push(edit.clone());
        }
    }
    Ok(())
}

pub(crate) fn merge_edit_delta(
    app: &AppType,
    source: &Provider,
    existing: &CloudRelayLocalEdits,
    delta: &CloudRelayLocalEdits,
    scope: CloudRelayEditScope,
) -> Result<CloudRelayLocalEdits, AppError> {
    let source = editable_provider_value(app, source)?;
    let mut merged = existing.clone();
    merge_fields(&source, &mut merged.fields, &delta.fields)?;
    if let Some(fields) = delta.scoped_fields.get(&scope) {
        merge_fields(
            &source,
            merged.scoped_fields.entry(scope).or_default(),
            fields,
        )?;
    }
    for seed in &delta.model_seeds {
        merged.model_seeds.retain(|old| old.path != seed.path);
        merged.model_seeds.push(seed.clone());
    }
    merged.model_seeds.retain(|seed| {
        merged
            .fields
            .iter()
            .chain(merged.scoped_fields.values().flatten())
            .any(|edit| {
                let path = field_path(edit);
                path.starts_with(&seed.path)
                    && !(path == seed.path && matches!(edit, CloudRelayFieldEdit::Remove { .. }))
            })
    });
    Ok(merged)
}
