use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use serial_test::serial;

use super::*;
use crate::database::Database;
use crate::services::cloudrelay::CredentialStore;
use crate::services::provider::ProviderService;
use crate::test_support::{EnvVars, TestHome};

const OPENAI: &str = "synthetic-cloudrelay-openai-credential-a";
const OPENAI_B: &str = "synthetic-cloudrelay-openai-credential-b";
const ANTHROPIC: &str = "synthetic-cloudrelay-anthropic-credential";
const AGY: &str = "synthetic-cloudrelay-antigravity-credential";
const SECRETS: [&str; 4] = [OPENAI, OPENAI_B, ANTHROPIC, AGY];

#[derive(Default)]
struct Vault(Mutex<HashMap<String, String>>);

impl CredentialStore for Vault {
    fn load(&self, reference: &str) -> Result<Option<String>, CloudRelayError> {
        Ok(self.0.lock_recover().get(reference).cloned())
    }

    fn store(&self, reference: &str, value: &str) -> Result<(), CloudRelayError> {
        self.0.lock_recover().insert(reference.into(), value.into());
        Ok(())
    }

    fn remove(&self, reference: &str) -> Result<(), CloudRelayError> {
        self.0.lock_recover().remove(reference);
        Ok(())
    }
}

fn ok(data: Value) -> Json<Value> {
    Json(json!({"code": 0, "data": data}))
}

fn keys() -> Json<Value> {
    let items: Vec<_> = ["openai", "openai", "anthropic", "antigravity"]
        .into_iter().zip(SECRETS).enumerate().map(|(i, (platform, key))| json!({
            "id": i + 1, "user_id": 1, "name": "Same fixture key name", "key": key,
            "status": "active", "group": { "name": "Fixture Group", "platform": platform, "rate_multiplier": 0 }
        })).collect();
    ok(json!({"items": items, "page": 1, "page_size": 100, "pages": 1, "total": items.len()}))
}

async fn models(headers: HeaderMap) -> Result<Json<Value>, StatusCode> {
    let key = headers
        .get("x-goog-api-key")
        .and_then(|value| value.to_str().ok())
        .or_else(|| {
            headers
                .get("authorization")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.strip_prefix("Bearer "))
        });
    let response = match key {
        Some(OPENAI | OPENAI_B) => {
            json!({"data": [{"id": "gpt-fixture", "supported_endpoint_types": ["openai-chat", "openai-responses"]}]})
        }
        Some(ANTHROPIC) => {
            json!({"data": [{"id": "claude-sonnet-fixture", "supported_endpoint_types": ["anthropic-messages"]}]})
        }
        Some(AGY) => {
            json!({"models": [{"name": "models/gemini-fixture", "supportedGenerationMethods": ["generateContent"], "supported_endpoint_types": ["gemini"]}]})
        }
        _ => return Err(StatusCode::UNAUTHORIZED),
    };
    Ok(Json(response))
}

fn files_containing(root: &Path, needle: &str) -> HashSet<PathBuf> {
    let mut matches = HashSet::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return matches;
    };
    for entry in entries.flatten() {
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            matches.extend(files_containing(&entry.path(), needle));
        } else if kind.is_file()
            && std::fs::read(entry.path())
                .unwrap()
                .windows(needle.len())
                .any(|bytes| bytes == needle.as_bytes())
        {
            matches.insert(entry.path());
        }
    }
    matches
}

#[test]
fn cloudrelay_compat_model_selection_falls_back_to_chat() {
    let catalog = CloudRelayCatalog {
        account: None,
        keys: Vec::new(),
        model_base_url: None,
        generation: 0,
        persistent: true,
    };
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id": "1", "name": "Fixture", "platform": "openai",
        "maskedKey": "••••", "status": "active"
    }))
    .unwrap();
    let models = HashMap::from([(
        "/v1/models".to_string(),
        compatibility::parse_models(&json!({"data": [
            {"id": "gpt-chat", "supported_endpoint_types": ["openai-chat"]},
            {"id": "gpt-unknown", "supported_endpoint_types": ["future-api"]}
        ]})),
    )]);

    let (protocol, selected) =
        compatible_models(&AppType::OpenCode, &catalog, &key, Some(&models), false).unwrap();
    assert_eq!(protocol, Protocol::Chat);
    assert_eq!(
        selected
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        ["gpt-chat"]
    );
    let empty = HashMap::from([("/v1/models".to_string(), Vec::new())]);
    assert_eq!(
        compatible_models(&AppType::OpenCode, &catalog, &key, Some(&empty), false).unwrap_err(),
        Reason::NoCompatibleModel
    );
    assert_eq!(
        compatible_models(&AppType::OpenCode, &catalog, &key, None, false).unwrap_err(),
        Reason::ModelCatalogUnavailable
    );
}

#[test]
#[serial]
fn cloudrelay_activation_restores_the_route_projection_after_logout() {
    let _home = TestHome::new();
    let state = AppState::new(Arc::new(Database::memory().unwrap()));
    let app = AppType::Claude;
    let id = card_id("https://relay.example", "1", "1");
    let placement = |kind, model: &str| {
        let mut provider = Provider::with_id(
            id.clone(),
            "Fixture".into(),
            json!({"env": {"ANTHROPIC_MODEL": model}}),
            None,
        );
        provider.meta = Some(ProviderMeta {
            cloudrelay: Some(CloudRelayProviderMeta::default()),
            ..Default::default()
        });
        Placement {
            app_id: app.as_str().into(),
            kind,
            projection: provider,
            model_base_url: "https://relay.example".into(),
            pin_id: model.into(),
        }
    };
    let direct = placement(PlacementKind::Direct, "old-direct-model");
    let route = placement(PlacementKind::Route, "new-route-model");
    state.db.save_provider(&app, &route.projection).unwrap();
    edit_placements(|rows| {
        rows.insert(placement_slot(&app, &id, PlacementKind::Direct), direct);
        rows.insert(placement_slot(&app, &id, PlacementKind::Route), route);
    })
    .unwrap();

    let check_reconciled = || {
        publish_catalog(&state, &state.cloudrelay.catalog(), &HashMap::new()).unwrap();
        let row = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        assert!(managed_meta(&row).unwrap().detached);
        assert_eq!(
            row.settings_config["env"]["ANTHROPIC_MODEL"],
            "new-route-model"
        );
    };
    check_reconciled();
    state.db.delete_provider(&app, &id).unwrap();
    check_reconciled();
}

#[tokio::test]
#[serial]
async fn cloudrelay_activation_switches_native_clients_without_persisting_keys() {
    let home = TestHome::new();
    let env = EnvVars::new()
        .set("HOME", home.path())
        .set("USERPROFILE", home.path())
        .remove("PI_CODING_AGENT_DIR")
        .remove("PI_CONFIG_DIR")
        .remove("PI_PROFILE")
        .remove("OMP_PROFILE")
        .remove("CODEX_HOME")
        .remove("DSH_HOME")
        .remove("HERMES_HOME")
        .remove("KIMI_CODE_HOME")
        .remove("MINIMAX_DATA_DIR")
        .remove("MAVIS_DATA_DIR")
        .remove("COPILOT_HOME")
        .remove("COPILOT_PROVIDERS_CONFIG")
        .remove("CODEBUDDY_CONFIG_DIR")
        .remove("WORKBUDDY_CONFIG_DIR")
        .remove("OPENCODE_DB")
        .remove("XDG_CONFIG_HOME")
        .remove("XDG_DATA_HOME")
        .set("APPDATA", home.path().join("AppData/Roaming"))
        .set("LOCALAPPDATA", home.path().join("AppData/Local"));
    let router = Router::new()
        .route("/api/v1/settings/public", get(|| async { ok(json!({"api_base_url": ""})) }))
        .route("/api/v1/auth/login", post(|| async { ok(json!({"access_token":"fixture-access", "refresh_token":"fixture-refresh", "expires_in":3600,"user":{"id":1,"email":"test@example.test"}})) }))
        .route("/api/v1/auth/me", get(|| async { ok(json!({"id":1,"email":"test@example.test"})) }))
        .route("/api/v1/auth/logout", post(|| async { ok(json!({})) }))
        .route("/api/v1/keys", get(|| async { keys() }))
        .route("/v1/models", get(models))
        .route("/v1beta/models", get(models))
        .route("/antigravity/v1/models", get(models))
        .route("/antigravity/v1beta/models", get(models));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let vault = Arc::new(Vault::default());
    let state_path = DeviceStore::for_device().file("cloudrelay-state.json");
    let mut state = AppState::new(Arc::new(Database::memory().unwrap()));
    state.cloudrelay = Arc::new(CloudRelayService::for_test(
        &origin,
        state_path.clone(),
        vault.clone(),
    ));
    state
        .cloudrelay
        .login_password("test@example.test", "fixture-password")
        .await
        .unwrap();
    reconcile(&state).await.unwrap();

    for secret in SECRETS {
        assert!(
            files_containing(home.path(), secret).is_empty(),
            "Sync wrote a native credential"
        );
    }

    let mut failures = Vec::new();
    for app in AppType::ALL {
        let (key_id, secret) = match app {
            AppType::Claude | AppType::ClaudeDesktop => ("3", ANTHROPIC),
            AppType::Agy | AppType::Gemini => ("4", AGY),
            _ => ("1", OPENAI),
        };
        let id = card_id(&origin, "1", key_id);
        let before = files_containing(home.path(), secret);
        if let Err(error) = ProviderService::switch(&state, app.clone(), &id) {
            failures.push(format!("{}: {error}", app.as_str()));
            continue;
        }
        let rows = ProviderService::list(&state, app.clone()).unwrap();
        assert_eq!(
            managed_meta(&rows[&id])
                .unwrap()
                .group_rate_multiplier
                .as_deref(),
            Some("0")
        );
        if let Ok(settings) = ProviderService::read_live_settings(app.clone()) {
            assert!(
                !settings.to_string().contains(secret),
                "{} generic readback",
                app.as_str()
            );
        }
        let after = files_containing(home.path(), secret);
        if !after
            .difference(&before)
            .any(|path| !path.starts_with(crate::config::get_app_config_dir()))
        {
            failures.push(format!(
                "{} did not write an agent credential",
                app.as_str()
            ));
        }
        if app == AppType::WorkBuddy || app == AppType::Codebuddy || app == AppType::Kimi {
            let second = card_id(&origin, "1", "2");
            if let Err(error) = ProviderService::switch(&state, app.clone(), &second) {
                failures.push(format!(
                    "{} switching to another key: {error}",
                    app.as_str()
                ));
            } else {
                let rows = ProviderService::list(&state, app.clone()).unwrap();
                assert!(rows.contains_key(&id) && rows.contains_key(&second));
                if app == AppType::Kimi {
                    assert_eq!(crate::kimi_config::current_provider().unwrap(), second);
                } else {
                    assert_eq!(
                        rows[&id].meta.as_ref().unwrap().live_config_managed,
                        Some(false)
                    );
                    let configured = match app {
                        AppType::WorkBuddy => crate::workbuddy_config::get_providers().unwrap()
                            [&second]["apiKey"]
                            .clone(),
                        AppType::Codebuddy => crate::codebuddy_config::get_providers().unwrap()
                            ["gpt-fixture"]["apiKey"]
                            .clone(),
                        _ => unreachable!("only WorkBuddy and CodeBuddy replace a model slot"),
                    };
                    assert_eq!(configured, OPENAI_B);
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));

    check_protocol_default_changes(&state, &origin).await;
    check_manual_route_entry_recovers_missing_pin(&state, &origin).await;

    let id = card_id(&origin, "1", "1");
    state.cloudrelay.logout().await.unwrap();
    reconcile(&state).await.unwrap();
    let claude = AppType::Claude;
    let route_slot = placement_slot(&claude, &id, PlacementKind::Route);
    let pin_id = placements().unwrap()[&route_slot].pin_id.clone();
    state.cloudrelay.unpin_key(&pin_id).unwrap();
    let detached_placements = std::fs::read(placements_path()).unwrap();
    assert!(
        crate::mode::controller::enter_with_route(&state, &claude, false, Some(&id))
            .await
            .is_err(),
        "a detached route with a missing pin cannot be restored"
    );
    assert_eq!(
        std::fs::read(placements_path()).unwrap(),
        detached_placements
    );

    state.cloudrelay = Arc::new(CloudRelayService::for_test(&origin, state_path, vault));
    let provider = state
        .db
        .get_provider_by_id(&id, &AppType::Pi)
        .unwrap()
        .unwrap();
    assert!(managed_meta(&provider).unwrap().detached);
    assert_eq!(
        live_provider(&state, &AppType::Pi, &provider)
            .unwrap()
            .unwrap()
            .settings_config["apiKey"],
        OPENAI
    );
    ProviderService::remove_from_live_config(&state, AppType::Pi, &id).unwrap();
    assert!(placed_native_provider(&state, &AppType::Pi, &id)
        .unwrap()
        .is_none());
    ProviderService::remove_from_live_config(&state, AppType::Dsh, &id).unwrap();
    assert!(
        !std::fs::read_to_string(crate::dsh_config::credentials_path())
            .unwrap()
            .contains(OPENAI)
    );

    let export = state.db.export_sql_string().unwrap();
    for secret in SECRETS {
        assert!(
            !export.contains(secret),
            "SQLite export contains a CloudRelay Key"
        );
        assert!(
            files_containing(&crate::config::get_app_config_dir(), secret).is_empty(),
            "CR-Switch device state or backup includes a CloudRelay Key"
        );
    }

    server.abort();
    drop(env);
}

async fn check_protocol_default_changes(state: &AppState, origin: &str) {
    use crate::mode::controller;

    let open_code = AppType::OpenCode;
    let claude = AppType::Claude;
    let codex = AppType::Codex;
    let id = card_id(origin, "1", "1");
    let with_responses = {
        let mut entries = state.cloudrelay.model_cache.entries.lock_recover();
        let entry = entries.get_mut(&id).unwrap();
        let original = entry.clone();
        entry.models.insert(
            "/v1/models".to_string(),
            compatibility::parse_models(&json!({"data": [
                {"id": "gpt-fixture", "supported_endpoint_types": ["openai-chat"]}
            ]})),
        );
        original
    };

    reconcile(state).await.unwrap();
    ProviderService::switch(state, open_code.clone(), &id).unwrap();
    let native_path = crate::opencode_config::get_opencode_config_path().unwrap();
    let before_native = std::fs::read(&native_path).unwrap();
    assert_eq!(
        crate::opencode_config::get_providers().unwrap()[&id]["npm"],
        "@ai-sdk/openai-compatible"
    );

    let mut proxy = state.db.get_global_proxy_config().await.unwrap();
    proxy.listen_port = 0;
    state.db.update_global_proxy_config(proxy).await.unwrap();
    controller::enter_with_route(state, &claude, false, Some(&id))
        .await
        .unwrap();
    controller::enter_with_route(state, &codex, false, Some(&id))
        .await
        .unwrap();
    controller::exit(state, &codex).await.unwrap();
    let before_placements = std::fs::read(placements_path()).unwrap();
    let before_route = state.db.get_provider_by_id(&id, &claude).unwrap().unwrap();
    assert_eq!(
        managed_meta(&before_route).unwrap().protocol,
        Some(Protocol::Chat)
    );

    state
        .cloudrelay
        .model_cache
        .entries
        .lock_recover()
        .insert(id.clone(), with_responses);
    state.cloudrelay.sync_keys().await.unwrap();
    reconcile(state).await.unwrap();

    assert!(
        std::fs::read(&native_path).unwrap() == before_native,
        "sync changed the OpenCode config"
    );
    assert_eq!(std::fs::read(placements_path()).unwrap(), before_placements);
    for app in [&open_code, &claude] {
        let saved = state.db.get_provider_by_id(&id, app).unwrap().unwrap();
        let meta = managed_meta(&saved).unwrap();
        assert_eq!(meta.protocol, Some(Protocol::Chat), "{app}");
        assert_eq!(
            meta.activation_disabled_reason.as_deref(),
            Some("protocolChanged"),
            "{app}"
        );
    }
    let saved_route = state.db.get_provider_by_id(&id, &claude).unwrap().unwrap();
    assert!(same_transport(&saved_route, &before_route));
    assert!(
        proxy_credential(&state.cloudrelay, &claude, &saved_route, None)
            .unwrap()
            .is_some()
    );

    // A database import can omit a managed row while its local placement survives.
    state.db.delete_provider(&claude, &id).unwrap();
    reconcile(state).await.unwrap();
    let restored = state.db.get_provider_by_id(&id, &claude).unwrap().unwrap();
    assert!(same_transport(&restored, &before_route));
    assert_eq!(
        managed_meta(&restored)
            .unwrap()
            .activation_disabled_reason
            .as_deref(),
        Some("protocolChanged")
    );

    // The mode picker submits its preselected route ID even when it has not changed.
    for stack_mode in [true, false] {
        controller::enter_with_route(state, &claude, stack_mode, Some(&id))
            .await
            .unwrap();
        assert!(
            std::fs::read(placements_path()).unwrap() == before_placements,
            "changing modes replaced the saved route"
        );
        let saved = state.db.get_provider_by_id(&id, &claude).unwrap().unwrap();
        assert!(same_transport(&saved, &before_route));
    }
    controller::enter_with_route(state, &codex, false, Some(&id))
        .await
        .unwrap();
    controller::exit(state, &codex).await.unwrap();
    assert!(
        std::fs::read(placements_path()).unwrap() == before_placements,
        "entering with the remembered route replaced the saved placement"
    );

    controller::resync_route(state, &claude).await.unwrap();
    assert!(
        std::fs::read(placements_path()).unwrap() == before_placements,
        "route resync changed the saved placement"
    );
    {
        let _guard = controller::lock_settled(state, &claude).await.unwrap();
        controller::switch_route_for_failover_locked(state, &claude, &id)
            .await
            .unwrap();
    }
    assert!(
        std::fs::read(placements_path()).unwrap() == before_placements,
        "enabling failover changed the saved placement"
    );
    controller::set_stack_member(state, &claude, &id, true)
        .await
        .unwrap();
    assert!(
        std::fs::read(placements_path()).unwrap() == before_placements,
        "adding an existing route to the stack changed its placement"
    );

    controller::detach_all(state).await;
    controller::startup(state).await;
    assert!(crate::mode::current::mode_state(&claude).attached);
    assert!(
        std::fs::read(placements_path()).unwrap() == before_placements,
        "reattaching saved routes changed their placements"
    );

    let new_member = card_id(origin, "1", "2");
    assert!(!has_route_placement(&claude, &new_member).unwrap());
    controller::set_stack_member(state, &claude, &new_member, true)
        .await
        .unwrap();
    assert!(has_route_placement(&claude, &new_member).unwrap());
    let before_member_selection = std::fs::read(placements_path()).unwrap();
    controller::enter_with_route(state, &claude, true, Some(&new_member))
        .await
        .unwrap();
    controller::enter_with_route(state, &claude, false, Some(&id))
        .await
        .unwrap();
    assert!(
        std::fs::read(placements_path()).unwrap() == before_member_selection,
        "selecting an existing stack member replaced a saved placement"
    );
    controller::set_stack_member(state, &claude, &new_member, false)
        .await
        .unwrap();

    ProviderService::switch(state, codex.clone(), &id).unwrap();
    let codex_route = state.db.get_provider_by_id(&id, &codex).unwrap().unwrap();
    assert_eq!(
        managed_meta(&codex_route).unwrap().protocol,
        Some(Protocol::Chat)
    );
    let codex_direct = placed_native_provider(state, &codex, &id).unwrap().unwrap();
    assert_eq!(
        managed_meta(&codex_direct).unwrap().protocol,
        Some(Protocol::Responses)
    );
    assert!(
        proxy_credential(&state.cloudrelay, &codex, &codex_route, None)
            .unwrap()
            .is_some()
    );

    ProviderService::switch(state, open_code.clone(), &id).unwrap();
    assert_eq!(
        crate::opencode_config::get_providers().unwrap()[&id]["npm"],
        "@ai-sdk/openai"
    );
    controller::set_route(state, &claude, &id).await.unwrap();
    for app in [&open_code, &claude] {
        let saved = state.db.get_provider_by_id(&id, app).unwrap().unwrap();
        let meta = managed_meta(&saved).unwrap();
        assert_eq!(meta.protocol, Some(Protocol::Responses), "{app}");
        assert_eq!(meta.activation_disabled_reason, None, "{app}");
    }

    controller::set_stack_member(state, &claude, &id, false)
        .await
        .unwrap();
    controller::exit(state, &claude).await.unwrap();
}

async fn check_manual_route_entry_recovers_missing_pin(state: &AppState, origin: &str) {
    use crate::mode::controller;

    let app = AppType::Claude;
    let id = card_id(origin, "1", "1");
    let route_slot = placement_slot(&app, &id, PlacementKind::Route);
    controller::enter_with_route(state, &app, false, Some(&id))
        .await
        .unwrap();
    let old_pin = placements().unwrap()[&route_slot].pin_id.clone();
    state.cloudrelay.unpin_key(&old_pin).unwrap();
    state.cloudrelay.sync_keys().await.unwrap();
    reconcile(state).await.unwrap();

    assert!(controller::resync_route(state, &app).await.is_err());
    {
        let _guard = controller::lock_settled(state, &app).await.unwrap();
        assert!(
            controller::switch_route_for_failover_locked(state, &app, &id)
                .await
                .is_err()
        );
    }
    assert!(controller::set_stack_member(state, &app, &id, true)
        .await
        .is_err());
    assert_eq!(placements().unwrap()[&route_slot].pin_id, old_pin);
    assert!(state.cloudrelay.placement_reference(&old_pin).is_none());

    controller::exit(state, &app).await.unwrap();
    controller::enter_with_route(state, &app, false, Some(&id))
        .await
        .expect("manual entry should recover the remembered route");
    let placement = &placements().unwrap()[&route_slot];
    assert_ne!(placement.pin_id, old_pin);
    let saved = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert!(proxy_credential(&state.cloudrelay, &app, &saved, None)
        .is_ok_and(|key| key.as_deref() == Some(OPENAI)));
    controller::exit(state, &app).await.unwrap();
}
