//! The helper does not choose its own grants. Each continuation must match the winner
//! independently observed and durably recorded by the parent.
use super::*;
use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::services::cursor_agent) struct Authorization {
    pub(in crate::services::cursor_agent) protocol: Rpc,
    pub(super) turn: String,
    pub(super) revision: u64,
    pub(super) selection: String,
    pub(super) channel_ids: Vec<String>,
    pub(super) locked: String,
}

struct Grant {
    protocol: Rpc,
    revision: u64,
    selection: String,
    channel_ids: Vec<String>,
    approved: Bindings,
    labels: BTreeMap<String, journal::Labels>,
    winner: Option<String>,
    confirmed: HashSet<String>,
    revoked: bool,
    pending: bool,
    limit: usize,
    touched: Instant,
}

#[derive(Default)]
pub(in crate::services::cursor_agent) struct Grants {
    active: HashMap<String, Grant>,
    // Tombstones are scoped to this child, preventing stale messages from reopening a turn.
    used: HashSet<String>,
    requests: HashSet<String>,
}

impl Authorization {
    fn initial(&self, profile: &Profile) -> Result<Vec<Row>, String> {
        if !self.locked.is_empty() || self.revision != profile.revision {
            return Err(STALE.into());
        }
        if self.selection == "auto" && !matches!(profile.control.as_str(), "native" | "auto") {
            return Err(DENIED.into());
        }
        let allowed = profile
            .rows
            .iter()
            .filter(|r| {
                if self.selection == "auto" {
                    r.auto
                } else {
                    r.id == self.selection
                }
            })
            .collect::<Vec<_>>();
        if allowed.is_empty() || allowed.iter().map(|r| &r.id).ne(&self.channel_ids) {
            return Err(DENIED.into());
        }
        Ok(allowed.into_iter().cloned().collect())
    }

    fn continuation(&self, grant: &Grant, profile: &Profile) -> Result<Vec<Row>, String> {
        if grant.pending
            || self.protocol != grant.protocol
            || self.revision != grant.revision
            || self.selection != grant.selection
            || self.channel_ids != grant.channel_ids
            || grant.winner.as_ref() != Some(&self.locked)
        {
            return Err(DENIED.into());
        }
        Ok(vec![current_slot(profile, &self.selection, &self.locked)?])
    }
}

fn current_slot(profile: &Profile, selection: &str, candidate: &str) -> Result<Row, String> {
    let (channel, slot) = candidate.split_once('/').ok_or(DENIED)?;
    let mut row = profile
        .rows
        .iter()
        .find(|r| {
            r.id == channel
                && (selection != "auto" || r.auto)
                && r.slot_ids.iter().any(|s| s == slot)
        })
        .cloned()
        .ok_or(DENIED)?;
    row.slot_ids = vec![slot.to_owned()];
    Ok(row)
}

fn labels(
    state: &AppState,
    rows: &[Row],
    routes: &[Value],
) -> Result<BTreeMap<String, journal::Labels>, String> {
    let mut labels = BTreeMap::new();
    for (row, route) in rows.iter().zip(routes) {
        let card = card(state, row)?;
        let slots = route["slots"].as_array().ok_or(DENIED)?;
        let safe = |raw: &str, fallback: &str| {
            if slots
                .iter()
                .filter_map(|s| s["key"].as_str())
                .any(|key| raw.contains(key))
            {
                fallback.to_owned()
            } else {
                journal::label(raw, fallback)
            }
        };
        let channel = safe(
            providers::managed_meta(&card)
                .and_then(|meta| meta.group_name.as_deref())
                .filter(|group| !group.trim().is_empty())
                .unwrap_or(&card.name),
            "Channel",
        );
        let model = safe(&row.model, "Model");
        for slot in &row.slot_ids {
            let name = if slot == "primary" {
                "Primary"
            } else {
                card.settings_config["credentialSlots"]
                    .as_array()
                    .and_then(|a| a.iter().find(|item| item["id"] == *slot))
                    .and_then(|item| item["label"].as_str())
                    .ok_or(DENIED)?
            };
            labels.insert(
                format!("{}/{slot}", row.id),
                journal::Labels {
                    channel: channel.clone(),
                    model: model.clone(),
                    slot: safe(name, "Backup"),
                },
            );
        }
    }
    Ok(labels)
}

impl Grants {
    pub(in crate::services::cursor_agent) fn end(&mut self, turn: &str) {
        self.active.remove(turn);
    }

    pub(in crate::services::cursor_agent) fn expire(&mut self) {
        self.active
            .retain(|_, g| g.touched.elapsed() < Duration::from_secs(60 * 60));
    }

    pub(in crate::services::cursor_agent) fn authorize(
        &mut self,
        state: &AppState,
        request: &Authorization,
    ) -> Result<Value, String> {
        self.expire();
        if !journal::uuid(&request.turn) {
            return Err(DENIED.into());
        }
        // Remove first. A denial is terminal and cannot be followed by a new authorization.
        let prior = self.active.remove(&request.turn);
        let _guard = WRITES.lock_recover();
        let saved = stored(state)?.ok_or(DENIED)?;
        let profile = &saved.profile;
        let rows = if let Some(grant) = &prior {
            request.continuation(grant, profile)?
        } else {
            if self.active.len() >= 256
                || self.used.len() >= 65536
                || !self.used.insert(request.turn.clone())
            {
                return Err(DENIED.into());
            }
            request.initial(profile)?
        };
        let approved = saved.check(state, &rows)?;
        if prior
            .as_ref()
            .is_some_and(|g| g.approved.get(&request.locked) != approved.get(&request.locked))
        {
            return Err(DENIED.into());
        }
        let mut routes = selected(state, &rows, true)?;
        let (labels, limit) = if let Some(mut g) = prior {
            let label = g.labels.remove(&request.locked).ok_or(DENIED)?;
            (BTreeMap::from([(request.locked.clone(), label)]), 1)
        } else {
            (labels(state, &rows, &routes)?, profile.retries as usize + 1)
        };
        // Re-read after resolving credentials to detect card replacement, key rotation,
        // revocation or account change during an interactive keychain request.
        if saved.check(state, &rows)? != approved {
            return Err(DENIED.into());
        }
        for (row, route) in rows.iter().zip(&mut routes) {
            route["id"] = json!(row.id);
            route["model"] = json!("agent");
        }
        let snapshot = json!({"revision":request.revision,"routes":routes,"policy":{
            "enabled":true,"strategy":profile.strategy,"maxFailoverAttempts":limit-1,
            "sessionAffinity":false,"latencyWeight":25,"costWeight":25,"reliabilityWeight":25,"balanceWeight":25
        }});
        self.active.insert(
            request.turn.clone(),
            Grant {
                protocol: request.protocol,
                revision: request.revision,
                selection: request.selection.clone(),
                channel_ids: request.channel_ids.clone(),
                approved,
                labels,
                winner: None,
                confirmed: HashSet::new(),
                revoked: false,
                pending: true,
                limit,
                touched: Instant::now(),
            },
        );
        Ok(snapshot)
    }

    // Ranking, queuing and a slow preceding provider can all outlive a
    // configuration edit. Revalidate the exact slot after the queue, including
    // its original binding even if the user has already saved a replacement.
    pub(in crate::services::cursor_agent) fn confirm(
        &mut self,
        state: &AppState,
        turn: &str,
        candidate: &str,
    ) -> bool {
        self.expire();
        let Some(grant) = self.active.get_mut(turn) else {
            return false;
        };
        if !grant.pending || grant.revoked {
            return false;
        }
        grant.revoked = true;
        if grant.confirmed.len() >= grant.limit || grant.confirmed.contains(candidate) {
            return false;
        }
        let Some(original) = grant.approved.get(candidate) else {
            return false;
        };
        let _guard = WRITES.lock_recover();
        let Ok(Some(saved)) = stored(state) else {
            return false;
        };
        let Ok(row) = current_slot(&saved.profile, &grant.selection, candidate) else {
            return false;
        };
        if !saved
            .check(state, &[row])
            .is_ok_and(|bindings| bindings.get(candidate) == Some(original))
        {
            return false;
        }
        grant.revoked = false;
        grant.touched = Instant::now();
        grant.confirmed.insert(candidate.to_owned())
    }

    pub(in crate::services::cursor_agent) fn observe(
        &mut self,
        observation: journal::Observation,
        path: &Path,
    ) -> Result<Rpc, String> {
        let turn = observation.turn.clone();
        let mut grant = self.active.remove(&turn).ok_or(DENIED)?;
        if !grant.pending
            || self.requests.len() >= 262144
            || !self.requests.insert(observation.request_id.clone())
        {
            return Err(DENIED.into());
        }
        grant.labels.retain(|key, _| grant.confirmed.contains(key));
        let (row, winner) = observation.project(&grant.labels, grant.limit)?;
        if grant.revoked && winner.is_some() {
            return Err(DENIED.into());
        }
        journal::append(path, row)?;
        let protocol = grant.protocol;
        if let Some(winner) = winner {
            grant.approved.retain(|id, _| *id == winner);
            grant.labels.retain(|id, _| *id == winner);
            grant.winner = Some(winner);
            grant.pending = false;
            grant.touched = Instant::now();
            self.active.insert(turn, grant);
        }
        Ok(protocol)
    }
}
