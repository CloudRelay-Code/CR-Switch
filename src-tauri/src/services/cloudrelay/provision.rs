//! Only an authenticated registration or an explicit route selection may create keys.
use std::collections::HashSet;

use serde::Deserialize;
use serde_json::{json, Value};

use super::catalog::WireId;
use super::{
    compatibility, providers, CloudRelayCatalog, CloudRelayError as Error, CloudRelayPhase,
};
use crate::app_config::AppType;
use crate::store::AppState;

#[cfg(test)]
#[path = "provision_tests.rs"]
mod tests;

const APPS: [AppType; 3] = [AppType::Claude, AppType::Codex, AppType::Gemini];

// The console's /groups/available includes protocol restrictions omitted from
// the public group editor DTO. Its order is the site's default ordering.
#[derive(Deserialize)]
struct Group {
    id: WireId,
    name: Option<String>,
    platform: String,
    status: Option<String>,
    #[serde(default)]
    claude_code_only: bool,
    fallback_group_id: Option<WireId>,
    #[serde(default)]
    allow_messages_dispatch: bool,
}

fn select_group(groups: &[Group], app: &AppType, routing: bool) -> Option<u64> {
    let preferred = match app {
        AppType::Claude => "anthropic",
        AppType::Codex => "openai",
        AppType::Gemini => "gemini",
        _ => return None,
    };
    groups
        .iter()
        .filter_map(|group| {
            let id = group.id.number().filter(|id| *id <= i64::MAX as u64)?;
            let protocols = compatibility::candidates(
                app,
                group
                    .status
                    .as_deref()
                    .is_none_or(|status| status == "active"),
                Some(&group.platform),
                group.claude_code_only,
                group
                    .fallback_group_id
                    .as_ref()
                    .and_then(WireId::number)
                    .is_some(),
                group.allow_messages_dispatch,
                routing,
            )
            .ok()?;
            let direct = compatibility::native_protocols(app).contains(protocols.first()?);
            Some(((!direct, group.platform != preferred), id))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, id)| id)
}

fn occupied_groups(catalog: &CloudRelayCatalog, groups: &[Group]) -> HashSet<u64> {
    let now = chrono::Utc::now();
    let mut used = HashSet::new();
    for key in catalog.keys.iter().filter(|key| key.active_at(now)) {
        if let Some(id) = key
            .group_id
            .as_deref()
            .and_then(|id| id.parse::<u64>().ok())
        {
            used.insert(id);
        } else {
            // Older desktop exports can omit both group_id and group.id.
            used.extend(groups.iter().filter_map(|group| {
                if key.platform.as_ref() == Some(&group.platform) && key.group_name == group.name {
                    group.id.number()
                } else {
                    None
                }
            }));
        }
    }
    used
}

async fn reconciled_catalog(state: &AppState, revision: u64) -> Result<CloudRelayCatalog, Error> {
    let catalog = {
        let mut relay = state.cloudrelay.state();
        if relay.revision != revision || relay.session.is_none() {
            return Err(Error::StaleSession);
        }
        if relay.phase != CloudRelayPhase::SignedIn || relay.visible_snapshot().is_none() {
            return Err(relay.error.unwrap_or(Error::SyncFailed));
        }
        relay.syncing = true;
        relay.catalog()
    };
    if !catalog.persistent {
        return Err(Error::CredentialStoreUnavailable);
    }
    if catalog.model_base_url.is_none() {
        return Err(Error::UntrustedEndpoint);
    }
    providers::reconcile_at(state, Some(catalog.generation))
        .await
        .map_err(|_| Error::SyncFailed)?;
    Ok(catalog)
}

// The caller holds sync_gate from the initial session check through the last
// catalog publication. Logout remains possible, so every request is scoped.
async fn prepare_missing(state: &AppState, revision: u64, apps: &[AppType]) -> Result<(), Error> {
    let relay = &state.cloudrelay;
    let catalog = reconciled_catalog(state, revision).await?;
    let account = catalog.account.as_ref().ok_or(Error::StaleSession)?;
    let mut missing = Vec::new();
    for app in apps {
        if !providers::has_usable_provider(state, &catalog, app)? {
            missing.push(app);
        }
    }
    if missing.is_empty() {
        return Ok(());
    }

    let generation = catalog.generation;
    let available = relay
        .console_request(
            generation,
            &account.id,
            "GET",
            "/groups/available",
            &json!({}),
        )
        .await?;
    let Value::Array(entries) = available else {
        return Err(Error::InvalidResponse);
    };
    if entries.is_empty() {
        return Err(Error::NoAvailableGroup);
    }
    let groups: Vec<Group> = entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect();
    if groups.is_empty() {
        return Err(Error::InvalidResponse);
    }
    let mut used = occupied_groups(&catalog, &groups);
    let mut attempted = false;
    let mut failure = None;
    for app in &missing {
        let Some(group_id) = select_group(&groups, app, true) else {
            failure.get_or_insert(Error::NoAvailableGroup);
            continue;
        };
        // A temporarily unavailable model list must not mint another key for
        // the same group. Several clients can also share a single group.
        if !used.insert(group_id) {
            continue;
        }
        attempted = true;
        let body = json!({ "name": app.display_name(), "group_id": group_id });
        if let Err(error) = relay
            .console_request(generation, &account.id, "POST", "/keys", &body)
            .await
        {
            match error {
                Error::StaleSession | Error::SessionExpired | Error::RefreshUncertain => {
                    return Err(error);
                }
                Error::RateLimited => {
                    failure = Some(error);
                    break;
                }
                _ => {
                    if failure.is_none() || failure == Some(Error::NoAvailableGroup) {
                        failure = Some(error);
                    }
                }
            }
        }
    }

    // A lost POST response can still mean a committed key. Always read back
    // once, including after partial failure, and never replay the write here.
    if !attempted {
        return Err(failure.unwrap_or(Error::SyncFailed));
    }
    relay.sync_session(Some(revision)).await?;
    let updated = reconciled_catalog(state, revision).await?;
    if let Some(error) = failure {
        return Err(error);
    }
    for app in missing {
        if !providers::has_usable_provider(state, &updated, app)? {
            return Err(Error::SyncFailed);
        }
    }
    Ok(())
}

fn finish(state: &AppState, revision: u64, result: Result<(), Error>) -> Result<u64, Error> {
    let mut relay = state.cloudrelay.state();
    if relay.revision == revision || relay.session.is_none() {
        relay.syncing = false;
    }
    if let Err(error @ (Error::StaleSession | Error::SessionExpired | Error::RefreshUncertain)) =
        result
    {
        return Err(error);
    }
    if relay.revision != revision || relay.session.is_none() {
        return Err(Error::StaleSession);
    }
    if let Err(error) = result {
        // sync_session clears the previous error. Preserve a partial failure
        // for the status fetched after the registration notification.
        relay.error.get_or_insert(error);
    }
    Ok(relay.generation)
}

pub(crate) async fn register(state: &AppState, data: &Value) -> Result<(), Error> {
    let revision = state.cloudrelay.register(data).await?;
    // The registration login has already synchronized the complete catalog.
    let _gate = state.cloudrelay.sync_gate.lock().await;
    let result = prepare_missing(state, revision, &APPS).await;
    let _ = finish(state, revision, result);
    Ok(())
}

pub(crate) async fn prepare(
    state: &AppState,
    app: &AppType,
    account_id: &str,
    generation: u64,
) -> Result<u64, Error> {
    if !APPS.contains(app) {
        return Err(Error::InvalidResponse);
    }
    let _gate = state.cloudrelay.sync_gate.lock().await;
    let revision = {
        let relay = state.cloudrelay.state();
        let session = relay.session.as_ref().ok_or(Error::StaleSession)?;
        if relay.generation != generation || session.account.id != account_id {
            return Err(Error::StaleSession);
        }
        relay.revision
    };
    // A previous creation may have succeeded while the local sync failed.
    // Never plan a new write against that old snapshot.
    let result = match state.cloudrelay.sync_session(Some(revision)).await {
        Ok(()) => prepare_missing(state, revision, std::slice::from_ref(app)).await,
        Err(error) => Err(error),
    };
    finish(state, revision, result)
}
