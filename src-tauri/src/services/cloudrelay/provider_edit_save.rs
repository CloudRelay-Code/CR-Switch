//! 受管供应商编辑的校验、增量合并和持久提交目标。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::*;
use crate::database::Database;
use crate::provider::{
    CloudRelayEditScope, CloudRelayEditSegment, CloudRelayFieldEdit, CloudRelayLocalEdits,
};
use crate::services::provider::{ConflictPolicy, EditorSave, ProviderService};

pub(crate) const EDITOR_PLACEHOLDER_KEY: &str = "cloudrelay-managed-credential";

/// 写入引擎恢复所需的完整脱敏目标，凭据始终通过原 placement pin 解析。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct EditTarget {
    pub(crate) provider: Provider,
    pub(crate) placements: Vec<Placement>,
}

impl PartialEq for EditTarget {
    fn eq(&self, other: &Self) -> bool {
        serde_json::to_value(self).ok() == serde_json::to_value(other).ok()
    }
}

impl EditTarget {
    pub(crate) fn commit(&self, db: &Database, app: &AppType) -> Result<(), AppError> {
        if self
            .placements
            .iter()
            .any(|row| row.app_id != app.as_str() || row.projection.id != self.provider.id)
        {
            return Err(AppError::InvalidInput(
                "CloudRelay 编辑提交目标身份无效".into(),
            ));
        }
        crate::mode::operation::failpoint::hit("cloudrelay:before-db")?;
        db.save_provider(app, &self.provider)?;
        if !self.placements.is_empty() {
            crate::mode::operation::failpoint::hit("cloudrelay:before-placements")?;
            edit_placements(|rows| {
                for placement in &self.placements {
                    rows.insert(
                        placement_slot(app, &self.provider.id, placement.kind),
                        placement.clone(),
                    );
                }
            })?;
        }
        Ok(())
    }

    pub(crate) fn native_pair(
        &self,
        state: &AppState,
        app: &AppType,
    ) -> Result<Option<(Provider, Provider)>, AppError> {
        let Some(next) = self
            .placements
            .iter()
            .find(|row| row.kind == PlacementKind::Direct)
        else {
            return Ok(None);
        };
        let previous = placements()?
            .remove(&placement_slot(
                app,
                &self.provider.id,
                PlacementKind::Direct,
            ))
            .ok_or(CloudRelayError::StaleSession)?;
        let previous_secret = resolve_pinned(&state.cloudrelay, &previous)?;
        let next_secret = resolve_pinned(&state.cloudrelay, next)?;
        Ok(Some((
            hydrate(app, &previous.projection, &previous_secret)?,
            hydrate(app, &next.projection, &next_secret)?,
        )))
    }
}

fn source_projection(
    state: &AppState,
    app: &AppType,
    saved: &Provider,
    scope: CloudRelayEditScope,
) -> Result<(Provider, Option<String>), AppError> {
    let catalog = state.cloudrelay.catalog();
    let rows = placements()?;
    let kind = if scope == CloudRelayEditScope::Route {
        PlacementKind::Route
    } else {
        PlacementKind::Direct
    };
    let applied = rows
        .get(&placement_slot(app, &saved.id, kind))
        .filter(|_| !app.spec().manual_setup);
    let fallback = || {
        applied.map_or_else(
            || (saved.clone(), catalog.model_base_url.clone()),
            |row| (row.projection.clone(), Some(row.model_base_url.clone())),
        )
    };
    let Some(key) = catalog_key(state, &catalog, saved) else {
        return Ok(fallback());
    };
    let cached = state
        .cloudrelay
        .model_cache
        .entries
        .lock_recover()
        .get(&saved.id)
        .cloned();
    let selected = compatible_models_for_provider(
        app,
        &catalog,
        key,
        cached.as_ref().map(|entry| &entry.models),
        kind == PlacementKind::Route,
        Some(saved),
    );
    let Ok(mut selected) = selected else {
        return Ok(fallback());
    };
    if let Some(protocol) = applied
        .and_then(|row| managed_meta(&row.projection))
        .and_then(|meta| meta.protocol)
        .filter(|protocol| *protocol != selected.protocol)
    {
        let Some((platform, cache)) = key.platform.as_deref().zip(cached.as_ref()) else {
            return Ok(fallback());
        };
        let Some(list) = cache.models.get(model_catalog_path(platform, protocol)) else {
            return Ok(fallback());
        };
        let matching: Vec<_> = list
            .iter()
            .filter(|model| compatibility::match_model(app, platform, protocol, model))
            .cloned()
            .collect();
        if matching.is_empty() {
            return Ok(fallback());
        }
        selected.protocol = protocol;
        selected.models = matching;
        selected.from_saved = false;
    }
    let base = applied
        .map(|row| row.model_base_url.as_str())
        .or(catalog.model_base_url.as_deref());
    let Some(base) = base else {
        return Ok(fallback());
    };
    let mut source = selected.project(app, &saved.id, key, base, Some(saved));
    source.created_at = saved.created_at;
    source.sort_index = saved.sort_index;
    source
        .meta
        .get_or_insert_with(Default::default)
        .live_config_managed = saved
        .meta
        .as_ref()
        .and_then(|meta| meta.live_config_managed);
    Ok((source, Some(base.to_owned())))
}

fn catalog_key<'a>(
    state: &AppState,
    catalog: &'a CloudRelayCatalog,
    saved: &Provider,
) -> Option<&'a CloudRelayKey> {
    let account = catalog.account.as_ref()?;
    let id = managed_meta(saved)?.key_id.as_deref()?;
    (saved.id == card_id(state.cloudrelay.account_origin(), &account.id, id))
        .then(|| catalog.keys.iter().find(|key| key.id == id))
        .flatten()
}

pub(crate) fn current_scope(app: &AppType) -> CloudRelayEditScope {
    if !app.spec().additive && crate::mode::current::is_proxy(app) {
        CloudRelayEditScope::Route
    } else {
        CloudRelayEditScope::Direct
    }
}

pub(crate) fn editor_projection(
    state: &AppState,
    app: &AppType,
    saved: &Provider,
    scope: CloudRelayEditScope,
) -> Result<Provider, AppError> {
    let (mut source, base) = source_projection(state, app, saved, scope)?;
    if managed_meta(saved).is_some_and(|meta| meta.detached) {
        source = retain_projection(&source, None, "detached");
    }
    apply_projection(app, source, saved, scope, base.as_deref())
}

pub(crate) fn preview_config(app: &AppType, provider: &Provider) -> Result<Value, AppError> {
    Ok(hydrate(app, provider, EDITOR_PLACEHOLDER_KEY)?.settings_config)
}

fn semantic_settings(app: &AppType, settings: &Value) -> Result<Value, AppError> {
    if !settings.is_object() {
        return Err(AppError::InvalidInput(
            "CloudRelay 供应商配置必须是对象".into(),
        ));
    }
    let mut value = settings.clone();
    if matches!(app, AppType::Codex | AppType::GrokBuild) {
        let text = settings.get("config").and_then(Value::as_str).unwrap_or("");
        let parsed: toml::Value = text
            .parse()
            .map_err(|error| AppError::InvalidInput(format!("CloudRelay TOML 配置无效 {error}")))?;
        value["config"] =
            serde_json::to_value(parsed).map_err(|source| AppError::JsonSerialize { source })?;
    }
    Ok(value)
}

fn connection_field(name: &str) -> bool {
    let normalized: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect();
    matches!(
        normalized.as_str(),
        "apikey"
            | "apitoken"
            | "authtoken"
            | "authorization"
            | "auth"
            | "authheader"
            | "token"
            | "accesstoken"
            | "refreshtoken"
            | "baseurl"
            | "url"
            | "endpoint"
            | "envkey"
            | "keyenv"
            | "apikeyenv"
            | "apikeyhelper"
            | "oauth"
            | "bearertoken"
            | "experimentalbearertoken"
            | "hasbearertokenprovider"
            | "claudecodeoauthtoken"
            | "claudecodeoauthrefreshtoken"
            | "claudecodeoauthscopes"
            | "claudecodeapikeyhelperttlms"
            | "awsauthrefresh"
            | "awscredentialexport"
            | "gcpauthrefresh"
            | "awsaccesskeyid"
            | "awssecretaccesskey"
            | "awssessiontoken"
            | "googleapplicationcredentials"
            | "requiresopenaiauth"
            | "xapikey"
            | "xgoogapikey"
            | "anthropiccustomheaders"
    ) || normalized.ends_with("apikey")
        || normalized.ends_with("authtoken")
        || normalized.ends_with("baseurl")
}

fn managed_connection_field(app: &AppType, name: &str) -> bool {
    if app.spec().manual_setup {
        return name != "model";
    }
    connection_field(name)
}

pub(crate) fn is_credential_header(name: &str) -> bool {
    let normalized: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect();
    connection_field(name)
        || matches!(
            normalized.as_str(),
            "host" | "cookie" | "proxyauthorization"
        )
}

fn connection_parents(app: &AppType, value: &Value) -> Vec<Vec<String>> {
    let mut parents: Vec<Vec<String>> = match app {
        AppType::Claude | AppType::ClaudeDesktop => vec![vec![], vec!["env".into()]],
        AppType::Gemini => vec![vec!["env".into()]],
        AppType::Agy => vec![
            vec!["env".into()],
            vec!["gateway".into()],
            vec!["liveConfig".into(), "gateway".into()],
        ],
        AppType::Codex => vec![vec!["auth".into()], vec!["config".into()]],
        AppType::GrokBuild => vec![],
        AppType::OpenCode | AppType::Mcode | AppType::Dsh | AppType::ZCode => {
            vec![vec!["options".into()]]
        }
        AppType::Kimi => vec![
            vec!["provider".into()],
            vec!["provider".into(), "env".into()],
        ],
        AppType::Copilot => vec![vec!["provider".into()]],
        _ => vec![vec![]],
    };
    let model_table = match app {
        AppType::Codex => Some("model_providers"),
        AppType::GrokBuild => Some("model"),
        _ => None,
    };
    if let Some(table) = model_table {
        if let Some(entries) = value
            .get("config")
            .and_then(|config| config.get(table))
            .and_then(Value::as_object)
        {
            parents.extend(
                entries
                    .keys()
                    .map(|id| vec!["config".into(), table.into(), id.clone()]),
            );
        }
    }
    if matches!(
        app,
        AppType::Pi | AppType::Omp | AppType::OpenClaw | AppType::WorkBuddy
    ) {
        if let Some(models) = value.get("models").and_then(Value::as_array) {
            parents.extend((0..models.len()).map(|index| vec!["models".into(), index.to_string()]));
        }
    }
    parents
}

fn connection_pointer(path: &[String]) -> String {
    path.iter().fold(String::new(), |mut pointer, key| {
        pointer.push('/');
        pointer.push_str(&key.replace('~', "~0").replace('/', "~1"));
        pointer
    })
}

const CONNECTION_HEADER_TABLES: &[&str] = &[
    "headers",
    "http_headers",
    "httpHeaders",
    "custom_headers",
    "customHeaders",
    "env_http_headers",
];

/// 只剥离受管连接节点，MCP、工具和其他高级配置中的地址可以正常编辑。
pub(crate) fn strip_managed_connection(app: &AppType, value: &mut Value) {
    if app == &AppType::Codex {
        if let Some(auth) = value.get_mut("auth") {
            *auth = json!({});
        }
    }
    for parent in connection_parents(app, value) {
        if let Some(object) = value
            .pointer_mut(&connection_pointer(&parent))
            .and_then(Value::as_object_mut)
        {
            object.retain(|name, _| !managed_connection_field(app, name));
            for name in CONNECTION_HEADER_TABLES {
                if let Some(headers) = object.get_mut(*name).and_then(Value::as_object_mut) {
                    headers.retain(|name, _| !is_credential_header(name));
                }
            }
        }
    }
}

pub(crate) fn restore_managed_connection(
    app: &AppType,
    source: &Value,
    edited: &mut Value,
) -> Result<(), AppError> {
    let source = semantic_settings(app, source)?;
    if !edited.is_object() {
        return Err(AppError::InvalidInput(
            "CloudRelay 供应商配置必须是对象".into(),
        ));
    }
    if app == &AppType::GrokBuild {
        restore_grok_model_connection(&source, edited);
    }
    if connection_fields(app, &source) != connection_fields(app, edited) {
        return Err(connection_edit_error());
    }
    Ok(())
}

fn restore_grok_model_connection(source: &Value, edited: &mut Value) {
    let selected = source
        .pointer("/config/models/default")
        .and_then(Value::as_str);
    let profiles = source.pointer("/config/model").and_then(Value::as_object);
    let connection = selected
        .and_then(|id| profiles.and_then(|profiles| profiles.get(id)))
        .or_else(|| profiles.and_then(|profiles| profiles.values().next()))
        .and_then(Value::as_object);
    if let (Some(connection), Some(models)) = (
        connection,
        edited
            .pointer_mut("/config/model")
            .and_then(Value::as_object_mut),
    ) {
        for (id, model) in models {
            if profiles.is_some_and(|profiles| profiles.contains_key(id)) {
                continue;
            }
            let Some(model) = model.as_object_mut() else {
                continue;
            };
            for (name, value) in connection.iter().filter(|(name, _)| connection_field(name)) {
                model.insert(name.clone(), value.clone());
            }
        }
    }
}

pub(crate) fn connection_snapshot(app: &AppType, settings: &Value) -> Result<Value, AppError> {
    let value = semantic_settings(app, settings)?;
    serde_json::to_value(connection_fields(app, &value))
        .map_err(|source| AppError::JsonSerialize { source })
}

fn connection_fields(app: &AppType, value: &Value) -> BTreeMap<String, BTreeSet<String>> {
    let mut snapshot: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    if app == &AppType::Codex {
        if let Some(auth) = value.get("auth").and_then(Value::as_object) {
            let meaningful: serde_json::Map<_, _> = auth
                .iter()
                .filter(|(_, value)| !value.is_null() && value.as_str() != Some(""))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            if !meaningful.is_empty() {
                snapshot
                    .entry("auth".into())
                    .or_default()
                    .insert(Value::Object(meaningful).to_string());
            }
        }
    }
    for parent in connection_parents(app, value) {
        let node = value.pointer(&connection_pointer(&parent));
        let Some(object) = node.and_then(Value::as_object) else {
            continue;
        };
        let mut scope = parent.clone();
        if scope.len() == 3 && scope[0] == "config" {
            scope[2] = "*".into();
        } else if scope.len() == 2 && scope[0] == "models" {
            scope[1] = "*".into();
        }
        let scope = connection_pointer(&scope);
        for (name, field) in object {
            if managed_connection_field(app, name) && !field.is_null() && field.as_str() != Some("")
            {
                snapshot
                    .entry(format!("{scope}/{name}"))
                    .or_default()
                    .insert(field.to_string());
            }
            if CONNECTION_HEADER_TABLES.contains(&name.as_str()) {
                if let Some(headers) = field.as_object() {
                    for (header, content) in headers
                        .iter()
                        .filter(|(header, _)| is_credential_header(header))
                    {
                        if !content.is_null() && content.as_str() != Some("") {
                            snapshot
                                .entry(format!("{scope}/{name}/{header}"))
                                .or_default()
                                .insert(content.to_string());
                        }
                    }
                }
            }
        }
    }
    snapshot
}

fn connection_edit_error() -> AppError {
    AppError::InvalidInput("CloudRelay API Key 和服务地址由账号同步管理，请保留连接字段".into())
}

pub(crate) fn connection_identity(provider: &Provider) -> Result<Value, AppError> {
    let source = serde_json::to_value(&provider.meta)
        .map_err(|source| AppError::JsonSerialize { source })?;
    let mut identity = serde_json::Map::new();
    for key in [
        "custom_endpoints",
        "endpointAutoSelect",
        "isFullUrl",
        "authKind",
        "authBinding",
        "apiKeyField",
        "githubAccountId",
        "providerType",
    ] {
        if let Some(value) = source.get(key) {
            if matches!(key, "endpointAutoSelect" | "isFullUrl") && value.as_bool() == Some(false) {
                continue;
            }
            identity.insert(key.into(), value.clone());
        }
    }
    Ok(Value::Object(identity))
}

fn validate_connection(
    app: &AppType,
    before: &Provider,
    edited: &Provider,
) -> Result<(), AppError> {
    if before.id != edited.id {
        return Err(AppError::InvalidInput(
            "CloudRelay 供应商 ID 由账号同步管理".into(),
        ));
    }
    if connection_snapshot(app, &before.settings_config)?
        != connection_snapshot(app, &edited.settings_config)?
    {
        return Err(connection_edit_error());
    }
    let old = connection_identity(before)?;
    let new = connection_identity(edited)?;
    for key in [
        "custom_endpoints",
        "endpointAutoSelect",
        "isFullUrl",
        "authKind",
        "authBinding",
        "apiKeyField",
        "githubAccountId",
        "providerType",
    ] {
        if old.get(key) != new.get(key) {
            return Err(AppError::InvalidInput(format!(
                "CloudRelay {key} 由账号同步管理"
            )));
        }
    }
    for name in edited
        .meta
        .as_ref()
        .and_then(|meta| meta.local_proxy_request_overrides.as_ref())
        .into_iter()
        .flat_map(|overrides| overrides.headers.keys())
    {
        if is_credential_header(name) {
            return Err(AppError::InvalidInput(format!(
                "CloudRelay 认证请求头 {name} 由账号同步管理"
            )));
        }
    }
    Ok(())
}

fn resolve_conflicts(
    app: &AppType,
    before: &Provider,
    edited: &Provider,
    latest: &Provider,
    delta: &mut CloudRelayLocalEdits,
    policy: ConflictPolicy,
) -> Result<(), AppError> {
    let before = edits::editable_provider_value(app, before)?;
    let edited = edits::editable_provider_value(app, edited)?;
    let latest = edits::editable_provider_value(app, latest)?;
    let resolve = |changes: &mut Vec<CloudRelayFieldEdit>| -> Result<(), AppError> {
        let accepted = policy.resolve(Path::new("cloudrelay-provider"), changes, |change| {
            let path = edits::field_path(change);
            let old = edits::field_value(&before, path);
            let mine = edits::field_value(&edited, path);
            let current = edits::field_value(&latest, path);
            (current != old && current != mine).then(|| format!("{path:?}"))
        })?;
        *changes = accepted.into_iter().cloned().collect();
        Ok(())
    };
    resolve(&mut delta.fields)?;
    for fields in delta.scoped_fields.values_mut() {
        resolve(fields)?;
    }
    Ok(())
}

pub(crate) fn save_from_editor(
    state: &AppState,
    app: &AppType,
    original_id: Option<&str>,
    mut draft: Provider,
    editor: Option<EditorSave>,
) -> Result<bool, AppError> {
    let id = original_id.unwrap_or(&draft.id).to_owned();
    let _switch = if app.spec().manual_setup {
        None
    } else {
        Some(futures::executor::block_on(
            crate::mode::controller::lock_settled(state, app),
        )?)
    };
    let _publication = lock_publication(state);
    let existing = state
        .db
        .get_provider_by_id(&id, app)?
        .ok_or(CloudRelayError::StaleSession)?;
    if managed_meta(&existing).is_none() || draft.id != id {
        return Err(AppError::InvalidInput(
            "CloudRelay 供应商身份不可修改".into(),
        ));
    }
    let scope = editor
        .as_ref()
        .and_then(|editor| editor.cloudrelay_scope)
        .unwrap_or_else(|| current_scope(app));
    let mut before = editor
        .as_ref()
        .and_then(|editor| editor.cloudrelay_base.clone())
        .unwrap_or_else(|| existing.clone());
    if let Some(editor) = &editor {
        before.settings_config = editor.base.clone();
    }
    if before.id != id {
        return Err(AppError::InvalidInput("CloudRelay 编辑快照身份无效".into()));
    }
    validate_connection(app, &before, &draft)?;
    if app == &AppType::WorkBuddy
        && draft
            .settings_config
            .get("models")
            .and_then(Value::as_array)
            .is_none_or(|models| models.len() != 1)
    {
        return Err(AppError::InvalidInput(
            "CloudRelay WorkBuddy 供应商需要配置一个模型".into(),
        ));
    }
    if let Some(model) = editor
        .as_ref()
        .and_then(|editor| editor.native_model_id.as_deref())
    {
        if app != &AppType::Codebuddy
            || model.trim().is_empty()
            || model.chars().any(char::is_control)
        {
            return Err(AppError::InvalidInput("CloudRelay 原生模型 ID 无效".into()));
        }
        draft
            .meta
            .get_or_insert_with(Default::default)
            .cloudrelay
            .get_or_insert_with(Default::default)
            .native_model = Some(model.trim().into());
    }
    let mut delta = edits::diff_provider(app, &before, &draft, scope)?;
    let mut latest = editor_projection(state, app, &existing, scope)?;
    if editor.is_some()
        && matches!(
            app,
            AppType::Claude | AppType::Codex | AppType::Gemini | AppType::GrokBuild | AppType::Agy
        )
    {
        let view = ProviderService::editor_view_with_meta_locked(
            state,
            app.clone(),
            &existing.settings_config,
            existing.category.as_deref(),
            Some(&existing.id),
            existing.meta.as_ref(),
            Some(scope),
        )?;
        latest = view.cloudrelay_provider.unwrap_or(latest);
        latest.settings_config = view.settings;
    }
    resolve_conflicts(
        app,
        &before,
        &draft,
        &latest,
        &mut delta,
        editor
            .as_ref()
            .map_or(ConflictPolicy::Refuse, |editor| editor.on_conflict),
    )?;
    let mut accepted = edits::apply_delta(app, &latest, &delta, scope)?;
    derive_model(app, &mut accepted)?;
    let (source, base) = source_projection(state, app, &existing, scope)?;
    let current_edits = managed_meta(&existing)
        .and_then(|meta| meta.local_edits.as_ref())
        .cloned()
        .unwrap_or_default();
    // Transport and model identity change the underlying defaults. Copilot's
    // fitted output depends on a user setting, so compare edits to the catalog
    // output and fit the generated value later when applying the projection.
    let mut merge_source = source.clone();
    if *app != AppType::Copilot {
        rebase_model_defaults(app, &mut merge_source, &accepted);
    }
    let mut merged = edits::merge_edit_delta(app, &merge_source, &current_edits, &delta, scope)?;
    let omitted = take_generated_opencode_variants(app, &mut merge_source, &accepted, &merged);
    if !omitted.is_empty() {
        preserve_explicit_opencode_variants(&mut merge_source, &accepted, &mut delta, omitted);
        merged = edits::merge_edit_delta(app, &merge_source, &current_edits, &delta, scope)?;
    }
    let mut holder = existing.clone();
    holder
        .meta
        .get_or_insert_with(Default::default)
        .cloudrelay
        .get_or_insert_with(Default::default)
        .local_edits = Some(merged);
    let mut effective = apply_projection(app, source, &holder, scope, base.as_deref())?;
    let catalog = state.cloudrelay.catalog();
    if let Some(key) = catalog_key(state, &catalog, &existing) {
        let allowed = key_protocols(app, &catalog, key, scope == CloudRelayEditScope::Route)
            .map_err(|reason| AppError::Config(reason_code(reason)))?;
        let format = applied_format(&effective).ok_or(CloudRelayError::InvalidResponse)?;
        if !allowed
            .iter()
            .any(|protocol| protocol.route_format() == format)
        {
            return Err(AppError::InvalidInput(
                "CloudRelay API 格式与客户端或 Key 不兼容".into(),
            ));
        }
    }
    ProviderService::validate_provider_settings(
        app,
        &hydrate(app, &effective, EDITOR_PLACEHOLDER_KEY)?,
    )?;
    if app.spec().manual_setup {
        state.db.save_provider(app, &effective)?;
        return Ok(true);
    }
    let rows = placements()?;
    let mut next = Vec::new();
    for row in rows
        .values()
        .filter(|row| row.app_id == app.as_str() && row.projection.id == id)
    {
        let scope = if row.kind == PlacementKind::Route {
            CloudRelayEditScope::Route
        } else {
            CloudRelayEditScope::Direct
        };
        let mut updated = row.clone();
        let (source, base) = source_projection(state, app, &existing, scope)?;
        updated.projection = apply_projection(app, source, &holder, scope, base.as_deref())?;
        next.push(updated);
    }
    let effective_scope = if let Some(placement) = next
        .iter()
        .find(|row| row.kind == PlacementKind::Route)
        .or_else(|| next.first())
    {
        effective = placement.projection.clone();
        if placement.kind == PlacementKind::Route {
            CloudRelayEditScope::Route
        } else {
            CloudRelayEditScope::Direct
        }
    } else {
        scope
    };
    if let Some(meta) = managed_meta(&existing).filter(|meta| meta.detached) {
        let reason = meta
            .activation_disabled_reason
            .as_deref()
            .unwrap_or("detached");
        let retained = retain_projection(&effective, None, reason);
        effective = edits::apply_provider(app, retained, &holder, effective_scope)?;
        derive_model(app, &mut effective)?;
    } else if let Some(reason) =
        managed_meta(&existing).and_then(|meta| meta.activation_disabled_reason.clone())
    {
        if let Some(meta) = effective
            .meta
            .as_mut()
            .and_then(|meta| meta.cloudrelay.as_mut())
        {
            meta.activation_disabled_reason = Some(reason);
        }
    }
    let target = EditTarget {
        provider: effective.clone(),
        placements: next,
    };
    crate::services::provider::apply_cloudrelay_edit_live(
        state,
        app,
        &existing,
        &effective,
        &target,
        editor.as_ref(),
        editor
            .as_ref()
            .map(|_| (&latest.settings_config, &accepted.settings_config)),
    )?;
    Ok(true)
}

fn rebase_model_defaults(app: &AppType, source: &mut Provider, effective: &Provider) -> bool {
    if *app == AppType::Copilot {
        return model_projection::fit_copilot_output_defaults(
            &mut source.settings_config,
            &effective.settings_config,
        );
    }
    let (Some(original), Some(effective)) = (managed_meta(source), managed_meta(effective)) else {
        return false;
    };
    if *app == AppType::Codebuddy {
        let previous = original.native_model.clone();
        return previous
            .filter(|id| Some(id) != effective.native_model.as_ref())
            .is_some_and(|id| {
                model_projection::clear_codebuddy_model_defaults(&mut source.settings_config, &id)
            });
    }
    let Some((from, to)) = original
        .protocol
        .zip(effective.protocol)
        .filter(|(from, to)| from != to)
    else {
        return false;
    };
    let platform = original.platform.clone();
    model_projection::refresh_protocol_defaults(
        app,
        &mut source.settings_config,
        platform.as_deref(),
        from,
        to,
    )
}

fn take_generated_opencode_variants(
    app: &AppType,
    source: &mut Provider,
    effective: &Provider,
    local: &CloudRelayLocalEdits,
) -> Vec<(String, Value)> {
    use CloudRelayEditSegment::Key;

    if *app != AppType::OpenCode {
        return Vec::new();
    }
    let Some(protocol) = managed_meta(effective).and_then(|meta| meta.protocol) else {
        return Vec::new();
    };
    let Some(models) = source
        .settings_config
        .get_mut("models")
        .and_then(Value::as_object_mut)
    else {
        return Vec::new();
    };
    let mut omitted = Vec::new();
    for edit in &local.fields {
        let [Key { key: config }, Key { key: collection }, Key { key: id }, Key { key: field }] =
            edits::field_path(edit)
        else {
            continue;
        };
        if config != "settingsConfig"
            || collection != "models"
            || !matches!(field.as_str(), "reasoning" | "reasoning_options")
        {
            continue;
        }
        let Some(row) = models.get_mut(id).and_then(Value::as_object_mut) else {
            continue;
        };
        if row.get("variants").is_some_and(|variants| {
            model_projection::keyed_model(app, protocol, id, "").get("variants") == Some(variants)
        }) {
            omitted.extend(
                row.remove("variants")
                    .map(|variants| (id.clone(), variants)),
            );
        }
    }
    omitted
}

fn preserve_explicit_opencode_variants(
    merge_source: &mut Provider,
    accepted: &Provider,
    delta: &mut CloudRelayLocalEdits,
    omitted: Vec<(String, Value)>,
) {
    for (id, generated) in omitted {
        let path = ["settingsConfig", "models", &id, "variants"]
            .map(|key| CloudRelayEditSegment::Key { key: key.into() });
        let before = delta.fields.len();
        delta
            .fields
            .retain(|edit| !edits::field_path(edit).starts_with(&path));
        if delta.fields.len() == before {
            continue;
        }
        // The accepted map includes unchanged fields that disappeared from the merge baseline.
        let edit = match edits::field_value(&accepted.settings_config, &path[1..]) {
            Some(variants) => CloudRelayFieldEdit::Set {
                path: path.into(),
                value: variants.clone(),
            },
            None => {
                // Compare an explicit deletion to the catalog so it survives an option reset.
                merge_source.settings_config["models"][&id]["variants"] = generated;
                CloudRelayFieldEdit::Remove { path: path.into() }
            }
        };
        delta.fields.push(edit);
    }
}

pub(super) fn apply_projection(
    app: &AppType,
    mut source: Provider,
    saved: &Provider,
    scope: CloudRelayEditScope,
    model_base_url: Option<&str>,
) -> Result<Provider, AppError> {
    let original = managed_meta(&source).and_then(|meta| meta.protocol);
    if app == &AppType::Claude {
        include_claude_role_models(&mut source, saved, scope)?;
    }
    let mut provider = edits::apply_provider(app, source.clone(), saved, scope)?;
    derive_model(app, &mut provider)?;
    let rebased = rebase_model_defaults(app, &mut source, &provider);
    let omitted = managed_meta(saved)
        .and_then(|meta| meta.local_edits.as_ref())
        .is_some_and(|edits| {
            !take_generated_opencode_variants(app, &mut source, &provider, edits).is_empty()
        });
    if rebased || omitted {
        provider = edits::apply_provider(app, source, saved, scope)?;
        derive_model(app, &mut provider)?;
    }
    let protocol = managed_meta(&provider).and_then(|meta| meta.protocol);
    if let Some((protocol, model_base_url)) = protocol
        .filter(|protocol| Some(*protocol) != original)
        .zip(model_base_url)
    {
        let platform = managed_meta(&provider)
            .and_then(|meta| meta.platform.as_deref())
            .unwrap_or_default();
        let base = compatibility::endpoint_base(model_base_url, platform, protocol);
        let versioned = format!("{base}{}", protocol.version());
        let settings = &mut provider.settings_config;
        match app {
            AppType::Claude | AppType::ClaudeDesktop => {
                settings["env"]["ANTHROPIC_BASE_URL"] = json!(if protocol == Protocol::Messages {
                    &base
                } else {
                    &versioned
                });
            }
            AppType::Gemini | AppType::Agy => {
                settings["env"]["GOOGLE_GEMINI_BASE_URL"] = json!(base)
            }
            AppType::OpenCode | AppType::Mcode | AppType::Dsh | AppType::ZCode => {
                settings["options"]["baseURL"] = json!(versioned)
            }
            AppType::OpenClaw | AppType::Pi | AppType::Omp | AppType::Cursor => {
                settings["baseUrl"] = json!(versioned)
            }
            AppType::Kimi => settings["provider"]["base_url"] = json!(versioned),
            AppType::Copilot => settings["provider"]["baseUrl"] = json!(versioned),
            AppType::Hermes => settings["base_url"] = json!(versioned),
            AppType::Codex | AppType::GrokBuild => {
                let mut document: toml_edit::DocumentMut = settings["config"]
                    .as_str()
                    .unwrap_or_default()
                    .parse()
                    .map_err(|error| {
                        AppError::InvalidInput(format!("CloudRelay TOML 配置无效 {error}"))
                    })?;
                let (table, id) = if app == &AppType::Codex {
                    (
                        "model_providers",
                        document
                            .get("model_provider")
                            .and_then(toml_edit::Item::as_str),
                    )
                } else {
                    (
                        "model",
                        document
                            .get("models")
                            .and_then(|models| models.get("default"))
                            .and_then(toml_edit::Item::as_str),
                    )
                };
                let id = id.map(str::to_owned).ok_or_else(connection_edit_error)?;
                let entry = document
                    .get_mut(table)
                    .and_then(|tables| tables.get_mut(&id))
                    .and_then(toml_edit::Item::as_table_like_mut)
                    .ok_or_else(connection_edit_error)?;
                entry.insert("base_url", toml_edit::value(versioned));
                settings["config"] = json!(document.to_string());
            }
            AppType::WorkBuddy | AppType::Codebuddy => {}
        }
    }
    Ok(provider)
}

fn include_claude_role_models(
    source: &mut Provider,
    saved: &Provider,
    scope: CloudRelayEditScope,
) -> Result<(), AppError> {
    let Some(models) = source
        .meta
        .as_mut()
        .and_then(|meta| meta.stack_models.as_mut())
    else {
        return Ok(());
    };
    let Some(local) = managed_meta(saved).and_then(|meta| meta.local_edits.as_ref()) else {
        return Ok(());
    };
    // 旧卡可能只配置了角色映射。先把它们补进站点目录，再重放用户对目录的编辑和删除。
    let mut mapped = json!({"settingsConfig": {"env": source.settings_config.get("env")}});
    for edit in local
        .fields
        .iter()
        .chain(local.scoped_fields.get(&scope).into_iter().flatten())
    {
        if matches!(edits::field_path(edit),
            [CloudRelayEditSegment::Key { key: settings }, CloudRelayEditSegment::Key { key: env }, ..]
                if settings == "settingsConfig" && env == "env")
        {
            edits::apply_field(&mut mapped, edit)?;
        }
    }

    for (priority, role_model) in
        crate::mode::stack::claude_mapped_models(&mapped["settingsConfig"])
            .into_iter()
            .enumerate()
    {
        let index = match models.iter().position(|entry| {
            crate::proxy::model_mapper::strip_one_m_suffix_for_upstream(&entry.model).trim()
                == role_model.model
        }) {
            Some(index) => {
                let entry = &mut models[index];
                if role_model.display_name.is_some() {
                    entry.display_name = role_model.display_name;
                }
                entry.one_m |= role_model.one_m;
                index
            }
            None => {
                models.push(role_model);
                models.len() - 1
            }
        };
        if priority == 0 {
            models[..=index].rotate_right(1);
        }
    }
    Ok(())
}

pub(crate) fn derive_model(app: &AppType, provider: &mut Provider) -> Result<(), AppError> {
    let config = &provider.settings_config;
    let format = match app {
        AppType::OpenCode => match config.get("npm").and_then(Value::as_str) {
            Some("@ai-sdk/anthropic") => Some(Protocol::Messages),
            Some("@ai-sdk/openai") => Some(Protocol::Responses),
            Some("@ai-sdk/openai-compatible") => Some(Protocol::Chat),
            Some("@ai-sdk/google") => Some(Protocol::Gemini),
            _ => None,
        },
        AppType::Pi | AppType::Omp | AppType::OpenClaw | AppType::Dsh | AppType::Mcode => {
            match config.get("api").and_then(Value::as_str) {
                Some("anthropic-messages") => Some(Protocol::Messages),
                Some("openai-responses") => Some(Protocol::Responses),
                Some("openai-completions") => Some(Protocol::Chat),
                Some("google-generative-ai") => Some(Protocol::Gemini),
                _ => None,
            }
        }
        AppType::ZCode => match config.get("kind").and_then(Value::as_str) {
            Some("anthropic") => Some(Protocol::Messages),
            Some("openai") => Some(Protocol::Responses),
            Some("openai-compatible") => Some(Protocol::Chat),
            _ => None,
        },
        AppType::Kimi => match config.pointer("/provider/type").and_then(Value::as_str) {
            Some("anthropic") => Some(Protocol::Messages),
            Some("openai_responses") => Some(Protocol::Responses),
            Some("openai") => Some(Protocol::Chat),
            Some("google-genai") => Some(Protocol::Gemini),
            _ => None,
        },
        AppType::Hermes => match config.get("api_mode").and_then(Value::as_str) {
            Some("anthropic_messages") => Some(Protocol::Messages),
            Some("codex_responses") => Some(Protocol::Responses),
            Some("chat_completions") => Some(Protocol::Chat),
            _ => None,
        },
        AppType::Copilot => match config.pointer("/provider/type").and_then(Value::as_str) {
            Some("anthropic") => Some(Protocol::Messages),
            Some("openai")
                if config.pointer("/provider/wireApi").and_then(Value::as_str)
                    == Some("responses") =>
            {
                Some(Protocol::Responses)
            }
            Some("openai") => Some(Protocol::Chat),
            _ => None,
        },
        AppType::Agy => match config
            .pointer("/gateway/wireProtocol")
            .and_then(Value::as_str)
        {
            Some("openai") => Some(Protocol::Chat),
            None | Some("genai") => Some(Protocol::Gemini),
            _ => None,
        },
        _ => match applied_format(provider) {
            Some("anthropic") => Some(Protocol::Messages),
            Some("openai_responses") => Some(Protocol::Responses),
            Some("openai_chat") => Some(Protocol::Chat),
            Some("gemini_native") => Some(Protocol::Gemini),
            _ => None,
        },
    };
    if let Some(protocol) = format {
        let meta = provider.meta.get_or_insert_with(Default::default);
        meta.api_format = Some(protocol.route_format().into());
        meta.cloudrelay
            .get_or_insert_with(Default::default)
            .protocol = Some(protocol);
    }
    let selected = match app {
        AppType::Cursor => {
            let model = config
                .get("model")
                .and_then(Value::as_str)
                .filter(|model| {
                    !model.is_empty()
                        && model.len() <= 256
                        && !model.chars().any(|c| c.is_whitespace() || c.is_control())
                })
                .ok_or_else(|| {
                    AppError::InvalidInput("CloudRelay Cursor model ID is invalid".into())
                })?;
            Some(model.to_owned())
        }
        AppType::WorkBuddy => workbuddy_model(provider),
        AppType::GrokBuild => {
            let doc: toml::Value = provider
                .settings_config
                .get("config")
                .and_then(Value::as_str)
                .unwrap_or("")
                .parse()
                .map_err(|error| AppError::InvalidInput(format!("Grok TOML 配置无效 {error}")))?;
            doc.get("models")
                .and_then(|models| models.get("default"))
                .and_then(toml::Value::as_str)
                .map(str::to_owned)
        }
        _ => None,
    };
    if let Some(model) = selected {
        provider
            .meta
            .get_or_insert_with(Default::default)
            .cloudrelay
            .get_or_insert_with(Default::default)
            .native_model = Some(model);
    }
    Ok(())
}

fn workbuddy_model(provider: &mut Provider) -> Option<String> {
    let edited_model = managed_meta(provider)
        .and_then(|meta| meta.local_edits.as_ref())
        .and_then(|edits| edits.fields.iter().rev().find_map(|edit| {
            let path = edits::field_path(edit);
            if let [CloudRelayEditSegment::Key { key: settings }, CloudRelayEditSegment::Key { key: models }, CloudRelayEditSegment::Model { id, .. }, tail @ ..] = path {
                if settings == "settingsConfig" && models == "models" && (!tail.is_empty() || !matches!(edit, CloudRelayFieldEdit::Remove { .. })) {
                    return Some(id.clone());
                }
            }
            None
        }));
    let models = provider.settings_config.get_mut("models")?.as_array_mut()?;
    let index = edited_model
        .and_then(|id| {
            models
                .iter()
                .position(|model| model.get("id").and_then(Value::as_str) == Some(id.as_str()))
        })
        .unwrap_or(0);
    if models.len() > 1 {
        let selected = models.swap_remove(index);
        *models = vec![selected];
    }
    models.first()?.get("id")?.as_str().map(str::to_owned)
}
