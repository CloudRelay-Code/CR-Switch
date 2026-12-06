use crate::provider::{AuthBinding, AuthBindingSource};
use crate::provider_kind::ProviderKind;
use crate::{
    app_config::AppType,
    commands,
    provider::{CloudRelayEditScope, Provider},
    services::provider::{codex_direct, EditorSave, ProviderService},
    store::AppState,
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

const MASK: &str = "••••••••";
const MAX_EDITORS: usize = 32;
const EDIT_LIFETIME: Duration = Duration::from_secs(3600);
const CONFIG_KEYS: &[&str] = &[
    "model_provider",
    "model",
    "review_model",
    "model_reasoning_effort",
    "plan_mode_reasoning_effort",
    "model_reasoning_summary",
    "model_verbosity",
    "model_context_window",
    "model_auto_compact_token_limit",
    "model_supports_reasoning_summaries",
    "model_catalog_json",
    "model_instructions_file",
    "service_tier",
    "openai_base_url",
    "base_url",
    "wire_api",
    "disable_response_storage",
    "model_providers",
];
const PROVIDER_KEYS: &[&str] = &[
    "name",
    "base_url",
    "wire_api",
    "env_key",
    "env_key_instructions",
    "query_params",
    "http_headers",
    "env_http_headers",
    "request_max_retries",
    "stream_max_retries",
    "stream_idle_timeout_ms",
    "websocket_connect_timeout_ms",
    "requires_openai_auth",
    "supports_websockets",
    "experimental_bearer_token",
];
const META_KEYS: &[&str] = &[
    "apiFormat",
    "apiKeyField",
    "codexCopilotApiFormat",
    "codexFastMode",
    "codexChatReasoning",
    "maxOutputTokens",
    "customUserAgent",
    "localProxyRequestOverrides",
    "stackModels",
    "promptCacheKey",
    "promptCacheRouting",
    "isFullUrl",
    "endpointAutoSelect",
    "commonConfigEnabled",
    "billingMultiplier",
    "limitDailyUsd",
    "limitMonthlyUsd",
    "custom_endpoints",
];

#[derive(Default)]
pub(super) struct Editors(Mutex<HashMap<String, Edit>>);

#[derive(Clone)]
struct Edit {
    created: Instant,
    row: Provider,
    stored: Option<Value>,
    base: Value,
    scope: Option<CloudRelayEditScope>,
    cloudrelay_base: Option<Provider>,
    endpoint_snapshot: Value,
}

fn lock_error() -> String {
    "供应商编辑状态不可用，请重新打开。".into()
}

fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("缺少字段 {key}"))
}

fn private_url(text: &str) -> bool {
    url::Url::parse(text).is_ok_and(|url| {
        url.has_host()
            && (!url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some())
    })
}

/// Older CRS cards store each custom endpoint twice, as the map key and as its URL.
/// Use a stable local placeholder for private URLs in map keys as well as in values.
fn private_endpoint_keys(fields: &Map<String, Value>) -> Vec<(String, String)> {
    let mut names: Vec<_> = fields
        .keys()
        .filter(|name| private_url(name))
        .cloned()
        .collect();
    names.sort();
    names
        .into_iter()
        .enumerate()
        .map(|(i, name)| (format!("{MASK}-{}", i + 1), name))
        .collect()
}

fn mask_values(value: &mut Value, key: &str) {
    let key = key.to_ascii_lowercase();
    let hide = key.contains("token")
        || key.contains("api_key")
        || key.contains("apikey")
        || key.contains("api-key")
        || key.contains("secret")
        || key == "authorization"
        || key == "cookie"
        || key == "password";
    if hide && value.is_string() && value.as_str() != Some("") {
        *value = Value::String(MASK.into());
        return;
    }
    if let Some(fields) = value.as_object_mut() {
        if key == "custom_endpoints" {
            for (alias, original) in private_endpoint_keys(fields) {
                if let Some(endpoint) = fields.remove(&original) {
                    fields.insert(alias, endpoint);
                }
            }
        }
        for (name, field) in fields {
            if matches!(key.as_str(), "http_headers" | "query_params" | "headers")
                && field.is_string()
            {
                *field = Value::String(MASK.into());
            } else {
                mask_values(field, name);
            }
        }
    } else if let Some(list) = value.as_array_mut() {
        for entry in list {
            mask_values(entry, &key);
        }
    } else if let Some(text) = value.as_str() {
        if private_url(text) {
            *value = Value::String(MASK.into());
        }
    }
}

fn unmask(value: &mut Value, source: Option<&Value>) -> Result<(), String> {
    if value.as_str() == Some(MASK) {
        *value = source.cloned().ok_or("请为新字段输入实际值。")?;
    } else if let Some(fields) = value.as_object_mut() {
        for (key, field) in fields {
            unmask(field, source.and_then(|obj| obj.get(key)))?;
        }
    } else if let Some(values) = value.as_array_mut() {
        for (index, item) in values.iter_mut().enumerate() {
            unmask(item, source.and_then(|list| list.get(index)))?;
        }
    }
    Ok(())
}

fn table(text: &str) -> Result<Map<String, Value>, String> {
    let parsed = toml::from_str::<toml::Table>(text).map_err(|_| "Codex TOML 格式不正确。")?;
    serde_json::to_value(parsed)
        .map_err(|_| "无法读取 Codex TOML。")?
        .as_object()
        .cloned()
        .ok_or_else(|| "配置必须是 TOML 表。".into())
}

fn selected_config(source: &Map<String, Value>) -> Map<String, Value> {
    let mut result: Map<_, _> = source
        .iter()
        .filter(|(key, _)| CONFIG_KEYS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    if let Some(tables) = result
        .get_mut("model_providers")
        .and_then(Value::as_object_mut)
    {
        let key = source
            .get("model_provider")
            .and_then(Value::as_str)
            .unwrap_or("custom");
        tables.retain(|id, _| id == key);
        for entry in tables.values_mut().filter_map(Value::as_object_mut) {
            entry.retain(|key, _| PROVIDER_KEYS.contains(&key.as_str()));
        }
    }
    result
}

fn public_toml(text: &str) -> Result<String, String> {
    let mut fields = Value::Object(selected_config(&table(text)?));
    mask_values(&mut fields, "");
    toml::to_string_pretty(&fields).map_err(|_| "无法显示 Codex 配置。".into())
}

fn merge_toml(base: &str, submitted: &str) -> Result<String, String> {
    if submitted == public_toml(base)? {
        return Ok(base.to_owned());
    }
    let original = table(base)?;
    let mut edit = table(submitted)?;
    if selected_config(&edit) != edit {
        return Err("此编辑器只管理当前 Codex 供应商和模型字段。".into());
    }
    let old = original
        .get("model_provider")
        .and_then(Value::as_str)
        .unwrap_or("custom");
    let new = edit
        .get("model_provider")
        .and_then(Value::as_str)
        .unwrap_or("custom")
        .to_owned();
    if old != new
        && original
            .get("model_providers")
            .and_then(|tables| tables.get(&new))
            .is_some()
    {
        return Err("这个供应商标识已经由另一条配置使用。".into());
    }
    let source = Value::Object(selected_config(&original));
    for (key, value) in &mut edit {
        if key == "model_providers" {
            if let Some(entry) = value.get_mut(&new) {
                unmask(entry, source[key].get(old))?;
            }
        } else {
            unmask(value, source.get(key))?;
        }
    }
    let mut doc = base
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| "无法读取原 Codex 配置。")?;
    let changes = toml::to_string(&edit)
        .map_err(|_| "无法保存 TOML。")?
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| "无法保存 TOML。")?;
    for key in CONFIG_KEYS
        .iter()
        .copied()
        .filter(|key| *key != "model_providers")
    {
        if source.get(key) == edit.get(key) {
            continue;
        }
        if let Some(item) = changes.get(key) {
            let mut replacement = item.clone();
            if let Some(previous) = doc.get(key) {
                crate::live::patch::toml::keep_layout(previous, &mut replacement);
            }
            doc[key] = replacement;
        } else {
            doc.remove(key);
        }
    }
    if source.get("model_providers") != edit.get("model_providers") {
        let patch = changes.get("model_providers").and_then(|v| v.get(&new));
        if let Some(tables) = doc
            .get_mut("model_providers")
            .and_then(toml_edit::Item::as_table_like_mut)
        {
            if patch.is_none() {
                tables.remove(old);
            } else if old != new {
                if let Some(table) = tables.remove(old) {
                    tables.insert(&new, table);
                }
            }
        }
        if let Some(patch) = patch {
            if doc.get("model_providers").is_none() {
                doc["model_providers"] = toml_edit::Item::Table(toml_edit::Table::new());
            }
            let tables = doc["model_providers"]
                .as_table_like_mut()
                .ok_or("model_providers 必须是表。")?;
            if !tables.contains_key(&new) {
                tables.insert(&new, toml_edit::Item::Table(toml_edit::Table::new()));
            }
            let entry = tables
                .get_mut(&new)
                .and_then(toml_edit::Item::as_table_like_mut)
                .ok_or("供应商配置必须是表。")?;
            for key in PROVIDER_KEYS {
                let previous = source["model_providers"]
                    .get(old)
                    .and_then(|value| value.get(*key));
                let submitted = edit
                    .get("model_providers")
                    .and_then(|tables| tables.get(&new))
                    .and_then(|value| value.get(*key));
                if previous == submitted {
                    continue;
                }
                if let Some(item) = patch.get(key) {
                    let mut replacement = item.clone();
                    if let Some(prior) = entry.get(key) {
                        crate::live::patch::toml::keep_layout(prior, &mut replacement);
                    }
                    entry.insert(key, replacement);
                } else {
                    entry.remove(key);
                }
            }
        }
    }
    Ok(doc.to_string())
}

fn editable_meta(provider: &Provider) -> Result<Map<String, Value>, String> {
    let meta = serde_json::to_value(&provider.meta).map_err(|e| e.to_string())?;
    Ok(meta
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| META_KEYS.contains(&key.as_str()))
        .map(|(key, v)| (key.clone(), v.clone()))
        .collect())
}

fn basic_config(text: &str) -> Result<Value, String> {
    let fields = table(text)?;
    let route = fields
        .get("model_provider")
        .and_then(Value::as_str)
        .unwrap_or("custom");
    let entry = fields
        .get("model_providers")
        .and_then(|tables| tables.get(route));
    Ok(json!({
        "model":fields.get("model").and_then(Value::as_str).unwrap_or(""),
        "effort":fields.get("model_reasoning_effort").and_then(Value::as_str).unwrap_or(""),
        "baseUrl":entry.and_then(|r| r.get("base_url")).or_else(|| fields.get("openai_base_url")).or_else(|| fields.get("base_url")).and_then(Value::as_str).unwrap_or(""),
        "headers":entry.and_then(|r| r.get("http_headers")).cloned().unwrap_or_else(|| json!({})),
    }))
}

/// Only individual fields changed in the simple form override the advanced TOML.
/// A conflicting edit to the same field must be resolved in the form.
fn apply_basic_config(base: &str, config: &str, patch: Option<&Value>) -> Result<String, String> {
    let Some(patch) = patch else {
        return Ok(config.to_owned());
    };
    let patch = patch.as_object().ok_or("模型参数格式不正确。")?;
    if patch.is_empty() {
        return Ok(config.to_owned());
    }
    let prior = basic_config(base)?;
    let current = basic_config(config)?;
    let mut fields = selected_config(&table(config)?);
    for (key, submitted) in patch {
        let mut value = submitted.clone();
        unmask(&mut value, prior.get(key))?;
        if current[key] != prior[key] && current[key] != value {
            return Err(format!("模型参数 {key} 在表单和 TOML 中有不同修改。"));
        }
        match key.as_str() {
            "model" | "effort" => {
                let text = value.as_str().ok_or("模型名称和推理强度需要文本。")?.trim();
                let name = if key == "model" {
                    "model"
                } else {
                    "model_reasoning_effort"
                };
                if text.is_empty() {
                    fields.remove(name);
                } else {
                    fields.insert(name.into(), text.into());
                }
            }
            "baseUrl" | "headers" => {
                if key == "baseUrl" && value.as_str().is_none() {
                    return Err("地址需要文本。".into());
                }
                if key == "headers"
                    && !value
                        .as_object()
                        .is_some_and(|h| h.values().all(Value::is_string))
                {
                    return Err("请求头需要由名称和文本值组成的 JSON 对象。".into());
                }
                if key == "baseUrl" && !fields.contains_key("model_providers") {
                    if let Some(name) = ["openai_base_url", "base_url"]
                        .into_iter()
                        .find(|k| fields.contains_key(*k))
                    {
                        fields.insert(name.into(), value);
                        continue;
                    }
                }
                let id = fields
                    .get("model_provider")
                    .and_then(Value::as_str)
                    .unwrap_or("custom")
                    .to_owned();
                fields
                    .entry("model_provider")
                    .or_insert_with(|| id.clone().into());
                let tables = fields
                    .entry("model_providers")
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or("供应商配置必须是表。")?;
                let entry = tables
                    .entry(id)
                    .or_insert_with(|| json!({"name":"Custom","wire_api":"responses"}))
                    .as_object_mut()
                    .ok_or("供应商配置必须是表。")?;
                if key == "headers" && value.as_object().is_some_and(Map::is_empty) {
                    entry.remove("http_headers");
                } else {
                    entry.insert(
                        if key == "headers" {
                            "http_headers"
                        } else {
                            "base_url"
                        }
                        .into(),
                        value,
                    );
                }
            }
            _ => return Err("未知的模型参数。".into()),
        }
    }
    merge_toml(
        config,
        &toml::to_string_pretty(&fields).map_err(|_| "模型配置格式不正确。")?,
    )
}

fn account_provider(row: &Provider) -> Option<ProviderKind> {
    match ProviderKind::of(row) {
        kind @ Some(ProviderKind::GitHubCopilot | ProviderKind::XaiOAuth) => kind,
        _ if codex_direct::is_official(row) => Some(ProviderKind::CodexOAuth),
        _ => None,
    }
}

async fn account_choices(app: &AppHandle, provider: ProviderKind) -> Result<Vec<Value>, String> {
    let state = app.state::<AppState>();
    Ok(match provider {
        ProviderKind::CodexOAuth => state
            .codex_oauth_manager
            .list_accounts()
            .await
            .into_iter()
            .map(|a| json!({"id":a.id,"login":a.login,"usable":!a.reauth_required}))
            .collect(),
        ProviderKind::GitHubCopilot => app
            .state::<commands::CopilotAuthState>()
            .0
            .read()
            .await
            .get_status()
            .await
            .accounts
            .into_iter()
            .map(|a| json!({"id":a.id,"login":a.login,"usable":!a.reauth_required}))
            .collect(),
        ProviderKind::XaiOAuth => state
            .xai_oauth_manager
            .read()
            .await
            .list_accounts()
            .await
            .into_iter()
            .map(|a| json!({"id":a.id,"login":a.login,"usable":!a.requires_reauth}))
            .collect(),
    })
}

fn check_account_choice(
    kind: ProviderKind,
    account: Option<&str>,
    choices: &[Value],
) -> Result<(), String> {
    if kind == ProviderKind::CodexOAuth && account.is_none() {
        return Ok(());
    }
    if choices
        .iter()
        .any(|choice| choice["usable"] == true && account.is_none_or(|id| choice["id"] == id))
    {
        return Ok(());
    }
    let name = match kind {
        ProviderKind::GitHubCopilot => "GitHub Copilot",
        ProviderKind::XaiOAuth => "xAI",
        ProviderKind::CodexOAuth => "ChatGPT",
    };
    Err(format!(
        "请先在 CRS 登录可用的 {name} 账号，或重新选择已登录账号。"
    ))
}

fn account_for_save(
    editors: &Editors,
    payload: &Value,
) -> Result<Option<(ProviderKind, Option<String>)>, String> {
    let entries = editors.0.lock().map_err(|_| lock_error())?;
    let edit = entries
        .get(string(payload, "ticket")?)
        .filter(|e| e.created.elapsed() < EDIT_LIFETIME)
        .ok_or("编辑已过期，请重新打开供应商。")?;
    let Some(kind) = account_provider(&edit.row).filter(|_| edit.cloudrelay_base.is_none()) else {
        return Ok(None);
    };
    let id = match payload.get("account") {
        Some(value) => value.as_str().ok_or("账号选择无效。")?.to_owned(),
        None => edit
            .row
            .meta
            .as_ref()
            .and_then(|m| m.managed_account_id_for(kind.as_str()))
            .unwrap_or_default(),
    };
    if id.is_empty() && kind == ProviderKind::CodexOAuth {
        return Ok(None);
    }
    Ok(Some((kind, (!id.is_empty()).then_some(id))))
}

/// Vite exports the actual CRS preset catalog with the desktop application assets.
fn presets(app: &AppHandle) -> Result<Vec<Value>, String> {
    let asset = app
        .asset_resolver()
        .get("codex-provider-presets.json".into())
        .ok_or("供应商预设目录未打包。")?;
    serde_json::from_slice(asset.bytes()).map_err(|_| "供应商预设目录无法读取。".into())
}

fn from_preset(preset: &Value) -> Result<Provider, String> {
    let mut template = preset.clone();
    template["id"] = Uuid::new_v4().to_string().into();
    let mut provider: Provider =
        serde_json::from_value(template).map_err(|_| "供应商预设格式不正确。")?;
    if let Some(endpoints) = preset["endpointCandidates"]
        .as_array()
        .filter(|list| !list.is_empty())
    {
        let meta = provider.meta.get_or_insert_with(Default::default);
        for url in endpoints.iter().filter_map(Value::as_str) {
            meta.custom_endpoints.insert(
                url.into(),
                crate::settings::CustomEndpoint {
                    url: url.into(),
                    added_at: chrono::Utc::now().timestamp_millis(),
                    last_used: None,
                },
            );
        }
    }
    Ok(provider)
}

// The provider JSON row and the provider_endpoints table have independent owners.
fn stored_row_snapshot(row: &Provider) -> Result<Value, String> {
    let mut snapshot = serde_json::to_value(row).map_err(|e| e.to_string())?;
    if let Some(meta) = snapshot["meta"].as_object_mut() {
        meta.remove("custom_endpoints");
    }
    Ok(snapshot)
}

fn endpoint_id(ticket: &str, url: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(ticket);
    hash.update([0]);
    hash.update(url);
    format!("{:x}", hash.finalize())
}

fn endpoint_options(ticket: &str, row: &Provider) -> Vec<Value> {
    let mut urls: Vec<_> = row
        .meta
        .iter()
        .flat_map(|m| m.custom_endpoints.keys())
        .collect();
    urls.sort();
    let mut private_index = 0;
    urls.into_iter()
        .map(|url| {
            let label = if private_url(url) {
                private_index += 1;
                format!("已隐藏的端点 {private_index}")
            } else {
                url.clone()
            };
            json!({"id":endpoint_id(ticket,url),"label":label})
        })
        .collect()
}

fn edit_endpoints(state: &AppState, cache: &Editors, request: &Value) -> Result<Value, String> {
    let ticket = string(request, "ticket")?;
    let mut entries = cache.0.lock().map_err(|_| lock_error())?;
    let edit = entries
        .get_mut(ticket)
        .filter(|e| e.created.elapsed() < EDIT_LIFETIME)
        .ok_or("编辑已过期，请重新打开供应商。")?;
    let existing = edit.stored.is_some();
    if existing {
        let rows = state
            .db
            .get_provider_rows(&AppType::Codex)
            .map_err(|e| e.to_string())?;
        let current = rows
            .get(&edit.row.id)
            .map_err(|e| e.to_string())?
            .ok_or("供应商已删除。")?;
        if Some(stored_row_snapshot(current)?) != edit.stored {
            return Err("供应商已在另一窗口更改，请重新读取后保存。".into());
        }
        edit.row
            .meta
            .get_or_insert_with(Default::default)
            .custom_endpoints = current
            .meta
            .as_ref()
            .map(|m| m.custom_endpoints.clone())
            .unwrap_or_default();
    }
    if edit.cloudrelay_base.is_some()
        || codex_direct::is_official(&edit.row)
        || edit.row.uses_managed_account_auth()
    {
        return Err("此供应商的地址由 CloudRelay 或账号管理。".into());
    }
    let endpoints = &mut edit
        .row
        .meta
        .get_or_insert_with(Default::default)
        .custom_endpoints;
    match string(request, "action")? {
        "add" => {
            let parsed = url::Url::parse(string(request, "url")?.trim())
                .map_err(|_| "请输入有效的 HTTP 或 HTTPS 地址。")?;
            if !matches!(parsed.scheme(), "http" | "https") || !parsed.has_host() {
                return Err("请输入有效的 HTTP 或 HTTPS 地址。".into());
            }
            let url = parsed.as_str().trim_end_matches('/').to_owned();
            if !endpoints.contains_key(&url) {
                if existing {
                    ProviderService::add_custom_endpoint(
                        state,
                        AppType::Codex,
                        &edit.row.id,
                        url.clone(),
                    )
                    .map_err(|_| "保存候选端点失败，请刷新后重试。")?;
                }
                endpoints.insert(
                    url.clone(),
                    crate::settings::CustomEndpoint {
                        url,
                        added_at: chrono::Utc::now().timestamp_millis(),
                        last_used: None,
                    },
                );
            }
        }
        "remove" => {
            let id = string(request, "id")?;
            // Re-read today's membership and resolve the ticket-scoped identifier.
            // A reordered or removed private URL can never select another endpoint.
            if let Some(url) = endpoints
                .keys()
                .find(|url| endpoint_id(ticket, url) == id)
                .cloned()
            {
                if existing {
                    ProviderService::remove_custom_endpoint(
                        state,
                        AppType::Codex,
                        &edit.row.id,
                        url.clone(),
                    )
                    .map_err(|_| "删除候选端点失败，请刷新后重试。")?;
                }
                endpoints.remove(&url);
            }
        }
        _ => return Err("不支持的候选端点操作。".into()),
    }
    Ok(json!({"status":"ok","endpointOptions":endpoint_options(ticket,&edit.row)}))
}

fn new_provider() -> Provider {
    Provider::with_id(
        Uuid::new_v4().to_string(),
        String::new(),
        json!({
            "auth": {},
            "config": "model_provider = \"custom\"\nmodel = \"\"\n\n[model_providers.custom]\nname = \"Custom\"\nbase_url = \"\"\nwire_api = \"responses\"\n"
        }),
        None,
    )
}

fn load_editor(
    state: &AppState,
    cache: &Editors,
    data: &Value,
    preset: Option<Provider>,
) -> Result<Value, String> {
    let stored = data
        .get("id")
        .and_then(Value::as_str)
        .map(|id| {
            state
                .db
                .get_provider_rows(&AppType::Codex)
                .map_err(|err| err.to_string())?
                .get(id)
                .map_err(|err| err.to_string())?
                .cloned()
                .ok_or_else(|| "供应商已删除。".to_owned())
        })
        .transpose()?;
    let duplicate = data["duplicate"].as_bool() == Some(true);
    let stored = if duplicate {
        let mut source = stored.ok_or("请选择要复制的供应商。")?;
        if codex_direct::is_official(&source)
            || source.uses_managed_account_auth()
            || source.meta.as_ref().is_some_and(|m| m.cloudrelay.is_some())
        {
            return Err("此供应商的账号绑定由 CRS 管理。".into());
        }
        source.id = Uuid::new_v4().to_string();
        source.name = format!("{}（副本）", source.name);
        source.sort_index = None;
        source.created_at = None;
        source.in_failover_queue = false;
        Some(source)
    } else {
        stored
    };
    let original = stored
        .as_ref()
        .filter(|_| !duplicate)
        .map(stored_row_snapshot)
        .transpose()?;
    let row = stored.or(preset).unwrap_or_else(new_provider);
    let scope: Option<CloudRelayEditScope> =
        serde_json::from_value(data.get("scope").cloned().unwrap_or(Value::Null))
            .map_err(|_| "不支持的供应商范围。")?;
    let official = codex_direct::is_official(&row);
    let category = if official {
        Some("official")
    } else {
        row.category.as_deref()
    };
    let managed = row.meta.as_ref().is_some_and(|m| m.cloudrelay.is_some());
    let scope = managed.then(|| {
        scope.unwrap_or_else(|| {
            crate::services::cloudrelay::providers::save::current_scope(&AppType::Codex)
        })
    });
    let view = ProviderService::editor_view_with_meta_scoped(
        state,
        AppType::Codex,
        &row.settings_config,
        category,
        original.as_ref().map(|_| row.id.as_str()),
        row.meta.as_ref(),
        scope,
    )
    .map_err(|e| e.to_string())?;
    let displayed = view.cloudrelay_provider.as_ref().unwrap_or(&row);
    let mut meta = Value::Object(editable_meta(displayed)?);
    mask_values(&mut meta, "");
    let ticket = Uuid::new_v4().to_string();
    let config = view.settings["config"].as_str().unwrap_or("");
    let public = public_toml(config)?;
    let binding = account_provider(&row).filter(|_| !managed);
    let account = binding.and_then(|kind| row.meta.as_ref()?.managed_account_id_for(kind.as_str()));
    let endpoint_snapshot = meta["custom_endpoints"].clone();
    let result = json!({"endpointOptions":endpoint_options(&ticket, &row),"endpointsPersisted":original.is_some(),
        "accountProvider":binding.map(ProviderKind::as_str), "account":account, "status":"ok","ticket":ticket,"id":row.id,"name":displayed.name,"notes":displayed.notes,
        "websiteUrl":displayed.website_url,"icon":displayed.icon,"iconColor":displayed.icon_color,"category":displayed.category,
        "managed":managed, "scope":scope, "official":official, "accountManaged":row.uses_managed_account_auth(),
        "hasKey":crate::codex_config::extract_codex_api_key(view.settings.get("auth"),Some(config)).is_some(),
        "basic":basic_config(&public)?, "config":public, "metadata":meta, "catalog":view.settings.get("modelCatalog")});
    let mut edits = cache.0.lock().map_err(|_| lock_error())?;
    edits.retain(|_, edit| edit.created.elapsed() < EDIT_LIFETIME);
    if edits.len() >= MAX_EDITORS {
        if let Some(oldest) = edits
            .iter()
            .min_by_key(|(_, e)| e.created)
            .map(|(k, _)| k.clone())
        {
            edits.remove(&oldest);
        }
    }
    edits.insert(
        ticket,
        Edit {
            created: Instant::now(),
            row,
            stored: original,
            base: view.settings,
            scope,
            cloudrelay_base: view.cloudrelay_provider,
            endpoint_snapshot,
        },
    );
    Ok(result)
}

fn save(state: &AppState, edits: &Editors, data: &Value) -> Result<Value, String> {
    let id = string(data, "ticket")?;
    let mut entries = edits.0.lock().map_err(|_| lock_error())?;
    let edit = entries
        .get(id)
        .filter(|e| e.created.elapsed() < EDIT_LIFETIME)
        .ok_or("编辑已过期，请重新打开供应商。")?;
    let stored = state
        .db
        .get_provider_by_id(&edit.row.id, &AppType::Codex)
        .map_err(|e| e.to_string())?
        .as_ref()
        .map(stored_row_snapshot)
        .transpose()?;
    if edit.stored != stored {
        return Err("供应商已在另一窗口更改，请重新读取后保存。".into());
    }
    let mut row = edit.cloudrelay_base.as_ref().unwrap_or(&edit.row).clone();
    row.name = string(data, "name")?.trim().to_owned();
    if row.name.is_empty() {
        return Err("请输入供应商名称。".into());
    }
    row.notes = data.get("notes").and_then(Value::as_str).map(str::to_owned);
    row.website_url = data
        .get("websiteUrl")
        .and_then(Value::as_str)
        .map(str::to_owned);
    row.icon = data.get("icon").and_then(Value::as_str).map(str::to_owned);
    row.icon_color = data
        .get("iconColor")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if let Some(category) = data.get("category") {
        let category = category.as_str().ok_or("分类格式不正确。")?;
        if codex_direct::is_official(&row)
            || row.uses_managed_account_auth()
            || edit.cloudrelay_base.is_some()
            || ![
                "",
                "third_party",
                "aggregator",
                "cn_official",
                "cloud_provider",
                "local",
            ]
            .contains(&category)
        {
            return Err("此分类由 CRS 管理。".into());
        }
        row.category = (!category.is_empty()).then(|| category.to_owned());
    }
    row.settings_config = edit.base.clone();
    let original_config = edit.base["config"].as_str().unwrap_or("");
    let merged = merge_toml(original_config, string(data, "config")?)?;
    let mut merged = apply_basic_config(original_config, &merged, data.get("basic"))?;
    if (edit.cloudrelay_base.is_some()
        || codex_direct::is_official(&row)
        || row.uses_managed_account_auth())
        && basic_config(original_config)?["baseUrl"] != basic_config(&merged)?["baseUrl"]
    {
        return Err("此供应商的地址由 CloudRelay 或账号管理。".into());
    }
    let provided_key = data
        .get("apiKey")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty());
    let clear_key = data["clearKey"].as_bool() == Some(true);
    if provided_key.is_some() || clear_key {
        if codex_direct::is_official(&row)
            || row.uses_managed_account_auth()
            || row.meta.as_ref().is_some_and(|m| m.cloudrelay.is_some())
        {
            return Err("这张卡的认证由账号或 CloudRelay 管理。".into());
        }
        // Normalize legacy TOML keys into the same auth field used by the CRS form.
        let mut config: toml_edit::DocumentMut =
            merged.parse().map_err(|_| "Codex TOML 格式不正确。")?;
        config.remove("experimental_bearer_token");
        let route = config
            .get("model_provider")
            .and_then(toml_edit::Item::as_str)
            .unwrap_or("custom")
            .to_owned();
        if let Some(table) = config
            .get_mut("model_providers")
            .and_then(|item| item.get_mut(&route))
            .and_then(toml_edit::Item::as_table_like_mut)
        {
            table.remove("experimental_bearer_token");
        }
        merged = config.to_string();
        if row.settings_config["auth"].is_null() {
            row.settings_config["auth"] = json!({});
        }
        let auth = row.settings_config["auth"]
            .as_object_mut()
            .ok_or("此卡不支持直接编辑 API Key。")?;
        if let Some(key) = provided_key {
            auth.insert("OPENAI_API_KEY".into(), key.into());
        } else {
            auth.remove("OPENAI_API_KEY");
        }
    }
    row.settings_config["config"] = merged.into();
    if let Some(catalog) = data.get("catalog") {
        if catalog.is_null() {
            if let Some(settings) = row.settings_config.as_object_mut() {
                settings.remove("modelCatalog");
            }
        } else {
            let models = catalog["models"]
                .as_array()
                .ok_or("模型目录需要 models 数组。")?;
            if models.iter().any(|item| {
                item["model"]
                    .as_str()
                    .is_none_or(|name| name.trim().is_empty())
            }) {
                return Err("每条模型目录记录都需要模型名称。".into());
            }
            if let Some(review) = catalog["autoReviewModel"]
                .as_str()
                .filter(|id| !id.is_empty())
            {
                if !models.iter().any(|model| model["model"] == review) {
                    return Err("审批模型必须列在当前模型目录中。".into());
                }
            }
            row.settings_config["modelCatalog"] = catalog.clone();
        }
    }
    let submitted = data["metadata"]
        .as_object()
        .ok_or("高级参数必须是 JSON 对象。")?;
    if submitted
        .keys()
        .any(|key| !META_KEYS.contains(&key.as_str()))
    {
        return Err("含有非供应商参数。".into());
    }
    let mut meta = serde_json::to_value(&row.meta)
        .map_err(|e| e.to_string())?
        .as_object()
        .cloned()
        .unwrap_or_default();
    for key in META_KEYS {
        if *key == "custom_endpoints" {
            if submitted
                .get(*key)
                .is_some_and(|v| v != &edit.endpoint_snapshot)
            {
                return Err("请在候选端点列表中编辑地址。".into());
            }
            if edit.stored.is_some() {
                meta.remove(*key);
            }
            continue;
        }
        if let Some(next) = submitted.get(*key) {
            let mut value = next.clone();
            unmask(&mut value, meta.get(*key))?;
            meta.insert((*key).into(), value);
        } else {
            meta.remove(*key);
        }
    }
    row.meta = if meta.is_empty() {
        None
    } else {
        Some(serde_json::from_value(Value::Object(meta)).map_err(|_| "高级参数格式不正确。")?)
    };
    let kind = account_provider(&edit.row).filter(|_| edit.cloudrelay_base.is_none());
    let default_binding = edit.stored.is_none()
        && matches!(
            kind,
            Some(ProviderKind::GitHubCopilot | ProviderKind::XaiOAuth)
        );
    if data.get("account").is_some() || default_binding {
        let kind = kind.ok_or("此供应商不使用托管账号。")?;
        let id = data
            .get("account")
            .map(|v| v.as_str().ok_or("账号选择无效。"))
            .transpose()?
            .unwrap_or("");
        let meta = row.meta.get_or_insert_with(Default::default);
        meta.github_account_id = None;
        meta.auth_binding = if kind == ProviderKind::CodexOAuth && id.is_empty() {
            None
        } else {
            Some(AuthBinding {
                source: AuthBindingSource::ManagedAccount,
                auth_provider: Some(kind.as_str().into()),
                account_id: (!id.is_empty()).then(|| id.to_owned()),
            })
        };
        if kind == ProviderKind::CodexOAuth {
            row.settings_config["auth"] = json!({});
        }
    }
    let editor = EditorSave {
        base: edit.base.clone(),
        draft: edit
            .stored
            .is_none()
            .then(|| edit.row.settings_config.clone()),
        on_conflict: serde_json::from_value(
            data.get("onConflict").cloned().unwrap_or(json!("refuse")),
        )
        .map_err(|_| "不支持的冲突处理方式。")?,
        cloudrelay_base: edit.cloudrelay_base.clone(),
        cloudrelay_scope: edit.scope,
        native_model_id: None,
    };
    if edit.stored.is_none() {
        ProviderService::add_from_editor(state, AppType::Codex, row, true, Some(editor))
    } else {
        ProviderService::update_from_editor(
            state,
            AppType::Codex,
            Some(&edit.row.id),
            row,
            Some(editor),
        )
    }
    .map_err(|err| err.to_string())?;
    let provider_id = edit.row.id.clone();
    entries.remove(id);
    Ok(json!({"status":"ok","id":provider_id}))
}

pub(super) async fn request(app: &AppHandle, route: &str, payload: Value) -> Result<Value, String> {
    let state = app.state::<AppState>();
    match route {
        "/providers/list" => {
            let current = commands::get_current_provider(app.state(), "codex".into()).await?;
            let rows = commands::get_providers(app.state(), "codex".into()).await?;
            let providers: Vec<_> = rows.values().map(|p| json!({"id":p.id,"name":p.name,"category":p.category,"official":codex_direct::is_official(p),"accountManaged":p.uses_managed_account_auth(),"managed":p.meta.as_ref().is_some_and(|m|m.cloudrelay.is_some())})).collect();
            Ok(json!({"status":"ok","providers":providers,"current":current}))
        }
        "/providers/edit" | "/providers/commit" => {
            let save_request = route.ends_with("/commit");
            if save_request {
                if let Some((kind, account)) = account_for_save(&app.state::<Editors>(), &payload)?
                {
                    check_account_choice(
                        kind,
                        account.as_deref(),
                        &account_choices(app, kind).await?,
                    )?;
                }
            }
            let new_card = !save_request && payload.get("id").is_none();
            let templates = if new_card { presets(app)? } else { Vec::new() };
            let preset = payload
                .get("preset")
                .map(|value| {
                    let index = value
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or("供应商预设无效。")?;
                    from_preset(templates.get(index).ok_or("供应商预设不存在。")?)
                })
                .transpose()?;
            let selected = payload.get("preset").cloned();
            let handle = app.clone();
            let mut result = tauri::async_runtime::spawn_blocking(move || {
                let state = handle.state::<AppState>();
                let editors = handle.state::<Editors>();
                if save_request {
                    save(&state, &editors, &payload)
                } else {
                    load_editor(&state, &editors, &payload, preset)
                }
            })
            .await
            .map_err(|err| err.to_string())??;
            if new_card {
                result["presets"] = templates
                    .iter()
                    .map(|preset| preset["name"].clone())
                    .collect();
                result["preset"] = selected.unwrap_or(Value::Null);
            }
            if !save_request {
                if let Some(kind) = result["accountProvider"]
                    .as_str()
                    .and_then(ProviderKind::from_key)
                {
                    result["accounts"] = json!(account_choices(app, kind).await?);
                }
            }
            if save_request {
                let _ = app.emit("codex-desktop-providers-changed", ());
                crate::tray::refresh_tray_menu(app);
            }
            Ok(result)
        }
        "/providers/endpoints" => {
            let handle = app.clone();
            let result = tauri::async_runtime::spawn_blocking(move || {
                edit_endpoints(
                    &handle.state::<AppState>(),
                    &handle.state::<Editors>(),
                    &payload,
                )
            })
            .await
            .map_err(|e| e.to_string())??;
            let _ = app.emit("codex-desktop-providers-changed", ());
            Ok(result)
        }
        "/providers/switch" => {
            let id = string(&payload, "id")?;
            let result = commands::switch_provider(app.clone(), "codex".into(), id.into()).await?;
            crate::tray::emit_switched(app, &AppType::Codex, id);
            crate::tray::refresh_tray_menu(app);
            let _ = app.emit("cloudrelay-status-changed", ());
            Ok(json!({"status":"ok","result":result}))
        }
        "/providers/delete" => {
            commands::delete_provider(state, "codex".into(), string(&payload, "id")?.into())
                .await?;
            let _ = app.emit("codex-desktop-providers-changed", ());
            crate::tray::refresh_tray_menu(app);
            Ok(json!({"status":"ok"}))
        }
        "/providers/test" => {
            let result = commands::stream_check_provider(
                state,
                app.state(),
                "codex".into(),
                string(&payload, "id")?.into(),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(json!({"status":"ok","success":result.success,"message":result.message}))
        }
        "/providers/models" => {
            let row = state
                .db
                .get_provider_by_id(string(&payload, "id")?, &AppType::Codex)
                .map_err(|e| e.to_string())?
                .ok_or("供应商已删除。")?;
            if row
                .meta
                .as_ref()
                .is_some_and(|meta| meta.cloudrelay.is_some())
            {
                let models =
                    commands::cloudrelay_get_provider_models(state, "codex".into(), row.id).await?;
                return Ok(json!({"status":"ok","models":models}));
            }
            if let Some(kind) = account_provider(&row) {
                let account = row
                    .meta
                    .as_ref()
                    .and_then(|meta| meta.managed_account_id_for(kind.as_str()));
                let models = match kind {
                    ProviderKind::GitHubCopilot => {
                        let options = match account {
                            Some(id) => {
                                commands::copilot_get_models_for_account(id, app.state()).await?
                            }
                            None => commands::copilot_get_models(app.state()).await?,
                        };
                        json!(options.models)
                    }
                    ProviderKind::XaiOAuth => {
                        json!(commands::get_xai_oauth_models(account, app.state()).await?)
                    }
                    ProviderKind::CodexOAuth => {
                        json!(commands::get_codex_oauth_models(account, app.state()).await?)
                    }
                };
                return Ok(json!({"status":"ok","models":models}));
            }
            let config = row.settings_config["config"].as_str().unwrap_or("");
            let base = basic_config(config)?["baseUrl"]
                .as_str()
                .filter(|url| !url.is_empty())
                .ok_or("这张卡需要先填写供应商地址。")?
                .to_owned();
            let key = crate::codex_config::extract_codex_api_key(
                row.settings_config.get("auth"),
                Some(config),
            )
            .unwrap_or_default();
            let parsed = table(config)?;
            let route = parsed
                .get("model_provider")
                .and_then(Value::as_str)
                .unwrap_or("custom");
            let mut headers: std::collections::BTreeMap<String, String> = parsed
                .get("model_providers")
                .and_then(|p| p.get(route))
                .and_then(|p| p.get("http_headers"))
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
                .collect();
            let meta = row.meta.as_ref();
            if let Some(overrides) = meta.and_then(|m| m.local_proxy_request_overrides.as_ref()) {
                headers.extend(overrides.headers.clone());
            }
            let models = commands::fetch_models_for_config(
                base,
                key,
                row.meta.as_ref().and_then(|m| m.is_full_url),
                None,
                meta.and_then(|m| m.custom_user_agent.clone()),
                meta.and_then(|m| m.api_format.clone()),
                Some(headers),
            )
            .await?;
            Ok(json!({"status":"ok","models":models}))
        }
        _ => Err("不支持的供应商操作。".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CONFIG: &str = "model_provider='custom'\nmodel='test'\n[model_providers.custom]\nbase_url='https://api.example/v1'\nhttp_headers={Authorization='stored-secret'}\n[mcp_servers.other]\ncommand='owner-tool'\n";
    #[test]
    fn provider_editor_preserves_saved_credentials_and_unrelated_native_configuration() {
        let shown = public_toml(CONFIG).unwrap();
        assert!(!shown.contains("stored-secret") && !shown.contains("owner-tool"));
        assert_eq!(merge_toml(CONFIG, &shown).unwrap(), CONFIG);
        let changed = shown.replace("\"test\"", "\"next\"");
        let merged = merge_toml(CONFIG, &changed).unwrap();
        assert!(merged.contains("stored-secret") && merged.contains("owner-tool"));
        assert_eq!(table(&merged).unwrap()["model"], "next");
        assert!(merge_toml(CONFIG, &format!("{shown}\n[hooks]\nvalue=true")).is_err());
    }
    #[test]
    fn renaming_a_provider_carries_its_private_fields_comments_and_saved_headers() {
        let base = concat!(
            "model_provider = 'first'
",
            "model = 'm' # keep model note
",
            "[model_providers.first]
",
            "name = 'First' # keep route note
",
            "base_url = 'https://first.invalid'
",
            "http_headers = { Authorization = 'private' }
",
            "[model_providers.first.aws]
",
            "region = 'eu-west-1'
",
            "[model_providers.other]
",
            "name = 'Second'
"
        );
        let edit = public_toml(base)
            .unwrap()
            .replace("first", "renamed")
            .replace("\"m\"", "\"n\"");
        let updated = merge_toml(base, &edit).unwrap();
        let fields = table(&updated).unwrap();
        assert_eq!(
            fields["model_providers"]["renamed"]["aws"]["region"],
            "eu-west-1"
        );
        assert_eq!(
            fields["model_providers"]["renamed"]["http_headers"]["Authorization"],
            "private"
        );
        assert!(updated.contains("# keep route note") && updated.contains("# keep model note"));
        assert_eq!(fields["model_providers"]["other"]["name"], "Second");
        assert!(merge_toml(base, &edit.replace("renamed", "other")).is_err());
    }

    #[test]
    fn custom_endpoint_map_keys_do_not_disclose_private_urls() {
        let mut value = json!({"custom_endpoints":{"https://example.invalid?secret=private":{"url":"https://example.invalid?secret=private","addedAt":3},"https://safe.invalid":{"url":"https://safe.invalid","addedAt":1}}});
        let original = value["custom_endpoints"].as_object().unwrap();
        let mapping = private_endpoint_keys(original);
        mask_values(&mut value, "");
        assert!(!value.to_string().contains("private"));
        assert_eq!(value["custom_endpoints"][&mapping[0].0]["url"], MASK);
        assert_eq!(
            value["custom_endpoints"]["https://safe.invalid"]["url"],
            "https://safe.invalid"
        );
    }

    #[test]
    fn simple_fields_round_trip_legacy_urls_and_keep_hidden_headers() {
        let merged = apply_basic_config(
            CONFIG,
            CONFIG,
            Some(&json!({"model":"edited","headers":{"Authorization":MASK,"x-extra":"fixture"}})),
        )
        .unwrap();
        let basic = basic_config(&merged).unwrap();
        assert_eq!(basic["model"], "edited");
        assert_eq!(
            basic["headers"],
            json!({"Authorization":"stored-secret","x-extra":"fixture"})
        );
        assert!(merged.contains("owner-tool"));
        assert!(apply_basic_config(CONFIG, &merged, Some(&json!({"model":"conflict"}))).is_err());
        let legacy = "openai_base_url='https://old.example/v1'
";
        let unsaved = apply_basic_config(
            legacy,
            legacy,
            Some(&json!({"baseUrl":"https://new.example/v1"})),
        )
        .unwrap();
        assert_eq!(
            table(&unsaved).unwrap()["openai_base_url"],
            "https://new.example/v1"
        );
    }

    #[test]
    #[serial_test::serial]
    fn desktop_presets_keep_endpoints_across_create_edit_duplicate_and_separate_manager_changes() {
        let home = crate::test_support::TempUserHome::new();
        let _env =
            crate::test_support::EnvVars::new().set("CODEX_HOME", home.path().join(".codex"));
        crate::settings::reload_settings().unwrap();
        let state = AppState::new(std::sync::Arc::new(
            crate::database::Database::memory().unwrap(),
        ));
        let editors = Editors::default();
        let private_url = "https://secret-user:fixture-password@private.invalid/v1";
        let second_private = "https://older.invalid/v1?token=fixture-token";
        let public_url = "https://primary.invalid/v1";
        let extra_url = "https://new.invalid/v1";
        let unrelated = "https://external.invalid/v1";
        let preset = from_preset(&json!({
            "name":"Preset fixture","category":"third_party",
            "settingsConfig":{"auth":{},"config":CONFIG},
            "endpointCandidates":[private_url, public_url]
        }))
        .unwrap();
        let draft = load_editor(&state, &editors, &json!({}), Some(preset)).unwrap();
        assert!(!draft.to_string().contains("fixture-password"));
        save(
            &state,
            &editors,
            &json!({"ticket":draft["ticket"],"name":draft["name"],
            "config":draft["config"],"metadata":draft["metadata"],"apiKey":"fixture-key"}),
        )
        .unwrap();
        let id = draft["id"].as_str().unwrap();
        let view = load_editor(&state, &editors, &json!({"id":id}), None).unwrap();
        assert_eq!(
            view["metadata"]["custom_endpoints"]
                .as_object()
                .map(Map::len),
            Some(2)
        );
        assert!(!view.to_string().contains("fixture-password"));
        let options = view["endpointOptions"].as_array().unwrap();
        let private_id = &options
            .iter()
            .find(|item| item["label"] != public_url)
            .unwrap()["id"];
        ProviderService::add_custom_endpoint(&state, AppType::Codex, id, second_private.into())
            .unwrap();
        ProviderService::add_custom_endpoint(&state, AppType::Codex, id, unrelated.into()).unwrap();
        let action = |op: &str, extra: Value| {
            let mut payload = json!({"action":op,"ticket":view["ticket"]});
            payload
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            edit_endpoints(&state, &editors, &payload)
        };
        let remove = action("remove", json!({"id":private_id})).unwrap();
        assert!(!remove.to_string().contains("fixture-token"));
        assert!(!remove.to_string().contains("fixture-password"));
        action("add", json!({"url":format!("{extra_url}/")})).unwrap();
        action("add", json!({"url":extra_url})).unwrap();
        // The provider form and the endpoint membership have separate save paths.
        let mut metadata = view["metadata"].clone();
        metadata.as_object_mut().unwrap().remove("custom_endpoints");
        let args = json!({"ticket":view["ticket"], "name":"Updated fixture","config":view["config"],"metadata":metadata});
        save(&state, &editors, &args).unwrap();
        let saved = ProviderService::get_custom_endpoints(&state, AppType::Codex, id).unwrap();
        let urls: std::collections::HashSet<_> = saved.iter().map(|e| e.url.as_str()).collect();
        assert_eq!(
            urls,
            std::collections::HashSet::from([public_url, extra_url, second_private, unrelated])
        );
        let copy = load_editor(&state, &editors, &json!({"id":id,"duplicate":true}), None).unwrap();
        assert!(!copy.to_string().contains("fixture-token"));
        let removed = &copy["endpointOptions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["label"] == extra_url)
            .unwrap()["id"];
        edit_endpoints(
            &state,
            &editors,
            &json!({"ticket":copy["ticket"],"action":"remove","id":removed}),
        )
        .unwrap();
        save(&state,&editors,&json!({"ticket":copy["ticket"],"name":"Copied fixture","config":copy["config"],"metadata":{}})).unwrap();
        let saved = ProviderService::get_custom_endpoints(
            &state,
            AppType::Codex,
            copy["id"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(
            saved
                .iter()
                .map(|e| e.url.as_str())
                .collect::<std::collections::HashSet<_>>(),
            std::collections::HashSet::from([public_url, second_private, unrelated])
        );
        assert_eq!(
            ProviderService::get_custom_endpoints(&state, AppType::Codex, id)
                .unwrap()
                .len(),
            4
        );
        let changed = load_editor(&state, &editors, &json!({"id":id}), None).unwrap();
        let mut tampered = changed["metadata"].clone();
        tampered["custom_endpoints"] = json!({});
        let err=save(&state,&editors,&json!({"ticket":changed["ticket"],"name":changed["name"],"config":changed["config"],"metadata":tampered})).unwrap_err();
        assert!(err.contains("候选端点"));
    }

    #[test]
    fn managed_presets_require_a_usable_account_and_official_native_login_stays_available() {
        let valid = json!({"id":"ready","usable":true});
        let expired = json!({"id":"expired","usable":false});
        for provider in [ProviderKind::GitHubCopilot, ProviderKind::XaiOAuth] {
            assert!(check_account_choice(provider, None, &[]).is_err());
            assert!(check_account_choice(provider, None, std::slice::from_ref(&expired)).is_err());
            assert!(check_account_choice(provider, None, std::slice::from_ref(&valid)).is_ok());
            assert!(check_account_choice(
                provider,
                Some("expired"),
                &[valid.clone(), expired.clone()]
            )
            .is_err());
        }
        assert!(check_account_choice(ProviderKind::CodexOAuth, None, &[]).is_ok());
        assert!(check_account_choice(ProviderKind::CodexOAuth, Some("ready"), &[valid]).is_ok());
        assert!(
            check_account_choice(ProviderKind::CodexOAuth, Some("expired"), &[expired]).is_err()
        );
    }

    #[test]
    #[serial_test::serial]
    fn desktop_editor_creates_updates_duplicates_and_detects_concurrent_manager_changes() {
        let _home = crate::test_support::TempUserHome::new();
        let _env =
            crate::test_support::EnvVars::new().set("CODEX_HOME", _home.path().join(".codex"));
        crate::settings::reload_settings().unwrap();
        let state = AppState::new(std::sync::Arc::new(
            crate::database::Database::memory().unwrap(),
        ));
        let cache = Editors::default();
        let view = load_editor(&state, &cache, &json!({}), None).unwrap();
        let args = json!({
            "ticket":view["ticket"],"name":"Desktop fixture","config":view["config"],
            "basic":{"model":"fixture-model","baseUrl":"https://fixture.invalid/v1"},
            "metadata":{"billingMultiplier":"1.5","apiFormat":"openai_responses"},
            "catalog":{"models":[{"model":"fixture-model","displayName":"Fixture"}]},
            "apiKey":"fixture-only"
        });
        save(&state, &cache, &args).unwrap();
        assert!(save(&state, &cache, &args).is_err());
        let id = view["id"].as_str().unwrap();
        let row = state
            .db
            .get_provider_by_id(id, &AppType::Codex)
            .unwrap()
            .unwrap();
        assert_eq!(
            row.settings_config["modelCatalog"]["models"][0]["model"],
            "fixture-model"
        );
        assert_eq!(row.meta.unwrap().billing_multiplier.as_deref(), Some("1.5"));
        let view = load_editor(&state, &cache, &json!({"id":id}), None).unwrap();
        assert_eq!(view["basic"]["baseUrl"], "https://fixture.invalid/v1");
        assert_eq!(view["hasKey"], true);
        assert!(!view.to_string().contains("fixture-only"));
        let mut update = json!({"ticket":view["ticket"],"name":"Changed","config":view["config"],"metadata":{},"catalog":null});
        let stale = load_editor(&state, &cache, &json!({"id":id}), None).unwrap();
        save(&state, &cache, &update).unwrap();
        update["ticket"] = stale["ticket"].clone();
        assert!(save(&state, &cache, &update)
            .unwrap_err()
            .contains("另一窗口"));
        let row = state
            .db
            .get_provider_by_id(id, &AppType::Codex)
            .unwrap()
            .unwrap();
        assert!(row.settings_config.get("modelCatalog").is_none());
        assert_eq!(
            row.settings_config["auth"]["OPENAI_API_KEY"],
            "fixture-only"
        );
        let copy = load_editor(&state, &cache, &json!({"id":id,"duplicate":true}), None).unwrap();
        assert_ne!(copy["id"], id);
        assert!(!copy.to_string().contains("fixture-only"));
        save(&state,&cache,&json!({"ticket":copy["ticket"],"name":copy["name"],"config":copy["config"],"metadata":copy["metadata"]})).unwrap();
        let row = state
            .db
            .get_provider_by_id(copy["id"].as_str().unwrap(), &AppType::Codex)
            .unwrap()
            .unwrap();
        assert_eq!(
            row.settings_config["auth"]["OPENAI_API_KEY"],
            "fixture-only"
        );
    }
}
