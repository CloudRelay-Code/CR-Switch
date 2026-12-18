use crate::app_config::AppType;
use crate::database::Database;
use crate::error::AppError;
use crate::provider::Provider;
use crate::services::{agy_account::keychain, cloudrelay::providers};
use crate::store::AppState;
use crate::sync_utils::MutexExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use url::Url;
use uuid::Uuid;

pub(crate) const CARD_SERVICE: &str = "com.cloudrelay.crswitch.cursor.providers";
static CARD_WRITES: Mutex<()> = Mutex::new(());
static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

fn invalid(code: &str) -> AppError {
    AppError::Message(code.to_owned())
}

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    static TEST_KEYS: std::cell::RefCell<Option<std::collections::HashMap<(String, String), String>>> =
        const { std::cell::RefCell::new(None) };
}

/// Run a synchronous test using a fresh, thread-local credential store.
#[cfg(any(test, feature = "test-hooks"))]
pub fn with_test_credentials<T>(run: impl FnOnce() -> T) -> T {
    struct Reset(Option<std::collections::HashMap<(String, String), String>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_KEYS.with(|keys| {
                keys.replace(self.0.take());
            });
        }
    }
    let _reset = Reset(TEST_KEYS.with(|keys| keys.replace(Some(Default::default()))));
    run()
}

/// Give every blocking worker of an isolated test runtime its own in-memory snapshot.
#[cfg(all(test, any(target_os = "macos", windows)))]
pub(crate) fn inherit_test_credentials(builder: &mut tokio::runtime::Builder) {
    let snapshot = TEST_KEYS.with(|keys| keys.borrow().clone().expect("missing test credentials"));
    builder.on_thread_start(move || {
        TEST_KEYS.with(|keys| {
            keys.replace(Some(snapshot.clone()));
        });
    });
}

pub(crate) fn read_secret(service: &str, account: &str) -> Result<Option<String>, AppError> {
    #[cfg(any(test, feature = "test-hooks"))]
    if let Some(result) = TEST_KEYS.with(|keys| {
        keys.borrow()
            .as_ref()
            .map(|map| map.get(&(service.to_owned(), account.to_owned())).cloned())
    }) {
        return Ok(result);
    }
    keychain::read_scoped(service, account).map_err(|_| invalid("cursorCredentialStoreUnavailable"))
}

pub(crate) fn write_secret(service: &str, account: &str, value: &str) -> Result<(), AppError> {
    #[cfg(any(test, feature = "test-hooks"))]
    if TEST_KEYS.with(|keys| {
        keys.borrow_mut()
            .as_mut()
            .map(|map| {
                map.insert((service.to_owned(), account.to_owned()), value.to_owned());
            })
            .is_some()
    }) {
        return Ok(());
    }
    keychain::write_scoped(service, account, value)
        .map_err(|_| invalid("cursorCredentialStoreUnavailable"))
}

pub(crate) fn remove_secret(service: &str, account: &str) -> Result<(), AppError> {
    #[cfg(any(test, feature = "test-hooks"))]
    if TEST_KEYS.with(|keys| {
        keys.borrow_mut()
            .as_mut()
            .map(|map| {
                map.remove(&(service.to_owned(), account.to_owned()));
            })
            .is_some()
    }) {
        return Ok(());
    }
    keychain::remove_scoped(service, account)
        .map_err(|_| invalid("cursorCredentialStoreUnavailable"))
}

fn card_account(id: &str, reference: &str) -> Result<String, AppError> {
    let slot = Uuid::parse_str(reference).map_err(|_| invalid("cursorInvalidCredentialRef"))?;
    // Length-bounded and unambiguous even when the imported card ID contains punctuation.
    Ok(format!("{:x}-{slot}", Sha256::digest(id.as_bytes())))
}

fn read_card_key(id: &str, reference: &str) -> Result<Option<String>, AppError> {
    read_secret(CARD_SERVICE, &card_account(id, reference)?)
}

pub(crate) fn endpoint(value: &str, require_https: bool) -> Result<Url, AppError> {
    let url = Url::parse(value).map_err(|_| invalid("cursorInvalidEndpoint"))?;
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !(url.scheme() == "https" || (!require_https && url.scheme() == "http"))
    {
        return Err(invalid("cursorInvalidEndpoint"));
    }
    Ok(url)
}

fn primary_ref(card: &Provider) -> Option<&str> {
    card.settings_config.get("credentialRef")?.as_str()
}

fn manual_settings(input: &Value) -> Result<Value, AppError> {
    let mode = input
        .get("connectionMode")
        .and_then(Value::as_str)
        .unwrap_or("openai-compatible");
    let default_base = match mode {
        "openai-compatible" => "",
        "openai" => "https://api.openai.com/v1",
        "anthropic" => "https://api.anthropic.com",
        "gemini" => "https://generativelanguage.googleapis.com/v1beta",
        _ => return Err(invalid("cursorUnsupportedProtocol")),
    };
    let base = input
        .get("baseUrl")
        .and_then(Value::as_str)
        .unwrap_or(default_base)
        .trim();
    if !base.is_empty() {
        endpoint(base, false)?;
    }
    let model = input
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if model.len() > 512 || model.chars().any(char::is_control) {
        return Err(invalid("cursorInvalidModel"));
    }
    let protocol = match mode {
        "anthropic" => "messages",
        "gemini" => "gemini_native",
        _ => match input
            .get("upstreamProtocol")
            .and_then(Value::as_str)
            .unwrap_or("chat_completions")
        {
            "chat" | "chat_completions" => "chat_completions",
            "responses" => "responses",
            _ => return Err(invalid("cursorUnsupportedProtocol")),
        },
    };
    Ok(json!({"connectionMode":mode,"baseUrl":base,"model":model,"upstreamProtocol":protocol}))
}

pub(crate) fn save_provider(
    state: &AppState,
    provider: Provider,
    original_id: Option<&str>,
) -> Result<bool, AppError> {
    save_in(&state.db, provider, original_id).map(|()| true)
}

fn save_in(db: &Database, mut card: Provider, original_id: Option<&str>) -> Result<(), AppError> {
    let _guard = CARD_WRITES.lock_recover();
    if card.id.trim().is_empty()
        || card.id.len() > 256
        || card.name.trim().is_empty()
        || original_id.is_some_and(|id| id != card.id)
        || providers::reserved_id(&card.id)
        || providers::managed_meta(&card).is_some()
    {
        return Err(invalid("cursorInvalidCard"));
    }
    let old = db.get_provider_by_id(&card.id, &AppType::Cursor)?;
    if old.is_some() != original_id.is_some() {
        return Err(invalid("cursorCardConflict"));
    }
    let old_ref = old.as_ref().and_then(primary_ref);
    let mut settings = manual_settings(&card.settings_config)?;
    // Credential pointers are issued by this backend. UI imports cannot move a reference
    // between cards. Probe results and backup slots survive ordinary form edits.
    if let Some(saved) = &old {
        for field in ["credentialSlots", "models", "probeGeneration"] {
            if let Some(value) = saved.settings_config.get(field) {
                settings[field] = value.clone();
            }
        }
    }
    let key = card
        .settings_config
        .get("apiKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let mut staged = None;
    if let Some(key) = key {
        if key.len() > 32768 || key.chars().any(char::is_control) {
            return Err(invalid("cursorInvalidCredential"));
        }
        let reference = Uuid::new_v4().to_string();
        let account = card_account(&card.id, &reference)?;
        write_secret(CARD_SERVICE, &account, key)?;
        settings["credentialRef"] = json!(reference);
        staged = Some(account);
    } else if let Some(reference) = old_ref {
        settings["credentialRef"] = json!(reference);
    }
    card.settings_config = settings;
    card.in_failover_queue = false;
    // Manual Cursor cards have no native projections, custom endpoints or usage scripts.
    // Accepting those general-provider fields would persist credentials outside the key store.
    card.meta = None;
    if let Err(e) = db.save_provider(&AppType::Cursor, &card) {
        if let Some(account) = &staged {
            let _ = remove_secret(CARD_SERVICE, account);
        }
        return Err(e);
    }
    if staged.is_some() {
        if let Some(reference) = old_ref {
            discard_card_secret(&card.id, reference);
        }
    }
    Ok(())
}

fn discard_card_secret(id: &str, reference: &str) {
    if let Ok(account) = card_account(id, reference) {
        if remove_secret(CARD_SERVICE, &account).is_err() {
            log::warn!("Could not remove a retired Cursor credential reference");
        }
    }
}

pub(crate) fn delete_provider(state: &AppState, id: &str) -> Result<(), AppError> {
    delete_in(&state.db, id)
}

fn delete_in(db: &Database, id: &str) -> Result<(), AppError> {
    let _guard = CARD_WRITES.lock_recover();
    let old = db.get_provider_by_id(id, &AppType::Cursor)?;
    if providers::reserved_id(id) || old.as_ref().and_then(providers::managed_meta).is_some() {
        return Err(invalid("cursorManagedProvider"));
    }
    db.delete_provider(&AppType::Cursor, id)?;
    if let Some(card) = old {
        if let Some(reference) = primary_ref(&card) {
            discard_card_secret(id, reference);
        }
        if let Some(slots) = card.settings_config["credentialSlots"].as_array() {
            for slot in slots {
                if let Some(reference) = slot["reference"].as_str() {
                    discard_card_secret(id, reference);
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn copy_to_clipboard(secret: String) -> Result<(), AppError> {
    let mut clipboard = CLIPBOARD.lock_recover();
    if clipboard.is_none() {
        *clipboard = Some(arboard::Clipboard::new().map_err(|_| invalid("clipboardUnavailable"))?);
    }
    clipboard
        .as_mut()
        .expect("clipboard initialized")
        .set_text(secret)
        .map_err(|_| invalid("clipboardUnavailable"))
}

pub(crate) fn manual_key(card: &Provider, slot_id: &str) -> Result<String, AppError> {
    let reference = if slot_id == "primary" {
        primary_ref(card)
    } else {
        card.settings_config["credentialSlots"]
            .as_array()
            .and_then(|slots| {
                slots
                    .iter()
                    .find(|slot| slot["id"].as_str() == Some(slot_id))?["reference"]
                    .as_str()
            })
    }
    .ok_or_else(|| invalid("cursorCredentialNotBound"))?;
    read_card_key(&card.id, reference)?.ok_or_else(|| invalid("cursorCredentialNotBound"))
}

fn managed_key_id<'a>(card: &'a Provider, slot: &str, probe: bool) -> Result<&'a str, AppError> {
    let meta = providers::managed_meta(card).ok_or_else(|| invalid("cursorUntrustedCard"))?;
    if slot != "primary" || meta.detached {
        return Err(invalid("cursorCredentialNotBound"));
    }
    if let Some(reason) = meta
        .activation_disabled_reason
        .as_deref()
        .filter(|reason| !reason.is_empty())
    {
        // An explicit probe may refresh stale model/protocol evidence using an active credential.
        if !probe
            || !matches!(
                reason,
                "modelCatalogUnavailable" | "noCompatibleModel" | "unsupportedProtocol"
            )
        {
            return Err(invalid("cursorCredentialNotBound"));
        }
    }
    meta.key_id
        .as_deref()
        .ok_or_else(|| invalid("cursorCredentialNotBound"))
}

pub(crate) fn managed_publication_version(
    state: &AppState,
    card: &Provider,
    slot: &str,
) -> Result<String, AppError> {
    let key_id = managed_key_id(card, slot, false)?;
    state
        .cloudrelay
        .cursor_key_binding(&card.id, key_id)
        .map(|(_, version)| version)
        .map_err(|_| invalid("cursorCredentialNotBound"))
}

pub(crate) fn authorized_key(
    state: &AppState,
    card: &Provider,
    slot: &str,
) -> Result<String, AppError> {
    resolve_key(state, card, slot, false)
}

pub(crate) fn probe_key(state: &AppState, card: &Provider, slot: &str) -> Result<String, AppError> {
    resolve_key(state, card, slot, true)
}

fn resolve_key(
    state: &AppState,
    card: &Provider,
    slot: &str,
    probe: bool,
) -> Result<String, AppError> {
    if providers::managed_meta(card).is_none() {
        if providers::reserved_id(&card.id) {
            return Err(invalid("cursorUntrustedCard"));
        }
        return manual_key(card, slot);
    }
    let key_id = managed_key_id(card, slot, probe)?;
    let (generation, _) = state
        .cloudrelay
        .cursor_key_binding(&card.id, key_id)
        .map_err(|_| invalid("cursorCredentialNotBound"))?;
    let credential = state.cloudrelay.key_for_model_catalog(generation, key_id)?;
    check_managed_endpoint(card, &credential.model_base_url)?;
    Ok(credential.secret)
}

pub(crate) fn check_managed_endpoint(card: &Provider, expected: &str) -> Result<(), AppError> {
    let base = endpoint(expected, true)?;
    let card_base = endpoint(card.settings_config["baseUrl"].as_str().unwrap_or(""), true)?;
    let prefix = base.path().trim_end_matches('/');
    let path = card_base.path().trim_end_matches('/');
    if base.origin() != card_base.origin()
        || !(path == prefix || path == format!("{prefix}/v1") || path == format!("{prefix}/v1beta"))
    {
        return Err(invalid("cursorUntrustedEndpoint"));
    }
    Ok(())
}

pub(crate) fn add_backup(
    db: &Database,
    id: &str,
    label: &str,
    key: &str,
) -> Result<String, AppError> {
    let _guard = CARD_WRITES.lock_recover();
    let mut card = db
        .get_provider_by_id(id, &AppType::Cursor)?
        .ok_or_else(|| invalid("cursorCardNotFound"))?;
    if providers::reserved_id(id) || providers::managed_meta(&card).is_some() {
        return Err(invalid("cursorManagedProvider"));
    }
    let label = label.trim();
    let key = key.trim();
    if label.is_empty()
        || label.len() > 120
        || key.is_empty()
        || key.len() > 32768
        || key.chars().any(char::is_control)
    {
        return Err(invalid("cursorInvalidSlot"));
    }
    let mut slots = card.settings_config["credentialSlots"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if slots.len() >= 63 {
        return Err(invalid("cursorSlotLimit"));
    }
    let refs = primary_ref(&card)
        .into_iter()
        .chain(slots.iter().filter_map(|s| s["reference"].as_str()));
    for reference in refs {
        if read_card_key(id, reference)?.as_deref() == Some(key) {
            return Err(invalid("cursorDuplicateCredential"));
        }
    }
    let slot_id = Uuid::new_v4().to_string();
    let reference = Uuid::new_v4().to_string();
    let account = card_account(id, &reference)?;
    write_secret(CARD_SERVICE, &account, key)?;
    slots.push(json!({"id":slot_id,"label":label,"reference":reference}));
    card.settings_config["credentialSlots"] = json!(slots);
    if let Err(err) = db.save_provider(&AppType::Cursor, &card) {
        let _ = remove_secret(CARD_SERVICE, &account);
        return Err(err);
    }
    Ok(slot_id)
}

pub(crate) fn remove_backup(db: &Database, id: &str, slot_id: &str) -> Result<(), AppError> {
    let _guard = CARD_WRITES.lock_recover();
    let mut card = db
        .get_provider_by_id(id, &AppType::Cursor)?
        .ok_or_else(|| invalid("cursorCardNotFound"))?;
    if providers::reserved_id(id) || providers::managed_meta(&card).is_some() {
        return Err(invalid("cursorManagedProvider"));
    }
    let slots = card.settings_config["credentialSlots"]
        .as_array_mut()
        .ok_or_else(|| invalid("cursorSlotMissing"))?;
    let index = slots
        .iter()
        .position(|s| s["id"].as_str() == Some(slot_id))
        .ok_or_else(|| invalid("cursorSlotMissing"))?;
    let removed = slots.remove(index);
    db.save_provider(&AppType::Cursor, &card)?;
    if let Some(reference) = removed["reference"].as_str() {
        discard_card_secret(id, reference)
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(id: &str, settings: Value) -> Provider {
        serde_json::from_value(json!({"id": id, "name": "Demo", "settingsConfig": settings}))
            .unwrap()
    }

    #[test]
    fn cursor_manual_save_and_edit_strip_unsupported_credential_metadata() {
        with_test_credentials(|| {
            let db = Database::memory().unwrap();
            let mut input = fixture("card", json!({"model":"m","apiKey":"fixture-provider-key"}));
            let unsupported=serde_json::from_value(json!({"usageScript":{"enabled":true,"language":"javascript","code":"fixture-embedded-key","apiKey":"fixture-meta-key","accessToken":"fixture-token","secretAccessKey":"fixture-secret"},
                "customEndpoints":{"https://bad.invalid/?key=fixture-url":{"url":"https://bad.invalid/?key=fixture-url","addedAt":1}}
            })).unwrap();
            input.meta = Some(unsupported);
            for original in [None, Some("card")] {
                save_in(&db, input.clone(), original).unwrap();
                let saved = db
                    .get_provider_by_id("card", &AppType::Cursor)
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    manual_key(&saved, "primary").unwrap(),
                    "fixture-provider-key"
                );
                let raw = serde_json::to_string(&saved).unwrap();
                for value in [
                    "fixture-provider-key",
                    "fixture-meta-key",
                    "fixture-token",
                    "fixture-url",
                    "fixture-secret",
                    "fixture-embedded-key",
                ] {
                    assert!(!raw.contains(value));
                }
            }
        });
    }

    #[test]
    fn cursor_key_lifecycle_separates_probing_from_copy_and_publication() {
        use crate::provider::{CloudRelayProviderMeta, ProviderMeta};
        let mut card = fixture("managed", json!({}));
        for (reason, can_probe) in [
            ("modelCatalogUnavailable", true),
            ("noCompatibleModel", true),
            ("unsupportedProtocol", true),
            ("inactive", false),
            ("expired", false),
            ("credentialStoreUnavailable", false),
            ("requiresRouting", false),
        ] {
            card.meta = Some(ProviderMeta {
                cloudrelay: Some(CloudRelayProviderMeta {
                    key_id: Some("1".into()),
                    activation_disabled_reason: Some(reason.into()),
                    ..Default::default()
                }),
                ..Default::default()
            });
            assert!(managed_key_id(&card, "primary", false).is_err());
            assert_eq!(managed_key_id(&card, "primary", true).is_ok(), can_probe);
        }
        let mut key: crate::services::cloudrelay::CloudRelayKey = serde_json::from_value(json!({
            "id":"1","name":"key","maskedKey":"masked","status":"active"
        }))
        .unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-07T09:00:00Z")
            .unwrap()
            .to_utc();
        for (status, expiry, allowed) in [
            ("active", None, true),
            ("inactive", None, false),
            ("active", Some("2026-12-07T09:00:00Z"), false),
            ("active", Some("2026-12-07T09:01:00Z"), true),
            ("active", Some("invalid"), false),
        ] {
            key.status = status.into();
            key.expires_at = expiry.map(str::to_owned);
            assert_eq!(key.active_at(now), allowed);
        }
    }

    #[test]
    fn manual_credentials_remain_owned_by_the_saved_card() {
        with_test_credentials(|| {
            let db = Database::memory().unwrap();
            let card = fixture(
                "demo",
                json!({"connectionMode":"openai-compatible","baseUrl":"https://example.test/v1","model":"sample","apiKey":"synthetic-cursor-key"}),
            );
            save_in(&db, card.clone(), None).unwrap();
            let saved = db
                .get_provider_by_id("demo", &AppType::Cursor)
                .unwrap()
                .unwrap();
            assert!(!serde_json::to_string(&saved)
                .unwrap()
                .contains("synthetic-cursor-key"));
            let reference = saved.settings_config["credentialRef"].as_str().unwrap();
            assert_eq!(
                read_card_key("demo", reference).unwrap().as_deref(),
                Some("synthetic-cursor-key")
            );
            assert_eq!(read_card_key("other", reference).unwrap(), None);

            let mut edited = saved.clone();
            edited.settings_config["credentialRef"] = json!("spoofed");
            edited.settings_config["model"] = json!("another-model");
            save_in(&db, edited, Some("demo")).unwrap();
            let saved = db
                .get_provider_by_id("demo", &AppType::Cursor)
                .unwrap()
                .unwrap();
            assert_eq!(saved.settings_config["credentialRef"], reference);
            assert!(save_in(&db, card, None).is_err());
            delete_in(&db, "demo").unwrap();
            assert!(read_card_key("demo", reference).unwrap().is_none());
        });
    }

    #[test]
    fn a_cursor_draft_saves_without_a_key_and_rejects_inline_url_secrets() {
        with_test_credentials(|| {
            let db = Database::memory().unwrap();
            let base = json!({"model":"demo","connectionMode":"openai","baseUrl":"https://api.openai.com/v1","credentialRef":"forged"});
            save_in(&db, fixture("new", base.clone()), None).unwrap();
            let saved = db
                .get_provider_by_id("new", &AppType::Cursor)
                .unwrap()
                .unwrap();
            assert!(saved.settings_config.get("credentialRef").is_none());
            assert!(db.get_current_provider(&AppType::Cursor).unwrap().is_none());
            for url in [
                "https://name:password@example.test/v1",
                "https://example.test/v1?token=secret",
            ] {
                let mut config = base.clone();
                config["baseUrl"] = json!(url);
                assert!(save_in(&db, fixture("bad", config), None).is_err());
            }
        });
    }

    #[test]
    fn backup_slots_remain_independent_and_never_store_the_key_in_sqlite() {
        with_test_credentials(|| {
            let db = Database::memory().unwrap();
            save_in(
                &db,
                fixture("demo", json!({"model":"m","apiKey":"test-primary"})),
                None,
            )
            .unwrap();
            let slot = add_backup(&db, "demo", "Backup", "test-secondary").unwrap();
            let card = db
                .get_provider_by_id("demo", &AppType::Cursor)
                .unwrap()
                .unwrap();
            assert_eq!(manual_key(&card, &slot).unwrap(), "test-secondary");
            assert_eq!(manual_key(&card, "primary").unwrap(), "test-primary");
            assert!(!card.settings_config.to_string().contains("test-secondary"));
            assert!(add_backup(&db, "demo", "Duplicate", "test-primary").is_err());
            remove_backup(&db, "demo", &slot).unwrap();
            let card = db
                .get_provider_by_id("demo", &AppType::Cursor)
                .unwrap()
                .unwrap();
            assert!(manual_key(&card, &slot).is_err());
        });
    }
}
