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

// Old single-model profiles still open. A group save rebuilds the menu from
// trusted catalog data and never accepts channel IDs from the renderer.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QuickPick {
    #[serde(default)]
    id: String,
    provider_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group_id: Option<String>,
    #[serde(default)]
    model: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    model_ids: BTreeMap<String, String>,
}

impl QuickPick {
    fn build(&mut self, state: &AppState, previous: Option<&Self>) -> Result<(), String> {
        let card = state
            .db
            .get_provider_by_id(&self.provider_id, &AppType::Cursor)
            .map_err(|_| DENIED)?
            .ok_or(DENIED)?;
        let group = providers::managed_meta(&card).and_then(|meta| meta.group_id.as_ref());
        if group != self.group_id.as_ref() {
            return Err(DENIED.into());
        }
        let models =
            cursor_tools::agent_group_models(state, &self.provider_id).map_err(|_| DENIED)?;
        if models.is_empty() {
            return Err("cursorAgentEmptyGroup".into());
        }
        if models.len() > 512 {
            return Err(INVALID.into());
        }
        let previous =
            previous.filter(|p| p.provider_id == self.provider_id && p.group_id == self.group_id);
        if self.model.is_empty() {
            self.model = models[0].clone();
        }
        self.model_ids.clear();
        for name in models {
            let known = previous.and_then(|p| {
                if p.model == name {
                    Some(&p.id)
                } else {
                    p.model_ids.get(&name)
                }
            });
            let id = known.cloned().unwrap_or_else(|| Uuid::new_v4().to_string());
            self.model_ids.insert(name, id);
        }
        self.id = self.model_ids.get(&self.model).cloned().ok_or(DENIED)?;
        Ok(())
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quick: Option<QuickPick>,
}

impl Profile {
    pub(crate) fn group_provider(&self) -> Option<&str> {
        self.quick.as_ref().map(|p| p.provider_id.as_str())
    }

    fn effective(&self) -> Self {
        let Some(pick) = &self.quick else {
            return self.clone();
        };
        let row = |model: &String, id: &String| Row {
            id: id.clone(),
            provider_id: pick.provider_id.clone(),
            model: model.clone(),
            slot_ids: vec!["primary".into()],
            auto: false,
        };
        let mut rows = vec![row(&pick.model, &pick.id)];
        rows.extend(
            pick.model_ids
                .iter()
                .filter(|(model, _)| *model != &pick.model)
                .map(|(model, id)| row(model, id)),
        );
        Self {
            revision: self.revision,
            strategy: "manual".into(),
            retries: 0,
            control: pick.id.clone(),
            rows,
            quick: self.quick.clone(),
        }
    }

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

fn configured(state: &AppState) -> Result<Option<Saved>, String> {
    let Some(text) = state.db.get_setting(KEY).map_err(|_| INVALID)? else {
        return Ok(None);
    };
    let saved: Saved = serde_json::from_str(&text).map_err(|_| INVALID)?;
    if !saved.profile.effective().valid() {
        return Err(INVALID.into());
    }
    Ok(Some(saved))
}

pub(crate) fn load(state: &AppState) -> Result<Option<Profile>, String> {
    Ok(configured(state)?.map(|s| s.profile))
}

// All reads for launch, catalog and per-turn authorization use this view.
fn stored(state: &AppState) -> Result<Option<Saved>, String> {
    Ok(configured(state)?.map(|mut saved| {
        saved.profile = saved.profile.effective();
        saved
    }))
}

pub(crate) fn save(state: &AppState, mut profile: Profile) -> Result<Profile, String> {
    let _guard = WRITES.lock_recover();
    let prior = load(state)?;
    if prior.as_ref().map_or(0, |p| p.revision) != profile.revision {
        return Err(STALE.into());
    }
    if let Some(mut pick) = profile.quick.take() {
        // A group does not enable the advanced editor's cross-card policy.
        profile = prior.unwrap_or_else(|| Profile {
            revision: 0,
            strategy: "manual".into(),
            retries: 5,
            control: "native".into(),
            rows: Vec::new(),
            quick: None,
        });
        pick.build(state, profile.quick.as_ref())?;
        profile.quick = Some(pick);
        return persist(state, profile);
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
    persist(state, profile)
}

fn persist(state: &AppState, mut profile: Profile) -> Result<Profile, String> {
    profile.revision += 1;
    let active = profile.effective();
    if !active.valid() {
        return Err(INVALID.into());
    }
    let bindings = bindings(state, &active.rows, active.quick.as_ref())?;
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

fn bindings(state: &AppState, rows: &[Row], quick: Option<&QuickPick>) -> Result<Bindings, String> {
    // A group shares one endpoint and primary credential. Check its inventory
    // once, instead of reparsing the full card for every model on each turn.
    let group = if let Some(pick) = quick {
        let first = rows.first().ok_or(DENIED)?;
        let source = card(state, first)?;
        if providers::managed_meta(&source).and_then(|m| m.group_id.as_ref())
            != pick.group_id.as_ref()
        {
            return Err(DENIED.into());
        }
        let models = cursor_tools::agent_group_models(state, &pick.provider_id)
            .map_err(|_| DENIED)?
            .into_iter()
            .collect::<HashSet<_>>();
        if rows.iter().any(|r| {
            r.provider_id != pick.provider_id
                || r.slot_ids != ["primary"]
                || r.auto
                || !models.contains(&r.model)
        }) {
            return Err(DENIED.into());
        }
        Some(source)
    } else {
        None
    };
    let routes = selected(
        state,
        if group.is_some() { &rows[..1] } else { rows },
        false,
    )?;
    let mut out = Bindings::new();
    for (index, row) in rows.iter().enumerate() {
        let route = &routes[if group.is_some() { 0 } else { index }];
        let individual;
        let card = if let Some(source) = &group {
            source
        } else {
            if !cursor_tools::agent_saved(&state.db, &row.provider_id, &row.model)
                .map_err(|_| DENIED)?
            {
                return Err(DENIED.into());
            }
            individual = card(state, row)?;
            &individual
        };
        let protocol = cursor_gateway::model_protocol(card, &row.model);
        if !matches!(
            protocol,
            "chat_completions" | "responses" | "messages" | "gemini_native"
        ) {
            return Err(DENIED.into());
        }
        let base = cursor::endpoint(route["baseUrl"].as_str().ok_or(DENIED)?, false)
            .map_err(|_| DENIED)?;
        if base.scheme() != "https" && !matches!(base.host_str(), Some("127.0.0.1" | "[::1]")) {
            return Err(DENIED.into());
        }
        let relay = providers::managed_meta(card);
        let managed = relay.is_some();
        let mut live_group = None;
        if let Some(meta) = relay {
            let catalog = state.cloudrelay.catalog();
            let key = catalog
                .keys
                .iter()
                .find(|k| Some(&k.id) == meta.key_id.as_ref())
                .ok_or(DENIED)?;
            // Legacy cards can lack group metadata. Bind those to the live
            // membership too, so a later key reassignment invalidates the grant.
            if meta.group_id.is_some() && key.group_id != meta.group_id {
                return Err(DENIED.into());
            }
            live_group = key.group_id.clone();
            let expected = catalog.model_base_url.ok_or(DENIED)?;
            cursor::check_managed_endpoint(card, &expected).map_err(|_| DENIED)?;
        } else if providers::reserved_id(&card.id) {
            return Err(DENIED.into());
        }
        for slot in route["slots"].as_array().ok_or(DENIED)? {
            let slot_id = slot["id"].as_str().ok_or(DENIED)?;
            if !managed && !journal::uuid(slot["reference"].as_str().ok_or(DENIED)?) {
                return Err(DENIED.into());
            }
            let key = format!("{}/{slot_id}", row.id);
            let mut bytes = serde_json::to_vec(&(
                &row.provider_id,
                &row.model,
                protocol,
                &route["baseUrl"],
                slot,
                managed,
            ))
            .map_err(|_| DENIED)?;
            if let Some(group) = live_group.as_deref() {
                bytes.extend_from_slice(group.as_bytes());
            }
            out.insert(key, format!("{:x}", Sha256::digest(bytes)));
        }
    }
    Ok(out)
}

impl Saved {
    fn check(&self, state: &AppState, rows: &[Row]) -> Result<Bindings, String> {
        let current = bindings(state, rows, self.profile.quick.as_ref())?;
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
    let saved = configured(state)?.ok_or(INVALID)?;
    let profile = saved.profile.effective();
    saved.check(state, &profile.rows)?;
    let mut rows = Vec::new();
    for row in &profile.rows {
        let model = journal::label(&row.model, "Model");
        let label = if saved.profile.quick.is_some() {
            format!("CRS · {model}")
        } else {
            let name = journal::label(&card(state, row)?.name, "Channel");
            format!("{name} · {model}")
        };
        rows.push(json!({"id":row.id,"label":label,"auto":row.auto,"model":model}));
    }
    Ok(json!({"revision":profile.revision,"control":profile.control,"rows":rows}))
}
