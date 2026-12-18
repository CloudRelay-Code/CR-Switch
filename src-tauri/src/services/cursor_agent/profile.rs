//! Public profile and private binding fingerprints. Neither saving nor catalog reads fetch keys.
use super::journal;
use crate::{
    services::{
        cloudrelay::providers,
        cursor,
        cursor_gateway::{self, Selection},
        cursor_tools,
    },
    sync_utils::MutexExt,
    AppState, AppType,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Mutex,
};
use uuid::Uuid;

mod grants;
pub(super) use grants::{Authorization, Grants};
#[cfg(test)]
mod tests;

static WRITES: Mutex<()> = Mutex::new(());
const KEY: &str = "cursor.agent.profile.v1";
const INVALID: &str = "cursorAgentProfile";
const STALE: &str = "cursorAgentRevision";
const DENIED: &str = "cursorAgentBinding";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Rpc {
    Classic,
    Inference,
}

impl Rpc {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Inference => "inference",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Row {
    id: String,
    provider_id: String,
    model: String,
    slot_ids: Vec<String>,
    auto: bool,
}

impl Row {
    fn valid(&self) -> bool {
        let mut seen = HashSet::new();
        let field = |s: &str, max| {
            !s.is_empty() && s.trim() == s && s.len() <= max && !s.chars().any(char::is_control)
        };
        journal::uuid(&self.id)
            && field(&self.provider_id, 256)
            && field(&self.model, 512)
            && (1..=64).contains(&self.slot_ids.len())
            && self
                .slot_ids
                .iter()
                .all(|id| (id == "primary" || journal::uuid(id)) && seen.insert(id))
    }

    fn choice(&self) -> Selection {
        let mut slots = self.slot_ids.clone();
        slots.sort_by_key(|id| id != "primary");
        Selection {
            provider_id: self.provider_id.clone(),
            model: self.model.clone(),
            public_model: Some(self.id.clone()),
            slot_ids: slots,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Profile {
    revision: u64,
    strategy: String,
    retries: u8,
    control: String,
    rows: Vec<Row>,
}

impl Profile {
    fn valid(&self) -> bool {
        let mut pairs = HashSet::new();
        let mut ids = HashSet::new();
        (1..=512).contains(&self.rows.len())
            && self.retries <= 5
            && self.revision > 0
            && self.revision < (1 << 53)
            && matches!(
                self.strategy.as_str(),
                "manual" | "balanced" | "latency" | "cost" | "stability"
            )
            && self
                .rows
                .iter()
                .all(|r| r.valid() && ids.insert(&r.id) && pairs.insert((&r.provider_id, &r.model)))
            && match self.control.as_str() {
                "native" => true,
                "auto" => self.rows.iter().any(|r| r.auto),
                _ => ids.contains(&self.control),
            }
    }
}

// Fingerprint each slot separately. Revoking an unused backup cannot redirect an active turn.
type Bindings = BTreeMap<String, String>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    profile: Profile,
    bindings: Bindings,
}

fn stored(state: &AppState) -> Result<Option<Saved>, String> {
    let Some(text) = state.db.get_setting(KEY).map_err(|_| INVALID)? else {
        return Ok(None);
    };
    let saved: Saved = serde_json::from_str(&text).map_err(|_| INVALID)?;
    if !saved.profile.valid() {
        return Err(INVALID.into());
    }
    Ok(Some(saved))
}

pub(crate) fn load(state: &AppState) -> Result<Option<Profile>, String> {
    Ok(stored(state)?.map(|s| s.profile))
}

pub(crate) fn save(state: &AppState, mut profile: Profile) -> Result<Profile, String> {
    let _guard = WRITES.lock_recover();
    let prior = load(state)?;
    if prior.as_ref().map_or(0, |p| p.revision) != profile.revision {
        return Err(STALE.into());
    }
    if profile.rows.len() > 512 {
        return Err(INVALID.into());
    }
    for row in &mut profile.rows {
        let old = prior.as_ref().and_then(|p| {
            p.rows
                .iter()
                .find(|r| r.provider_id == row.provider_id && r.model == row.model)
        });
        if row.id.is_empty() {
            row.id = old
                .map(|r| r.id.clone())
                .unwrap_or_else(|| Uuid::new_v4().to_string());
        } else if old.is_none_or(|r| r.id != row.id) {
            return Err(INVALID.into());
        }
    }
    profile.revision += 1;
    if !profile.valid() {
        return Err(INVALID.into());
    }
    let bindings = bindings(state, &profile.rows)?;
    let saved = Saved { profile, bindings };
    let text = serde_json::to_string(&saved).map_err(|_| INVALID)?;
    state.db.set_setting(KEY, &text).map_err(|_| INVALID)?;
    Ok(saved.profile)
}

fn selected(state: &AppState, rows: &[Row], resolve: bool) -> Result<Vec<Value>, String> {
    let choices = rows.iter().map(Row::choice).collect::<Vec<_>>();
    let Ok(Value::Array(routes)) = cursor_gateway::selected(state, &choices, resolve) else {
        return Err(DENIED.into());
    };
    if routes.len() != rows.len() || routes.is_empty() {
        return Err(DENIED.into());
    }
    Ok(routes)
}

fn card(state: &AppState, row: &Row) -> Result<crate::provider::Provider, String> {
    state
        .db
        .get_provider_by_id(&row.provider_id, &AppType::Cursor)
        .map_err(|_| DENIED)?
        .ok_or_else(|| DENIED.into())
}

fn bindings(state: &AppState, rows: &[Row]) -> Result<Bindings, String> {
    let routes = selected(state, rows, false)?;
    let mut out = Bindings::new();
    for (row, route) in rows.iter().zip(routes) {
        if !cursor_tools::agent_saved(&state.db, &row.provider_id, &row.model)
            .map_err(|_| DENIED)?
            || !matches!(
                route["protocol"].as_str(),
                Some("chat_completions" | "responses" | "messages" | "gemini_native")
            )
        {
            return Err(DENIED.into());
        }
        let base = cursor::endpoint(route["baseUrl"].as_str().ok_or(DENIED)?, false)
            .map_err(|_| DENIED)?;
        if base.scheme() != "https" && !matches!(base.host_str(), Some("127.0.0.1" | "[::1]")) {
            return Err(DENIED.into());
        }
        let card = card(state, row)?;
        let managed = providers::managed_meta(&card).is_some();
        if managed {
            let expected = state.cloudrelay.catalog().model_base_url.ok_or(DENIED)?;
            cursor::check_managed_endpoint(&card, &expected).map_err(|_| DENIED)?;
        } else if providers::reserved_id(&card.id) {
            return Err(DENIED.into());
        }
        for slot in route["slots"].as_array().ok_or(DENIED)? {
            let slot_id = slot["id"].as_str().ok_or(DENIED)?;
            if !managed && !journal::uuid(slot["reference"].as_str().ok_or(DENIED)?) {
                return Err(DENIED.into());
            }
            let key = format!("{}/{slot_id}", row.id);
            let bytes = serde_json::to_vec(&(
                &row.provider_id,
                &row.model,
                &route["protocol"],
                &route["baseUrl"],
                slot,
                managed,
            ))
            .map_err(|_| DENIED)?;
            out.insert(key, format!("{:x}", Sha256::digest(bytes)));
        }
    }
    Ok(out)
}

impl Saved {
    fn check(&self, state: &AppState, rows: &[Row]) -> Result<Bindings, String> {
        let current = bindings(state, rows)?;
        if current
            .iter()
            .any(|(id, v)| self.bindings.get(id) != Some(v))
        {
            return Err(DENIED.into());
        }
        Ok(current)
    }
}

pub(super) fn validate(state: &AppState, revision: u64) -> Result<(), String> {
    let saved = stored(state)?.ok_or(INVALID)?;
    if saved.profile.revision != revision {
        return Err(STALE.into());
    }
    saved.check(state, &saved.profile.rows)?;
    Ok(())
}

pub(super) fn catalog(state: &AppState) -> Result<Value, String> {
    let saved = stored(state)?.ok_or(INVALID)?;
    let profile = &saved.profile;
    saved.check(state, &profile.rows)?;
    let mut rows = Vec::new();
    for row in &profile.rows {
        let name = journal::label(&card(state, row)?.name, "Channel");
        let model = journal::label(&row.model, "Model");
        rows.push(
            json!({"id":row.id,"label":format!("{name} · {model}"),"auto":row.auto,"model":model}),
        );
    }
    Ok(json!({"revision":profile.revision,"control":profile.control,"rows":rows}))
}
