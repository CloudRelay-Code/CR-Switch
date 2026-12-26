#[cfg(test)]
#[path = "provider_tests.rs"]
mod tests;

#[path = "provider_edits.rs"]
pub(crate) mod edits;

#[path = "model_projection.rs"]
mod model_projection;

#[path = "provider_edit_save.rs"]
pub(crate) mod save;

use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::compatibility::{self, ClientCompatibility, Model, Protocol, Reason};
use super::model_parameters;
use super::{CloudRelayCatalog, CloudRelayError, CloudRelayKey, CloudRelayService};
use crate::app_config::AppType;
use crate::error::AppError;
use crate::live::engine::DeviceStore;
use crate::provider::{
    ClaudeDesktopMode, ClaudeDesktopModelRoute, ClaudeStackModel, CloudRelayEditSegment,
    CloudRelayFieldEdit, CloudRelayProviderMeta, Provider, ProviderMeta,
};
use crate::store::AppState;
use crate::sync_utils::MutexExt;

const CATALOG_LIFETIME: Duration = Duration::from_secs(300);

pub(crate) fn managed_meta(provider: &Provider) -> Option<&CloudRelayProviderMeta> {
    provider.meta.as_ref()?.cloudrelay.as_ref()
}

fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub(crate) fn card_id(origin: &str, account_id: &str, key_id: &str) -> String {
    let value = serde_json::to_vec(&(origin, account_id, key_id)).expect("string tuple serializes");
    format!("cr-{}", &digest(&value)[..48])
}

pub(crate) fn reserved_id(id: &str) -> bool {
    id.strip_prefix("cr-")
        .is_some_and(|tail| tail.len() == 48 && tail.bytes().all(|c| c.is_ascii_hexdigit()))
}

fn reason_code(reason: Reason) -> String {
    serde_json::to_value(reason)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "unsupportedProtocol".into())
}

fn key_protocols(
    app: &AppType,
    catalog: &CloudRelayCatalog,
    key: &CloudRelayKey,
    routing: bool,
) -> Result<Vec<Protocol>, Reason> {
    if key
        .expires_at
        .as_deref()
        .and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok())
        .is_some_and(|expiration| expiration <= chrono::Utc::now())
    {
        return Err(Reason::Expired);
    }
    if !catalog.persistent {
        return Err(Reason::CredentialStoreUnavailable);
    }
    compatibility::candidates(
        app,
        key.status == "active",
        key.platform.as_deref(),
        key.claude_code_only,
        key.fallback_group_id.is_some(),
        key.allow_messages_dispatch,
        routing,
    )
}

type ModelsByEndpoint = HashMap<String, Vec<Model>>;

#[derive(Clone)]
struct CachedModels {
    generation: u64,
    managed: bool,
    reference: String,
    group_id: Option<String>,
    obtained: Instant,
    models: ModelsByEndpoint,
}

#[derive(Default)]
pub(crate) struct ModelCache {
    entries: Mutex<HashMap<String, CachedModels>>,
    reconcile: tokio::sync::Mutex<()>,
    publication: Mutex<()>,
}

pub(crate) fn lock_publication(state: &AppState) -> std::sync::MutexGuard<'_, ()> {
    state.cloudrelay.model_cache.publication.lock_recover()
}

fn model_catalog_path(platform: &str, protocol: Protocol) -> &'static str {
    match (platform, protocol) {
        ("antigravity", Protocol::Gemini) => "/antigravity/v1beta/models",
        ("antigravity", Protocol::Messages) => "/antigravity/v1/models",
        (_, Protocol::Gemini) => "/v1beta/models",
        _ => "/v1/models",
    }
}

fn catalog_paths(platform: &str) -> Vec<&'static str> {
    match platform {
        "antigravity" => vec![
            "/antigravity/v1beta/models",
            "/antigravity/v1/models",
            "/v1/models",
        ],
        "gemini" | "composite" => vec!["/v1beta/models", "/v1/models"],
        _ => vec!["/v1/models"],
    }
}

fn compatible_models(
    app: &AppType,
    catalog: &CloudRelayCatalog,
    key: &CloudRelayKey,
    models: Option<&ModelsByEndpoint>,
    routing: bool,
) -> Result<(Protocol, Vec<Model>), Reason> {
    let protocols = key_protocols(app, catalog, key, routing)?;
    let models = models.ok_or(Reason::ModelCatalogUnavailable)?;
    let platform = key.platform.as_deref().ok_or(Reason::Ungrouped)?;
    let mut read_model_list = false;
    for protocol in protocols {
        let Some(list) = models.get(model_catalog_path(platform, protocol)) else {
            continue;
        };
        read_model_list = true;
        let compatible: Vec<_> = list
            .iter()
            .filter(|model| compatibility::match_model(app, platform, protocol, model))
            .cloned()
            .collect();
        if !compatible.is_empty() {
            return Ok((protocol, compatible));
        }
    }
    Err(if read_model_list {
        Reason::NoCompatibleModel
    } else {
        Reason::ModelCatalogUnavailable
    })
}

// A single key can serve both Chat and Responses. The card's default
// transport cannot describe the entire group.
fn cursor_group_models(
    key: &CloudRelayKey,
    catalog: &CloudRelayCatalog,
    discovered: &ModelsByEndpoint,
) -> BTreeMap<String, Protocol> {
    let mut out = BTreeMap::new();
    let Some(platform) = key.platform.as_deref() else {
        return out;
    };
    let Ok(protocols) = key_protocols(&AppType::Cursor, catalog, key, true) else {
        return out;
    };
    for protocol in protocols {
        if let Some(models) = discovered.get(model_catalog_path(platform, protocol)) {
            for model in models {
                if compatibility::match_model(&AppType::Cursor, platform, protocol, model) {
                    out.entry(model.id.clone()).or_insert(protocol);
                }
            }
        }
    }
    out
}

fn local_models(app: &AppType, provider: &Provider) -> Vec<Model> {
    let settings = &provider.settings_config;
    let catalog_models: Option<Vec<_>> = match app {
        AppType::Codex => settings
            .pointer("/modelCatalog/models")
            .and_then(Value::as_array)
            .map(|models| {
                models
                    .iter()
                    .map(|model| {
                        json!({
                            "id": model.get("model"),
                            "displayName": model.get("displayName").or_else(|| model.get("display_name")),
                        })
                    })
                    .collect()
            }),
        AppType::Claude => provider
            .meta
            .as_ref()
            .and_then(|meta| meta.stack_models.as_ref())
            .map(|models| {
                models
                    .iter()
                    .map(|model| json!({"id": model.model, "displayName": model.display_name}))
                    .collect()
            }),
        _ => None,
    };
    if let Some(mut models) = catalog_models {
        // Keep the source's default. Local edits then restore any selected model order or removal.
        if let Some(primary) = managed_meta(provider).and_then(|meta| meta.native_model.as_deref())
        {
            match models.iter().position(|model| model["id"] == primary) {
                Some(index) => models[..=index].rotate_right(1),
                None => models.insert(0, json!({"id": primary})),
            }
        }
        return compatibility::parse_models(&json!({"data": models}));
    }
    let ids: Vec<String> = if let Some(models) = settings.get("models").and_then(Value::as_array) {
        models
            .iter()
            .filter_map(|model| model.get("id").and_then(Value::as_str))
            .map(str::to_owned)
            .collect()
    } else if let Some(models) = settings.get("models").and_then(Value::as_object) {
        models
            .iter()
            .map(|(id, model)| {
                if app == &AppType::Kimi {
                    model.get("model").and_then(Value::as_str).unwrap_or(id)
                } else {
                    id
                }
            })
            .map(str::to_owned)
            .collect()
    } else {
        managed_meta(provider)
            .and_then(|meta| meta.native_model.as_ref())
            .into_iter()
            .cloned()
            .collect()
    };
    compatibility::parse_models(
        &json!({"data":ids.into_iter().map(|id|json!({"id":id})).collect::<Vec<_>>()}),
    )
}

struct CompatibleModelSelection {
    protocol: Protocol,
    models: Vec<Model>,
    from_saved: bool,
}

impl CompatibleModelSelection {
    fn project(
        &self,
        app: &AppType,
        id: &str,
        key: &CloudRelayKey,
        base: &str,
        saved: Option<&Provider>,
    ) -> Provider {
        let mut provider = project(app, id, key, base, self.protocol, &self.models);
        if self.from_saved && app == &AppType::Codebuddy {
            let model_id = self.models[0].id.as_str();
            let has_manual_id = saved
                .and_then(managed_meta)
                .and_then(|meta| meta.local_edits.as_ref())
                .is_some_and(|edits| {
                    edits.fields.iter().any(|edit| {
                        matches!(
                            edit,
                            CloudRelayFieldEdit::Set { path, value }
                            if matches!(path.as_slice(), [CloudRelayEditSegment::Key { key }] if key == "nativeModelId")
                                && value.as_str() == Some(model_id)
                        )
                    })
                });
            if has_manual_id {
                // The saved ID came from an edit rather than a fresh site catalog.
                model_projection::clear_codebuddy_model_defaults(
                    &Default::default(),
                    &mut provider.settings_config,
                    model_id,
                );
            }
        }
        if self.from_saved && app == &AppType::ClaudeDesktop {
            let saved_routes = saved
                .filter(|saved| {
                    managed_meta(saved).and_then(|meta| meta.protocol) == Some(self.protocol)
                })
                .and_then(|saved| saved.meta.as_ref())
                .map(|meta| &meta.claude_desktop_model_routes)
                .filter(|routes| !routes.is_empty());
            if let (Some(routes), Some(meta)) = (saved_routes, provider.meta.as_mut()) {
                // Only fresh discovery can generate a replacement catalogue. Keep every stored
                // alias, label and capability when recovering this transport from local edits.
                meta.claude_desktop_model_routes.clone_from(routes);
            }
        }
        provider
    }
}

fn compatible_models_for_provider(
    app: &AppType,
    catalog: &CloudRelayCatalog,
    key: &CloudRelayKey,
    cached: Option<&CachedModels>,
    routing: bool,
    saved: Option<&Provider>,
) -> Result<CompatibleModelSelection, Reason> {
    let models = cached.map(|entry| &entry.models);
    let reason = match compatible_models(app, catalog, key, models, routing) {
        Ok((protocol, models)) => {
            return Ok(CompatibleModelSelection {
                protocol,
                models,
                from_saved: false,
            })
        }
        Err(reason @ (Reason::NoCompatibleModel | Reason::ModelCatalogUnavailable)) => reason,
        Err(reason) => return Err(reason),
    };
    // A positive, site-managed response (including an empty list) takes
    // precedence over the legacy offline fallback to locally edited names.
    if app.spec().manual_setup
        || cached.is_some_and(|entry| entry.managed)
        || saved
            .and_then(managed_meta)
            .is_some_and(|meta| meta.catalog_fingerprint.is_some())
            && cached.is_none()
    {
        return Err(reason);
    }
    let Some(saved) =
        saved.filter(|saved| managed_meta(saved).is_some_and(|meta| meta.local_edits.is_some()))
    else {
        return Err(reason);
    };
    let models = local_models(app, saved);
    if models.is_empty() {
        return Err(reason);
    }
    let allowed = key_protocols(app, catalog, key, routing)?;
    let protocol = managed_meta(saved)
        .and_then(|meta| meta.protocol)
        .filter(|protocol| allowed.contains(protocol))
        .or_else(|| allowed.first().copied())
        .ok_or(Reason::UnsupportedProtocol)?;
    Ok(CompatibleModelSelection {
        protocol,
        models,
        from_saved: true,
    })
}

// The simple view enters routing even when the current client is direct.
// Reuse routes that need conversion, but never a stale or detached row.
pub(super) fn has_usable_provider(
    state: &AppState,
    catalog: &CloudRelayCatalog,
    app: &AppType,
) -> Result<bool, CloudRelayError> {
    let account = catalog
        .account
        .as_ref()
        .ok_or(CloudRelayError::StaleSession)?;
    let now = chrono::Utc::now();
    let routing = true;
    for key in catalog.keys.iter().filter(|key| key.active_at(now)) {
        let id = card_id(state.cloudrelay.account_origin(), &account.id, &key.id);
        let provider = state
            .db
            .get_provider_by_id(&id, app)
            .map_err(|_| CloudRelayError::SyncFailed)?;
        let Some(meta) = provider.as_ref().and_then(managed_meta) else {
            continue;
        };
        if meta.detached || meta.key_id.as_deref() != Some(key.id.as_str()) {
            continue;
        }
        if let Some(reason) = meta.activation_disabled_reason.as_deref() {
            if reason != "requiresRouting" {
                continue;
            }
        }
        let cache = state.cloudrelay.model_cache.entries.lock_recover();
        let models = cache.get(&id);
        if compatible_models_for_provider(app, catalog, key, models, routing, provider.as_ref())
            .is_ok()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn key_compatibility(
    state: &AppState,
    catalog: &CloudRelayCatalog,
    key: &CloudRelayKey,
    routing_flags: [bool; AppType::ALL.len()],
) -> Vec<ClientCompatibility> {
    let cache = state.cloudrelay.model_cache.entries.lock_recover();
    let provider_id = key.provider_id.as_deref();
    let models = provider_id.and_then(|id| cache.get(id));
    AppType::ALL
        .into_iter()
        .zip(routing_flags)
        .map(|(app, routing)| {
            let saved =
                provider_id.and_then(|id| state.db.get_provider_by_id(id, &app).ok().flatten());
            let reason =
                compatible_models_for_provider(&app, catalog, key, models, routing, saved.as_ref())
                    .err();
            let reason = if !routing
                && reason.is_some()
                && compatible_models_for_provider(&app, catalog, key, models, true, saved.as_ref())
                    .is_ok()
            {
                Some(Reason::RequiresRouting)
            } else {
                reason
            };
            ClientCompatibility {
                app_id: app.as_str().into(),
                compatible: reason.is_none(),
                reason,
            }
        })
        .collect()
}

async fn discover_models(
    cloudrelay: Arc<CloudRelayService>,
    generation: u64,
    id: String,
    key_id: String,
    group_id: Option<String>,
    paths: Vec<&'static str>,
) -> Option<(String, CachedModels)> {
    let credential = cloudrelay.key_for_model_catalog(generation, &key_id).ok()?;
    let old = cloudrelay
        .model_cache
        .entries
        .lock_recover()
        .get(&id)
        .cloned();
    if let Some(old) = old.filter(|entry| {
        entry.generation == generation
            && entry.reference == credential.reference
            && entry.group_id == group_id
            && entry.obtained.elapsed() < CATALOG_LIFETIME
    }) {
        return Some((id, old));
    }
    let mut models = HashMap::new();
    let mut managed = false;
    for path in paths {
        if let Ok(value) = cloudrelay.fetch_model_catalog(&credential, path).await {
            if value
                .get("data")
                .or_else(|| value.get("models"))
                .is_some_and(Value::is_array)
                && value
                    .get("crs_version")
                    .is_none_or(|version| version.as_u64() == Some(1))
            {
                managed |= value.get("crs_version").is_some();
                models.insert(path.to_string(), compatibility::parse_models(&value));
            }
        }
    }
    (!models.is_empty()).then_some((
        id,
        CachedModels {
            generation,
            managed,
            reference: credential.reference,
            group_id,
            obtained: Instant::now(),
            models,
        },
    ))
}

pub(crate) async fn editor_models(
    state: &AppState,
    app: &AppType,
    provider_id: &str,
) -> Result<Vec<crate::services::model_fetch::FetchedModel>, AppError> {
    let provider = state
        .db
        .get_provider_by_id(provider_id, app)?
        .ok_or(CloudRelayError::StaleSession)?;
    let catalog = state.cloudrelay.catalog();
    let account = catalog
        .account
        .as_ref()
        .ok_or(CloudRelayError::StaleSession)?;
    let key = managed_meta(&provider)
        .and_then(|meta| meta.key_id.as_deref())
        .and_then(|id| catalog.keys.iter().find(|key| key.id == id))
        .ok_or(CloudRelayError::StaleSession)?;
    if provider_id != card_id(state.cloudrelay.account_origin(), &account.id, &key.id) {
        return Err(CloudRelayError::StaleSession.into());
    }
    key_protocols(app, &catalog, key, true)
        .map_err(|reason| AppError::Config(reason_code(reason)))?;
    let platform = key
        .platform
        .as_deref()
        .ok_or(CloudRelayError::InvalidResponse)?;
    let (_, cached) = discover_models(
        state.cloudrelay.clone(),
        catalog.generation,
        provider_id.into(),
        key.id.clone(),
        key.group_id.clone(),
        catalog_paths(platform),
    )
    .await
    .ok_or_else(|| AppError::Config(reason_code(Reason::ModelCatalogUnavailable)))?;
    let selected =
        compatible_models_for_provider(app, &catalog, key, Some(&cached), true, Some(&provider))
            .map_err(|reason| AppError::Config(reason_code(reason)))?;
    let managed = cached.managed;
    let _publication = lock_publication(state);
    if state.cloudrelay.catalog().generation != catalog.generation {
        return Err(CloudRelayError::StaleSession.into());
    }
    state
        .cloudrelay
        .model_cache
        .entries
        .lock_recover()
        .insert(provider_id.into(), cached);
    let mut result: Vec<_> = selected
        .models
        .into_iter()
        .map(|model| crate::services::model_fetch::FetchedModel {
            id: model.id,
            owned_by: None,
        })
        .collect();
    // Discovery already de-duplicates managed entries in site priority order.
    if !managed {
        result.sort_by(|first, second| first.id.cmp(&second.id));
        result.dedup_by(|first, second| first.id == second.id);
    }
    Ok(result)
}

pub(crate) async fn reconcile(state: &AppState) -> Result<(), AppError> {
    reconcile_at(state, None).await
}

pub(super) async fn reconcile_at(
    state: &AppState,
    expected_generation: Option<u64>,
) -> Result<(), AppError> {
    let _gate = state.cloudrelay.model_cache.reconcile.lock().await;
    let catalog = state.cloudrelay.catalog();
    if expected_generation.is_some_and(|expected| catalog.generation != expected) {
        return Err(CloudRelayError::StaleSession.into());
    }
    let models = match &catalog.account {
        Some(account) if catalog.persistent => {
            let origin = state.cloudrelay.account_origin();
            let jobs: Vec<_> = catalog
                .keys
                .iter()
                .filter_map(|key| {
                    let platform = key.platform.as_deref()?;
                    AppType::ALL
                        .iter()
                        .any(|app| key_protocols(app, &catalog, key, true).is_ok())
                        .then(|| {
                            discover_models(
                                state.cloudrelay.clone(),
                                catalog.generation,
                                card_id(origin, &account.id, &key.id),
                                key.id.clone(),
                                key.group_id.clone(),
                                catalog_paths(platform),
                            )
                        })
                })
                .collect();
            stream::iter(jobs)
                .buffer_unordered(6)
                .collect::<Vec<_>>()
                .await
                .into_iter()
                .flatten()
                .collect()
        }
        _ => HashMap::new(),
    };

    let store = DeviceStore::for_device();
    loop {
        let pending = {
            let _publication = lock_publication(state);
            if state.cloudrelay.catalog().generation != catalog.generation {
                return Ok(());
            }
            let pending = crate::mode::state::apps_with_pending_cloudrelay_edit(&store)?;
            if pending.is_empty() {
                publish_catalog(state, &catalog, &models)?;
                *state.cloudrelay.model_cache.entries.lock_recover() = models;
                break;
            }
            pending
        };
        // 恢复先拿应用切换锁，再拿 publication。恢复前同步不能用过期行重新生成覆盖。
        for app in pending {
            let _switch = crate::mode::controller::lock_settled(state, &app.parse()?).await?;
        }
    }
    let state = state.clone();
    tokio::task::spawn_blocking(move || refresh_group_placements(&state, &catalog))
        .await
        .map_err(|error| AppError::Message(error.to_string()))?
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum PlacementKind {
    Direct,
    Route,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Placement {
    app_id: String,
    kind: PlacementKind,
    projection: Provider,
    model_base_url: String,
    pin_id: String,
}

type Placements = BTreeMap<String, Placement>;
static PLACEMENTS_LOCK: Mutex<()> = Mutex::new(());

fn placement_needs_group_refresh(row: &Placement, key: &CloudRelayKey) -> bool {
    let Some(previous) = managed_meta(&row.projection) else {
        return false;
    };
    key.group_id.is_some()
        && previous.key_id.as_deref() == Some(key.id.as_str())
        && match &previous.group_id {
            Some(id) => Some(id) != key.group_id.as_ref(),
            None => previous.group_name != key.group_name || previous.platform != key.platform,
        }
}

// Use the same recoverable writer as a managed provider edit. The key and
// trusted base still have to match the installed placement. Incompatible
// groups keep the existing placement and the reason set by publish_catalog.
fn refresh_group_placements(state: &AppState, catalog: &CloudRelayCatalog) -> Result<(), AppError> {
    let (Some(account), Some(base)) = (&catalog.account, &catalog.model_base_url) else {
        return Ok(());
    };
    if !catalog.persistent {
        return Ok(());
    }
    let keys: HashMap<_, _> = catalog
        .keys
        .iter()
        .map(|key| {
            (
                card_id(state.cloudrelay.account_origin(), &account.id, &key.id),
                key,
            )
        })
        .collect();
    let managed_ids: std::collections::HashSet<_> = state
        .cloudrelay
        .model_cache
        .entries
        .lock_recover()
        .iter()
        .filter(|(_, cached)| cached.managed)
        .map(|(id, _)| id.clone())
        .collect();
    let candidates: std::collections::BTreeSet<_> = placements()?
        .into_values()
        .filter(|row| {
            keys.get(&row.projection.id).is_some_and(|key| {
                placement_needs_group_refresh(row, key) || managed_ids.contains(&row.projection.id)
            })
        })
        .map(|row| (row.app_id, row.projection.id))
        .collect();
    for (app, id) in candidates {
        let app: AppType = app.parse()?;
        if app.spec().manual_setup {
            continue;
        }
        let Some(_switch) =
            futures::executor::block_on(crate::mode::controller::lock_owned_route(state, &app))?
        else {
            continue;
        };
        let _publication = lock_publication(state);
        if state.cloudrelay.catalog().generation != catalog.generation {
            return Ok(());
        }
        let Some(saved) = state.db.get_provider_by_id(&id, &app)? else {
            continue;
        };
        let key = keys[&id];
        let reference = {
            let session = state.cloudrelay.state();
            state
                .cloudrelay
                .validate_active_key(&session, catalog.generation, &key.id)
                .ok()
                .map(|entry| entry.reference.clone())
        };
        let Some(reference) = reference else {
            continue;
        };
        let models = state
            .cloudrelay
            .model_cache
            .entries
            .lock_recover()
            .get(&id)
            .cloned();
        let rows = placements()?;
        let direct = rows
            .get(&placement_slot(&app, &id, PlacementKind::Direct))
            .cloned();
        let has_route = rows.contains_key(&placement_slot(&app, &id, PlacementKind::Route));
        let mut updated = Vec::new();
        for mut row in rows
            .into_values()
            .filter(|row| row.app_id == app.as_str() && row.projection.id == id)
        {
            let changed_group = placement_needs_group_refresh(&row, key);
            if row.model_base_url != *base
                || state.cloudrelay.placement_reference(&row.pin_id).as_deref()
                    != Some(reference.as_str())
            {
                continue;
            }
            let routing = row.kind == PlacementKind::Route;
            let Ok(selected) = compatible_models_for_provider(
                &app,
                catalog,
                key,
                models.as_ref(),
                routing,
                Some(&saved),
            ) else {
                continue;
            };
            let scope = if routing {
                crate::provider::CloudRelayEditScope::Route
            } else {
                crate::provider::CloudRelayEditScope::Direct
            };
            let projection = save::apply_projection(
                &app,
                selected.project(&app, &id, key, base, Some(&saved)),
                &saved,
                scope,
                Some(base),
            )?;
            if !changed_group {
                let next =
                    managed_meta(&projection).and_then(|meta| meta.catalog_fingerprint.as_deref());
                let previous = managed_meta(&row.projection)
                    .and_then(|meta| meta.catalog_fingerprint.as_deref());
                if next.is_none()
                    || next == previous
                    || !matches_pinned_connection(&app, &projection, &row.projection)
                    || applied_format(&projection) != applied_format(&row.projection)
                {
                    continue;
                }
            }
            let protocol = managed_meta(&projection).and_then(|meta| meta.protocol);
            if !key_protocols(&app, catalog, key, routing)
                .is_ok_and(|allowed| protocol.is_some_and(|protocol| allowed.contains(&protocol)))
            {
                continue;
            }
            crate::services::provider::ProviderService::validate_provider_settings(
                &app,
                &hydrate(&app, &projection, save::EDITOR_PLACEHOLDER_KEY)?,
            )?;
            row.projection = projection;
            updated.push(row);
        }
        if updated.is_empty() {
            continue;
        }
        let provider = updated
            .iter()
            .find(|row| row.kind == PlacementKind::Route)
            .or_else(|| (!has_route).then(|| &updated[0]))
            .map_or_else(|| saved.clone(), |row| row.projection.clone());
        if !updated.iter().any(|row| row.kind == PlacementKind::Direct) {
            updated.extend(direct);
        }
        let target = save::EditTarget {
            provider,
            placements: updated,
        };
        crate::services::provider::apply_cloudrelay_edit_live(
            state,
            &app,
            &saved,
            &target.provider,
            &target,
            None,
            None,
        )?;
    }
    Ok(())
}

fn placements_path() -> PathBuf {
    DeviceStore::for_device().file("cloudrelay-placements.json")
}

fn placement_slot(app: &AppType, id: &str, kind: PlacementKind) -> String {
    let kind = match kind {
        PlacementKind::Direct => "direct",
        PlacementKind::Route => "route",
    };
    format!("{kind}:{}:{id}", app.as_str())
}

fn read_placements() -> Result<Placements, AppError> {
    let path = placements_path();
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|_| AppError::Config("CloudRelay placements cannot be read".into())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Placements::new()),
        Err(error) => Err(AppError::io(&path, error)),
    }
}

fn placements() -> Result<Placements, AppError> {
    let _guard = PLACEMENTS_LOCK.lock_recover();
    read_placements()
}

/// 只统计本机直连和已保存的路由绑定。自动生成的供应商卡片不代表已使用。
pub(crate) fn placed_apps_by_provider() -> Result<HashMap<String, Vec<String>>, AppError> {
    let mut apps = HashMap::<String, Vec<String>>::new();
    for (slot, row) in placements()? {
        let Some(app) = AppType::all().find(|app| app.as_str() == row.app_id) else {
            continue;
        };
        if app.spec().manual_setup || slot != placement_slot(&app, &row.projection.id, row.kind) {
            continue;
        }
        apps.entry(row.projection.id).or_default().push(row.app_id);
    }
    for ids in apps.values_mut() {
        ids.sort_unstable();
        ids.dedup();
    }
    Ok(apps)
}

fn edit_placements<T>(edit: impl FnOnce(&mut Placements) -> T) -> Result<T, AppError> {
    let _guard = PLACEMENTS_LOCK.lock_recover();
    let mut placements = read_placements()?;
    let result = edit(&mut placements);
    let data =
        serde_json::to_vec(&placements).map_err(|source| AppError::JsonSerialize { source })?;
    crate::config::atomic_write_private(&placements_path(), &data)?;
    Ok(result)
}

fn active_placement<'a>(
    placements: &'a Placements,
    app: &AppType,
    id: &str,
) -> Option<&'a Placement> {
    // The database row serves routing. Native writes resolve their own placement.
    [PlacementKind::Route, PlacementKind::Direct]
        .into_iter()
        .find_map(|kind| placements.get(&placement_slot(app, id, kind)))
}

pub(crate) fn native_id<'a>(app: &AppType, provider: &'a Provider) -> &'a str {
    if matches!(app, AppType::Codebuddy | AppType::WorkBuddy) {
        if let Some(model) = managed_meta(provider).and_then(|meta| meta.native_model.as_deref()) {
            return model;
        }
    }
    &provider.id
}

pub(crate) fn codebuddy_native_slots() -> Result<HashMap<String, String>, AppError> {
    Ok(placements()?
        .values()
        .filter(|row| {
            row.kind == PlacementKind::Direct && row.app_id == AppType::Codebuddy.as_str()
        })
        .map(|row| {
            (
                native_id(&AppType::Codebuddy, &row.projection).to_owned(),
                row.projection.id.clone(),
            )
        })
        .collect())
}

pub(crate) fn has_direct_placement(app: &AppType) -> Result<bool, AppError> {
    Ok(placements()?
        .values()
        .any(|row| row.kind == PlacementKind::Direct && row.app_id == app.as_str()))
}

pub(crate) fn redact_secret(value: &mut Value, secret: &str) {
    match value {
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|value| redact_secret(value, secret)),
        Value::Array(items) => items
            .iter_mut()
            .for_each(|value| redact_secret(value, secret)),
        Value::String(text) if text.contains(secret) => *text = text.replace(secret, ""),
        _ => {}
    }
}

pub(crate) fn redact_editor_view(
    state: &AppState,
    app: &AppType,
    value: &mut Value,
) -> Result<(), AppError> {
    for row in placements()?
        .values()
        .filter(|row| row.kind == PlacementKind::Direct && row.app_id == app.as_str())
    {
        let secret = resolve_pinned(&state.cloudrelay, row)?;
        redact_secret(value, &secret);
    }
    Ok(())
}

pub(crate) fn redact_native_settings(app: &AppType, settings: &mut Value) -> Result<(), AppError> {
    let rows = placements()?;
    let direct = rows
        .values()
        .filter(|row| row.kind == PlacementKind::Direct && row.app_id == app.as_str());
    if app.spec().additive {
        let safe: HashMap<&str, &Value> = direct
            .map(|row| {
                let id = if *app == AppType::WorkBuddy {
                    row.projection.id.as_str()
                } else {
                    native_id(app, &row.projection)
                };
                (id, &row.projection.settings_config)
            })
            .collect();
        let redact_map = |value: &mut Value| {
            if let Some(providers) = value.as_object_mut() {
                providers.retain(|id, config| {
                    if let Some(projection) = safe.get(id.as_str()) {
                        *config = (*projection).clone();
                        true
                    } else {
                        !reserved_id(id)
                    }
                });
            }
        };
        match app {
            AppType::OpenCode => {
                for key in ["provider", "providers"] {
                    if let Some(value) = settings.get_mut(key) {
                        redact_map(value);
                    }
                }
            }
            AppType::OpenClaw => {
                if let Some(value) = settings.pointer_mut("/models/providers") {
                    redact_map(value);
                }
            }
            AppType::Hermes => {
                if let Some(providers) = settings
                    .get_mut("custom_providers")
                    .and_then(Value::as_array_mut)
                {
                    providers.retain_mut(|provider| {
                        let Some(id) = provider.get("name").and_then(Value::as_str) else {
                            return true;
                        };
                        if let Some(projection) = safe.get(id) {
                            let id = id.to_owned();
                            *provider = (*projection).clone();
                            provider["name"] = json!(id);
                            true
                        } else {
                            !reserved_id(id)
                        }
                    });
                }
                if let Some(value) = settings.get_mut("providers") {
                    redact_map(value);
                }
            }
            AppType::Copilot => {} // The generic Copilot reader only returns the official model selector.
            _ => redact_map(settings),
        }
        return Ok(());
    }

    let direct: Vec<_> = direct.collect();
    if direct.is_empty() {
        return Ok(());
    }
    let remove = |settings: &mut Value, object: &str, fields: &[&str]| {
        if let Some(fields_object) = settings.pointer_mut(object).and_then(Value::as_object_mut) {
            for field in fields {
                fields_object.remove(*field);
            }
        }
    };
    match app {
        AppType::Claude => remove(
            settings,
            "/env",
            &["ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY"],
        ),
        AppType::Gemini | AppType::Agy => {
            remove(settings, "/env", &["GEMINI_API_KEY"]);
            if *app == AppType::Agy {
                let headers = settings
                    .pointer_mut("/gateway/customHeaders")
                    .and_then(Value::as_object_mut);
                if let Some(headers) = headers {
                    headers.retain(|name, _| !save::is_credential_header(name));
                    if headers.is_empty() {
                        remove(settings, "/gateway", &["customHeaders"]);
                    }
                }
            }
        }
        AppType::Codex | AppType::GrokBuild => {
            let Some(config) = settings.get_mut("config") else {
                return Ok(());
            };
            let Some(text) = config.as_str() else {
                return Ok(());
            };
            let mut doc = text.parse::<toml_edit::DocumentMut>().map_err(|_| {
                AppError::Config("Cannot redact CloudRelay from the native TOML config".into())
            })?;
            if *app == AppType::Codex {
                doc.remove("experimental_bearer_token");
                if let Some(table) = doc
                    .get_mut("model_providers")
                    .and_then(toml_edit::Item::as_table_like_mut)
                    .and_then(|providers| providers.get_mut("custom"))
                    .and_then(toml_edit::Item::as_table_like_mut)
                {
                    table.remove("experimental_bearer_token");
                }
            } else if let Some(models) = doc
                .get_mut("model")
                .and_then(toml_edit::Item::as_table_like_mut)
            {
                for row in direct {
                    if let Some(name) =
                        managed_meta(&row.projection).and_then(|meta| meta.native_model.as_deref())
                    {
                        if let Some(table) = models
                            .get_mut(name)
                            .and_then(toml_edit::Item::as_table_like_mut)
                        {
                            table.remove("api_key");
                        }
                    }
                }
            }
            *config = json!(doc.to_string());
            if *app == AppType::Codex {
                remove(settings, "/auth", &["OPENAI_API_KEY"]);
            }
        }
        _ => {}
    }
    Ok(())
}

fn resolve_pinned(
    cloudrelay: &CloudRelayService,
    placement: &Placement,
) -> Result<String, AppError> {
    let reference = cloudrelay
        .placement_reference(&placement.pin_id)
        .ok_or(CloudRelayError::StaleSession)?;
    Ok(cloudrelay.pinned_key(&reference, &placement.model_base_url)?)
}

fn same_transport(first: &Provider, second: &Provider) -> bool {
    first.settings_config == second.settings_config
        && first.meta.as_ref().map(|m| &m.api_format) == second.meta.as_ref().map(|m| &m.api_format)
        && first.meta.as_ref().map(|m| &m.claude_desktop_model_routes)
            == second.meta.as_ref().map(|m| &m.claude_desktop_model_routes)
        && first.meta.as_ref().is_none_or(|m| {
            m.custom_endpoints.is_empty()
                && !m.endpoint_auto_select.unwrap_or(false)
                && !m.is_full_url.unwrap_or(false)
                && m.local_proxy_request_overrides.is_none()
        })
}

fn applied_format(provider: &Provider) -> Option<&str> {
    provider.meta.as_ref()?.api_format.as_deref()
}

pub(crate) fn proxy_credential(
    cloudrelay: &CloudRelayService,
    app: &AppType,
    provider: &Provider,
    request_url: Option<&str>,
) -> Result<Option<String>, AppError> {
    if managed_meta(provider).is_none() {
        return if reserved_id(&provider.id) {
            Err(CloudRelayError::StaleSession.into())
        } else {
            Ok(None)
        };
    }
    let rows = placements()?;
    let placement = active_placement(&rows, app, &provider.id)
        .filter(|row| matches_pinned_connection(app, provider, &row.projection))
        .ok_or(CloudRelayError::UntrustedEndpoint)?;
    if let Some(request_url) = request_url {
        let base = url::Url::parse(&placement.model_base_url)
            .map_err(|_| CloudRelayError::UntrustedEndpoint)?;
        let target =
            url::Url::parse(request_url).map_err(|_| CloudRelayError::UntrustedEndpoint)?;
        if base.scheme() != "https" || base.origin() != target.origin() {
            return Err(CloudRelayError::UntrustedEndpoint.into());
        }
    }
    resolve_pinned(cloudrelay, placement).map(Some)
}

fn matches_pinned_connection(app: &AppType, candidate: &Provider, pinned: &Provider) -> bool {
    if candidate.id != pinned.id {
        return false;
    }
    let Some(candidate_meta) = managed_meta(candidate) else {
        return false;
    };
    let Some(pinned_meta) = managed_meta(pinned) else {
        return false;
    };
    let same_key = candidate_meta.key_id == pinned_meta.key_id
        && candidate_meta.platform == pinned_meta.platform;
    let detached = candidate_meta.detached
        && candidate_meta.key_id.is_none()
        && candidate_meta.platform.is_none();
    if !same_key && !detached {
        return false;
    }
    match (
        save::connection_snapshot(app, &candidate.settings_config),
        save::connection_snapshot(app, &pinned.settings_config),
    ) {
        (Ok(candidate), Ok(pinned)) if candidate == pinned => {}
        _ => return false,
    }
    let (Ok(candidate_identity), Ok(pinned_identity)) = (
        save::connection_identity(candidate),
        save::connection_identity(pinned),
    ) else {
        return false;
    };
    if candidate_identity != pinned_identity {
        return false;
    }
    let Some(meta) = candidate.meta.as_ref() else {
        return false;
    };
    meta.custom_endpoints.is_empty()
        && !meta.endpoint_auto_select.unwrap_or(false)
        && !meta.is_full_url.unwrap_or(false)
        && meta
            .local_proxy_request_overrides
            .as_ref()
            .is_none_or(|overrides| {
                overrides
                    .headers
                    .keys()
                    .all(|name| !save::is_credential_header(name))
            })
}

pub(crate) fn live_provider(
    state: &AppState,
    app: &AppType,
    provider: &Provider,
) -> Result<Option<Provider>, AppError> {
    if !reserved_id(&provider.id) && managed_meta(provider).is_none() {
        return Ok(None);
    }
    placed_native_provider(state, app, &provider.id)?
        .map(Some)
        .ok_or_else(|| CloudRelayError::StaleSession.into())
}

pub(crate) fn placed_native_provider(
    state: &AppState,
    app: &AppType,
    id: &str,
) -> Result<Option<Provider>, AppError> {
    let rows = placements()?;
    let Some(placement) = rows.get(&placement_slot(app, id, PlacementKind::Direct)) else {
        return Ok(None);
    };
    let secret = resolve_pinned(&state.cloudrelay, placement)?;
    hydrate(app, &placement.projection, &secret).map(Some)
}

pub(crate) struct Activation {
    cloudrelay: Arc<CloudRelayService>,
    slot: String,
    pin_id: Option<String>,
    previous: Option<Placement>,
    previous_route_row: Option<(Arc<crate::database::Database>, Provider, u64)>,
    pub(crate) projection: Provider,
    live: Option<Provider>,
    app: AppType,
}

impl Activation {
    pub(crate) fn live(&self) -> &Provider {
        self.live
            .as_ref()
            .expect("native placement always contains a projection")
    }

    pub(crate) fn previous_live(&self) -> Result<Option<Provider>, AppError> {
        let target = native_id(&self.app, &self.projection);
        if let Some(previous) = &self.previous {
            let secret = resolve_pinned(&self.cloudrelay, previous)?;
            return hydrate(&self.app, &previous.projection, &secret).map(Some);
        }
        if !matches!(self.app, AppType::WorkBuddy | AppType::Codebuddy) {
            return Ok(None);
        }
        let rows = placements()?;
        let mut matching = rows.values().filter(|row| {
            row.kind == PlacementKind::Direct
                && row.app_id == self.app.as_str()
                && row.projection.id != self.projection.id
                && native_id(&self.app, &row.projection) == target
        });
        let Some(owner) = matching.next() else {
            return Ok(None);
        };
        if matching.next().is_some() {
            return Err(AppError::Conflict(
                "Multiple CloudRelay cards claim this native model".into(),
            ));
        }
        let secret = resolve_pinned(&self.cloudrelay, owner)?;
        hydrate(&self.app, &owner.projection, &secret).map(Some)
    }

    pub(crate) fn commit(mut self) {
        self.pin_id = None;
        if let Some(previous) = self.previous.take() {
            if let Err(error) = self.cloudrelay.unpin_key(&previous.pin_id) {
                log::warn!("CloudRelay could not release a replaced placement: {error}");
            }
        }
        self.cloudrelay.collect_unused_credentials();
    }
}

impl Drop for Activation {
    fn drop(&mut self) {
        let Some(pin_id) = self.pin_id.take() else {
            return;
        };
        // An in-progress native engine operation may recover forward. Keep its
        // protected credential until the engine has caught up with the staged files.
        if crate::mode::state::pending(&DeviceStore::for_device(), self.app.as_str())
            .ok()
            .flatten()
            .is_some_and(|pending| pending.published)
        {
            return;
        }
        match edit_placements(|rows| {
            if rows.get(&self.slot).is_some_and(|row| row.pin_id == pin_id) {
                if let Some(previous) = self.previous.take() {
                    rows.insert(self.slot.clone(), previous);
                } else {
                    rows.remove(&self.slot);
                }
            }
        }) {
            Ok(()) => {
                let _ = self.cloudrelay.unpin_key(&pin_id);
            }
            Err(error) => log::warn!("CloudRelay could not roll back a placement: {error}"),
        }
        if let Some((db, previous, generation)) = self.previous_route_row.take() {
            let previous = if self.cloudrelay.catalog().generation == generation {
                previous
            } else {
                retain_projection(&previous, None, "detached")
            };
            if let Err(error) = db.save_provider(&self.app, &previous) {
                log::warn!("CloudRelay could not restore a previous route: {error}");
            }
        }
    }
}

fn prepare(
    state: &AppState,
    app: &AppType,
    provider: &Provider,
    kind: PlacementKind,
) -> Result<Option<Activation>, AppError> {
    if app.spec().manual_setup {
        return Err(crate::services::provider::cursor_manual_setup_error());
    }
    let Some(meta) = managed_meta(provider) else {
        return if reserved_id(&provider.id) {
            Err(CloudRelayError::StaleSession.into())
        } else {
            Ok(None)
        };
    };
    let slot = placement_slot(app, &provider.id, kind);
    let catalog = state.cloudrelay.catalog();
    let key = meta
        .key_id
        .as_deref()
        .and_then(|id| catalog.keys.iter().find(|key| key.id == id));
    if key.is_none() && kind == PlacementKind::Route {
        // Selecting the same detached route for recovery needs no new grant or write.
        let rows = placements()?;
        if rows
            .get(&slot)
            .is_some_and(|row| same_transport(provider, &row.projection))
        {
            return Ok(None);
        }
    }
    let key = key.ok_or(CloudRelayError::StaleSession)?;
    let account = catalog
        .account
        .as_ref()
        .ok_or(CloudRelayError::StaleSession)?;
    if provider.id != card_id(state.cloudrelay.account_origin(), &account.id, &key.id) {
        return Err(CloudRelayError::StaleSession.into());
    }
    let credential = state
        .cloudrelay
        .key_for_activation(catalog.generation, &key.id)?;
    let models = state
        .cloudrelay
        .model_cache
        .entries
        .lock_recover()
        .get(&provider.id)
        .cloned()
        .filter(|entry| entry.reference == credential.reference);
    let saved = state
        .db
        .get_provider_by_id(&provider.id, app)?
        .unwrap_or_else(|| provider.clone());
    let selected = compatible_models_for_provider(
        app,
        &catalog,
        key,
        models.as_ref(),
        kind == PlacementKind::Route,
        Some(&saved),
    )
    .map_err(|reason| AppError::Config(reason_code(reason)))?;
    let mut projection = selected.project(
        app,
        &provider.id,
        key,
        &credential.model_base_url,
        Some(&saved),
    );
    projection.created_at = provider.created_at;
    projection.sort_index = provider.sort_index;
    projection = save::apply_projection(
        app,
        projection,
        &saved,
        if kind == PlacementKind::Route {
            crate::provider::CloudRelayEditScope::Route
        } else {
            crate::provider::CloudRelayEditScope::Direct
        },
        Some(&credential.model_base_url),
    )?;
    let projected_protocol = managed_meta(&projection).and_then(|meta| meta.protocol);
    let allowed = key_protocols(app, &catalog, key, kind == PlacementKind::Route)
        .map_err(|reason| AppError::Config(reason_code(reason)))?;
    if projected_protocol.is_none_or(|protocol| !allowed.contains(&protocol)) {
        return Err(AppError::Config(reason_code(Reason::UnsupportedProtocol)));
    }
    projection
        .meta
        .get_or_insert_with(Default::default)
        .live_config_managed = app.spec().additive.then_some(true);
    let live = if kind == PlacementKind::Direct {
        Some(hydrate(app, &projection, &credential.secret)?)
    } else {
        None
    };
    let pin_id = format!("{slot}:{}", uuid::Uuid::new_v4());
    state.cloudrelay.pin_key(&pin_id, &credential)?;
    let placement = Placement {
        app_id: app.as_str().into(),
        kind,
        projection: projection.clone(),
        model_base_url: credential.model_base_url,
        pin_id: pin_id.clone(),
    };
    let previous = match edit_placements(|rows| rows.insert(slot.clone(), placement)) {
        Ok(previous) => previous,
        Err(error) => {
            let _ = state.cloudrelay.unpin_key(&pin_id);
            return Err(error);
        }
    };
    Ok(Some(Activation {
        cloudrelay: state.cloudrelay.clone(),
        slot,
        pin_id: Some(pin_id),
        previous,
        previous_route_row: None,
        projection,
        live,
        app: app.clone(),
    }))
}

pub(crate) fn prepare_route(
    state: &AppState,
    app: &AppType,
    provider: &Provider,
) -> Result<Option<Activation>, AppError> {
    prepare_route_inner(state, app, provider, RoutePreparation::Reenable)
}

pub(crate) fn prepare_route_for_membership(
    state: &AppState,
    app: &AppType,
    provider: &Provider,
) -> Result<Option<Activation>, AppError> {
    prepare_route_inner(state, app, provider, RoutePreparation::Membership)
}

pub(crate) fn prepare_route_for_entry(
    state: &AppState,
    app: &AppType,
    provider: &Provider,
) -> Result<Option<Activation>, AppError> {
    prepare_route_inner(state, app, provider, RoutePreparation::Enter)
}

pub(crate) fn has_route_placement(app: &AppType, id: &str) -> Result<bool, AppError> {
    Ok(placements()?.contains_key(&placement_slot(app, id, PlacementKind::Route)))
}

enum RoutePreparation {
    Reenable,
    Membership,
    Enter,
}

fn prepare_route_inner(
    state: &AppState,
    app: &AppType,
    provider: &Provider,
    preparation: RoutePreparation,
) -> Result<Option<Activation>, AppError> {
    if !reserved_id(&provider.id) && managed_meta(provider).is_none() {
        return Ok(None);
    }
    let _publication = lock_publication(state);
    let provider = state
        .db
        .get_provider_by_id(&provider.id, app)?
        .ok_or(CloudRelayError::StaleSession)?;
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
    let generation = state.cloudrelay.catalog().generation;
    let mut activation = prepare(state, app, &provider, PlacementKind::Route)?;
    if let Some(activation) = activation.as_mut() {
        let needs_update = !same_transport(&provider, &activation.projection)
            || matches!(
                managed_meta(&provider).and_then(|meta| meta.activation_disabled_reason.as_deref()),
                Some("credentialChanged" | "protocolChanged")
            );
        if needs_update {
            state.db.save_provider(app, &activation.projection)?;
            activation.previous_route_row = Some((state.db.clone(), provider, generation));
        }
    } else if let Some(error) = saved_pin_error {
        // Recovery requires a new pin when the saved one failed validation.
        return Err(error);
    }
    Ok(activation)
}

pub(crate) fn prepare_native(
    state: &AppState,
    app: &AppType,
    provider: &Provider,
) -> Result<Option<Activation>, AppError> {
    prepare(state, app, provider, PlacementKind::Direct)
}

pub(crate) fn release_if_unused(state: &AppState, app: &AppType, id: &str) -> Result<(), AppError> {
    if !reserved_id(id) {
        return Ok(());
    }
    let native = if app.spec().additive {
        state
            .db
            .get_provider_by_id(id, app)?
            .and_then(|row| row.meta)
            .and_then(|meta| meta.live_config_managed)
            == Some(true)
    } else {
        crate::mode::current::provider_for(&state.db, app, crate::mode::current::Purpose::Direct)?
            .as_deref()
            == Some(id)
    };
    let mode = crate::mode::current::mode_state(app);
    let route = mode.proxy_route.as_deref() == Some(id)
        || crate::mode::stack::is_member(app, id)?
        || state
            .db
            .get_failover_queue(app)?
            .iter()
            .any(|entry| entry.provider_id == id);
    let released = edit_placements(|rows| {
        let mut removed = Vec::new();
        if !native {
            removed.extend(rows.remove(&placement_slot(app, id, PlacementKind::Direct)));
        }
        if !route {
            removed.extend(rows.remove(&placement_slot(app, id, PlacementKind::Route)));
        }
        removed
    })?;
    for placement in released {
        state.cloudrelay.unpin_key(&placement.pin_id)?;
    }
    state.cloudrelay.collect_unused_credentials();
    if !native
        && !route
        && state
            .db
            .get_provider_by_id(id, app)?
            .as_ref()
            .and_then(managed_meta)
            .is_some_and(|meta| meta.detached)
    {
        state.db.delete_provider(app, id)?;
    }
    Ok(())
}

pub(crate) fn release_unused_agy_placements(state: &AppState) -> Result<(), AppError> {
    let app = AppType::Agy;
    let mut ids: std::collections::BTreeSet<String> = placements()?
        .into_values()
        .filter(|p| p.kind == PlacementKind::Direct && p.app_id == app.as_str())
        .map(|p| p.projection.id)
        .collect();
    let rows = state.db.get_provider_rows(&app)?.readable;
    ids.extend(
        rows.values()
            .filter(|p| managed_meta(p).is_some_and(|meta| meta.detached))
            .map(|p| p.id.clone()),
    );
    for id in ids {
        release_if_unused(state, &app, &id)?;
    }
    Ok(())
}

/// 仅在启动时确认已切回本机登录、无未完成写入后调用。调用方持有发布锁，
/// 避免把正在启用、还没保存 placement 的新引用当成孤立引用。
pub(crate) fn resume_agy_cleanup(state: &AppState) -> Result<(), AppError> {
    release_unused_agy_placements(state)?;

    // 移除 placement 和解除引用分两次落盘，中间中断后只能从设备上的 pin 找回。
    let live: std::collections::BTreeSet<_> = placements()?
        .into_values()
        .map(|placement| placement.pin_id)
        .collect();
    let prefix = placement_slot(&AppType::Agy, "", PlacementKind::Direct);
    let orphaned: Vec<_> = state
        .cloudrelay
        .state()
        .device
        .pins
        .keys()
        .filter(|pin| pin.starts_with(&prefix) && !live.contains(*pin))
        .cloned()
        .collect();
    if !orphaned.is_empty() {
        for pin in orphaned {
            state.cloudrelay.unpin_key(&pin)?;
        }
        state.cloudrelay.collect_unused_credentials();
    }
    Ok(())
}

fn publish_catalog(
    state: &AppState,
    catalog: &CloudRelayCatalog,
    models: &HashMap<String, CachedModels>,
) -> Result<(), AppError> {
    let mut updates = Vec::new();
    let mut removals = Vec::new();
    let mut placements = placements()?;
    placements.retain(|_, row| row.app_id != AppType::Cursor.as_str());
    let current_references = {
        let session = state.cloudrelay.state();
        catalog
            .keys
            .iter()
            .filter_map(|key| {
                state
                    .cloudrelay
                    .validate_active_key(&session, catalog.generation, &key.id)
                    .ok()
                    .map(|entry| (key.id.as_str(), entry.reference.clone()))
            })
            .collect::<HashMap<_, _>>()
    };
    for app in AppType::ALL {
        let mut saved = state.db.get_provider_rows(&app)?.readable;
        let mut candidates = HashMap::new();
        if let (Some(account), Some(base)) = (&catalog.account, &catalog.model_base_url) {
            for key in &catalog.keys {
                let id = card_id(state.cloudrelay.account_origin(), &account.id, &key.id);
                let discovered = models.get(&id);
                candidates.insert(
                    id.clone(),
                    (
                        key,
                        compatible_models_for_provider(
                            &app,
                            catalog,
                            key,
                            discovered,
                            true,
                            saved.get(&id),
                        ),
                    ),
                );
            }
            for (id, (key, result)) in &candidates {
                let Ok(selected) = result else {
                    continue;
                };
                let previous = saved.shift_remove(id);
                let mut provider = selected.project(&app, id, key, base, previous.as_ref());
                let placement = active_placement(&placements, &app, id);
                let local = previous.as_ref().or(placement.map(|row| &row.projection));
                let scope = match placement.map(|row| row.kind) {
                    Some(PlacementKind::Route) => crate::provider::CloudRelayEditScope::Route,
                    Some(PlacementKind::Direct) => crate::provider::CloudRelayEditScope::Direct,
                    None if !app.spec().additive && crate::mode::current::is_proxy(&app) => {
                        crate::provider::CloudRelayEditScope::Route
                    }
                    None => crate::provider::CloudRelayEditScope::Direct,
                };
                if let Some(local) = local {
                    provider = save::apply_projection(&app, provider, local, scope, Some(base))?;
                }
                let effective_protocol = managed_meta(&provider)
                    .and_then(|meta| meta.protocol)
                    .unwrap_or(selected.protocol);
                let requires_routing = !app.spec().manual_setup
                    && !compatibility::native_protocols(&app).contains(&effective_protocol);
                if requires_routing {
                    if let Some(meta) = provider
                        .meta
                        .as_mut()
                        .and_then(|meta| meta.cloudrelay.as_mut())
                    {
                        meta.activation_disabled_reason =
                            Some(reason_code(Reason::RequiresRouting));
                    }
                }
                if let Some(placement) = placement {
                    let applied = &placement.projection;
                    let reference_changed = state
                        .cloudrelay
                        .placement_reference(&placement.pin_id)
                        .as_deref()
                        != current_references.get(key.id.as_str()).map(String::as_str);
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
                    } else if placement.model_base_url != *base
                        || !matches_pinned_connection(&app, &provider, applied)
                    {
                        Some("credentialChanged".to_string())
                    } else {
                        None
                    };
                    if let Some(reason) = reason {
                        provider = retain_projection(applied, Some(key), &reason);
                        if let Some(local) = local {
                            provider = save::apply_projection(
                                &app,
                                provider,
                                local,
                                scope,
                                Some(&placement.model_base_url),
                            )?;
                        }
                    }
                    if app.spec().additive {
                        provider
                            .meta
                            .get_or_insert_with(Default::default)
                            .live_config_managed = Some(true);
                    }
                }
                if let Some(previous) = previous.as_ref().or(placement.map(|row| &row.projection)) {
                    provider.sort_index = previous.sort_index;
                    provider.created_at = previous.created_at;
                }
                if app == AppType::Cursor {
                    if let (Some(meta), Some(discovered)) = (
                        provider.meta.as_mut().and_then(|m| m.cloudrelay.as_mut()),
                        models.get(id),
                    ) {
                        meta.cursor_models = cursor_group_models(key, catalog, &discovered.models);
                    }
                }
                updates.push((app.clone(), provider));
            }
        }
        for (id, previous) in saved {
            if managed_meta(&previous).is_none() {
                continue;
            }
            // Keep saved edits recoverable when a managed list becomes empty.
            // A temporary outage must not delete a previously projected row.
            let previously_managed =
                managed_meta(&previous).is_some_and(|meta| meta.catalog_fingerprint.is_some());
            let edited = managed_meta(&previous).is_some_and(|meta| meta.local_edits.is_some());
            let unavailable = matches!(
                candidates.get(&id),
                Some((_, Err(Reason::ModelCatalogUnavailable)))
            );
            if (edited
                && (app.spec().manual_setup
                    || previously_managed
                    || models.get(&id).is_some_and(|entry| entry.managed)))
                || (unavailable && previously_managed)
            {
                if let Some((
                    key,
                    Err(reason @ (Reason::ModelCatalogUnavailable | Reason::NoCompatibleModel)),
                )) = candidates.get(&id)
                {
                    // Keep the user's edits available for the next successful sync.
                    let mut pending =
                        retain_projection(&previous, Some(key), &reason_code(*reason));
                    pending.name = previous.name;
                    updates.push((app.clone(), pending));
                    continue;
                }
            }
            if let Some(placement) = active_placement(&placements, &app, &id) {
                let key = candidates.get(&id).map(|(key, _)| *key);
                let why = candidates
                    .get(&id)
                    .and_then(|(_, result)| result.as_ref().err().copied())
                    .map(reason_code);
                let retained = retain_projection(
                    &placement.projection,
                    key,
                    why.as_deref().unwrap_or("detached"),
                );
                let scope = if placement.kind == PlacementKind::Route {
                    crate::provider::CloudRelayEditScope::Route
                } else {
                    crate::provider::CloudRelayEditScope::Direct
                };
                updates.push((
                    app.clone(),
                    edits::apply_provider(&app, retained, &previous, scope)?,
                ));
            } else {
                removals.push((app.clone(), id));
            }
        }
        // Restore local attached rows after a backup/import omitted them.
        for placement in placements.values().filter(|row| row.app_id == app.as_str()) {
            let id = &placement.projection.id;
            if active_placement(&placements, &app, id)
                .is_some_and(|selected| selected.kind != placement.kind)
            {
                continue;
            }
            if updates
                .iter()
                .any(|(target, row)| target == &app && &row.id == id)
            {
                continue;
            }
            let key = candidates.get(id).map(|(key, _)| *key);
            updates.push((
                app.clone(),
                retain_projection(&placement.projection, key, "detached"),
            ));
        }
    }
    state.db.reconcile_cloudrelay_providers(&updates, &removals)
}

fn retain_projection(previous: &Provider, key: Option<&CloudRelayKey>, reason: &str) -> Provider {
    let mut provider = previous.clone();
    let meta = provider.meta.get_or_insert_with(Default::default);
    let cloudrelay = meta.cloudrelay.get_or_insert_with(Default::default);
    if let Some(key) = key {
        cloudrelay.name = Some(key.name.clone());
        cloudrelay.group_id = key.group_id.clone();
        cloudrelay.group_name = key.group_name.clone();
        cloudrelay.group_rate_multiplier = key.group_rate_multiplier.clone();
        provider.name = key.name.clone();
    } else {
        provider.name = "CloudRelay".into();
        cloudrelay.name = None;
        cloudrelay.group_id = None;
        cloudrelay.group_name = None;
        cloudrelay.platform = None;
        cloudrelay.group_rate_multiplier = None;
        cloudrelay.key_id = None;
    }
    cloudrelay.detached = key.is_none();
    cloudrelay.activation_disabled_reason = Some(reason.into());
    cloudrelay.cursor_models.clear();
    provider
}

fn project(
    app: &AppType,
    id: &str,
    key: &CloudRelayKey,
    base: &str,
    protocol: Protocol,
    models: &[Model],
) -> Provider {
    let base =
        compatibility::endpoint_base(base, key.platform.as_deref().unwrap_or_default(), protocol);
    let versioned = format!("{base}{}", protocol.version());
    let primary = &models[0];
    let defaults = model_parameters::ModelDefaults::from_models(models);
    let model_map = || {
        models
            .iter()
            .map(|model| {
                (
                    model.id.clone(),
                    model_projection::keyed_model(
                        &defaults,
                        app,
                        protocol,
                        &model.id,
                        &model.label,
                    ),
                )
            })
            .collect::<Map<_, _>>()
    };
    let mut meta = ProviderMeta {
        api_format: Some(protocol.route_format().into()),
        live_config_managed: app.spec().additive.then_some(false),
        cloudrelay: Some(CloudRelayProviderMeta {
            name: Some(key.name.clone()),
            group_id: key.group_id.clone(),
            group_name: key.group_name.clone(),
            platform: key.platform.clone(),
            group_rate_multiplier: key.group_rate_multiplier.clone(),
            key_id: Some(key.id.clone()),
            model_defaults: defaults.clone(),
            native_model: Some(primary.id.clone()),
            protocol: Some(protocol),
            ..Default::default()
        }),
        ..Default::default()
    };
    let settings = match app {
        AppType::Cursor => json!({
            "connectionMode": "openai-compatible",
            "upstreamProtocol": if protocol == Protocol::Responses { "responses" } else { "chat_completions" },
            "baseUrl": versioned,
            "model": primary.id,
        }),
        AppType::Claude | AppType::ClaudeDesktop => {
            if app == &AppType::ClaudeDesktop {
                let direct = protocol == Protocol::Messages;
                meta.claude_desktop_mode = Some(if direct {
                    ClaudeDesktopMode::Direct
                } else {
                    ClaudeDesktopMode::Proxy
                });
                meta.claude_desktop_model_routes = models
                    .iter()
                    .enumerate()
                    .map(|(index, model)| {
                        let route = if direct {
                            model.id.clone()
                        } else {
                            format!("claude-relay-{}", index + 1)
                        };
                        (
                            route,
                            ClaudeDesktopModelRoute {
                                model: model.id.clone(),
                                label_override: Some(model.label.clone()),
                                supports_1m: None,
                            },
                        )
                    })
                    .collect();
            } else {
                meta.stack_models = Some(
                    models
                        .iter()
                        .map(|model| ClaudeStackModel {
                            model: model.id.clone(),
                            display_name: Some(model.label.clone()),
                            one_m: false,
                        })
                        .collect(),
                );
            }
            let endpoint = if protocol == Protocol::Messages {
                &base
            } else {
                &versioned
            };
            let mut settings = json!({"env": {"ANTHROPIC_BASE_URL": endpoint, "ANTHROPIC_MODEL": primary.id,
                "ANTHROPIC_DEFAULT_OPUS_MODEL": primary.id, "ANTHROPIC_DEFAULT_SONNET_MODEL": primary.id,
                "ANTHROPIC_DEFAULT_HAIKU_MODEL": primary.id }});
            if *app == AppType::Claude {
                // Claude Code has a single context-window setting for the provider.
                // A model missing from the table leaves the existing client default in effect.
                let window = models.iter().try_fold(u64::MAX, |window, model| {
                    defaults
                        .lookup(&model.id)
                        .map(|p| window.min(p.context_window))
                });
                if let Some(window) = window {
                    settings["env"]["CLAUDE_CODE_MAX_CONTEXT_TOKENS"] = json!(window.to_string());
                }
            }
            settings
        }
        AppType::Codex => {
            let mut config = toml_edit::DocumentMut::new();
            config["model_provider"] = toml_edit::value("custom");
            config["model"] = toml_edit::value(primary.id.as_str());
            let model_provider = &mut config["model_providers"]["custom"];
            model_provider["name"] = toml_edit::value("CloudRelay");
            model_provider["base_url"] = toml_edit::value(versioned.as_str());
            model_provider["wire_api"] = toml_edit::value("responses");
            let catalog: Vec<_> = models
                .iter()
                .map(|model| {
                    model_projection::codex_model(
                        &defaults,
                        key.platform.as_deref(),
                        protocol,
                        &model.id,
                        &model.label,
                    )
                })
                .collect();
            json!({"auth": {}, "config": config.to_string(), "modelCatalog": {"models": catalog}})
        }
        AppType::GrokBuild => {
            let mut config = toml_edit::DocumentMut::new();
            config["models"]["default"] = toml_edit::value(primary.id.as_str());
            let entry = &mut config["model"][primary.id.as_str()];
            entry["name"] = toml_edit::value(primary.label.as_str());
            entry["model"] = toml_edit::value(primary.id.as_str());
            entry["base_url"] = toml_edit::value(versioned.as_str());
            entry["api_backend"] = toml_edit::value("responses");
            let window = defaults
                .lookup(&primary.id)
                .map_or(model_projection::DEFAULT_CONTEXT, |p| p.context_window);
            entry["context_window"] = toml_edit::value(window as i64);
            json!({"config": config.to_string()})
        }
        AppType::Gemini | AppType::Agy => {
            let mut value = json!({"env":{"GOOGLE_GEMINI_BASE_URL":base,"GEMINI_MODEL":primary.id},"config":{"model":{"name":primary.id}}});
            if app == &AppType::Agy {
                value["gateway"] = json!({"wireProtocol": if protocol == Protocol::Gemini {"genai"} else {"openai"}, "models":models.iter().map(|m| &m.id).collect::<Vec<_>>()});
            }
            value
        }
        AppType::OpenCode => json!({ "name": key.name, "npm": match protocol {
            Protocol::Messages => "@ai-sdk/anthropic", Protocol::Responses => "@ai-sdk/openai",
            Protocol::Chat => "@ai-sdk/openai-compatible", Protocol::Gemini => "@ai-sdk/google",
        }, "options": { "baseURL": versioned }, "models": model_map() }),
        AppType::OpenClaw | AppType::Pi | AppType::Omp => {
            let model_list: Vec<_> = models
                .iter()
                .map(|model| {
                    model_projection::list_model(&defaults, app, protocol, &model.id, &model.label)
                })
                .collect();
            json!({"name":key.name,"baseUrl":versioned,"api":protocol.api(),"models":model_list})
        }
        AppType::Dsh | AppType::Mcode => {
            json!({"name":key.name,"api":protocol.api(),"options":{"baseURL":versioned},"models":model_map()})
        }
        AppType::ZCode => json!({"name":key.name,"kind":match protocol {
            Protocol::Messages=>"anthropic",Protocol::Responses=>"openai",_=>"openai-compatible"
        },"options":{"baseURL":versioned},"models":model_map()}),
        AppType::Kimi => {
            let models = models
                .iter()
                .map(|m| {
                    (
                        format!("{id}-{}", &digest(m.id.as_bytes())[..12]),
                        model_projection::kimi_model(&defaults, protocol, &m.id, &m.label),
                    )
                })
                .collect::<Map<_, _>>();
            json!({"provider":{"type":match protocol {Protocol::Messages=>"anthropic",Protocol::Responses=>"openai_responses",Protocol::Chat=>"openai",Protocol::Gemini=>"google-genai"},"base_url":versioned},"models":models})
        }
        AppType::Hermes => {
            let model_list: Vec<_> = models
                .iter()
                .map(|model| model_projection::hermes_model(&defaults, &model.id, &model.label))
                .collect();
            json!({"name":key.name,"base_url":versioned,"api_mode":match protocol {
                Protocol::Messages=>"anthropic_messages",Protocol::Responses=>"codex_responses",_=>"chat_completions"
            },"model":primary.id,"models":model_list})
        }
        AppType::WorkBuddy => {
            let mut model = json!({"id":primary.id,"name":primary.label});
            model_projection::buddy_model_fields(&defaults, &mut model, &primary.id);
            model_projection::workbuddy_reasoning(&defaults, &mut model, key, &primary.id);
            json!({"vendor":"CloudRelay","url":format!("{versioned}/chat/completions"),"models":[model]})
        }
        AppType::Codebuddy => {
            let mut settings = json!({"vendor":"CloudRelay","url":format!("{versioned}/chat/completions"),"name":primary.label});
            model_projection::buddy_model_fields(&defaults, &mut settings, &primary.id);
            settings
        }
        AppType::Copilot => {
            let mut transport = json!({"type":if protocol == Protocol::Messages {"anthropic"} else {"openai"},"baseUrl":versioned});
            match protocol {
                Protocol::Chat => transport["wireApi"] = json!("completions"),
                Protocol::Responses => transport["wireApi"] = json!("responses"),
                _ => {}
            }
            let model_list: Vec<_> = models
                .iter()
                .map(|model| model_projection::copilot_model(&defaults, &model.id, &model.label))
                .collect();
            json!({"provider":transport,"models":model_list})
        }
    };
    if primary.managed_catalog {
        // Only reapply a managed desktop placement when its own generated
        // settings or labels changed, not for unrelated admin edits.
        let labels: Vec<_> = models.iter().map(|m| (&m.id, &m.label)).collect();
        if let Some(relay) = meta.cloudrelay.as_mut() {
            relay.catalog_fingerprint = Some(digest(
                &serde_json::to_vec(&(&settings, labels)).expect("model projection serializes"),
            ));
        }
    }
    let mut provider = Provider::with_id(
        id.into(),
        key.name.clone(),
        settings,
        Some("https://vpsairobot.com".into()),
    );
    provider.category = Some("third_party".into());
    provider.meta = Some(meta);
    provider
}

pub(crate) fn hydrate(
    app: &AppType,
    projection: &Provider,
    secret: &str,
) -> Result<Provider, AppError> {
    if secret.is_empty() || secret.chars().any(char::is_control) {
        return Err(CloudRelayError::InvalidResponse.into());
    }
    let mut provider = projection.clone();
    let config = &mut provider.settings_config;
    match app {
        // The manual editor only needs the public settings. Copying a CloudRelay Key
        // uses the account generation and Key ID at the user's request.
        AppType::Cursor => {}
        AppType::Claude | AppType::ClaudeDesktop => {
            config["env"]["ANTHROPIC_AUTH_TOKEN"] = json!(secret)
        }
        AppType::Gemini | AppType::Agy => config["env"]["GEMINI_API_KEY"] = json!(secret),
        AppType::Codex => config["auth"]["OPENAI_API_KEY"] = json!(secret),
        AppType::GrokBuild => {
            let model_name = managed_meta(projection)
                .and_then(|meta| meta.native_model.as_deref())
                .ok_or(CloudRelayError::InvalidResponse)?;
            let mut toml = config["config"]
                .as_str()
                .and_then(|value| value.parse::<toml_edit::DocumentMut>().ok())
                .ok_or(CloudRelayError::InvalidResponse)?;
            toml["model"][model_name]["api_key"] = toml_edit::value(secret);
            config["config"] = json!(toml.to_string());
        }
        AppType::Dsh | AppType::Mcode | AppType::OpenCode | AppType::ZCode => {
            config["options"]["apiKey"] = json!(secret)
        }
        AppType::Kimi => config["provider"]["api_key"] = json!(secret),
        AppType::Hermes => config["api_key"] = json!(secret),
        AppType::Copilot => config["provider"]["apiKey"] = json!(secret),
        AppType::OpenClaw
        | AppType::Pi
        | AppType::Omp
        | AppType::WorkBuddy
        | AppType::Codebuddy => config["apiKey"] = json!(secret),
    }
    Ok(provider)
}
