//! Device-local route permissions for a verified copy shared with CC Switch.

use std::fs;

use crate::app_config::AppType;
use crate::database::{admission::SchemaOwnership, Database};
use crate::error::AppError;
use crate::live::engine::DeviceStore;
use crate::proxy::types::GlobalProxyConfig;
use crate::store::AppState;

use super::state::{self, LiveState};

pub(crate) fn scoped(db: &Database) -> Option<SchemaOwnership> {
    db.schema_ownership().filter(|receipt| receipt.defer_routes)
}

fn store(receipt: &SchemaOwnership) -> DeviceStore {
    DeviceStore::with_generation(crate::config::device_dir(), Some(&receipt.nonce))
}

/// Switch the operation journal before recovering pending files, also after a database replacement.
pub(crate) fn select_database(db: &Database) {
    DeviceStore::select_generation(scoped(db).map(|receipt| receipt.nonce));
}

pub(crate) fn allows_automatic_route_writes(
    db: &Database,
    app: &AppType,
) -> Result<bool, AppError> {
    let Some(receipt) = scoped(db).filter(|_| app.spec().route_mode) else {
        return Ok(true);
    };
    Ok(state::load(&store(&receipt))?
        .apps
        .get(app.as_str())
        .is_some_and(|entry| entry.route_claimed))
}

fn unbound_route_evidence() -> LiveState {
    // Reading evidence must never settle, archive or otherwise change the old journal.
    let path = DeviceStore::at(crate::config::device_dir()).state_path();
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn deferred_apps(
    state: &AppState,
    candidates: impl Iterator<Item = AppType>,
) -> Result<Vec<String>, AppError> {
    let recorded = state.db.saved_takeover_apps()?;
    let unbound = unbound_route_evidence();
    let mut apps = Vec::new();
    for app in candidates {
        let prior_intent = unbound.apps.get(app.as_str()).is_some_and(|entry| {
            entry.attached
                || entry.mode_state().is_proxy()
                || entry.pending.as_ref().is_some_and(|p| {
                    p.target
                        .state
                        .as_ref()
                        .is_some_and(|mode| mode.attached || mode.is_proxy())
                        || matches!(
                            p.op.as_str(),
                            state::op::ENTER
                                | state::op::ATTACH
                                | state::op::ROUTE
                                | state::op::STACK
                        )
                })
        });
        if recorded.contains(app.as_str())
            || prior_intent
            || state.proxy_service.live_uses_saved_proxy(&app)?
        {
            apps.push(app.as_str().to_owned());
        }
    }
    Ok(apps)
}

/// The notification is emitted only after its client list is durably recorded for this generation.
pub(crate) fn prepare(state: &AppState) -> Result<Vec<String>, AppError> {
    select_database(&state.db);
    let Some(receipt) = scoped(&state.db) else {
        return Ok(Vec::new());
    };
    let store = store(&receipt);
    if state::load(&store)?.deferred_apps.is_some() {
        return Ok(Vec::new());
    }
    let apps = deferred_apps(state, AppType::all().filter(|app| app.spec().route_mode))?;
    state::update(&store, |live| {
        if live.deferred_apps.is_some() {
            return Vec::new();
        }
        let pending = apps
            .into_iter()
            .filter(|app| !live.apps.get(app).is_some_and(|entry| entry.route_claimed))
            .collect::<Vec<_>>();
        live.deferred_apps = Some(pending.clone());
        pending
    })
}

pub(crate) fn takeover_deferred(state: &AppState, app: &AppType) -> Result<bool, AppError> {
    if !app.spec().route_mode {
        return Ok(false);
    }
    let Some(receipt) = scoped(&state.db) else {
        return Ok(false);
    };
    let live = state::load(&store(&receipt))?;
    if live
        .apps
        .get(app.as_str())
        .is_some_and(|entry| entry.route_claimed)
    {
        return Ok(false);
    }
    if live
        .deferred_apps
        .is_some_and(|apps| apps.iter().any(|name| name == app.as_str()))
    {
        return Ok(true);
    }
    // CC can enable another route after the one-time startup notice has been delivered.
    Ok(!deferred_apps(state, std::iter::once(app.clone()))?.is_empty())
}

/// Once the user changes a listener setting, the complete local setting wins over the import default.
pub(crate) fn effective_config(
    db: &Database,
    mut original: GlobalProxyConfig,
) -> Result<GlobalProxyConfig, AppError> {
    let Some(receipt) = scoped(db) else {
        return Ok(original);
    };
    if let Some(local) = state::load(&store(&receipt))?.local_proxy {
        return Ok(local);
    }
    original.proxy_enabled = false;
    if let Some(port) = receipt.imported_port {
        original.listen_port = port;
    }
    Ok(original)
}

pub(crate) fn save_local_config(
    db: &Database,
    config: &GlobalProxyConfig,
) -> Result<bool, AppError> {
    let Some(receipt) = scoped(db) else {
        return Ok(false);
    };
    state::update(&store(&receipt), |live| {
        live.local_proxy = Some(config.clone())
    })?;
    Ok(true)
}
