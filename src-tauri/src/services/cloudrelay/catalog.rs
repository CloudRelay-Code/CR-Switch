use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use super::compatibility::ClientCompatibility;
use super::{reference, CloudRelayError, CloudRelayService, LoginKind};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRelayAccount {
    #[serde(deserialize_with = "deserialize_id")]
    pub id: String,
    pub email: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRelayKey {
    pub id: String,
    // 仅由公开状态填充，读取快照时忽略。
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub(crate) provider_id: Option<String>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub(crate) used_by_apps: Option<Vec<String>>,
    pub name: String,
    #[serde(default)]
    pub group_id: Option<String>,
    pub group_name: Option<String>,
    pub platform: Option<String>,
    pub group_rate_multiplier: Option<String>,
    pub masked_key: String,
    pub status: String,
    pub expires_at: Option<String>,
    #[serde(default)]
    pub claude_code_only: bool,
    #[serde(default)]
    pub fallback_group_id: Option<String>,
    #[serde(default)]
    pub allow_messages_dispatch: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) clients: Vec<ClientCompatibility>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRelayGroup {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub rate_multiplier: String,
    pub description: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct WireAvailableGroup {
    #[serde(deserialize_with = "deserialize_id")]
    id: String,
    name: String,
    platform: String,
    rate_multiplier: serde_json::Number,
    description: Option<String>,
}

impl From<WireAvailableGroup> for CloudRelayGroup {
    fn from(group: WireAvailableGroup) -> Self {
        Self {
            id: group.id,
            name: group.name,
            platform: group.platform,
            rate_multiplier: multiplier(group.rate_multiplier),
            description: group.description,
        }
    }
}

fn multiplier(value: serde_json::Number) -> String {
    let value = value.to_string();
    value.strip_suffix(".0").unwrap_or(&value).to_string()
}

pub struct CloudRelayCatalog {
    pub account: Option<CloudRelayAccount>,
    pub keys: Vec<CloudRelayKey>,
    pub model_base_url: Option<String>,
    pub generation: u64,
    pub persistent: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    pub(super) account_id: String,
    pub(super) model_base_url: Option<String>,
    pub(super) synchronized_at: String,
    pub(super) keys: Vec<StoredKey>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StoredKey {
    pub(super) metadata: CloudRelayKey,
    pub(super) reference: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum WireId {
    Number(u64),
    String(String),
}

impl WireId {
    pub(super) fn number(&self) -> Option<u64> {
        match self {
            Self::Number(value) => Some(*value),
            Self::String(value) => value.parse().ok(),
        }
        .filter(|id| *id > 0)
    }
}

fn deserialize_id<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    WireId::deserialize(de)?
        .number()
        .map(|id| id.to_string())
        .ok_or_else(|| serde::de::Error::custom("invalid id"))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WireGroup {
    id: Option<WireId>,
    name: Option<String>,
    platform: Option<String>,
    rate_multiplier: Option<serde_json::Number>,
    claude_code_only: bool,
    fallback_group_id: Option<WireId>,
    allow_messages_dispatch: bool,
}

#[derive(Deserialize)]
struct WireKey {
    id: WireId,
    user_id: Option<WireId>,
    name: String,
    key: String,
    status: String,
    expires_at: Option<String>,
    group_id: Option<WireId>,
    group: Option<WireGroup>,
}

impl WireKey {
    fn into_metadata(self, id: u64) -> (CloudRelayKey, String) {
        let group = self.group.unwrap_or_default();
        let masked_key = if self.key.len() >= 12 && self.key.is_ascii() {
            format!("••••{}", &self.key[self.key.len() - 4..])
        } else {
            "••••".into()
        };
        (
            CloudRelayKey {
                id: id.to_string(),
                provider_id: None,
                used_by_apps: None,
                name: self.name,
                group_id: self
                    .group_id
                    .or(group.id)
                    .and_then(|id| id.number())
                    .map(|id| id.to_string()),
                group_name: group.name,
                platform: group.platform,
                group_rate_multiplier: group.rate_multiplier.map(multiplier),
                masked_key,
                status: self.status,
                expires_at: self.expires_at,
                claude_code_only: group.claude_code_only,
                fallback_group_id: group
                    .fallback_group_id
                    .and_then(|id| id.number())
                    .map(|id| id.to_string()),
                allow_messages_dispatch: group.allow_messages_dispatch,
                clients: Vec::new(),
            },
            self.key,
        )
    }
}

#[derive(Deserialize)]
pub(super) struct KeyPage {
    pub(super) account: Option<CloudRelayAccount>,
    page: usize,
    page_size: usize,
    pages: usize,
    total: usize,
    items: Vec<WireKey>,
}

fn add_page(
    result: &mut BTreeMap<u64, WireKey>,
    page: KeyPage,
    expected_page: usize,
    total: usize,
    pages: usize,
    kind: LoginKind,
    account: &CloudRelayAccount,
) -> Result<(), CloudRelayError> {
    if page.page != expected_page
        || page.page_size != 100
        || page.total != total
        || page.pages != pages
        || page.items.len() != (total.saturating_sub((expected_page - 1) * 100)).min(100)
    {
        return Err(CloudRelayError::SyncFailed);
    }
    if kind == LoginKind::Browser
        && page.account.as_ref().map(|value| &value.id) != Some(&account.id)
    {
        return Err(CloudRelayError::StaleSession);
    }
    let account_id = account
        .id
        .parse::<u64>()
        .map_err(|_| CloudRelayError::InvalidResponse)?;
    for key in page.items {
        let id = key.id.number().ok_or(CloudRelayError::InvalidResponse)?;
        if key
            .user_id
            .as_ref()
            .is_some_and(|value| value.number() != Some(account_id))
        {
            return Err(CloudRelayError::StaleSession);
        }
        if key.key.is_empty()
            || key
                .key
                .bytes()
                .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
        {
            return Err(CloudRelayError::InvalidResponse);
        }
        if result
            .last_key_value()
            .is_some_and(|(previous, _)| *previous >= id)
        {
            return Err(CloudRelayError::SyncFailed);
        }
        result.insert(id, key);
    }
    Ok(())
}

impl CloudRelayService {
    pub(super) async fn collect_catalog(
        &self,
        revision: u64,
        kind: LoginKind,
        account: &CloudRelayAccount,
    ) -> Result<Vec<(CloudRelayKey, String)>, CloudRelayError> {
        let first = self.list_authorized(revision, kind, 1).await?;
        let pages = first.pages;
        let total = first.total;
        if pages != total.div_ceil(100).max(1) || pages > 4096 {
            return Err(CloudRelayError::SyncFailed);
        }
        let mut items = BTreeMap::new();
        add_page(&mut items, first, 1, total, pages, kind, account)?;
        for page_number in 2..=pages {
            let page = self.list_authorized(revision, kind, page_number).await?;
            add_page(&mut items, page, page_number, total, pages, kind, account)?;
        }
        Ok(items
            .into_iter()
            .map(|(id, item)| item.into_metadata(id))
            .collect())
    }

    pub(super) fn publish_catalog(
        &self,
        revision: u64,
        account: &CloudRelayAccount,
        keys: Vec<(CloudRelayKey, String)>,
    ) -> Result<(), CloudRelayError> {
        let mut state = self.state();
        if state.revision != revision || state.account().map(|value| &value.id) != Some(&account.id)
        {
            return Err(CloudRelayError::StaleSession);
        }

        let model_base_url = state.capabilities.model_base_url.clone();
        let previous: HashMap<_, _> = state
            .device
            .snapshot
            .as_ref()
            .filter(|snapshot| {
                snapshot.account_id == account.id && snapshot.model_base_url == model_base_url
            })
            .into_iter()
            .flat_map(|snapshot| snapshot.keys.iter())
            .map(|entry| (&entry.metadata.id, &entry.reference))
            .collect();

        let mut new_references = Vec::new();
        let mut values = HashMap::with_capacity(keys.len());
        let mut entries = Vec::with_capacity(keys.len());
        for (metadata, value) in keys {
            let reusable = previous
                .get(&metadata.id)
                .copied()
                .filter(|old| self.vault.load(old).ok().flatten().as_deref() == Some(&value));
            let reference = match reusable {
                Some(existing) => existing.clone(),
                None => {
                    let reference = reference("key", self.api.origin(), &account.id, &metadata.id);
                    new_references.push(reference.clone());
                    reference
                }
            };
            values.insert(reference.clone(), value);
            entries.push(StoredKey {
                metadata,
                reference,
            });
        }
        let snapshot = Snapshot {
            account_id: account.id.clone(),
            model_base_url: model_base_url.clone(),
            synchronized_at: chrono::Utc::now().to_rfc3339(),
            keys: entries,
        };
        let persist = (|| {
            let mut journal = state.device.clone();
            journal.references.extend(
                new_references
                    .iter()
                    .map(|id| (id.clone(), model_base_url.clone())),
            );
            self.write_device(&mut state, journal)?;
            for reference in &new_references {
                self.vault.store(reference, &values[reference])?;
            }
            let mut device = state.device.clone();
            device.snapshot = Some(snapshot.clone());
            self.write_device(&mut state, device)
        })();
        if persist.is_err() {
            state.memory_snapshot = Some(snapshot);
            state.memory_keys = values;
        } else {
            state.memory_snapshot = None;
            state.memory_keys.clear();
        }
        self.reap_unused(&mut state);
        state.generation = state.generation.wrapping_add(1);
        state.error = persist.err();
        Ok(())
    }
}
