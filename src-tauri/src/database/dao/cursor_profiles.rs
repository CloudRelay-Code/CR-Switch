//! Credential-free Cursor import drafts. Only the settings row is written.
use crate::database::{lock_conn, Database};
use crate::error::AppError;
use crate::services::cloudrelay::providers::{card_id, reserved_id};
use crate::services::cloudrelay::CloudRelayService;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const PREFIX: &str = "cursor_profile_draft/";
fn invalid(code: &'static str) -> AppError {
    AppError::Message(code.to_owned())
}
fn db_error(_: rusqlite::Error) -> AppError {
    invalid("cursorProfileDatabase")
}
fn string<'a>(obj: &'a Value, key: &str) -> &'a str {
    obj.get(key).and_then(Value::as_str).unwrap_or("")
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SourceModel {
    pub adapter_id: String,
    pub model_id: String,
    #[serde(default)]
    pub group_name: String,
    #[serde(default)]
    pub display_name: String,
    pub binding_state: String,
    #[serde(default)]
    pub fields: BTreeMap<String, Value>,
    #[serde(default)]
    pub changes: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ParsedProfile {
    pub profile: Value,
    pub models: Vec<SourceModel>,
    #[serde(default)]
    pub routing: Option<Value>,
    #[serde(default)]
    pub skipped_domains: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProfileBinding {
    pub adapter_id: String,
    pub provider_id: String,
    pub slot_id: String,
    pub version: String,
    #[serde(default)]
    pub keep_local: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ManagedReference {
    pub origin: String,
    pub account_id: String,
    pub key_id: String,
    pub credential_version: String,
}
#[derive(Clone, Default)]
pub(crate) struct ProfileDirectory {
    pub verified: BTreeMap<String, ManagedReference>,
}

impl ProfileDirectory {
    pub(crate) fn local(service: &CloudRelayService) -> Self {
        let (catalog, versions) = service.cursor_binding_catalog();
        let mut directory = Self::default();
        let Some(account) = catalog.account else {
            return directory;
        };
        for key in catalog.keys {
            let Some(version) = versions.get(&key.id) else {
                continue;
            };
            let origin = service.account_origin();
            directory.verified.insert(
                card_id(origin, &account.id, &key.id),
                ManagedReference {
                    origin: origin.to_owned(),
                    account_id: account.id.clone(),
                    key_id: key.id,
                    credential_version: version.clone(),
                },
            );
        }
        directory
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BindingCandidate {
    pub provider_id: String,
    pub slot_id: String,
    pub name: String,
    pub source: String,
    pub available: bool,
    pub status: String,
    pub version: String,
    pub fields: BTreeMap<String, Value>,
    pub explicit_fields: BTreeSet<String>,
    pub model_windows: BTreeMap<String, u32>,
    #[serde(skip)]
    managed: Option<ManagedReference>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CursorDraftSelection {
    pub adapter_id: String,
    pub provider_id: String,
    pub model: String,
    pub public_model: String,
    pub slot_ids: Vec<String>,
    pub fields: BTreeMap<String, Value>,
    pub binding_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    managed_reference: Option<ManagedReference>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CursorProfileDraft {
    pub id: String,
    pub name: String,
    pub selections: Vec<CursorDraftSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<Value>,
}

fn hash(value: &Value) -> String {
    fn sorted(v: &Value) -> Value {
        match v {
            Value::Array(rows) => Value::Array(rows.iter().map(sorted).collect()),
            Value::Object(map) => {
                let by_key: BTreeMap<_, _> =
                    map.iter().map(|(k, v)| (k.clone(), sorted(v))).collect();
                Value::Object(by_key.into_iter().collect())
            }
            v => v.clone(),
        }
    }
    format!("{:x}", Sha256::digest(sorted(value).to_string().as_bytes()))
}
fn mapped_field(key: &str) -> Option<&'static str> {
    match key {
        "name" | "displayName" => Some("displayName"),
        "baseUrl" | "baseURL" => Some("baseURL"),
        "model" | "modelID" => Some("modelID"),
        "groupName" => Some("groupName"),
        "upstreamProtocol" | "connectionMode" => Some("type"),
        "reasoningEffort" => Some("reasoningEffort"),
        "contextWindowTokens" => Some("contextWindowTokens"),
        "maxCompletionTokens" => Some("maxCompletionTokens"),
        "supplierID" => Some("supplierID"),
        "protocolMode" => Some("protocolMode"),
        "openAIEndpoint" => Some("openAIEndpoint"),
        "openAIServiceTier" => Some("openAIServiceTier"),
        "anthropicThinkingEffort" => Some("anthropicThinkingEffort"),
        "anthropicMaxTokens" => Some("anthropicMaxTokens"),
        "thinkingBudgetTokens" => Some("thinkingBudgetTokens"),
        "fastMode" => Some("fastMode"),
        "customHeadersEnabled" => Some("customHeadersEnabled"),
        _ => None,
    }
}
fn candidates(
    conn: &Connection,
    directory: &ProfileDirectory,
) -> Result<Vec<BindingCandidate>, AppError> {
    // Extract only binding metadata and approved card fields. Keep secret values out of the query.
    let mut stmt = conn.prepare(r#"
        SELECT id, name,
            json_object(
                'baseURL', COALESCE(json_extract(settings_config, '$.baseUrl'), ''),
                'modelID', COALESCE(json_extract(settings_config, '$.model'), ''),
                'protocol', COALESCE(json_extract(settings_config, '$.upstreamProtocol'), ''),
                'groupName', COALESCE(json_extract(meta, '$.cloudrelay.groupName'), json_extract(settings_config, '$.groupName'), '')
            ),
            json_extract(settings_config, '$.credentialRef'),
            json_type(meta, '$.cloudrelay') = 'object', json_extract(meta, '$.cloudrelay.keyId'),
            COALESCE(json_extract(meta, '$.cloudrelay.detached'), 0),
            json_extract(meta, '$.cloudrelay.activationDisabledReason'),
            (SELECT json_group_array(json(edit.value -> 'path')) FROM (
                SELECT value FROM json_each(meta, '$.cloudrelay.localEdits.fields') WHERE type = 'object'
                UNION ALL SELECT value FROM json_each(meta, '$.cloudrelay.localEdits.scopedFields.direct') WHERE type = 'object'
            ) edit WHERE json_type(edit.value, '$.path') = 'array'),
            (SELECT json_group_array(json_object(
                'id', json_extract(slot.value, '$.id'),
                'name', COALESCE(json_extract(slot.value, '$.label'), json_extract(slot.value, '$.name')),
                'ref', json_extract(slot.value, '$.reference')
            )) FROM json_each(settings_config, '$.credentialSlots') slot WHERE slot.type = 'object'),
            (SELECT json_group_object(field.key, json(settings_config -> field.key))
                FROM json_each(settings_config) field WHERE
                (field.type = 'text' AND field.key IN ('reasoningEffort','supplierID','protocolMode','openAIEndpoint','openAIServiceTier','anthropicThinkingEffort')) OR
                (field.type = 'integer' AND field.key IN ('contextWindowTokens','maxCompletionTokens','anthropicMaxTokens','thinkingBudgetTokens')) OR
                (field.type IN ('true','false') AND field.key IN ('fastMode','customHeadersEnabled'))),
            (SELECT json_group_object(entry.key, entry.value)
                FROM settings s JOIN json_each(CASE WHEN json_valid(s.value) THEN s.value ELSE '{}' END, '$.configured') entry
                WHERE s.key = 'cursor_model_tools_v1:' || providers.id AND entry.type = 'integer' AND entry.value BETWEEN 1 AND 4294967295)
        FROM providers
        WHERE app_type = 'cursor' AND json_valid(settings_config) AND json_valid(COALESCE(meta, '{}'))
        ORDER BY COALESCE(sort_index,2147483647), name, id
    "#).map_err(db_error)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<bool>>(4)?.unwrap_or(false),
                row.get::<_, Option<String>>(5)?,
                row.get::<_, bool>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, String>(11)?,
            ))
        })
        .map_err(db_error)?;
    let mut list = Vec::new();
    for row in rows {
        let (
            id,
            name,
            metadata,
            primary,
            is_managed,
            key_id,
            detached,
            disabled,
            edits,
            backups,
            extra_fields,
            configured,
        ) = row.map_err(db_error)?;
        let data: Value =
            serde_json::from_str(&metadata).map_err(|_| invalid("cursorProfileDatabase"))?;
        let mut fields: BTreeMap<String, Value> = ["baseURL", "modelID", "groupName"]
            .into_iter()
            .map(|k| (k.to_owned(), data[k].clone()))
            .collect();
        let endpoint = string(&data, "baseURL");
        let invalid_endpoint =
            !endpoint.is_empty() && crate::services::cursor::endpoint(endpoint, false).is_err();
        if invalid_endpoint {
            fields.remove("baseURL");
        }
        let extra: BTreeMap<String, Value> =
            serde_json::from_str(&extra_fields).map_err(|_| invalid("cursorProfileDatabase"))?;
        fields.extend(extra.clone());
        let model_windows: BTreeMap<String, u32> =
            serde_json::from_str(&configured).map_err(|_| invalid("cursorProfileDatabase"))?;
        fields.insert("displayName".into(), json!(name));
        let protocol = string(&data, "protocol");
        fields.insert(
            "type".into(),
            json!(match protocol {
                "messages" => "anthropic",
                "gemini_native" => "gemini",
                _ => "openai",
            }),
        );
        fields.insert("upstreamProtocol".into(), json!(protocol));
        match protocol {
            "responses" => {
                fields.insert("openAIEndpoint".into(), json!("/v1/responses"));
            }
            "chat_completions" | "chat" => {
                fields.insert("openAIEndpoint".into(), json!("/v1/chat/completions"));
            }
            _ => {
                fields.remove("openAIEndpoint");
            }
        }
        let paths: Vec<Vec<Value>> =
            serde_json::from_str(&edits).map_err(|_| invalid("cursorProfileDatabase"))?;
        let mut explicit = BTreeSet::new();
        for path in paths {
            let keys: Vec<_> = path
                .iter()
                .filter(|segment| string(segment, "kind") == "key")
                .map(|segment| string(segment, "key"))
                .collect();
            if keys.len() != path.len() {
                continue;
            }
            let field = match keys.as_slice() {
                ["name"] => Some("displayName"),
                ["settingsConfig", field] => mapped_field(field),
                ["meta", "cloudrelay", "groupName"] => Some("groupName"),
                _ => None,
            };
            if let Some(field) = field {
                explicit.insert(field.to_owned());
            }
        }
        // A binding points at a card's credential. Each imported model keeps its own ID.
        explicit.remove("modelID");
        if !is_managed {
            explicit.insert("displayName".into());
            explicit.extend(extra.keys().cloned());
            if !string(&data, "groupName").is_empty() {
                explicit.insert("groupName".into());
            }
        }
        let managed = directory
            .verified
            .get(&id)
            .filter(|m| {
                Some(m.key_id.as_str()) == key_id.as_deref()
                    && card_id(&m.origin, &m.account_id, &m.key_id) == id
            })
            .cloned();
        let mut slots = vec![("primary".to_owned(), name.clone(), primary)];
        if !is_managed {
            let extra: Vec<Value> = serde_json::from_str(&backups).unwrap_or_default();
            for slot in extra {
                let slot_id = string(&slot, "id");
                if slot_id.is_empty() || slot_id == "primary" {
                    continue;
                }
                let label = string(&slot, "name");
                slots.push((
                    slot_id.into(),
                    format!(
                        "{name} · {}",
                        if label.is_empty() { slot_id } else { label }
                    ),
                    slot["ref"].as_str().map(str::to_owned),
                ));
            }
        }
        let mut counts = BTreeMap::<String, usize>::new();
        for (slot, _, _) in &slots {
            *counts.entry(slot.clone()).or_default() += 1;
        }
        for (slot_id, label, reference) in slots {
            let status = if invalid_endpoint {
                "invalidEndpoint"
            } else if counts[&slot_id] != 1 {
                "ambiguous"
            } else if is_managed {
                if detached || disabled.as_deref().is_some_and(|reason| !reason.is_empty()) {
                    "inactive"
                } else if managed.is_none() {
                    "offline"
                } else {
                    "verified"
                }
            } else if reserved_id(&id)
                || reference
                    .as_deref()
                    .and_then(|r| Uuid::parse_str(r).ok())
                    .is_none()
            {
                "missing"
            } else {
                "referencePresent"
            };
            let version = hash(&json!([
                id,
                slot_id,
                label,
                fields,
                explicit,
                model_windows,
                reference,
                managed,
                key_id,
                detached,
                disabled
            ]));
            list.push(BindingCandidate {
                provider_id: id.clone(),
                slot_id,
                name: label,
                source: if is_managed { "cloudrelay" } else { "manual" }.into(),
                available: matches!(status, "verified" | "referencePresent"),
                status: status.into(),
                version,
                fields: fields.clone(),
                explicit_fields: explicit.clone(),
                model_windows: model_windows.clone(),
                managed: managed.clone(),
            });
        }
    }
    Ok(list)
}

fn ownership_conflict(model: &SourceModel, candidate: &BindingCandidate) -> bool {
    ["baseURL", "type", "openAIEndpoint"]
        .into_iter()
        .any(|key| {
            let imported = model
                .fields
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim_end_matches('/');
            let local = candidate
                .fields
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim_end_matches('/');
            !imported.is_empty() && !local.is_empty() && imported != local
        })
}
fn stored(conn: &Connection, id: &str) -> Result<Option<CursorProfileDraft>, AppError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key=?1",
            [format!("{PREFIX}{id}")],
            |row| row.get(0),
        )
        .optional()
        .map_err(db_error)?;
    raw.map(|s| serde_json::from_str(&s).map_err(|_| invalid("cursorProfileDatabase")))
        .transpose()
}
impl Database {
    pub(crate) fn cursor_profile_candidates(
        &self,
        directory: &ProfileDirectory,
    ) -> Result<Vec<BindingCandidate>, AppError> {
        let conn = lock_conn!(self.conn);
        candidates(&conn, directory)
    }
    pub(crate) fn save_cursor_profile_draft(
        &self,
        parsed: &ParsedProfile,
        bindings: &[ProfileBinding],
        include_routing: bool,
        directory: impl FnOnce() -> ProfileDirectory,
    ) -> Result<CursorProfileDraft, AppError> {
        let selected: BTreeMap<_, _> = bindings
            .iter()
            .map(|b| (b.adapter_id.as_str(), b))
            .collect();
        if selected.len() != bindings.len() {
            return Err(invalid("cursorProfileAmbiguous"));
        }
        let mut ordered = Vec::new();
        for m in &parsed.models {
            if let Some(b) = selected.get(m.adapter_id.as_str()) {
                if m.binding_state != "missing" {
                    return Err(invalid("cursorProfileAmbiguous"));
                }
                ordered.push((m, *b));
            }
        }
        if ordered.len() != bindings.len() {
            return Err(invalid("cursorProfileBindingMissing"));
        }
        let routing = parsed.routing.as_ref().filter(|_| include_routing);
        if ordered.is_empty() && routing.is_none() {
            return Err(invalid("cursorProfileNothingSelected"));
        }
        let name = string(&parsed.profile, "name").to_owned();
        let id = hash(&json!([
            string(&parsed.profile, "id"),
            name,
            ordered
                .iter()
                .map(|(m, b)| json!([m.adapter_id, m.model_id, m.group_name, m.fields, b]))
                .collect::<Vec<_>>(),
            routing
        ]));
        let mut conn = lock_conn!(self.conn);
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        if let Some(existing) = stored(&tx, &id)? {
            return Ok(existing);
        }
        let current = candidates(&tx, &directory())?;
        let mut selections = Vec::with_capacity(ordered.len());
        for (model, choice) in ordered {
            let option = current
                .iter()
                .find(|c| {
                    c.provider_id == choice.provider_id
                        && c.slot_id == choice.slot_id
                        && c.available
                        && c.version == choice.version
                })
                .ok_or_else(|| invalid("cursorProfileBindingStale"))?;
            if ownership_conflict(model, option) && !choice.keep_local {
                return Err(invalid("cursorProfileBindingConflict"));
            }
            let mut fields = model.fields.clone();
            for key in ["baseURL", "type", "upstreamProtocol", "openAIEndpoint"]
                .into_iter()
                .chain(option.explicit_fields.iter().map(String::as_str))
            {
                if let Some(local) = option.fields.get(key) {
                    fields.insert(key.to_owned(), local.clone());
                } else {
                    fields.remove(key);
                }
            }
            if let Some(window) = option.model_windows.get(&model.model_id) {
                fields.insert("contextWindowTokens".into(), json!(window));
            }
            // Model selection is independent of the card's default model. Multiple explicitly
            // selected models can share this credential without rewriting the card.
            let group = if option.explicit_fields.contains("groupName") {
                fields
                    .get("groupName")
                    .and_then(Value::as_str)
                    .unwrap_or("")
            } else {
                &model.group_name
            };
            let public_model = if group.is_empty() {
                model.model_id.clone()
            } else {
                format!("{group}/{}", model.model_id)
            };
            selections.push(CursorDraftSelection {
                adapter_id: model.adapter_id.clone(),
                provider_id: choice.provider_id.clone(),
                model: model.model_id.clone(),
                public_model,
                slot_ids: vec![choice.slot_id.clone()],
                fields,
                binding_version: choice.version.clone(),
                managed_reference: option.managed.clone(),
            });
        }
        let draft = CursorProfileDraft {
            id: id.clone(),
            name,
            selections,
            routing_mode: routing.and_then(|r| r["mode"].as_str()).map(str::to_owned),
            policy: routing.and_then(|r| r.get("policy")).cloned(),
        };
        let data = serde_json::to_string(&draft).map_err(|_| invalid("cursorProfileDatabase"))?;
        tx.execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2)",
            params![format!("{PREFIX}{id}"), data],
        )
        .map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        Ok(draft)
    }
    pub(crate) fn cursor_profile_drafts(&self) -> Result<Vec<CursorProfileDraft>, AppError> {
        let conn = lock_conn!(self.conn);
        let mut q=conn.prepare("SELECT value FROM settings WHERE key GLOB 'cursor_profile_draft/*' ORDER BY rowid DESC").map_err(db_error)?;
        let rows = q
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(db_error)?;
        rows.map(|r| {
            serde_json::from_str(&r.map_err(db_error)?)
                .map_err(|_| invalid("cursorProfileDatabase"))
        })
        .collect()
    }
    pub(crate) fn cursor_profile_for_publication(
        &self,
        id: &str,
        directory: impl FnOnce() -> ProfileDirectory,
    ) -> Result<CursorProfileDraft, AppError> {
        let mut conn = lock_conn!(self.conn);
        let tx = conn.transaction().map_err(db_error)?;
        let draft = stored(&tx, id)?.ok_or_else(|| invalid("cursorProfileNotFound"))?;
        let options = candidates(&tx, &directory())?;
        for selection in &draft.selections {
            if selection.slot_ids.len() != 1
                || !options.iter().any(|o| {
                    o.provider_id == selection.provider_id
                        && o.slot_id == selection.slot_ids[0]
                        && o.version == selection.binding_version
                        && o.available
                })
            {
                return Err(invalid("cursorProfileBindingStale"));
            }
        }
        tx.commit().map_err(db_error)?;
        Ok(draft)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_config::AppType;
    use crate::provider::{CloudRelayProviderMeta, Provider, ProviderMeta};

    const PRIMARY: &str = "00000000-0000-4000-8000-000000000001";
    const BACKUP: &str = "00000000-0000-4000-8000-000000000002";
    const ROTATED: &str = "00000000-0000-4000-8000-000000000003";

    fn manual(id: &str) -> Provider {
        Provider::with_id(
            id.into(),
            "Same name".into(),
            json!({
                "connectionMode":"openai-compatible", "upstreamProtocol":"chat_completions",
                "baseUrl":"https://local.example.invalid/v1", "model":"default",
                "credentialRef":PRIMARY, "credentialSlots":[{"id":"backup","label":"Extra","reference":BACKUP}],
                "reasoningEffort":"low", "fastMode":false, "privateOnly":"not-for-the-draft"
            }),
            None,
        )
    }
    fn model(id: &str) -> SourceModel {
        SourceModel {
            adapter_id: id.into(),
            model_id: format!("model-{id}"),
            group_name: "legacy".into(),
            display_name: format!("old {id}"),
            binding_state: "missing".into(),
            fields: [
                ("displayName".into(), json!(format!("old {id}"))),
                ("modelID".into(), json!(format!("model-{id}"))),
                ("reasoningEffort".into(), json!("high")),
                ("fastMode".into(), json!(true)),
                ("contextWindowTokens".into(), json!(120_000)),
                ("groupName".into(), json!("legacy")),
                ("type".into(), json!("openai")),
                ("baseURL".into(), json!("https://local.example.invalid/v1")),
            ]
            .into(),
            changes: vec![],
        }
    }
    fn profile(ids: &[&str]) -> ParsedProfile {
        ParsedProfile {
            profile: json!({"id":"source","name":"Imported"}),
            models: ids.iter().map(|id| model(id)).collect(),
            routing: Some(json!({"mode":"local","policy":{"strategy":"balanced"}})),
            skipped_domains: vec![],
        }
    }
    fn binding(
        list: &[BindingCandidate],
        adapter: &str,
        provider: &str,
        slot: &str,
    ) -> ProfileBinding {
        let row = list
            .iter()
            .find(|c| c.provider_id == provider && c.slot_id == slot)
            .unwrap();
        ProfileBinding {
            adapter_id: adapter.into(),
            provider_id: provider.into(),
            slot_id: slot.into(),
            version: row.version.clone(),
            keep_local: false,
        }
    }
    fn rows(db: &Database) -> (i64, i64) {
        let conn = db.conn.lock().unwrap();
        conn.query_row(
            "SELECT (SELECT count(*) FROM providers),(SELECT count(*) FROM settings)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    }
    fn original_card(db: &Database, id: &str) -> Value {
        serde_json::to_value(
            db.get_provider_by_id(id, &AppType::Cursor)
                .unwrap()
                .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn preview_and_partial_binding_keep_cards_and_explicit_values() {
        let db = Database::memory().unwrap();
        let directory = ProfileDirectory::default();
        for id in ["one", "two", "missing"] {
            let mut card = manual(id);
            if id == "missing" {
                card.settings_config["credentialRef"] = Value::Null;
                card.settings_config["credentialSlots"] = json!([]);
            }
            db.save_provider(&AppType::Cursor, &card).unwrap();
        }
        db.set_setting(
            "cursor_model_tools_v1:two",
            &json!({"configured":{"model-b":8192},"availability":{}}).to_string(),
        )
        .unwrap();
        let before = rows(&db);
        let original = original_card(&db, "two");
        let list = db.cursor_profile_candidates(&directory).unwrap();
        assert_eq!(before, rows(&db));
        assert!(db.cursor_profile_drafts().unwrap().is_empty());
        assert_eq!(
            list.iter()
                .filter(|c| c.name == "Same name" && c.available)
                .count(),
            2
        );
        assert!(list
            .iter()
            .any(|c| c.provider_id == "missing" && c.status == "missing" && !c.available));
        let preview = serde_json::to_string(&list).unwrap();
        for private in [PRIMARY, BACKUP, "privateOnly", "not-for-the-draft"] {
            assert!(!preview.contains(private));
        }
        let source = profile(&["a", "b", "c"]);
        let choices = [
            binding(&list, "c", "two", "backup"),
            binding(&list, "b", "two", "backup"),
        ];
        let draft = db
            .save_cursor_profile_draft(&source, &choices, false, || directory.clone())
            .unwrap();
        assert_eq!(rows(&db), (before.0, before.1 + 1));
        assert_eq!(db.cursor_profile_drafts().unwrap().len(), 1);
        assert_eq!(original_card(&db, "two"), original);
        assert!(draft.routing_mode.is_none() && draft.policy.is_none());
        assert_eq!(
            draft
                .selections
                .iter()
                .map(|s| s.adapter_id.as_str())
                .collect::<Vec<_>>(),
            ["b", "c"]
        );
        for selection in &draft.selections {
            assert_eq!(selection.provider_id, "two");
            assert_eq!(selection.slot_ids, ["backup"]);
            assert_eq!(
                selection.public_model,
                format!("legacy/{}", selection.model)
            );
            assert_eq!(selection.fields["displayName"], "Same name");
            assert_eq!(selection.fields["reasoningEffort"], "low");
            assert_eq!(selection.fields["fastMode"], false);
            assert!(!selection.fields.contains_key("privateOnly"));
        }
        assert_eq!(draft.selections[0].fields["contextWindowTokens"], 8192);
        assert_eq!(draft.selections[1].fields["contextWindowTokens"], 120_000);
        assert_eq!(
            db.cursor_profile_for_publication(&draft.id, || directory.clone())
                .unwrap()
                .id,
            draft.id
        );
    }

    #[test]
    fn changed_reference_removed_slot_or_ambiguous_source_rejects_first_save() {
        let db = Database::memory().unwrap();
        let directory = ProfileDirectory::default();
        let mut card = manual("one");
        db.save_provider(&AppType::Cursor, &card).unwrap();
        let list = db.cursor_profile_candidates(&directory).unwrap();
        let old = [binding(&list, "a", "one", "primary")];
        let old_backup = [binding(&list, "a", "one", "backup")];
        let mut duplicated = profile(&["a", "a"]);
        for source in &mut duplicated.models {
            source.binding_state = "ambiguous".into();
        }
        assert_eq!(
            db.save_cursor_profile_draft(&duplicated, &old, false, || directory.clone())
                .unwrap_err()
                .to_string(),
            "cursorProfileAmbiguous"
        );
        let source = profile(&["a"]);
        let forged = [ProfileBinding {
            adapter_id: "absent".into(),
            ..old[0].clone()
        }];
        assert_eq!(
            db.save_cursor_profile_draft(&source, &forged, false, || directory.clone())
                .unwrap_err()
                .to_string(),
            "cursorProfileBindingMissing"
        );
        card.settings_config["credentialRef"] = json!(ROTATED);
        card.settings_config["credentialSlots"] = json!([]);
        db.save_provider(&AppType::Cursor, &card).unwrap();
        for choice in [&old, &old_backup] {
            assert_eq!(
                db.save_cursor_profile_draft(&source, choice, false, || directory.clone())
                    .unwrap_err()
                    .to_string(),
                "cursorProfileBindingStale"
            );
        }
        assert!(db.cursor_profile_drafts().unwrap().is_empty());
    }

    #[test]
    fn owner_conflict_requires_confirmation_and_publication_rechecks_binding() {
        let db = Database::memory().unwrap();
        let directory = ProfileDirectory::default();
        let mut card = manual("one");
        card.settings_config["upstreamProtocol"] = json!("messages");
        db.save_provider(&AppType::Cursor, &card).unwrap();
        let before = original_card(&db, "one");
        let list = db.cursor_profile_candidates(&directory).unwrap();
        let mut selected = [binding(&list, "a", "one", "backup")];
        let mut source = profile(&["a"]);
        source.models[0].fields.insert(
            "baseURL".into(),
            json!("https://different.example.invalid/v1"),
        );
        assert_eq!(
            db.save_cursor_profile_draft(&source, &selected, false, || directory.clone())
                .unwrap_err()
                .to_string(),
            "cursorProfileBindingConflict"
        );
        assert!(db.cursor_profile_drafts().unwrap().is_empty());
        selected[0].keep_local = true;
        let draft = db
            .save_cursor_profile_draft(&source, &selected, false, || directory.clone())
            .unwrap();
        assert_eq!(
            draft.selections[0].fields["baseURL"],
            "https://local.example.invalid/v1"
        );
        assert_eq!(draft.selections[0].fields["type"], "anthropic");
        assert_eq!(draft.selections[0].fields["upstreamProtocol"], "messages");
        assert_eq!(original_card(&db, "one"), before);
        card.settings_config["credentialSlots"][0]["reference"] = json!(ROTATED);
        db.save_provider(&AppType::Cursor, &card).unwrap();
        assert_eq!(
            db.cursor_profile_for_publication(&draft.id, || directory.clone())
                .unwrap_err()
                .to_string(),
            "cursorProfileBindingStale"
        );
    }

    #[test]
    fn write_failure_rolls_back_and_retry_returns_existing_edit() {
        let db = Database::memory().unwrap();
        let directory = ProfileDirectory::default();
        db.save_provider(&AppType::Cursor, &manual("one")).unwrap();
        let list = db.cursor_profile_candidates(&directory).unwrap();
        let selected = [binding(&list, "a", "one", "primary")];
        let source = profile(&["a"]);
        let before = rows(&db);
        let card = original_card(&db, "one");
        db.conn.lock().unwrap().execute_batch("CREATE TRIGGER fail_cursor_draft BEFORE INSERT ON settings WHEN NEW.key GLOB 'cursor_profile_draft/*' BEGIN SELECT RAISE(ABORT,'injected'); END").unwrap();
        assert_eq!(
            db.save_cursor_profile_draft(&source, &selected, true, || directory.clone())
                .unwrap_err()
                .to_string(),
            "cursorProfileDatabase"
        );
        assert_eq!(before, rows(&db));
        assert_eq!(card, original_card(&db, "one"));
        db.conn
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_cursor_draft")
            .unwrap();
        let draft = db
            .save_cursor_profile_draft(&source, &selected, true, || directory.clone())
            .unwrap();
        let mut edited = draft.clone();
        edited.name = "Edited after first save".into();
        db.set_setting(
            &format!("{PREFIX}{}", draft.id),
            &serde_json::to_string(&edited).unwrap(),
        )
        .unwrap();
        let retry = db
            .save_cursor_profile_draft(&source, &selected, true, || directory.clone())
            .unwrap();
        assert_eq!(retry.id, draft.id);
        assert_eq!(retry.name, edited.name);
        assert_eq!(rows(&db), (before.0, before.1 + 1));
        assert_eq!(db.cursor_profile_drafts().unwrap().len(), 1);
    }

    #[test]
    fn concurrent_routing_only_saves_have_one_receipt_and_no_model() {
        let db = Database::memory().unwrap();
        let directory = ProfileDirectory::default();
        let source = profile(&[]);
        let before = rows(&db);
        assert_eq!(
            db.save_cursor_profile_draft(&source, &[], false, || directory.clone())
                .unwrap_err()
                .to_string(),
            "cursorProfileNothingSelected"
        );
        let (a, b) = std::thread::scope(|s| {
            let run = || {
                db.save_cursor_profile_draft(&source, &[], true, || directory.clone())
                    .unwrap()
            };
            let a = s.spawn(run);
            let b = s.spawn(run);
            (a.join().unwrap(), b.join().unwrap())
        });
        assert_eq!(a.id, b.id);
        assert_eq!(a.routing_mode.as_deref(), Some("local"));
        assert_eq!(a.policy.unwrap()["strategy"], "balanced");
        assert!(a.selections.is_empty());
        assert_eq!(rows(&db), (before.0, before.1 + 1));
        assert_eq!(db.cursor_profile_drafts().unwrap().len(), 1);
    }

    #[test]
    fn explicitly_edited_and_removed_managed_fields_survive_draft_import() {
        let db = Database::memory().unwrap();
        let reference = ManagedReference {
            origin: "https://relay.example.invalid".into(),
            account_id: "account".into(),
            key_id: "one".into(),
            credential_version: "fixture".into(),
        };
        let id = card_id(&reference.origin, &reference.account_id, &reference.key_id);
        let mut card = manual(&id);
        card.meta=Some(serde_json::from_value(json!({"cloudrelay":{"keyId":"one","localEdits":{"version":1,"fields":[
            {"op":"set","path":[{"kind":"key","key":"settingsConfig"},{"kind":"key","key":"reasoningEffort"}],"value":"low"},
            {"op":"remove","path":[{"kind":"key","key":"settingsConfig"},{"kind":"key","key":"openAIServiceTier"}]},
            {"op":"set","path":[{"kind":"key","key":"settingsConfig"},{"kind":"key","key":"unrelated"},{"kind":"key","key":"fastMode"}],"value":false}
        ]}}})).unwrap());
        db.save_provider(&AppType::Cursor, &card).unwrap();
        let directory = ProfileDirectory {
            verified: [(id.clone(), reference)].into(),
        };
        let list = db.cursor_profile_candidates(&directory).unwrap();
        assert!(list[0].explicit_fields.contains("reasoningEffort"));
        assert!(!list[0].explicit_fields.contains("fastMode"));
        let chosen = [binding(&list, "a", &id, "primary")];
        let mut source = profile(&["a"]);
        source.models[0]
            .fields
            .insert("openAIServiceTier".into(), json!("priority"));
        let draft = db
            .save_cursor_profile_draft(&source, &chosen, false, || directory.clone())
            .unwrap();
        assert_eq!(draft.selections[0].fields["reasoningEffort"], "low");
        assert_eq!(draft.selections[0].fields["fastMode"], true);
        assert!(!draft.selections[0].fields.contains_key("openAIServiceTier"));
        card.settings_config["reasoningEffort"] = json!("medium");
        db.save_provider(&AppType::Cursor, &card).unwrap();
        assert_eq!(
            db.cursor_profile_for_publication(&draft.id, || directory.clone())
                .unwrap_err()
                .to_string(),
            "cursorProfileBindingStale"
        );
    }

    #[test]
    fn managed_binding_requires_matching_local_account_and_key() {
        let db = Database::memory().unwrap();
        let reference = ManagedReference {
            origin: "https://relay.example.invalid".into(),
            account_id: "local-user".into(),
            key_id: "key-id".into(),
            credential_version: "opaque-version".into(),
        };
        let id = card_id(&reference.origin, &reference.account_id, &reference.key_id);
        let mut card = manual(&id);
        card.meta = Some(ProviderMeta {
            cloudrelay: Some(CloudRelayProviderMeta {
                key_id: Some(reference.key_id.clone()),
                ..Default::default()
            }),
            ..Default::default()
        });
        db.save_provider(&AppType::Cursor, &card).unwrap();
        let directory = |reference: ManagedReference| ProfileDirectory {
            verified: [(id.clone(), reference)].into(),
        };
        let wrong = ManagedReference {
            account_id: "other-user".into(),
            ..reference.clone()
        };
        for evidence in [ProfileDirectory::default(), directory(wrong)] {
            let list = db.cursor_profile_candidates(&evidence).unwrap();
            assert_eq!(list.len(), 1);
            assert!(!list[0].available && list[0].status == "offline");
        }
        let local = directory(reference.clone());
        let list = db.cursor_profile_candidates(&local).unwrap();
        assert_eq!(list[0].source, "cloudrelay");
        assert!(list[0].available && list[0].status == "verified");
        let choice = [binding(&list, "a", &id, "primary")];
        let draft = db
            .save_cursor_profile_draft(&profile(&["a"]), &choice, false, || local.clone())
            .unwrap();
        let rotated = directory(ManagedReference {
            credential_version: "rotated".into(),
            ..reference.clone()
        });
        assert_eq!(
            db.cursor_profile_for_publication(&draft.id, || rotated.clone())
                .unwrap_err()
                .to_string(),
            "cursorProfileBindingStale"
        );
        let changed_profile = profile(&["a", "b"]);
        let second_choice = [binding(&list, "b", &id, "primary")];
        assert_eq!(
            db.save_cursor_profile_draft(&changed_profile, &second_choice, false, || rotated
                .clone())
                .unwrap_err()
                .to_string(),
            "cursorProfileBindingStale"
        );
        assert_eq!(draft.selections[0].managed_reference, Some(reference));
        card.meta
            .as_mut()
            .unwrap()
            .cloudrelay
            .as_mut()
            .unwrap()
            .detached = true;
        db.save_provider(&AppType::Cursor, &card).unwrap();
        assert!(!db.cursor_profile_candidates(&local).unwrap()[0].available);
        assert_eq!(
            db.cursor_profile_for_publication(&draft.id, || local.clone())
                .unwrap_err()
                .to_string(),
            "cursorProfileBindingStale"
        );
    }
}
