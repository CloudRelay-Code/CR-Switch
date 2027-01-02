pub(crate) mod metadata;

use crate::app_config::AppType;
use crate::error::AppError;
use crate::services::{cloudrelay::providers, cursor, cursor_tools};
use crate::store::AppState;
use crate::sync_utils::MutexExt;
use reqwest::{Client, Method};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

const ACCOUNT_SERVICE: &str = "com.cloudrelay.crswitch.cursor.gateways";
const SETTINGS_KEY: &str = "cursor.personal_gateways.v1";
static WRITES: Mutex<()> = Mutex::new(());
static PENDING: LazyLock<Mutex<HashMap<String, Pending>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn error(code: &str) -> AppError {
    AppError::Message(code.to_owned())
}

fn canonical_address(value: &str) -> Result<String, AppError> {
    let u = cursor::endpoint(value.trim(), true)?;
    Ok(u.as_str().trim_end_matches('/').to_owned())
}
fn gateway_id(address: &str) -> String {
    format!("{:x}", Sha256::digest(address.as_bytes()))
}
fn fingerprint(id: &str, revision: i64, snapshot: &Value) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(id, revision, snapshot)).unwrap_or_default())
    )
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Gateway {
    pub id: String,
    pub address: String,
    pub name: String,
    pub has_chat_token: bool,
}
#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    gateway: Gateway,
    admin_ref: String,
    chat_ref: Option<String>,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    pub provider_id: String,
    pub model: String,
    #[serde(default)]
    pub public_model: Option<String>,
    #[serde(default = "primary_slot")]
    pub slot_ids: Vec<String>,
}
fn primary_slot() -> Vec<String> {
    vec!["primary".into()]
}

#[derive(Clone)]
struct Pending {
    gateway: String,
    revision: i64,
    fingerprint: String,
    selections: Vec<Selection>,
    draft_id: Option<String>,
    policy: Value,
    expires: Instant,
}

fn saved(state: &AppState) -> Result<BTreeMap<String, Saved>, AppError> {
    state
        .db
        .get_setting(SETTINGS_KEY)?
        .map(|s| serde_json::from_str(&s).map_err(|_| error("cursorGatewaySettingsInvalid")))
        .transpose()
        .map(Option::unwrap_or_default)
}
fn save_index(state: &AppState, index: &BTreeMap<String, Saved>) -> Result<(), AppError> {
    let s = serde_json::to_string(index).map_err(|_| error("cursorGatewaySettingsInvalid"))?;
    state.db.set_setting(SETTINGS_KEY, &s)
}
fn lookup(state: &AppState, id: &str) -> Result<Saved, AppError> {
    let item = saved(state)?
        .remove(id)
        .ok_or_else(|| error("cursorGatewayMissing"))?;
    if canonical_address(&item.gateway.address)? != item.gateway.address
        || gateway_id(&item.gateway.address) != id
        || item.gateway.id != id
    {
        return Err(error("cursorGatewayAddressChanged"));
    }
    Ok(item)
}
fn secret_account(gateway: &str, kind: &str, reference: &str) -> Result<String, AppError> {
    let id = Uuid::parse_str(reference).map_err(|_| error("cursorGatewayTokenMissing"))?;
    Ok(format!("{gateway}-{kind}-{id}"))
}
fn secret(item: &Saved, kind: &str) -> Result<String, AppError> {
    let r = if kind == "admin" {
        Some(item.admin_ref.as_str())
    } else {
        item.chat_ref.as_deref()
    }
    .ok_or_else(|| error("cursorGatewayTokenMissing"))?;
    cursor::read_secret(ACCOUNT_SERVICE, &secret_account(&item.gateway.id, kind, r)?)?
        .ok_or_else(|| error("cursorGatewayTokenMissing"))
}
fn retired(id: &str, kind: &str, reference: Option<&str>) {
    if let Some(r) = reference {
        if let Ok(account) = secret_account(id, kind, r) {
            if cursor::remove_secret(ACCOUNT_SERVICE, &account).is_err() {
                log::warn!("Could not clear retired Cursor gateway token")
            }
        }
    }
}

pub(crate) fn list(state: &AppState) -> Result<Vec<Gateway>, AppError> {
    Ok(saved(state)?.into_values().map(|v| v.gateway).collect())
}

async fn request(
    address: &str,
    token: &str,
    method: Method,
    path: &str,
    query: &[(String, String)],
    body: Option<&Value>,
) -> Result<Value, AppError> {
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| error("cursorGatewayUnavailable"))?;
    let mut req = client
        .request(method.clone(), format!("{address}/admin/v1/{path}"))
        .bearer_auth(token)
        .query(query);
    if let Some(value) = body {
        req = req.json(value)
    }
    let mut res = req
        .send()
        .await
        .map_err(|_| error("cursorGatewayUnavailable"))?;
    if !res.status().is_success() {
        return Err(error(match res.status().as_u16() {
            401 | 403 => "cursorGatewayUnauthorized",
            409 => "cursorGatewayRevisionConflict",
            404 => "cursorGatewayNotFound",
            400 | 422 => "cursorGatewayInvalidRequest",
            _ => "cursorGatewayUnavailable",
        }));
    }
    let mut raw = Vec::new();
    while let Some(chunk) = res
        .chunk()
        .await
        .map_err(|_| error("cursorGatewayUnavailable"))?
    {
        if raw.len() + chunk.len() > 4 << 20 {
            return Err(error("cursorGatewayResponseTooLarge"));
        }
        raw.extend_from_slice(&chunk);
    }
    metadata::public_reply(&method, path, &raw)
}

pub(crate) async fn connect(
    state: &AppState,
    address: String,
    name: String,
    admin: String,
    chat: Option<String>,
) -> Result<Gateway, AppError> {
    let address = canonical_address(&address)?;
    let admin = admin.trim();
    let chat = chat.as_deref().map(str::trim).filter(|v| !v.is_empty());
    if admin.is_empty()
        || admin.len() > 32768
        || chat == Some(admin)
        || chat.is_some_and(|v| v.len() > 32768)
    {
        return Err(error("cursorGatewayInvalidToken"));
    }
    let view = request(&address, admin, Method::GET, "config", &[], None).await?;
    if view["revision"].as_i64().is_none() || !view["routes"].is_array() {
        return Err(error("cursorGatewayInvalidResponse"));
    }
    let id = gateway_id(&address);
    let _guard = WRITES.lock_recover();
    let mut data = saved(state)?;
    let old = data.get(&id).cloned();
    let admin_ref = Uuid::new_v4().to_string();
    cursor::write_secret(
        ACCOUNT_SERVICE,
        &secret_account(&id, "admin", &admin_ref)?,
        admin,
    )?;
    let inherited = old.as_ref().and_then(|o| o.chat_ref.clone());
    let chat_ref = if let Some(value) = chat {
        let reference = Uuid::new_v4().to_string();
        if let Err(e) = cursor::write_secret(
            ACCOUNT_SERVICE,
            &secret_account(&id, "chat", &reference)?,
            value,
        ) {
            retired(&id, "admin", Some(&admin_ref));
            return Err(e);
        }
        Some(reference)
    } else {
        inherited
    };
    let name = name.trim();
    let info = Gateway {
        id: id.clone(),
        name: if name.is_empty() {
            address.clone()
        } else {
            name.chars().take(120).collect()
        },
        address,
        has_chat_token: chat_ref.is_some(),
    };
    data.insert(
        id.clone(),
        Saved {
            gateway: info.clone(),
            admin_ref: admin_ref.clone(),
            chat_ref: chat_ref.clone(),
        },
    );
    if let Err(e) = save_index(state, &data) {
        retired(&id, "admin", Some(&admin_ref));
        if chat.is_some() {
            retired(&id, "chat", chat_ref.as_deref())
        }
        return Err(e);
    }
    if let Some(old) = old {
        retired(&id, "admin", Some(&old.admin_ref));
        if chat.is_some() {
            retired(&id, "chat", old.chat_ref.as_deref())
        }
    }
    PENDING.lock_recover().retain(|_, plan| plan.gateway != id);
    Ok(info)
}
pub(crate) fn disconnect(state: &AppState, id: &str) -> Result<(), AppError> {
    let _guard = WRITES.lock_recover();
    let mut data = saved(state)?;
    if let Some(old) = data.remove(id) {
        save_index(state, &data)?;
        PENDING.lock_recover().retain(|_, plan| plan.gateway != id);
        retired(id, "admin", Some(&old.admin_ref));
        retired(id, "chat", old.chat_ref.as_deref())
    }
    PENDING.lock_recover().retain(|_, p| p.gateway != id);
    Ok(())
}

pub(crate) fn copy_chat(state: &AppState, id: &str) -> Result<(), AppError> {
    cursor::copy_to_clipboard(secret(&lookup(state, id)?, "chat")?)
}

pub(crate) async fn metadata(
    state: &AppState,
    id: &str,
    kind: &str,
    filter: Option<BTreeMap<String, String>>,
) -> Result<Value, AppError> {
    let path = match kind {
        "config" => "config",
        "requests" => "requests",
        "usage" => "usage",
        "decisions" => "routes/decisions",
        _ => return Err(error("cursorGatewayInvalidRequest")),
    };
    let query: Vec<_> = filter
        .unwrap_or_default()
        .into_iter()
        .filter(|(k, v)| {
            matches!(
                k.as_str(),
                "model" | "provider" | "session" | "from" | "before" | "cursor" | "limit"
            ) && v.len() <= 512
        })
        .collect();
    let item = lookup(state, id)?;
    request(
        &item.gateway.address,
        &secret(&item, "admin")?,
        Method::GET,
        path,
        &query,
        None,
    )
    .await
}
pub(crate) async fn balance(
    state: &AppState,
    id: &str,
    provider: &str,
    model: &str,
    slot: &str,
) -> Result<Value, AppError> {
    let item = lookup(state, id)?;
    request(
        &item.gateway.address,
        &secret(&item, "admin")?,
        Method::POST,
        "balance",
        &[],
        Some(&json!({"providerId":provider,"model":model,"slotId":slot})),
    )
    .await
}
pub(crate) async fn preview_route(
    state: &AppState,
    id: &str,
    model: &str,
) -> Result<Value, AppError> {
    let item = lookup(state, id)?;
    request(
        &item.gateway.address,
        &secret(&item, "admin")?,
        Method::POST,
        "routes/preview",
        &[],
        Some(&json!({"modelId":model})),
    )
    .await
}

pub(super) fn model_protocol<'a>(card: &'a crate::provider::Provider, name: &str) -> &'a str {
    use crate::services::cloudrelay::compatibility::Protocol;
    match providers::managed_meta(card).and_then(|meta| meta.cursor_models.get(name)) {
        Some(Protocol::Chat) => "chat_completions",
        Some(Protocol::Responses) => "responses",
        _ => card.settings_config["upstreamProtocol"].as_str().unwrap_or(
            match card.settings_config["connectionMode"].as_str() {
                Some("anthropic") => "messages",
                Some("gemini") => "gemini_native",
                _ => "chat_completions",
            },
        ),
    }
}

pub(crate) fn selected(
    state: &AppState,
    choices: &[Selection],
    resolve: bool,
) -> Result<Value, AppError> {
    if choices.len() > 512 {
        return Err(error("cursorGatewayInvalidSelection"));
    }
    let mut routes = Vec::new();
    let mut seen = HashSet::new();
    for c in choices {
        let card = state
            .db
            .get_provider_by_id(&c.provider_id, &AppType::Cursor)?
            .ok_or_else(|| error("cursorCardNotFound"))?;
        let name = c.model.trim();
        let public = c.public_model.as_deref().unwrap_or(name).trim();
        if name.is_empty()
            || public.is_empty()
            || !seen.insert((card.id.clone(), public.to_string()))
            || !cursor_tools::model_enabled(state, &card.id, name)?
        {
            return Err(error("cursorGatewayModelUnavailable"));
        }
        let raw = &card.settings_config;
        let base = cursor::endpoint(raw["baseUrl"].as_str().unwrap_or(""), false)?;
        let protocol = model_protocol(&card, name);
        if c.slot_ids.is_empty() || c.slot_ids.len() > 64 {
            return Err(error("cursorGatewayInvalidSelection"));
        }
        let mut slots = Vec::new();
        let mut slot_seen = HashSet::new();
        for id in &c.slot_ids {
            if !slot_seen.insert(id) {
                return Err(error("cursorGatewayInvalidSelection"));
            }
            let reference = if providers::managed_meta(&card).is_some() {
                cursor::managed_publication_version(state, &card, id)?
            } else if id == "primary" {
                raw["credentialRef"]
                    .as_str()
                    .ok_or_else(|| error("cursorCredentialNotBound"))?
                    .to_owned()
            } else {
                raw["credentialSlots"]
                    .as_array()
                    .and_then(|slots| slots.iter().find(|v| v["id"].as_str() == Some(id.as_str())))
                    .and_then(|v| v["reference"].as_str())
                    .ok_or_else(|| error("cursorSlotMissing"))?
                    .to_owned()
            };
            slots.push(if resolve {
                json!({"id":id,"key":cursor::authorized_key(state,&card,id)?})
            } else {
                json!({"id":id,"reference":reference})
            })
        }
        routes.push(json!({"id":card.id,"model":public,"upstreamModel":name,"protocol":protocol,"baseUrl":base.as_str().trim_end_matches('/'),"enabled":true,"slots":slots}));
    }
    Ok(Value::Array(routes))
}

fn show_slots(routes: &Value) -> Value {
    let mut public = routes.clone();
    if let Some(rows) = public.as_array_mut() {
        for row in rows {
            if let Some(slots) = row["slots"].as_array_mut() {
                for slot in slots {
                    *slot = json!({"id":slot["id"]})
                }
            }
        }
    }
    public
}

fn draft_allows(
    draft: &crate::database::cursor_profiles::CursorProfileDraft,
    choices: &[Selection],
) -> bool {
    choices.iter().all(|choice| {
        let public = choice.public_model.as_deref().unwrap_or(&choice.model);
        !choice.slot_ids.is_empty()
            && choice.slot_ids.iter().all(|id| {
                draft.selections.iter().any(|bound| {
                    bound.provider_id == choice.provider_id
                        && bound.model == choice.model
                        && bound.public_model == public
                        && bound.slot_ids.contains(id)
                })
            })
    })
}

fn bound_draft(
    state: &AppState,
    id: Option<&str>,
    choices: &[Selection],
) -> Result<Option<crate::database::cursor_profiles::CursorProfileDraft>, AppError> {
    let Some(id) = id else { return Ok(None) };
    let draft = state.db.cursor_profile_for_publication(id, || {
        crate::database::cursor_profiles::ProfileDirectory::local(&state.cloudrelay)
    })?;
    if !draft_allows(&draft, choices) {
        return Err(error("cursorProfileSelectionMismatch"));
    }
    Ok(Some(draft))
}

pub(crate) async fn prepare(
    state: &AppState,
    id: &str,
    choices: Vec<Selection>,
    policy: Option<Value>,
    draft_id: Option<String>,
) -> Result<Value, AppError> {
    let draft = bound_draft(state, draft_id.as_deref(), &choices)?;
    let current = metadata(state, id, "config", None).await?;
    let rev = current["revision"]
        .as_i64()
        .ok_or_else(|| error("cursorGatewayInvalidResponse"))?;
    let policy = policy
        .or_else(|| draft.as_ref().and_then(|d| d.policy.clone()))
        .unwrap_or_else(|| current["policy"].clone());
    let policy = metadata::public_policy(policy)?;
    let routes = selected(state, &choices, false)?;
    let plan = json!({"routes":routes,"policy":policy,"draft":draft});
    let stamp = fingerprint(id, rev, &plan);
    let op = Uuid::new_v4().to_string();
    let item = lookup(state, id)?;
    let mut pending = PENDING.lock_recover();
    pending.retain(|_, v| v.expires > Instant::now());
    if pending.len() >= 128 {
        return Err(error("cursorGatewayPreviewLimit"));
    }
    pending.insert(
        op.clone(),
        Pending {
            gateway: id.into(),
            revision: rev,
            fingerprint: stamp,
            selections: choices,
            draft_id,
            policy: policy.clone(),
            expires: Instant::now() + Duration::from_secs(900),
        },
    );
    Ok(
        json!({"operationId":op,"address":item.gateway.address,"expectedRevision":rev,"routes":show_slots(&routes),"previousRoutes":current["routes"],"previousPolicy": current["policy"],"policy":policy}),
    )
}

pub(crate) async fn publish(state: &AppState, id: &str, op: &str) -> Result<Value, AppError> {
    let pending = PENDING
        .lock_recover()
        .get(op)
        .cloned()
        .ok_or_else(|| error("cursorGatewayPreviewExpired"))?;
    if pending.gateway != id || pending.expires < Instant::now() {
        return Err(error("cursorGatewayPreviewExpired"));
    }
    let draft = bound_draft(state, pending.draft_id.as_deref(), &pending.selections)?;
    let snapshot = selected(state, &pending.selections, false)?;
    if fingerprint(
        id,
        pending.revision,
        &json!({"routes":snapshot,"policy":pending.policy,"draft":draft}),
    ) != pending.fingerprint
    {
        return Err(error("cursorGatewaySelectionChanged"));
    }
    let routes = selected(state, &pending.selections, true)?;
    // Credential changes during hydration must also invalidate the confirmation.
    let after = selected(state, &pending.selections, false)?;
    if after != snapshot {
        return Err(error("cursorGatewaySelectionChanged"));
    }
    let item = lookup(state, id)?;
    let body = json!({
        "operationId": op,
        "expectedRevision": pending.revision,
        "routes": routes,
        "policy": pending.policy
    });
    request(
        &item.gateway.address,
        &secret(&item, "admin")?,
        Method::PUT,
        "config",
        &[],
        Some(&body),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gateway_address_never_reuses_a_token_for_a_new_origin() {
        let a = canonical_address("https://Gateway.Example.test/personal/").unwrap();
        assert_eq!(a, "https://gateway.example.test/personal");
        assert_ne!(
            gateway_id(&a),
            gateway_id("https://elsewhere.example.test/personal")
        );
        for bad in [
            "http://gateway.example.test",
            "https://user:secret@gateway.example.test",
            "https://gateway.example.test/?token=private",
            "https://gateway.example.test/#private",
        ] {
            assert!(canonical_address(bad).is_err());
        }
    }
    #[test]
    fn draft_publication_must_stay_within_the_reviewed_model_and_key_slots() {
        let draft = serde_json::from_value(json!({"id":"draft","name":"draft","selections":[
            {"adapterId":"a","providerId":"card","model":"up","publicModel":"alias","slotIds":["backup"],"fields":{},"bindingVersion":"1"}
        ]})).unwrap();
        let mut selection: Selection = serde_json::from_value(json!({
            "providerId":"card","model":"up","publicModel":"alias","slotIds":["backup"]
        }))
        .unwrap();
        assert!(draft_allows(&draft, std::slice::from_ref(&selection)));
        selection.slot_ids.push("primary".into());
        assert!(!draft_allows(&draft, std::slice::from_ref(&selection)));
        selection.slot_ids.pop();
        selection.public_model = Some("different".into());
        assert!(!draft_allows(&draft, std::slice::from_ref(&selection)));
        selection.public_model = Some("alias".into());
        selection.provider_id = "other".into();
        assert!(!draft_allows(&draft, std::slice::from_ref(&selection)));
    }

    #[test]
    fn publication_fingerprint_tracks_binding_and_revision_without_credentials() {
        let data = json!({"routes":[{"id":"demo","slots":[{"id":"primary","reference":"v1"}]}]});
        assert_ne!(fingerprint("g", 2, &data), fingerprint("g", 3, &data));
        assert_ne!(fingerprint("g", 2, &data), fingerprint("other", 2, &data));
        let mut next = data.clone();
        next["routes"][0]["slots"][0]["reference"] = json!("v2");
        assert_ne!(fingerprint("g", 2, &data), fingerprint("g", 2, &next));
    }
}
