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
use crate::services::cloudrelay::{catalog::Snapshot, CredentialStore};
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
    assert_eq!(headers.get("x-cr-switch-catalog").unwrap(), "1");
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

fn snapshot_with_injected_public_fields() -> Snapshot {
    let legacy_key = json!({
        "id": "42", "name": "Fixture", "platform": "openai",
        "maskedKey": "••••", "status": "active"
    });
    let mut injected_key = legacy_key.clone();
    injected_key["id"] = json!("43");
    injected_key["providerId"] = json!("forged-provider-id");
    injected_key["usedByApps"] = json!(["codex"]);
    serde_json::from_value(json!({
        "accountId": "1",
        "modelBaseUrl": "https://relay.invalid",
        "synchronizedAt": "2026-12-01T00:00:00Z",
        "keys": [
            {"metadata": legacy_key, "reference": "fixture-ref-a"},
            {"metadata": injected_key, "reference": "fixture-ref-b"}
        ]
    }))
    .unwrap()
}

#[test]
fn cloudrelay_snapshot_ignores_provider_ids() {
    let snapshot = snapshot_with_injected_public_fields();
    for entry in &snapshot.keys {
        assert!(entry.metadata.provider_id.is_none());
        assert!(entry.metadata.used_by_apps.is_none());
    }
    let encoded = serde_json::to_value(snapshot).unwrap();
    for key in encoded["keys"].as_array().unwrap() {
        assert!(key["metadata"].get("providerId").is_none());
        assert!(key["metadata"].get("usedByApps").is_none());
    }
}

#[test]
#[serial]
fn cloudrelay_public_status_counts_only_local_key_placements() {
    use super::PlacementKind::{Direct, Route};
    use crate::services::cloudrelay::{CloudRelayAccount, CloudRelayPhase, LoginKind, SavedLogin};

    let _home = TestHome::new();
    let state = AppState::new(Arc::new(Database::memory().unwrap()));
    {
        let mut relay = state.cloudrelay.state();
        relay.phase = CloudRelayPhase::Offline;
        relay.device.saved_login = Some(SavedLogin {
            account: CloudRelayAccount {
                id: "1".into(),
                email: "test@example.test".into(),
            },
            kind: LoginKind::Password,
            refresh_reference: "fixture-login".into(),
        });
        relay.device.snapshot = Some(snapshot_with_injected_public_fields());
    }

    let origin = state.cloudrelay.account_origin();
    let id = card_id(origin, "1", "42");
    let other_origin = card_id("https://other.invalid", "1", "42");
    edit_placements(|rows| {
        for (app, kind, provider_id) in [
            (AppType::Codex, Direct, id.clone()),
            (AppType::Codex, Route, id.clone()),
            (AppType::Claude, Route, id.clone()),
            (AppType::OpenCode, Direct, id.clone()),
            (AppType::Cursor, Direct, id),
            (AppType::Pi, Direct, card_id(origin, "2", "42")),
            (AppType::Hermes, Direct, other_origin),
        ] {
            let slot = placement_slot(&app, &provider_id, kind);
            let projection = Provider::with_id(
                provider_id,
                "Fixture".into(),
                json!({"apiKey": OPENAI}),
                None,
            );
            rows.insert(
                slot,
                Placement {
                    app_id: app.as_str().into(),
                    kind,
                    projection,
                    model_base_url: "https://private.invalid".into(),
                    pin_id: "fixture-pin".into(),
                },
            );
        }
    })
    .unwrap();

    let public = serde_json::to_value(crate::commands::public_status(&state)).unwrap();
    assert_eq!(
        public["keys"][0]["usedByApps"],
        json!(["claude", "codex", "opencode"])
    );
    assert_eq!(public["keys"][1]["usedByApps"], json!([]));
    let encoded = public.to_string();
    for private in [OPENAI, "private.invalid", "fixture-pin", "fixture-ref-a"] {
        assert!(!encoded.contains(private));
    }

    std::fs::write(placements_path(), b"{").unwrap();
    let unknown = crate::commands::public_status(&state);
    assert_eq!(unknown.keys.len(), 2);
    for key in unknown.keys {
        assert!(key.provider_id.is_some());
        assert!(key.used_by_apps.is_none());
        assert!(serde_json::to_value(key)
            .unwrap()
            .get("usedByApps")
            .is_none());
    }
}

#[test]
#[serial]
fn cloudrelay_cursor_projects_active_text_keys_and_identifies_gateway_only_upstreams() {
    let _home = TestHome::new();
    let app: AppType = "cursor".parse().expect("Cursor client");
    let state = AppState::new(Arc::new(Database::memory().unwrap()));
    let base = "https://relay.example";
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id":"1","name":"Fixture","maskedKey":"••••","platform":"openai","status":"active"
    }))
    .unwrap();
    let catalog = CloudRelayCatalog {
        account: Some(crate::services::cloudrelay::CloudRelayAccount {
            id: "1".into(),
            email: "test@example.test".into(),
        }),
        keys: vec![key.clone()],
        model_base_url: Some(base.into()),
        generation: 0,
        persistent: true,
    };
    let discovered = compatibility::parse_models(&json!({"data":[
        {"id":"responses-only", "supported_endpoint_types":["openai-responses"]},
        {"id":"image-only", "supported_endpoint_types":["openai-chat"], "output_modalities":["image"]},
        {"id":"chat-text", "supported_endpoint_types":["openai-chat"], "output_modalities":["text"]},
        {"id":"site-model-pending"}
    ]}));
    let by_endpoint = HashMap::from([("/v1/models".to_owned(), discovered)]);
    let (protocol, selected) =
        compatible_models(&app, &catalog, &key, Some(&by_endpoint), false).unwrap();
    assert_eq!(protocol, Protocol::Chat);
    assert_eq!(
        selected
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        ["chat-text", "site-model-pending"]
    );
    assert_eq!(
        compatible_models(&app, &catalog, &key, None, false).unwrap_err(),
        Reason::ModelCatalogUnavailable
    );
    let wrong = HashMap::from([(
        "/v1/models".to_owned(),
        compatibility::parse_models(&json!({
        "data":[{"id":"messages-only","supported_endpoint_types":["anthropic-messages"]}]})),
    )]);
    assert_eq!(
        compatible_models(&app, &catalog, &key, Some(&wrong), true).unwrap_err(),
        Reason::NoCompatibleModel
    );
    let mut disabled = key.clone();
    disabled.status = "inactive".into();
    assert_eq!(
        compatible_models(&app, &catalog, &disabled, Some(&by_endpoint), false).unwrap_err(),
        Reason::Inactive
    );
    let mut expired = key.clone();
    expired.expires_at = Some("2000-01-01T00:00:00Z".into());
    assert_eq!(
        compatible_models(&app, &catalog, &expired, Some(&by_endpoint), false).unwrap_err(),
        Reason::Expired
    );

    let id = card_id(state.cloudrelay.account_origin(), "1", &key.id);
    let cached = HashMap::from([(
        id.clone(),
        CachedModels {
            managed: false,
            generation: catalog.generation,
            reference: "fixture".into(),
            group_id: None,
            obtained: Instant::now(),
            models: by_endpoint,
        },
    )]);
    publish_catalog(&state, &catalog, &cached).unwrap();
    let saved = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    let group = &managed_meta(&saved).unwrap().cursor_models;
    assert_eq!(group.get("chat-text"), Some(&Protocol::Chat));
    assert_eq!(group.get("responses-only"), Some(&Protocol::Responses));
    assert!(!group.contains_key("image-only"));
    let model_ids = crate::services::cursor_tools::agent_group_models(&state, &id).unwrap();
    assert_eq!(
        model_ids,
        ["chat-text", "responses-only", "site-model-pending"]
    );
    assert_eq!(
        saved.settings_config,
        json!({"connectionMode":"openai-compatible","baseUrl":"https://relay.example/v1","model":"chat-text","upstreamProtocol":"chat_completions"})
    );
    assert_eq!(managed_meta(&saved).unwrap().key_id.as_deref(), Some("1"));
    assert_eq!(ProviderService::current(&state, app.clone()).unwrap(), "");
    assert!(state.db.get_failover_queue(&app).unwrap().is_empty());
    assert!(saved.meta.as_ref().unwrap().live_config_managed.is_none());
    assert!(placements()
        .unwrap()
        .values()
        .all(|row| row.app_id != "cursor"));

    // The personal HTTPS gateway can translate Cursor Chat to a Responses upstream.
    // This card remains usable independently of the CRS local proxy.
    let responses_catalog = compatibility::parse_models(&json!({"data":[
        {"id":"responses-only", "supported_endpoint_types":["openai-responses"], "output_modalities":["text"]}
    ]}));
    let response_cache = HashMap::from([(
        id.clone(),
        CachedModels {
            managed: false,
            generation: catalog.generation,
            reference: "fixture".into(),
            group_id: None,
            obtained: Instant::now(),
            models: HashMap::from([("/v1/models".into(), responses_catalog)]),
        },
    )]);
    publish_catalog(&state, &catalog, &response_cache).unwrap();
    let saved = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert_eq!(saved.settings_config["upstreamProtocol"], "responses");
    assert_eq!(
        crate::services::cursor_tools::agent_group_models(&state, &id).unwrap(),
        ["responses-only"]
    );
    assert_eq!(saved.settings_config["model"], "responses-only");
    let managed = managed_meta(&saved).unwrap();
    assert_eq!(managed.protocol, Some(Protocol::Responses));
    assert!(managed.activation_disabled_reason.is_none());
    let mut listed_key = key.clone();
    listed_key.provider_id = Some(id.clone());
    state
        .cloudrelay
        .model_cache
        .entries
        .lock_recover()
        .extend(response_cache.clone());
    let clients = key_compatibility(&state, &catalog, &listed_key, [false; AppType::ALL.len()]);
    let cursor = clients
        .iter()
        .find(|client| client.app_id == "cursor")
        .unwrap();
    assert!(cursor.compatible);
    assert!(cursor.reason.is_none());
    assert_eq!(ProviderService::current(&state, app.clone()).unwrap(), "");
    assert!(!placements()
        .unwrap()
        .values()
        .any(|row| row.app_id == "cursor"));

    // Keep a user's model edit through a directory outage without advertising it
    // as a fresh, compatible protocol or making it current.
    let mut edited = saved;
    edited.name = "Cursor custom label".into();
    edited.settings_config["model"] = json!("custom-id");
    ProviderService::update(&state, app.clone(), None, edited).unwrap();
    publish_catalog(&state, &catalog, &HashMap::new()).unwrap();
    let pending = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert_eq!(pending.name, "Cursor custom label");
    assert_eq!(pending.settings_config["model"], "custom-id");
    assert_eq!(
        managed_meta(&pending)
            .unwrap()
            .activation_disabled_reason
            .as_deref(),
        Some("modelCatalogUnavailable")
    );
    assert_eq!(
        compatible_models_for_provider(&app, &catalog, &key, None, false, Some(&pending)).err(),
        Some(Reason::ModelCatalogUnavailable)
    );
    publish_catalog(&state, &catalog, &response_cache).unwrap();
    let restored = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert_eq!(restored.name, "Cursor custom label");
    assert_eq!(restored.settings_config["model"], "custom-id");
    assert!(managed_meta(&restored)
        .unwrap()
        .activation_disabled_reason
        .is_none());
}

#[test]
#[serial]
fn cloudrelay_cursor_edits_preserve_managed_connection_and_only_change_the_saved_card() {
    let _home = TestHome::new();
    let app: AppType = "cursor".parse().expect("Cursor client");
    let state = AppState::new(Arc::new(Database::memory().unwrap()));
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id":"1","name":"Fixture","maskedKey":"••••","platform":"openai","status":"active"
    }))
    .unwrap();
    let id = card_id(state.cloudrelay.account_origin(), "1", &key.id);
    let initial = project(
        &app,
        &id,
        &key,
        "https://relay.example",
        Protocol::Chat,
        &compatibility::parse_models(&json!({"data":[{"id":"chat-text"}]})),
    );
    state.db.save_provider(&app, &initial).unwrap();
    assert!(ProviderService::add_custom_endpoint(
        &state,
        app.clone(),
        &id,
        "https://other.example/v1".into()
    )
    .is_err());
    assert!(
        ProviderService::get_custom_endpoints(&state, app.clone(), &id)
            .unwrap()
            .is_empty()
    );
    for (field, change) in [
        ("apiKey", "replacement"),
        ("baseUrl", "https://another.example/v1"),
        ("connectionMode", "anthropic"),
        ("upstreamProtocol", "responses"),
        ("credentialRef", "other-local-reference"),
        ("credentialSlots", "another-card"),
    ] {
        let mut draft = initial.clone();
        draft.settings_config[field] = json!(change);
        assert!(
            ProviderService::update(&state, app.clone(), None, draft).is_err(),
            "{field}"
        );
        assert_eq!(
            state
                .db
                .get_provider_by_id(&id, &app)
                .unwrap()
                .unwrap()
                .settings_config,
            initial.settings_config
        );
    }
    let mut draft = initial.clone();
    draft.settings_config["model"] = json!("other-chat");
    draft
        .meta
        .as_mut()
        .unwrap()
        .cloudrelay
        .as_mut()
        .unwrap()
        .key_id = Some("forged-key-id".into());
    ProviderService::update(&state, app.clone(), None, draft).unwrap();
    let saved = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert_eq!(saved.settings_config["model"], "other-chat");
    assert_eq!(
        managed_meta(&saved).unwrap().native_model.as_deref(),
        Some("other-chat")
    );
    assert_eq!(
        managed_meta(&saved).unwrap().key_id,
        managed_meta(&initial).unwrap().key_id
    );
    assert!(saved.settings_config.get("apiKey").is_none());
    assert_eq!(ProviderService::current(&state, app).unwrap(), "");
    assert!(placements().unwrap().is_empty());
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
fn cloudrelay_consumes_versioned_model_parameters_without_expanding_permissions() {
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id":"1","name":"Test","platform":"openai","maskedKey":"****","status":"active"
    }))
    .unwrap();
    let body = json!({"crs_version":1,"data":[
        {"id":"future-v1","displayName":"Future","crs_protocols":["responses","chat"],
         "supported_endpoint_types":["openai-responses"],
         "crs_parameters":{"contextWindow":420000,"maxOutputTokens":80000,"configuredOutputTokens":32000,
            "inputModalities":["text","image"],"reasoning":true,"reasoningEfforts":["low","high"],
            "effortProtocols":["responses"],"defaultReasoningEffort":"low","toolCall":false}},
        {"id":"gpt-5.4","crs_parameters":{"contextWindow":1000,"maxOutputTokens":1100}},
        {"id":"invalid","crs_parameters":{"contextWindow":128000,"url":"untrusted"}}
    ]});
    let models = compatibility::parse_models(&body);
    assert!(compatibility::match_model(
        &AppType::Codex,
        "openai",
        Protocol::Responses,
        &models[0]
    ));
    assert!(!compatibility::match_model(
        &AppType::Cursor,
        "openai",
        Protocol::Chat,
        &models[0]
    ));
    let build = |app: AppType| {
        project(
            &app,
            "id",
            &key,
            "https://relay.example",
            Protocol::Responses,
            &models,
        )
        .settings_config
    };
    let codex = build(AppType::Codex);
    let rows = &codex["modelCatalog"]["models"];
    assert_eq!(rows[0]["contextWindow"], 420000);
    assert_eq!(rows[0]["inputModalities"], json!(["text", "image"]));
    assert_eq!(rows[0]["reasoningLevels"], json!(["low", "high"]));
    assert_eq!(rows[0]["defaultReasoningLevel"], "low");
    assert_eq!(rows[1]["contextWindow"], 500000);
    assert!(rows[2].get("contextWindow").is_none());
    let open = build(AppType::OpenCode);
    assert_eq!(open["models"]["future-v1"]["limit"]["output"], 32000);
    assert_eq!(open["models"]["future-v1"]["tool_call"], false);
    let legacy = compatibility::parse_models(&json!({"data":body["data"]}));
    assert!(legacy[0].remote_parameters.is_none());
}

#[test]
fn cloudrelay_projects_model_parameters_without_replacing_site_ids() {
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id": "1", "name": "Fixture", "platform": "openai",
        "maskedKey": "••••", "status": "active"
    }))
    .unwrap();
    let models = compatibility::parse_models(&json!({"data": [
        {"id": "gpt-5.4-mini", "displayName": "Site Mini"},
        {"id": "kimi-k3.1-pro"},
        {"id": "grok-4.7"},
        {"id": "gpt-5.4-2026-03-05"}
    ]}));
    let projected = |app, protocol| {
        project(
            &app,
            "fixture",
            &key,
            "https://relay.example",
            protocol,
            &models,
        )
        .settings_config
    };

    let codex = projected(AppType::Codex, Protocol::Responses);
    assert_eq!(codex["modelCatalog"]["models"][0]["contextWindow"], 272_000);
    assert_eq!(
        codex["modelCatalog"]["models"][0]["displayName"],
        "Site Mini"
    );
    assert_eq!(
        codex["modelCatalog"]["models"][0]["defaultReasoningLevel"],
        "none"
    );
    assert_eq!(codex["modelCatalog"]["models"][0]["fast"], true);
    assert_eq!(codex["modelCatalog"]["models"][0]["lite"], false);
    assert!(codex["modelCatalog"]["models"][0]
        .get("supportsParallelToolCalls")
        .is_none());
    assert!(!codex["config"].as_str().unwrap().contains("service_tier"));
    assert_eq!(
        codex["modelCatalog"]["models"][3]["model"],
        "gpt-5.4-2026-03-05"
    );
    assert!(codex["modelCatalog"]["models"][3]
        .get("contextWindow")
        .is_none());

    let oc = projected(AppType::OpenCode, Protocol::Responses);
    assert_eq!(
        oc["models"]["grok-4.7"]["limit"],
        json!({"context": 272_000, "output": 8192})
    );
    assert_eq!(oc["models"]["gpt-5.4-mini"]["tool_call"], true);
    assert!(oc["models"]["gpt-5.4-2026-03-05"].get("limit").is_none());

    let dsh = projected(AppType::Dsh, Protocol::Responses);
    assert_eq!(
        dsh["models"]["gpt-5.4-mini"]["reasoningEfforts"],
        json!({"off": "none", "low": "low", "medium": "medium", "high": "high", "xhigh": "xhigh"})
    );
    assert!(
        projected(AppType::Dsh, Protocol::Chat)["models"]["gpt-5.4-mini"]
            .get("reasoningEfforts")
            .is_none()
    );

    let zcode = projected(AppType::ZCode, Protocol::Responses);
    assert_eq!(
        zcode["models"]["gpt-5.4-mini"]["limit"],
        json!({"context": 272_000, "output": 128_000})
    );
    assert!(zcode["models"]["grok-4.7"]["limit"].get("output").is_none());

    let pi = projected(AppType::Pi, Protocol::Responses);
    assert_eq!(pi["models"][1]["id"], "kimi-k3.1-pro");
    assert_eq!(pi["models"][1]["contextWindow"], 500_000);
    assert_eq!(pi["models"][1]["maxTokens"], 131_072);
    assert_eq!(pi["models"][3]["contextWindow"], 65_536);
    assert_eq!(pi["models"][3]["maxTokens"], 8192);

    let copilot = projected(AppType::Copilot, Protocol::Chat);
    assert_eq!(copilot["models"][1]["maxContextWindowTokens"], 500_000);
    assert_eq!(copilot["models"][1]["maxOutputTokens"], 131_072);
    crate::copilot_config::validate_provider("fixture", &copilot).unwrap();

    let hermes = projected(AppType::Hermes, Protocol::Responses);
    assert_eq!(hermes["models"][0]["context_length"], 272_000);
    assert_eq!(hermes["models"][0]["supports_vision"], true);
    assert!(hermes["models"][0].get("max_tokens").is_none());

    let kimi = projected(AppType::Kimi, Protocol::Messages);
    let kimi_key = format!("fixture-{}", &digest(b"kimi-k3.1-pro")[..12]);
    assert_eq!(
        kimi["models"][kimi_key.as_str()]["max_output_size"],
        131_072
    );
    let kimi_chat = projected(AppType::Kimi, Protocol::Chat);
    let kimi_chat_row = &kimi_chat["models"][kimi_key.as_str()];
    assert_eq!(kimi_chat_row["max_context_size"], 500_000);
    assert_eq!(
        kimi_chat_row["support_efforts"],
        json!(["low", "high", "max"])
    );
    assert_eq!(kimi_chat_row["default_effort"], "max");
    assert!(kimi_chat_row.get("max_output_size").is_none());
}

#[test]
fn cloudrelay_new_models_inherit_parameters_and_keep_site_ids() {
    for (id, previous, platform, protocol, effort) in [
        (
            "gpt-6.3-astra",
            "gpt-6.2-astra",
            "openai",
            Protocol::Responses,
            "medium",
        ),
        (
            "claude-opus-5-6",
            "claude-opus-5-5",
            "anthropic",
            Protocol::Messages,
            "medium",
        ),
        (
            "claude-sonnet-5-6",
            "claude-sonnet-5-5",
            "anthropic",
            Protocol::Messages,
            "high",
        ),
    ] {
        let expected = model_parameters::lookup(previous).unwrap();
        assert_eq!(model_parameters::lookup(id), Some(expected), "{id}");
        assert_eq!(expected.output_limit(), Some(128_000), "{id}");
        let row = model_projection::codex_model(
            &model_parameters::ModelDefaults::default(),
            Some(platform),
            protocol,
            id,
            "Site",
        );
        assert_eq!(row["model"], id);
        assert_eq!(row["displayName"], "Site");
        assert_eq!(row["contextWindow"], 500_000, "{id}");
        assert_eq!(row["defaultReasoningLevel"], effort, "{id}");
        assert_eq!(
            row["reasoningLevels"],
            json!(["low", "medium", "high", "xhigh", "max"]),
            "{id}"
        );
    }
    assert!(model_parameters::lookup("gpt-6.3-astra-latest").is_none());
    assert!(model_parameters::lookup("claude-opus-5.6").is_none());
}

#[test]
fn cloudrelay_projects_protocol_and_client_specific_catalog_fields() {
    let key_for = |platform| {
        serde_json::from_value(json!({
            "id": "1", "name": "Fixture", "platform": platform,
            "maskedKey": "••••", "status": "active"
        }))
        .unwrap()
    };
    let projected = |app, key: &CloudRelayKey, protocol, ids: &[&str]| {
        let models = compatibility::parse_models(&json!({"data":
            ids.iter().map(|id| json!({"id": id})).collect::<Vec<_>>()
        }));
        project(
            &app,
            "fixture",
            key,
            "https://relay.example",
            protocol,
            &models,
        )
    };

    let opencode = projected(
        AppType::OpenCode,
        &key_for("antigravity"),
        Protocol::Gemini,
        &["gemini-4-hydrogen", "deepseek-v4-pro"],
    );
    let gemini = &opencode.settings_config["models"]["gemini-4-hydrogen"];
    assert_eq!(
        gemini["modalities"]["input"],
        json!(["text", "image", "video", "audio", "pdf"])
    );
    assert_eq!(
        gemini["reasoning_options"],
        json!([{"type": "effort", "values": ["low", "medium", "high", "xhigh"]}])
    );
    assert_eq!(
        opencode.settings_config["models"]["deepseek-v4-pro"]["modalities"]["input"],
        json!(["text"])
    );

    let workbuddy = projected(
        AppType::WorkBuddy,
        &key_for("kimi"),
        Protocol::Chat,
        &["kimi-k3.1-pro", "kimi-k3.1-pro-highspeed"],
    );
    let models = workbuddy.settings_config["models"].as_array().unwrap();
    assert_eq!(models.len(), 1);
    let model = &models[0];
    assert_eq!(model["id"], "kimi-k3.1-pro");
    assert_eq!(model["maxInputTokens"], 500_000);
    assert_eq!(model["maxOutputTokens"], 131_072);
    assert_eq!(
        model["reasoning"],
        json!({
            "supportedEfforts": ["low", "high", "max"],
            "defaultEffort": "max",
            "canDisableThinking": false
        })
    );
    assert_eq!(model["thinkingLevelMap"]["max"], "max");
    assert_eq!(model["thinkingLevelMap"]["off"], Value::Null);

    let key = key_for("anthropic");
    let claude_ids = ["claude-sonnet-4-6", "claude-sonnet-4-5"];
    let claude = projected(AppType::Claude, &key, Protocol::Messages, &claude_ids);
    assert_eq!(
        claude.settings_config["env"]["CLAUDE_CODE_MAX_CONTEXT_TOKENS"],
        "272000"
    );
    let desktop = projected(
        AppType::ClaudeDesktop,
        &key,
        Protocol::Messages,
        &claude_ids,
    );
    assert!(desktop.settings_config["env"]
        .get("CLAUDE_CODE_MAX_CONTEXT_TOKENS")
        .is_none());
    let routes = &desktop.meta.as_ref().unwrap().claude_desktop_model_routes;
    assert_eq!(routes["claude-sonnet-4-6"].model, "claude-sonnet-4-6");
    assert!(routes["claude-sonnet-4-6"].supports_1m.is_none());

    let key = key_for("grok");
    for id in ["grok-4.5", "grok-4.7-build-fast"] {
        let grok = projected(AppType::GrokBuild, &key, Protocol::Responses, &[id]);
        let config: toml_edit::DocumentMut = grok.settings_config["config"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(config["models"]["default"].as_str(), Some(id));
        assert_eq!(
            config["model"][id]["context_window"].as_integer(),
            Some(272_000)
        );
    }
}

#[test]
fn cloudrelay_table_defaults_follow_edited_transport_and_keep_user_limits() {
    let app = AppType::OpenCode;
    let base = "https://relay.example";
    let scope = crate::provider::CloudRelayEditScope::Direct;
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id": "1", "name": "Fixture", "platform": "openai",
        "maskedKey": "••••", "status": "active"
    }))
    .unwrap();
    let models = compatibility::parse_models(&json!({"data":[{"id":"gpt-5.4"}]}));
    let source = project(&app, "fixture", &key, base, Protocol::Responses, &models);
    let mut edited = source.clone();
    edited.settings_config["npm"] = json!("@ai-sdk/openai-compatible");
    edited.settings_config["models"]["gpt-5.4"]["limit"]["context"] = json!(200_000);
    let edits = edits::diff_provider(&app, &source, &edited, scope).unwrap();
    edited
        .meta
        .as_mut()
        .unwrap()
        .cloudrelay
        .as_mut()
        .unwrap()
        .local_edits = Some(edits);
    let effective = save::apply_projection(&app, source, &edited, scope, Some(base)).unwrap();

    assert_eq!(
        managed_meta(&effective).unwrap().protocol,
        Some(Protocol::Chat)
    );
    let model = &effective.settings_config["models"]["gpt-5.4"];
    assert_eq!(model["limit"], json!({"context":200_000, "output":128_000}));
    assert!(model.get("reasoning_options").is_none());
    assert_eq!(model["tool_call"], true);
}

#[test]
fn cloudrelay_table_defaults_follow_codebuddy_model_id_edits() {
    let app = AppType::Codebuddy;
    let base = "https://relay.example";
    let manual_id = "gpt-5.4-mini";
    let scope = crate::provider::CloudRelayEditScope::Direct;
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id": "1", "name": "Fixture", "platform": "openai",
        "maskedKey": "••••", "status": "active"
    }))
    .unwrap();
    let models = compatibility::parse_models(&json!({"data": [{"id":"gpt-5.4"}]}));
    let source = project(&app, "fixture", &key, base, Protocol::Chat, &models);
    let mut edited = source.clone();
    edited
        .meta
        .as_mut()
        .unwrap()
        .cloudrelay
        .as_mut()
        .unwrap()
        .native_model = Some(manual_id.into());
    edited.settings_config["maxInputTokens"] = json!(180_000);
    let edits = edits::diff_provider(&app, &source, &edited, scope).unwrap();
    edited
        .meta
        .as_mut()
        .unwrap()
        .cloudrelay
        .as_mut()
        .unwrap()
        .local_edits = Some(edits);
    let effective = save::apply_projection(&app, source, &edited, scope, Some(base)).unwrap();
    let assert_only_edited_limits = |provider: &Provider| {
        assert_eq!(
            managed_meta(provider).unwrap().native_model.as_deref(),
            Some(manual_id)
        );
        assert_eq!(provider.settings_config["maxInputTokens"], 180_000);
        assert!(provider.settings_config.get("maxOutputTokens").is_none());
        assert!(provider.settings_config.get("supportsToolCall").is_none());
    };
    assert_only_edited_limits(&effective);

    let catalog = CloudRelayCatalog {
        account: None,
        keys: vec![key.clone()],
        model_base_url: Some(base.into()),
        generation: 0,
        persistent: true,
    };
    let mut empty_models = CachedModels {
        managed: true,
        generation: catalog.generation,
        reference: "fixture".into(),
        group_id: key.group_id.clone(),
        obtained: Instant::now(),
        models: HashMap::from([("/v1/models".into(), Vec::new())]),
    };
    assert_eq!(
        compatible_models_for_provider(
            &app,
            &catalog,
            &key,
            Some(&empty_models),
            false,
            Some(&effective)
        )
        .err(),
        Some(Reason::NoCompatibleModel)
    );
    empty_models.managed = false;
    for cached in [None, Some(&empty_models)] {
        let selection =
            compatible_models_for_provider(&app, &catalog, &key, cached, false, Some(&effective))
                .unwrap();
        assert!(selection.from_saved);
        let recovered = selection.project(&app, "fixture", &key, base, Some(&effective));
        let recovered =
            save::apply_projection(&app, recovered, &effective, scope, Some(base)).unwrap();
        assert_only_edited_limits(&recovered);
    }
}

#[test]
fn cloudrelay_table_defaults_follow_copilot_local_context_limit() {
    let app = AppType::Copilot;
    let base = "https://relay.example";
    let scope = crate::provider::CloudRelayEditScope::Direct;
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id": "1", "name": "Fixture", "platform": "openai",
        "maskedKey": "••••", "status": "active"
    }))
    .unwrap();
    let models = compatibility::parse_models(&json!({"data": [{"id": "gpt-5.4"}]}));
    let source = project(&app, "fixture", &key, base, Protocol::Responses, &models);
    assert_eq!(
        source.settings_config["models"][0]["maxOutputTokens"],
        128_000
    );
    let mut legacy = source.clone();
    legacy.settings_config["models"][0]["maxContextWindowTokens"] = json!(65_536);
    legacy.settings_config["models"][0]["maxOutputTokens"] = json!(8192);
    for (context, explicit_output, expected_output) in [
        (64_000, None, Some(8192)),
        (8_192, None, None),
        (64_000, Some(16_384), Some(16_384)),
    ] {
        let mut edited = legacy.clone();
        let row = &mut edited.settings_config["models"][0];
        row["maxContextWindowTokens"] = json!(context);
        if let Some(output) = explicit_output {
            row["maxOutputTokens"] = json!(output);
        }
        let edits = edits::diff_provider(&app, &legacy, &edited, scope).unwrap();
        edited
            .meta
            .as_mut()
            .unwrap()
            .cloudrelay
            .as_mut()
            .unwrap()
            .local_edits = Some(edits);
        let effective =
            save::apply_projection(&app, source.clone(), &edited, scope, Some(base)).unwrap();
        let row = &effective.settings_config["models"][0];
        assert_eq!(row["maxContextWindowTokens"], context);
        assert_eq!(
            row.get("maxOutputTokens").and_then(Value::as_u64),
            expected_output
        );
        crate::copilot_config::validate_provider("fixture", &effective.settings_config).unwrap();
    }
}

#[test]
#[serial]
fn cloudrelay_sync_backfills_codex_and_claude_model_catalogs() {
    let _home = TestHome::new();
    let state = AppState::new(Arc::new(Database::memory().unwrap()));
    let base = "https://relay.example";
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id": "1", "name": "Fixture", "platform": "openai", "maskedKey": "••••",
        "status": "active", "allowMessagesDispatch": true
    }))
    .unwrap();
    let catalog = CloudRelayCatalog {
        account: Some(crate::services::cloudrelay::CloudRelayAccount {
            id: "1".into(),
            email: "test@example.test".into(),
        }),
        keys: vec![key.clone()],
        model_base_url: Some(base.into()),
        generation: 0,
        persistent: true,
    };
    let discovered = compatibility::parse_models(&json!({"data": [
        {"id": "gpt-first", "displayName": "First", "supported_endpoint_types": ["openai-responses", "anthropic-messages"]},
        {"id": "gpt-second", "displayName": "Second", "supported_endpoint_types": ["openai-responses", "anthropic-messages"]},
        {"id": "gpt-chat-only", "supported_endpoint_types": ["openai-chat"]}
    ]}));
    let id = card_id(state.cloudrelay.account_origin(), "1", &key.id);
    let mut codex_before = project(
        &AppType::Codex,
        &id,
        &key,
        base,
        Protocol::Responses,
        &discovered,
    );
    codex_before
        .settings_config
        .as_object_mut()
        .unwrap()
        .remove("modelCatalog");
    state
        .db
        .save_provider(&AppType::Codex, &codex_before)
        .unwrap();
    let mut claude_before = project(
        &AppType::Claude,
        &id,
        &key,
        base,
        Protocol::Messages,
        &discovered,
    );
    claude_before.meta.as_mut().unwrap().stack_models = None;
    state
        .db
        .save_provider(&AppType::Claude, &claude_before)
        .unwrap();

    let models = HashMap::from([(
        id.clone(),
        CachedModels {
            managed: false,
            generation: catalog.generation,
            reference: "fixture-reference".into(),
            group_id: None,
            obtained: Instant::now(),
            models: HashMap::from([("/v1/models".into(), discovered)]),
        },
    )]);
    publish_catalog(&state, &catalog, &models).unwrap();

    let codex = state
        .db
        .get_provider_by_id(&id, &AppType::Codex)
        .unwrap()
        .unwrap();
    let claude = state
        .db
        .get_provider_by_id(&id, &AppType::Claude)
        .unwrap()
        .unwrap();
    assert_eq!(
        codex.settings_config["config"],
        codex_before.settings_config["config"]
    );
    assert_eq!(
        claude.settings_config["env"],
        claude_before.settings_config["env"]
    );
    let expected = json!([
        {"model": "gpt-first", "displayName": "First"},
        {"model": "gpt-second", "displayName": "Second"}
    ]);
    let synced_models = |codex: &Provider, claude: &Provider| {
        (
            codex.settings_config["modelCatalog"]["models"].clone(),
            serde_json::to_value(&claude.meta.as_ref().unwrap().stack_models).unwrap(),
        )
    };
    assert_eq!(synced_models(&codex, &claude), (expected.clone(), expected));

    let mut desktop = state
        .db
        .get_provider_by_id(&id, &AppType::ClaudeDesktop)
        .unwrap()
        .unwrap();
    assert_eq!(
        managed_meta(&desktop).unwrap().protocol,
        Some(Protocol::Responses)
    );
    let routes = &mut desktop.meta.as_mut().unwrap().claude_desktop_model_routes;
    let mut second = routes.remove("claude-relay-2").unwrap();
    second.supports_1m = Some(true);
    routes.insert("claude-haiku-custom".into(), second);

    // Editing only the note enables the existing fallback when discovery fails.
    let mut saved = [
        (AppType::Codex, codex),
        (AppType::Claude, claude),
        (AppType::ClaudeDesktop, desktop),
    ];
    for (app, provider) in &mut saved {
        let mut draft = provider.clone();
        draft.notes = Some("A local note".into());
        let local_edits = edits::diff_provider(
            app,
            provider,
            &draft,
            crate::provider::CloudRelayEditScope::Direct,
        )
        .unwrap();
        provider.notes = draft.notes;
        provider
            .meta
            .as_mut()
            .unwrap()
            .cloudrelay
            .as_mut()
            .unwrap()
            .local_edits = Some(local_edits);
        state.db.save_provider(app, provider).unwrap();
    }
    publish_catalog(&state, &catalog, &HashMap::new()).unwrap();
    for (app, before) in saved {
        let after = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        assert_eq!(after.notes, before.notes, "{app}");
        assert_eq!(after.settings_config, before.settings_config, "{app}");
        assert_eq!(
            after.meta.as_ref().unwrap().stack_models,
            before.meta.as_ref().unwrap().stack_models,
            "{app}"
        );
        assert_eq!(
            after.meta.as_ref().unwrap().claude_desktop_model_routes,
            before.meta.as_ref().unwrap().claude_desktop_model_routes,
            "{app}"
        );
        assert_eq!(
            managed_meta(&after).unwrap().protocol,
            managed_meta(&before).unwrap().protocol
        );
    }
}

#[test]
fn cloudrelay_legacy_desktop_leaf_edit_retains_only_its_original_route() {
    use crate::provider::{
        CloudRelayEditScope, CloudRelayEditSegment, CloudRelayFieldEdit, CloudRelayLocalEdits,
        CloudRelayModelSeed,
    };

    let app = AppType::ClaudeDesktop;
    let base = "https://relay.example";
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id": "1", "name": "Fixture", "platform": "anthropic",
        "maskedKey": "••••", "status": "active"
    }))
    .unwrap();
    let projection = |protocol, ids: &[&str]| {
        let entries: Vec<_> = ids.iter().map(|id| json!({"id": id})).collect();
        let models = compatibility::parse_models(&json!({"data": entries}));
        project(&app, "fixture", &key, base, protocol, &models)
    };
    let path = |keys: &[&str]| {
        keys.iter()
            .map(|key| CloudRelayEditSegment::Key { key: (*key).into() })
            .collect()
    };
    let edited = "claude-sonnet-edited";
    let removed = "claude-sonnet-removed";
    let untouched = "claude-sonnet-untouched";
    let current = "claude-sonnet-current";
    let mut saved = projection(Protocol::Messages, &[edited, untouched]);
    let meta = saved.meta.as_mut().unwrap();
    let old_route = meta.claude_desktop_model_routes.get_mut(edited).unwrap();
    old_route.supports_1m = Some(true);
    let old_route = old_route.clone();
    meta.cloudrelay.as_mut().unwrap().local_edits = Some(CloudRelayLocalEdits {
        fields: vec![
            CloudRelayFieldEdit::Set {
                path: path(&["meta", "claudeDesktopModelRoutes", edited, "supports1m"]),
                value: json!(true),
            },
            CloudRelayFieldEdit::Remove {
                path: path(&["meta", "claudeDesktopModelRoutes", removed]),
            },
        ],
        ..Default::default()
    });

    let source = projection(Protocol::Messages, &[current, removed]);
    let actual = save::apply_projection(
        &app,
        source.clone(),
        &saved,
        CloudRelayEditScope::Direct,
        Some(base),
    )
    .unwrap();
    assert_eq!(
        managed_meta(&actual).unwrap().local_edits,
        managed_meta(&saved).unwrap().local_edits
    );
    let actual_routes = actual.meta.unwrap().claude_desktop_model_routes;
    assert_eq!(actual_routes.len(), 2);
    assert_eq!(actual_routes[edited], old_route);
    assert!(actual_routes.contains_key(current));

    let mut routed_messages = source;
    routed_messages.meta.as_mut().unwrap().claude_desktop_mode = Some(ClaudeDesktopMode::Proxy);
    let mut saved_with_seed = saved.clone();
    saved_with_seed
        .meta
        .as_mut()
        .unwrap()
        .cloudrelay
        .as_mut()
        .unwrap()
        .local_edits
        .as_mut()
        .unwrap()
        .model_seeds
        .push(CloudRelayModelSeed {
            path: path(&["meta", "claudeDesktopModelRoutes", edited]),
            value: json!(old_route),
        });
    for saved in [&saved, &saved_with_seed] {
        for source in [
            routed_messages.clone(),
            projection(Protocol::Responses, &["gpt-current"]),
        ] {
            let actual =
                save::apply_projection(&app, source, saved, CloudRelayEditScope::Route, Some(base))
                    .unwrap();
            assert_eq!(
                managed_meta(&actual).unwrap().local_edits,
                managed_meta(saved).unwrap().local_edits
            );
            let actual_routes = actual.meta.unwrap().claude_desktop_model_routes;
            assert_eq!(actual_routes.len(), 1);
            assert!(!actual_routes.contains_key(edited));
        }
    }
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

#[test]
#[serial]
fn agy_native_retries_interrupted_unpin_without_releasing_live_or_other_app_pins() {
    use crate::services::provider::agy_native::resume_cleanup;
    let home = TestHome::new();
    let vault = Arc::new(Vault::default());
    let origin = "https://relay.example";
    let restart = || {
        Arc::new(CloudRelayService::for_test(
            origin,
            home.path().join("device.json"),
            vault.clone(),
        ))
    };
    let mut state = AppState::new(Arc::new(Database::memory().unwrap()));
    state.cloudrelay = restart();
    let id = card_id(origin, "1", "1");
    let direct = placement_slot(&AppType::Agy, &id, PlacementKind::Direct);
    let other = placement_slot(&AppType::Gemini, &id, PlacementKind::Direct);
    let pin = |slot: &str| format!("{slot}:{}", uuid::Uuid::new_v4());
    let old_pin = pin(&direct);
    let shared_pin = pin(&direct);
    let other_pin = pin(&other);
    let route_pin = pin(&placement_slot(&AppType::Agy, &id, PlacementKind::Route));
    for (pin, reference) in [
        (&old_pin, "old"),
        (&shared_pin, "shared"),
        (&other_pin, "shared"),
        (&route_pin, "route"),
    ] {
        vault.store(reference, "fixture").unwrap();
        state
            .cloudrelay
            .state()
            .device
            .references
            .insert(reference.into(), Some(origin.into()));
        state
            .cloudrelay
            .pin_reference(pin, Some(reference))
            .unwrap();
    }
    let placement = |app: AppType, pin_id: &str| Placement {
        app_id: app.as_str().into(),
        kind: PlacementKind::Direct,
        projection: Provider::with_id(id.clone(), "Fixture".into(), json!({}), None),
        model_base_url: origin.into(),
        pin_id: pin_id.into(),
    };
    edit_placements(|rows| {
        rows.insert(direct.clone(), placement(AppType::Agy, &old_pin));
        rows.insert(other.clone(), placement(AppType::Gemini, &other_pin));
    })
    .unwrap();
    // 未明确切回，保留正在使用的直连配置和引用。
    crate::settings::set_current_provider(&AppType::Agy, Some(&id)).unwrap();
    resume_cleanup(&state);
    assert!(placements().unwrap().contains_key(&direct));
    assert!(state.cloudrelay.placement_reference(&old_pin).is_some());
    assert!(state.cloudrelay.placement_reference(&shared_pin).is_some());

    // 移除 placement 成功，但保存解除引用的操作失败。
    crate::settings::select_agy_native().unwrap();
    state.cloudrelay.state().device_writable = false;
    resume_cleanup(&state);
    assert!(!placements().unwrap().contains_key(&direct));
    state.cloudrelay = restart();
    assert!(state.cloudrelay.placement_reference(&old_pin).is_some());
    resume_cleanup(&state);
    state.cloudrelay = restart();
    assert!(state.cloudrelay.placement_reference(&old_pin).is_none());
    assert!(state.cloudrelay.placement_reference(&shared_pin).is_none());
    assert!(vault.load("old").unwrap().is_none());
    assert!(placements().unwrap().contains_key(&other));
    assert!(state.cloudrelay.placement_reference(&other_pin).is_some());
    assert!(state.cloudrelay.placement_reference(&route_pin).is_some());
    assert!(vault.load("shared").unwrap().is_some());
}

#[tokio::test]
#[serial]
async fn cloudrelay_activation_switches_native_clients_without_persisting_keys() {
    // The Tauri commands call the synchronous provider service on blocking threads.
    // This fixture shares one runtime with its mock server, so release its cooperative budget.
    tokio::task::unconstrained(check_cloudrelay_activation_and_edits()).await;
}

async fn check_cloudrelay_activation_and_edits() {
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
    let alternate_models = Arc::new(Mutex::new(None::<Value>));
    let models_for_v1 = {
        let alternate_models = Arc::clone(&alternate_models);
        move |headers: HeaderMap| {
            let alternate = alternate_models.lock_recover().clone();
            async move {
                let is_second_key = headers
                    .get("authorization")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.strip_prefix("Bearer "))
                    == Some(OPENAI_B);
                if let Some(alternate) = alternate.filter(|_| is_second_key) {
                    return Ok(Json(alternate));
                }
                models(headers).await
            }
        }
    };
    let router = Router::new()
        .route("/api/v1/settings/public", get(|| async { ok(json!({"api_base_url": ""})) }))
        .route("/api/v1/auth/login", post(|| async { ok(json!({"access_token":"fixture-access", "refresh_token":"fixture-refresh", "expires_in":3600,"user":{"id":1,"email":"test@example.test"}})) }))
        .route("/api/v1/auth/me", get(|| async { ok(json!({"id":1,"email":"test@example.test"})) }))
        .route("/api/v1/auth/logout", post(|| async { ok(json!({})) }))
        .route("/api/v1/keys", get(|| async { keys() }))
        .route("/v1/models", get(models_for_v1))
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

    let status = crate::commands::public_status(&state);
    let account = status.account.as_ref().unwrap();
    assert_eq!(account.id, "1");
    assert_eq!(status.keys.len(), SECRETS.len());
    let encoded = serde_json::to_value(&status).unwrap();
    for (key, encoded_key) in status.keys.iter().zip(encoded["keys"].as_array().unwrap()) {
        let expected = card_id(&origin, &account.id, &key.id);
        assert_eq!(key.provider_id.as_deref(), Some(expected.as_str()));
        assert_eq!(encoded_key["providerId"].as_str(), Some(expected.as_str()));
        assert_eq!(encoded_key["usedByApps"], json!([]));
    }
    let key = &status.keys[0];
    let id = key.provider_id.as_ref().unwrap();
    assert!(ProviderService::list(&state, AppType::Codex)
        .unwrap()
        .contains_key(id));
    assert_ne!(id, &card_id(&origin, "2", &key.id));
    assert_ne!(id, &card_id("https://other.invalid", "1", &key.id));
    assert!(state
        .cloudrelay
        .status()
        .keys
        .iter()
        .all(|key| key.provider_id.is_none() && key.used_by_apps.is_none()));

    let claude_app_id = AppType::Claude.as_str();
    assert!(key.clients.iter().any(|client| {
        client.app_id == claude_app_id && client.reason == Some(Reason::RequiresRouting)
    }));
    let routing = AppType::ALL.map(|app| app == AppType::Claude);
    let routed = key_compatibility(&state, &state.cloudrelay.catalog(), key, routing);
    assert!(routed
        .iter()
        .any(|client| client.app_id == claude_app_id && client.compatible));

    check_local_parameter_edits(&state, &origin).await;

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
        if app.spec().manual_setup {
            assert!(ProviderService::switch(&state, app.clone(), &id).is_err());
            assert_eq!(ProviderService::current(&state, app).unwrap(), "");
            assert_eq!(files_containing(home.path(), secret), before);
            continue;
        }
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

    // A site group change updates a compatible installed placement while
    // keeping its original credential pin and the current-provider pointer.
    let claude = AppType::Claude;
    let claude_id = card_id(&origin, "1", "3");
    let slot = placement_slot(&claude, &claude_id, PlacementKind::Direct);
    let old_pin = placements().unwrap()[&slot].pin_id.clone();
    let mut changed = state.cloudrelay.catalog();
    let key = changed.keys.iter_mut().find(|key| key.id == "3").unwrap();
    key.group_id = Some("42".into());
    key.group_name = Some("New Claude Group".into());
    let state_for_refresh = state.clone();
    tokio::task::spawn_blocking(move || refresh_group_placements(&state_for_refresh, &changed))
        .await
        .unwrap()
        .unwrap();
    let refreshed = &placements().unwrap()[&slot];
    assert_eq!(refreshed.pin_id, old_pin);
    assert_eq!(
        managed_meta(&refreshed.projection)
            .unwrap()
            .group_id
            .as_deref(),
        Some("42")
    );

    use crate::services::provider::agy_native::{restore, RestoreOutcome};
    let agy_id = card_id(&origin, "1", "4");
    let slot = placement_slot(&AppType::Agy, &agy_id, PlacementKind::Direct);
    let pin = placements().unwrap()[&slot].pin_id.clone();
    let reference = state.cloudrelay.placement_reference(&pin).unwrap();
    let before = std::fs::read(crate::agy_config::gateway_config_path()).unwrap();
    state.cloudrelay.unpin_key(&pin).unwrap();
    let task_state = state.clone();
    let unverified = tokio::task::spawn_blocking(move || restore(&task_state, None))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(&unverified, RestoreOutcome::Confirm { .. }));
    assert!(!serde_json::to_string(&unverified).unwrap().contains(AGY));
    assert!(std::fs::read(crate::agy_config::gateway_config_path()).unwrap() == before);
    assert!(placements().unwrap().contains_key(&slot));
    state
        .cloudrelay
        .pin_reference(&pin, Some(&reference))
        .unwrap();
    let task_state = state.clone();
    let outcome = tokio::task::spawn_blocking(move || restore(&task_state, None))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome, RestoreOutcome::Applied);
    assert!(state.cloudrelay.placement_reference(&pin).is_none());
    assert!(!placements().unwrap().contains_key(&slot));
    assert!(state.db.provider_exists(&agy_id, &AppType::Agy).unwrap());
    assert!(!crate::agy_config::live_gateway_enabled());
    ProviderService::switch(&state, AppType::Agy, &agy_id).unwrap();
    assert_ne!(placements().unwrap()[&slot].pin_id, pin);
    assert!(crate::agy_config::live_gateway_enabled());
    assert!(!ProviderService::read_live_settings(AppType::Agy)
        .unwrap()
        .to_string()
        .contains(AGY));

    // 模拟在共享文件发布后、释放托管引用前中断。恢复只清理 agy，不影响 Gemini。
    let interrupted_state = state.clone();
    tokio::task::spawn_blocking(move || {
        use crate::mode::operation::{self, failpoint};
        use crate::services::provider::agy_native::resume_cleanup;
        failpoint::crash_at(Some("published:0"));
        let result = restore(&interrupted_state, None);
        failpoint::crash_at(None);
        assert!(result.is_err());
        operation::recover_on_startup(&interrupted_state.db);
        assert!(has_direct_placement(&AppType::Agy).unwrap());
        resume_cleanup(&interrupted_state);
        assert!(!has_direct_placement(&AppType::Agy).unwrap());
        assert!(has_direct_placement(&AppType::Gemini).unwrap());
    })
    .await
    .unwrap();
    ProviderService::switch(&state, AppType::Agy, &agy_id).unwrap();

    check_direct_parameter_edit_recovery(&state, &origin).await;
    check_additive_parameter_edits(&state, &origin).await;

    check_protocol_default_changes(&state, &origin).await;
    check_manual_route_entry_recovers_missing_pin(&state, &origin).await;
    check_table_sync_and_reapply(&state, &origin, &alternate_models).await;

    let id = card_id(&origin, "1", "1");
    let pi = AppType::Pi;
    let before = state.db.get_provider_by_id(&id, &pi).unwrap().unwrap();
    let mut edited = before.clone();
    edited.settings_config["models"][0]["id"] = json!("persisted-local-model");
    edited.settings_config["models"][0]["contextWindow"] = json!(200000);
    save_additive_edit(&state, &pi, &before, edited, None);
    state.cloudrelay.logout().await.unwrap();
    reconcile(&state).await.unwrap();
    let detached = state
        .db
        .get_provider_by_id(&agy_id, &AppType::Agy)
        .unwrap()
        .unwrap();
    assert!(managed_meta(&detached).unwrap().detached);
    let task_state = state.clone();
    let result = tokio::task::spawn_blocking(move || restore(&task_state, None))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result, RestoreOutcome::Applied);
    assert!(!placements().unwrap().contains_key(&slot));
    assert!(!state.db.provider_exists(&agy_id, &AppType::Agy).unwrap());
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
    let provider = state.db.get_provider_by_id(&id, &pi).unwrap().unwrap();
    assert!(managed_meta(&provider).unwrap().detached);
    let live = live_provider(&state, &pi, &provider).unwrap().unwrap();
    assert_eq!(live.settings_config["apiKey"], OPENAI);
    assert_eq!(
        live.settings_config["models"][0]["id"],
        "persisted-local-model"
    );
    assert_eq!(
        provider.settings_config["models"][0]["contextWindow"],
        200000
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

async fn check_table_sync_and_reapply(
    state: &AppState,
    origin: &str,
    alternate_models: &Mutex<Option<Value>>,
) {
    let id = card_id(origin, "1", "2");
    let first_id = card_id(origin, "1", "1");
    let app = AppType::Pi;
    ProviderService::switch(state, app.clone(), &id).unwrap();
    let native_path = crate::pi_config::get_pi_models_path().unwrap();
    let native_before = std::fs::read(&native_path).unwrap();
    let placements_before = std::fs::read(placements_path()).unwrap();
    let first_key_before = state
        .db
        .get_provider_by_id(&first_id, &app)
        .unwrap()
        .unwrap();
    let cache = &state.cloudrelay.model_cache.entries;
    *alternate_models.lock_recover() = Some(json!({"data": [
        {"id":"gpt-5.4", "supported_endpoint_types":["openai-chat", "openai-responses"]},
        {"id":"gpt-fixture", "supported_endpoint_types":["openai-chat", "openai-responses"]}
    ]}));
    // Expire the second key's cached model list so normal sync fetches the new catalog.
    cache.lock_recover().remove(&id);

    state.cloudrelay.sync_keys().await.unwrap();
    reconcile(state).await.unwrap();
    let synced = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    let synced_models = &synced.settings_config["models"];
    assert_eq!(synced_models[0]["id"], "gpt-5.4");
    assert_eq!(synced_models[0]["contextWindow"], 500_000);
    assert_eq!(synced_models[0]["maxTokens"], 128_000);
    assert_eq!(synced_models[1]["id"], "gpt-fixture");
    assert_eq!(synced_models[1]["contextWindow"], 65_536);
    assert_eq!(std::fs::read(&native_path).unwrap(), native_before);
    assert_eq!(std::fs::read(placements_path()).unwrap(), placements_before);

    ProviderService::switch(state, app.clone(), &id).unwrap();
    let native = additive_native_provider(&app, &id, &synced);
    assert_eq!(native["models"][0]["id"], "gpt-5.4");
    assert_eq!(native["models"][0]["contextWindow"], 500_000);
    assert_eq!(native["models"][0]["maxTokens"], 128_000);

    let mut edited = synced.clone();
    edited.settings_config["models"][0]["contextWindow"] = json!(300_000);
    save_additive_edit(state, &app, &synced, edited, None);
    reconcile(state).await.unwrap();
    let after_edit = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert_eq!(
        after_edit.settings_config["models"][0]["contextWindow"],
        300_000
    );
    assert_eq!(
        after_edit.settings_config["models"][0]["maxTokens"],
        128_000
    );
    let native_after_edit = additive_native_provider(&app, &id, &after_edit);
    assert_eq!(native_after_edit["models"][0]["contextWindow"], 300_000);
    assert_eq!(native_after_edit["models"][0]["maxTokens"], 128_000);
    let codex = state
        .db
        .get_provider_by_id(&id, &AppType::Codex)
        .unwrap()
        .unwrap();
    assert_eq!(
        codex.settings_config["modelCatalog"]["models"][0]["contextWindow"],
        500_000
    );
    let first_key_after = state
        .db
        .get_provider_by_id(&first_id, &app)
        .unwrap()
        .unwrap();
    assert_eq!(
        first_key_after.settings_config,
        first_key_before.settings_config
    );

    // A site-managed catalog must bypass the five minute discovery cache on
    // explicit sync, refresh this installed provider, and replay local edits.
    *alternate_models.lock_recover() = Some(json!({"crs_version":1,"revision":9,"data":[
        {"id":"gpt-5.4","crs_parameters":{"contextWindow":600000,"maxOutputTokens":64000}},
        {"id":"gpt-fixture","crs_parameters":{"contextWindow":125000,"maxOutputTokens":21000}},
        {"id":"future-v3","crs_parameters":{"contextWindow":200000,"maxOutputTokens":16000}}
    ]}));
    state.cloudrelay.sync_keys().await.unwrap();
    reconcile(state).await.unwrap();
    let remote = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    let live = additive_native_provider(&app, &id, &remote);
    assert_eq!(live["models"][0]["contextWindow"], 300_000);
    assert_eq!(live["models"][0]["maxTokens"], 64_000);
    assert_eq!(live["models"][1]["contextWindow"], 125_000);
    assert_eq!(live["models"][2]["id"], "future-v3");
    let unrelated = state
        .db
        .get_provider_by_id(&first_id, &app)
        .unwrap()
        .unwrap();
    assert_eq!(unrelated.settings_config, first_key_before.settings_config);
    // A malformed response keeps the previous settings but disables fresh activation.
    // A valid empty catalog must not revive a model from the user's edits.
    for (body, reason) in [
        (
            json!({"crs_version":1,"data":"broken"}),
            "modelCatalogUnavailable",
        ),
        (
            json!({"crs_version":1,"revision":10,"data":[]}),
            "noCompatibleModel",
        ),
    ] {
        *alternate_models.lock_recover() = Some(body);
        state.cloudrelay.sync_keys().await.unwrap();
        reconcile(state).await.unwrap();
        let held = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        assert_eq!(
            managed_meta(&held)
                .unwrap()
                .activation_disabled_reason
                .as_deref(),
            Some(reason)
        );
        assert_eq!(held.settings_config, remote.settings_config);
        assert!(managed_meta(&held).unwrap().local_edits.is_some());
    }
    *alternate_models.lock_recover() = Some(json!({"crs_version":1,"revision":11,"data":[
        {"id":"gpt-5.4","supported_endpoint_types":["openai-chat","openai-responses"]},
        {"id":"gpt-fixture","supported_endpoint_types":["openai-chat","openai-responses"]}
    ]}));
    state.cloudrelay.sync_keys().await.unwrap();
    reconcile(state).await.unwrap();
    let restored = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert_eq!(restored.settings_config, after_edit.settings_config);
    save_additive_edit(state, &app, &restored, synced, None);
    ProviderService::remove_from_live_config(state, app, &id).unwrap();
    check_copilot_saved_output_survives_window_reset(state, &id);
    check_codebuddy_saved_limit_survives_site_default_change(state, &id, alternate_models).await;
}

fn check_copilot_saved_output_survives_window_reset(state: &AppState, id: &str) {
    let app = AppType::Copilot;
    let load = || state.db.get_provider_by_id(id, &app).unwrap().unwrap();
    let imported = load();
    assert_eq!(
        imported.settings_config["models"][0]["maxOutputTokens"],
        128_000
    );
    let mut draft = imported.clone();
    draft.settings_config["models"][0]["maxContextWindowTokens"] = json!(64_000);
    draft.settings_config["models"][0]["maxOutputTokens"] = json!(8192);
    save_additive_edit(state, &app, &imported, draft, None);

    let narrow = load();
    assert_eq!(narrow.settings_config["models"][0]["maxOutputTokens"], 8192);
    let mut draft = narrow.clone();
    draft.settings_config["models"][0]["maxContextWindowTokens"] = json!(500_000);
    save_additive_edit(state, &app, &narrow, draft, None);
    let reset = load();
    assert_eq!(
        reset.settings_config["models"][0]["maxContextWindowTokens"],
        500_000
    );
    assert_eq!(reset.settings_config["models"][0]["maxOutputTokens"], 8192);

    save_additive_edit(state, &app, &reset, imported, None);
}

async fn check_codebuddy_saved_limit_survives_site_default_change(
    state: &AppState,
    id: &str,
    alternate_models: &Mutex<Option<Value>>,
) {
    let app = AppType::Codebuddy;
    let row = || state.db.get_provider_by_id(id, &app).unwrap().unwrap();
    let imported = row();
    assert_eq!(imported.settings_config["maxOutputTokens"], 128_000);

    let unlisted = "gpt-5.4-mini";
    let mut draft = imported.clone();
    draft.settings_config["maxOutputTokens"] = json!(32_000);
    save_additive_edit(state, &app, &imported, draft, Some(unlisted));

    let renamed = row();
    assert_eq!(renamed.settings_config["maxOutputTokens"], 32_000);
    let mut draft = renamed.clone();
    // This is a new edit for the custom ID, even though it equals the old site's default.
    draft.settings_config["maxOutputTokens"] = json!(128_000);
    save_additive_edit(state, &app, &renamed, draft, None);

    *alternate_models.lock_recover() = None;
    state
        .cloudrelay
        .model_cache
        .entries
        .lock_recover()
        .remove(id);
    reconcile(state).await.unwrap();
    let saved = row();
    assert_eq!(
        managed_meta(&saved).unwrap().native_model.as_deref(),
        Some(unlisted)
    );
    assert_eq!(saved.settings_config["maxOutputTokens"], 128_000);
    assert!(saved.settings_config.get("maxInputTokens").is_none());

    ProviderService::switch(state, app.clone(), id).unwrap();
    let native = additive_native_provider(&app, id, &saved);
    assert_eq!(native["maxOutputTokens"], 128_000);
    assert!(native.get("maxInputTokens").is_none());
    ProviderService::remove_from_live_config(state, app.clone(), id).unwrap();

    let mut draft = saved.clone();
    draft
        .settings_config
        .as_object_mut()
        .unwrap()
        .remove("maxOutputTokens");
    save_additive_edit(state, &app, &saved, draft, Some("gpt-fixture"));
}

async fn check_direct_parameter_edit_recovery(state: &AppState, origin: &str) {
    use crate::mode::{controller, operation::failpoint, state as live_state};
    use crate::services::provider::EditorSave;

    let app = AppType::Codex;
    let id = card_id(origin, "1", "1");
    let slot = placement_slot(&app, &id, PlacementKind::Direct);
    let previous_placement = placements().unwrap()[&slot].clone();
    let config_path = crate::codex_config::get_codex_config_path();
    let save = |model: &str, window: Option<i64>| {
        let before = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        let base = ProviderService::editor_view_with_meta(
            state,
            app.clone(),
            &before.settings_config,
            before.category.as_deref(),
            Some(&id),
            before.meta.as_ref(),
        )
        .unwrap()
        .settings;
        let mut document: toml_edit::DocumentMut =
            base["config"].as_str().unwrap().parse().unwrap();
        document["model"] = toml_edit::value(model);
        if let Some(window) = window {
            document["model_context_window"] = toml_edit::value(window);
            document["model_verbosity"] = toml_edit::value("high");
        } else {
            document.remove("model_context_window");
            document.remove("model_verbosity");
        }
        let mut edited = before.clone();
        edited.settings_config = base.clone();
        edited.settings_config["config"] = json!(document.to_string());
        let editor: EditorSave = serde_json::from_value(json!({
            "base": base, "cloudrelayBase": before, "cloudrelayScope": "direct"
        }))
        .unwrap();
        ProviderService::update_from_editor(state, app.clone(), None, edited, Some(editor))
    };

    let store = DeviceStore::for_device();
    for point in [
        "published:0",
        "cloudrelay:before-db",
        "cloudrelay:before-placements",
    ] {
        failpoint::crash_at(Some(point));
        let result = save("custom-codex-model", Some(196_000));
        failpoint::crash_at(None);
        let error = result.unwrap_err();
        assert!(
            error.to_string().contains("injected crash"),
            "{point}: {error}"
        );
        let pending = live_state::pending(&store, app.as_str()).unwrap().unwrap();
        assert!(pending.published && pending.target.cloudrelay_edit.is_some());
        let saved = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        assert_eq!(
            saved.settings_config["config"]
                .as_str()
                .unwrap()
                .contains("custom-codex-model"),
            point == "cloudrelay:before-placements",
        );
        let old = &placements().unwrap()[&slot];
        assert_eq!(old.pin_id, previous_placement.pin_id);
        assert!(same_transport(
            &old.projection,
            &previous_placement.projection
        ));

        if point == "cloudrelay:before-placements" {
            reconcile(state).await.unwrap();
        } else {
            let _guard = controller::lock_settled(state, &app).await.unwrap();
        }
        let text = std::fs::read_to_string(&config_path).unwrap();
        let document: toml::Value = text.parse().unwrap();
        assert_eq!(document["model"].as_str(), Some("custom-codex-model"));
        assert_eq!(document["model_context_window"].as_integer(), Some(196_000));
        assert_eq!(document["model_verbosity"].as_str(), Some("high"));
        let actual = &placements().unwrap()[&slot];
        assert_eq!(actual.pin_id, previous_placement.pin_id);
        assert_eq!(resolve_pinned(&state.cloudrelay, actual).unwrap(), OPENAI);
        assert!(actual.projection.settings_config["config"]
            .as_str()
            .unwrap()
            .contains("custom-codex-model"));
        assert!(live_state::pending(&store, app.as_str()).unwrap().is_none());

        save("gpt-fixture", None).unwrap();
        let document: toml::Value = std::fs::read_to_string(&config_path)
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(document["model"].as_str(), Some("gpt-fixture"));
        assert!(document.get("model_context_window").is_none());
        assert!(document.get("model_verbosity").is_none());
    }
}

async fn check_local_parameter_edits(state: &AppState, origin: &str) {
    use crate::services::provider::EditorSave;

    let app = AppType::Pi;
    let id = card_id(origin, "1", "1");
    for (app, patch) in [
        (
            AppType::Kimi,
            json!({"provider":{"custom_headers":{"Authorization":"Bearer forged"}}}),
        ),
        (
            AppType::Kimi,
            json!({"provider":{"oauth":{"storage":"file","key":"oauth/forged"}}}),
        ),
        (
            AppType::Kimi,
            json!({"provider":{"api_key_env":"FORGED_API_KEY"}}),
        ),
        (
            AppType::Kimi,
            json!({"provider":{"env":{"OPENAI_API_KEY":"forged"}}}),
        ),
        (AppType::Hermes, json!({"key_env":"FORGED_API_KEY"})),
        (
            AppType::Copilot,
            json!({"provider":{"bearerToken":"forged"}}),
        ),
        (
            AppType::Omp,
            json!({"models":[{"id":"gpt-fixture","baseUrl":"https://other.example/v1"}]}),
        ),
        (AppType::Omp, json!({"auth":"none"})),
        (AppType::Omp, json!({"authHeader":false})),
        (
            AppType::WorkBuddy,
            json!({"models":[{"id":"gpt-fixture","url":"https://other.example/v1"}]}),
        ),
        (
            AppType::Agy,
            json!({"gateway":{"customHeaders":{"X-Goog-Api-Key":"forged"}}}),
        ),
    ] {
        let provider_id = if app == AppType::Agy {
            card_id(origin, "1", "4")
        } else {
            id.clone()
        };
        let before = state
            .db
            .get_provider_by_id(&provider_id, &app)
            .unwrap()
            .unwrap();
        let mut rejected = before.clone();
        for (key, value) in patch.as_object().unwrap() {
            if let (Some(existing), Some(fields)) = (
                rejected.settings_config[key].as_object_mut(),
                value.as_object(),
            ) {
                existing.extend(fields.clone());
            } else {
                rejected.settings_config[key] = value.clone();
            }
        }
        let context: EditorSave = serde_json::from_value(json!({
            "base":before.settings_config, "cloudrelayBase":before, "cloudrelayScope":"direct"
        }))
        .unwrap();
        assert!(
            ProviderService::update_from_editor(state, app.clone(), None, rejected, Some(context))
                .is_err(),
            "{} accepted a native credential override",
            app.as_str()
        );
    }
    for field in ["experimental_bearer_token", "env_http_headers"] {
        let app = AppType::Codex;
        let before = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        let mut rejected = before.clone();
        let mut document: toml_edit::DocumentMut = rejected.settings_config["config"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        if field == "env_http_headers" {
            document["model_providers"]["custom"][field]["Authorization"] =
                toml_edit::value("FORGED_AUTH_HEADER");
        } else {
            document["model_providers"]["custom"][field] = toml_edit::value("forged");
        }
        rejected.settings_config["config"] = json!(document.to_string());
        let context: EditorSave = serde_json::from_value(json!({
            "base":before.settings_config, "cloudrelayBase":before, "cloudrelayScope":"direct"
        }))
        .unwrap();
        assert!(
            ProviderService::update_from_editor(state, app, None, rejected, Some(context)).is_err()
        );
    }
    let claude_before = state
        .db
        .get_provider_by_id(&card_id(origin, "1", "3"), &AppType::Claude)
        .unwrap()
        .unwrap();
    let mut claude_draft = claude_before.clone();
    claude_draft
        .meta
        .as_mut()
        .unwrap()
        .local_proxy_request_overrides =
        Some(serde_json::from_value(json!({"headers":{"Cookie":""}})).unwrap());
    let context: EditorSave = serde_json::from_value(json!({
        "base":claude_before.settings_config, "cloudrelayBase":claude_before, "cloudrelayScope":"route"
    })).unwrap();
    assert!(ProviderService::update_from_editor(
        state,
        AppType::Claude,
        None,
        claude_draft,
        Some(context)
    )
    .is_err());
    let before = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert_eq!(
        editor_models(state, &app, &id).await.unwrap()[0].id,
        "gpt-fixture"
    );
    assert!(editor_models(state, &app, "cr-unknown").await.is_err());
    for (field, value) in [
        ("apiKey", "forged-key"),
        ("baseUrl", "https://unexpected.example/v1"),
    ] {
        let mut rejected = before.clone();
        rejected.settings_config[field] = json!(value);
        let context: EditorSave = serde_json::from_value(json!({"base":before.settings_config,"cloudrelayBase":before,"cloudrelayScope":"direct"})).unwrap();
        assert!(ProviderService::update_from_editor(
            state,
            app.clone(),
            None,
            rejected,
            Some(context)
        )
        .is_err());
    }
    let mut forged_base = before.clone();
    forged_base.settings_config["baseUrl"] = json!("https://untrusted.example/v1");
    let mut forged_draft = forged_base.clone();
    forged_draft.notes = Some("retained local note".into());
    let context: EditorSave = serde_json::from_value(json!({
        "base":forged_base.settings_config, "cloudrelayBase":forged_base, "cloudrelayScope":"direct"
    }))
    .unwrap();
    ProviderService::update_from_editor(state, app.clone(), None, forged_draft, Some(context))
        .unwrap();
    let saved = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert_eq!(
        saved.settings_config["baseUrl"],
        before.settings_config["baseUrl"]
    );
    assert_eq!(saved.notes.as_deref(), Some("retained local note"));
    state.db.save_provider(&app, &before).unwrap();

    let open_code = state
        .db
        .get_provider_by_id(&id, &AppType::OpenCode)
        .unwrap()
        .unwrap();
    let mut forged_base = open_code.clone();
    forged_base.settings_config["options"] = json!({"headers":{"X-Team":"fixture"}});
    let mut forged_draft = forged_base.clone();
    forged_draft
        .settings_config
        .as_object_mut()
        .unwrap()
        .remove("options");
    let context: EditorSave = serde_json::from_value(json!({
        "base":forged_base.settings_config, "cloudrelayBase":forged_base, "cloudrelayScope":"direct", "onConflict":"keepMine"
    })).unwrap();
    assert!(ProviderService::update_from_editor(
        state,
        AppType::OpenCode,
        None,
        forged_draft,
        Some(context)
    )
    .is_err());
    let normal = state
        .db
        .get_provider_by_id(&id, &AppType::OpenCode)
        .unwrap()
        .unwrap();
    assert_eq!(normal.settings_config, open_code.settings_config);
    let mut edited = before.clone();
    edited.name = "My local model".into();
    edited.settings_config["models"][0]["id"] = json!("custom-user-model");
    edited.settings_config["models"][0]["contextWindow"] = json!(200000);
    edited.settings_config["models"][0]["reasoning"] = json!(true);
    edited.settings_config["models"][0]["input"] = json!(["text", "image"]);
    let context: EditorSave = serde_json::from_value(json!({
        "base": before.settings_config,
        "cloudrelayBase": before,
        "cloudrelayScope": "direct"
    }))
    .unwrap();
    ProviderService::update_from_editor(state, app.clone(), None, edited, Some(context)).unwrap();
    reconcile(state).await.unwrap();
    let actual = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert_eq!(actual.name, "My local model");
    assert_eq!(
        actual.settings_config["models"][0]["id"],
        "custom-user-model"
    );
    assert_eq!(actual.settings_config["models"][0]["contextWindow"], 200000);
    assert_eq!(actual.settings_config["models"][0]["reasoning"], true);
    assert_eq!(
        actual.settings_config["models"][0]["input"],
        json!(["text", "image"])
    );
    let cache = &state.cloudrelay.model_cache.entries;
    let original_catalog = cache.lock_recover()[&id].clone();
    let mut expanded_catalog = original_catalog.clone();
    expanded_catalog.models.insert(
        "/v1/models".into(),
        compatibility::parse_models(&json!({"data":[
            {"id":"gpt-fixture","supported_endpoint_types":["openai-chat","openai-responses"]},
            {"id":"gpt-updated-site-model","supported_endpoint_types":["openai-chat","openai-responses"]}
        ]})),
    );
    cache.lock_recover().insert(id.clone(), expanded_catalog);
    reconcile(state).await.unwrap();
    let refreshed = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    let refreshed_models = refreshed.settings_config["models"].as_array().unwrap();
    assert_eq!(refreshed_models.len(), 2);
    assert!(refreshed_models.contains(&actual.settings_config["models"][0]));
    assert!(refreshed_models
        .iter()
        .any(|model| model["id"] == "gpt-updated-site-model"));
    let mut empty_catalog = original_catalog.clone();
    for models in empty_catalog.models.values_mut() {
        models.clear();
    }
    cache.lock_recover().insert(id.clone(), empty_catalog);
    reconcile(state).await.unwrap();
    let fallback = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    assert!(fallback.settings_config["models"]
        .as_array()
        .unwrap()
        .contains(&actual.settings_config["models"][0]));
    cache.lock_recover().insert(id.clone(), original_catalog);
    reconcile(state).await.unwrap();
    let open_code = state
        .db
        .get_provider_by_id(&id, &AppType::OpenCode)
        .unwrap()
        .unwrap();
    assert!(open_code.settings_config["models"]
        .get("gpt-fixture")
        .is_some());
    let mut edited_open_code = open_code.clone();
    edited_open_code.settings_config["npm"] = json!("@ai-sdk/openai-compatible");
    let context: EditorSave = serde_json::from_value(json!({
        "base":open_code.settings_config, "cloudrelayBase":open_code, "cloudrelayScope":"direct"
    }))
    .unwrap();
    ProviderService::update_from_editor(
        state,
        AppType::OpenCode,
        None,
        edited_open_code,
        Some(context),
    )
    .unwrap();
    reconcile(state).await.unwrap();
    let actual = state
        .db
        .get_provider_by_id(&id, &AppType::OpenCode)
        .unwrap()
        .unwrap();
    assert_eq!(actual.settings_config["npm"], "@ai-sdk/openai-compatible");
    assert_eq!(applied_format(&actual), Some("openai_chat"));
    state
        .db
        .save_provider(&AppType::OpenCode, &open_code)
        .unwrap();

    // Restore the original fixture before the existing all-client checks.
    state.db.save_provider(&app, &before).unwrap();
    reconcile(state).await.unwrap();

    let app = AppType::GrokBuild;
    let before = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    let mut edited = before.clone();
    let mut document: toml_edit::DocumentMut = before.settings_config["config"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let old = document["models"]["default"].as_str().unwrap().to_owned();
    let mut model = document["model"]
        .as_table_like_mut()
        .unwrap()
        .remove(&old)
        .unwrap();
    model["model"] = toml_edit::value("custom-grok-model");
    model["context_window"] = toml_edit::value(200000);
    document["model"]["custom-grok-profile"] = model;
    document["models"]["default"] = toml_edit::value("custom-grok-profile");
    edited.settings_config["config"] = json!(document.to_string());
    let context: EditorSave = serde_json::from_value(json!({
        "base":before.settings_config, "cloudrelayBase":before, "cloudrelayScope":"direct"
    }))
    .unwrap();
    ProviderService::update_from_editor(state, app.clone(), None, edited, Some(context)).unwrap();
    reconcile(state).await.unwrap();
    let actual = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
    let document: toml::Value = actual.settings_config["config"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        document["model"]["custom-grok-profile"]["model"].as_str(),
        Some("custom-grok-model")
    );
    assert_eq!(
        document["model"]["custom-grok-profile"]["base_url"].as_str(),
        Some(format!("{origin}/v1").as_str())
    );
    assert_eq!(
        managed_meta(&actual).unwrap().native_model.as_deref(),
        Some("custom-grok-profile")
    );
    assert!(
        !serde_json::to_string(&managed_meta(&actual).unwrap().local_edits)
            .unwrap()
            .contains(origin)
    );
    state.db.save_provider(&app, &before).unwrap();
    reconcile(state).await.unwrap();

    for app in AppType::ALL.into_iter().filter(|app| app.spec().additive) {
        let before = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        let mut edited = before.clone();
        let marker = format!("inactive-local-{}", app.as_str());
        additive_model_settings(&app, &mut edited, &marker);
        save_additive_edit(state, &app, &before, edited, None);
        reconcile(state).await.unwrap();
        let actual = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        assert!(
            actual.settings_config.to_string().contains(&marker),
            "{} inactive sync dropped local parameters",
            app.as_str()
        );
        assert!(!placements().unwrap().contains_key(&placement_slot(
            &app,
            &id,
            PlacementKind::Direct
        )));
        save_additive_edit(state, &app, &actual, before, None);
        reconcile(state).await.unwrap();
        let reset = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        assert!(
            !reset.settings_config.to_string().contains(&marker),
            "{} inactive reset kept local parameters",
            app.as_str()
        );
    }
}

fn additive_model_settings(app: &AppType, provider: &mut Provider, marker: &str) {
    let settings = &mut provider.settings_config;
    match app {
        AppType::Kimi => {
            let models = settings["models"].as_object_mut().unwrap();
            let model = models.values_mut().next().unwrap();
            model["model"] = json!(format!("{marker}-model"));
            model["display_name"] = json!(marker);
            model["max_context_size"] = json!(200000);
            model["capabilities"] = json!(["thinking", "image_in"]);
        }
        AppType::OpenCode | AppType::Mcode | AppType::Dsh | AppType::ZCode => {
            let models = settings["models"].as_object_mut().unwrap();
            let model = models.values_mut().next().unwrap();
            model["name"] = json!(marker);
            model["limit"] = json!({"context":200000,"output":8192});
            model["modalities"] = json!({"input":["text","image"],"output":["text"]});
            if app == &AppType::ZCode {
                let original = models.keys().next().unwrap().to_owned();
                let model = models.shift_remove(&original).unwrap();
                models.insert(marker.into(), model);
            }
        }
        AppType::Codebuddy => settings["name"] = json!(marker),
        AppType::Copilot => {
            settings["models"][0]["name"] = json!(marker);
            settings["models"][0]["maxContextWindowTokens"] = json!(200000);
        }
        _ => {
            settings["models"][0]["name"] = json!(marker);
            settings["models"][0]["contextWindow"] = json!(200000);
            settings["models"][0]["reasoning"] = json!(true);
            settings["models"][0]["input"] = json!(["text", "image"]);
        }
    }
}

fn additive_native_provider(app: &AppType, id: &str, provider: &Provider) -> Value {
    match app {
        AppType::OpenCode => crate::opencode_config::get_providers().unwrap()[id].clone(),
        AppType::OpenClaw => crate::openclaw_config::get_providers().unwrap()[id].clone(),
        AppType::Pi => crate::pi_config::read_pi_native_provider(id)
            .unwrap()
            .unwrap(),
        AppType::Omp => crate::omp_config::get_providers().unwrap()[id].clone(),
        AppType::Mcode => crate::mcode_config::get_providers().unwrap()[id].clone(),
        AppType::Dsh => crate::dsh_config::get_providers().unwrap()[id].clone(),
        AppType::Kimi => crate::kimi_config::get_providers().unwrap()[id].clone(),
        AppType::Hermes => crate::hermes_config::get_providers().unwrap()[id].clone(),
        AppType::ZCode => crate::zcode_config::get_providers().unwrap()[id].clone(),
        AppType::WorkBuddy => crate::workbuddy_config::get_providers().unwrap()[id].clone(),
        AppType::Codebuddy => {
            let model = managed_meta(provider)
                .unwrap()
                .native_model
                .as_deref()
                .unwrap();
            crate::codebuddy_config::get_providers().unwrap()[model].clone()
        }
        AppType::Copilot => crate::copilot_config::get_providers().unwrap()[id].clone(),
        _ => unreachable!("only additive clients are tested"),
    }
}

fn save_additive_edit(
    state: &AppState,
    app: &AppType,
    before: &Provider,
    edited: Provider,
    native_model: Option<&str>,
) {
    let context: crate::services::provider::EditorSave = serde_json::from_value(json!({
        "base":before.settings_config, "cloudrelayBase":before,
        "cloudrelayScope":"direct", "nativeModelId":native_model
    }))
    .unwrap();
    ProviderService::update_from_editor(state, app.clone(), None, edited, Some(context))
        .unwrap_or_else(|error| panic!("{} local edit failed {error}", app.as_str()));
}

async fn check_additive_parameter_edits(state: &AppState, origin: &str) {
    let id = card_id(origin, "1", "1");
    for app in AppType::ALL.into_iter().filter(|app| app.spec().additive) {
        ProviderService::switch(state, app.clone(), &id).unwrap();
        let before = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        let mut edited = before.clone();
        let marker = format!("cloudrelay-local-{}", app.as_str());
        additive_model_settings(&app, &mut edited, &marker);
        let new_model = format!("custom-{}-model", app.as_str());
        let selection = match app {
            AppType::WorkBuddy | AppType::Codebuddy => {
                let path = if app == AppType::WorkBuddy {
                    crate::workbuddy_config::config_path().with_file_name("settings.json")
                } else {
                    crate::codebuddy_config::settings_path()
                };
                let old_model = managed_meta(&before)
                    .unwrap()
                    .native_model
                    .as_deref()
                    .unwrap();
                std::fs::write(&path, format!("{{\n // keep selection comment\n \"model\": \"custom-local:{old_model}\",\n \"other\": true\n}}\n")).unwrap();
                if app == AppType::WorkBuddy {
                    edited.settings_config["models"][0]["id"] = json!(new_model);
                }
                Some(path)
            }
            _ => None,
        };
        save_additive_edit(
            state,
            &app,
            &before,
            edited,
            (app == AppType::Codebuddy).then_some(new_model.as_str()),
        );
        let current = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        let native = additive_native_provider(&app, &id, &current);
        assert!(
            native.to_string().contains(&marker),
            "{} active save was not applied",
            app.as_str()
        );
        if let Some(path) = &selection {
            let content = std::fs::read_to_string(path).unwrap();
            assert!(
                content.contains(&format!("custom-local:{new_model}")),
                "{} selection was not migrated",
                app.as_str()
            );
            assert!(content.contains("// keep selection comment"));
        }
        if app == AppType::Dsh {
            for path in crate::dsh_config::target_paths() {
                assert!(std::fs::read_to_string(path).unwrap().contains(&marker));
            }
        }
        if matches!(app, AppType::Pi | AppType::WorkBuddy) {
            let slot = placement_slot(&app, &id, PlacementKind::Direct);
            let pin = placements().unwrap()[&slot].pin_id.clone();
            let cache = &state.cloudrelay.model_cache.entries;
            let original_catalog = cache.lock_recover()[&id].clone();
            let mut updated_catalog = original_catalog.clone();
            updated_catalog.models.insert("/v1/models".into(), compatibility::parse_models(&json!({
                "data":[{"id":"gpt-new-site-primary","supported_endpoint_types":["openai-chat","openai-responses"]}]
            })));
            cache.lock_recover().insert(id.clone(), updated_catalog);
            reconcile(state).await.unwrap();
            let refreshed = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
            assert!(refreshed.settings_config.to_string().contains(&marker));
            assert_eq!(placements().unwrap()[&slot].pin_id, pin);
            assert_eq!(
                managed_meta(&refreshed).unwrap().activation_disabled_reason,
                None
            );
            if app == AppType::WorkBuddy {
                assert_eq!(
                    refreshed.settings_config["models"]
                        .as_array()
                        .unwrap()
                        .len(),
                    1
                );
                assert_eq!(
                    managed_meta(&refreshed).unwrap().native_model.as_deref(),
                    Some(new_model.as_str())
                );
                ProviderService::switch(state, app.clone(), &id).unwrap();
                let reenabled = additive_native_provider(&app, &id, &refreshed);
                assert_eq!(reenabled["models"][0]["id"], new_model);
            } else {
                assert!(refreshed.settings_config["models"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|model| model["id"] == "gpt-new-site-primary"));
                assert!(!additive_native_provider(&app, &id, &refreshed)
                    .to_string()
                    .contains("gpt-new-site-primary"));
            }
            cache.lock_recover().insert(id.clone(), original_catalog);
        }
        reconcile(state).await.unwrap();
        let synced = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        assert!(
            synced.settings_config.to_string().contains(&marker),
            "{} sync dropped local model fields",
            app.as_str()
        );
        ProviderService::switch(state, app.clone(), &id).unwrap();
        let native = additive_native_provider(&app, &id, &synced);
        assert!(
            native.to_string().contains(&marker),
            "{} re-enable dropped model fields",
            app.as_str()
        );

        let original_model = managed_meta(&before).unwrap().native_model.as_deref();
        save_additive_edit(
            state,
            &app,
            &synced,
            before.clone(),
            (app == AppType::Codebuddy).then_some(original_model.unwrap()),
        );
        reconcile(state).await.unwrap();
        let reset = state.db.get_provider_by_id(&id, &app).unwrap().unwrap();
        assert!(
            !reset.settings_config.to_string().contains(&marker),
            "{} reset kept obsolete edits",
            app.as_str()
        );
        assert!(
            !additive_native_provider(&app, &id, &reset)
                .to_string()
                .contains(&marker),
            "{} reset was not applied",
            app.as_str()
        );
    }
}

#[test]
fn cloudrelay_edit_connection_check_allows_model_snapshots_only() {
    let mut pinned = Provider::with_id(
        "fixture".into(),
        "CloudRelay".into(),
        json!({
            "baseUrl":"https://relay.example/v1", "api":"openai-completions",
            "models":[{"id":"old","contextWindow":65536}]
        }),
        None,
    );
    pinned.meta = Some(ProviderMeta {
        cloudrelay: Some(CloudRelayProviderMeta {
            key_id: Some("1".into()),
            platform: Some("openai".into()),
            ..Default::default()
        }),
        ..Default::default()
    });
    let mut candidate = pinned.clone();
    candidate.settings_config["models"] =
        json!([{"id":"new","contextWindow":200000,"reasoning":true,"input":["text","image"]}]);
    assert!(matches_pinned_connection(&AppType::Pi, &candidate, &pinned));
    candidate.settings_config["baseUrl"] = json!("https://other.example/v1");
    assert!(!matches_pinned_connection(
        &AppType::Pi,
        &candidate,
        &pinned
    ));
    candidate.settings_config = pinned.settings_config.clone();
    candidate.settings_config["apiKey"] = json!("forged");
    assert!(!matches_pinned_connection(
        &AppType::Pi,
        &candidate,
        &pinned
    ));
    candidate.settings_config = pinned.settings_config.clone();
    candidate
        .meta
        .as_mut()
        .unwrap()
        .cloudrelay
        .as_mut()
        .unwrap()
        .key_id = Some("2".into());
    assert!(!matches_pinned_connection(
        &AppType::Pi,
        &candidate,
        &pinned
    ));
    let detached = retain_projection(&pinned, None, "detached");
    assert!(matches_pinned_connection(&AppType::Pi, &detached, &pinned));
}

#[test]
fn cloudrelay_edit_managed_connections_keep_advanced_urls_editable() {
    let mut config = json!({"options":{"baseURL":"https://relay.example/v1","apiKey":"secret","headers":{"Authorization":"Bearer secret","X-Trace":"local"}},"mcpServers":{"tools":{"url":"https://tools.example/mcp","headers":{"Authorization":"tool-key"}}}});
    save::strip_managed_connection(&AppType::OpenCode, &mut config);
    assert!(config["options"].get("baseURL").is_none());
    assert!(config["options"].get("apiKey").is_none());
    assert!(config["options"]["headers"].get("Authorization").is_none());
    assert_eq!(config["options"]["headers"]["X-Trace"], "local");
    assert_eq!(
        config["mcpServers"]["tools"]["url"],
        "https://tools.example/mcp"
    );
    assert_eq!(
        config["mcpServers"]["tools"]["headers"]["Authorization"],
        "tool-key"
    );
}

#[test]
fn cloudrelay_edit_protocol_rebuilds_provider_endpoint_from_account_base() {
    use crate::provider::CloudRelayEditScope;
    let key: CloudRelayKey = serde_json::from_value(json!({
        "id":"1", "name":"Fixture", "platform":"antigravity", "maskedKey":"••••", "status":"active"
    }))
    .unwrap();
    let models = compatibility::parse_models(&json!({"data":[{"id":"fixture-model"}]}));
    let app = AppType::Agy;
    let base = "https://relay.example";
    let original = project(&app, "fixture", &key, base, Protocol::Gemini, &models);
    let mut draft = original.clone();
    draft.settings_config["gateway"]["wireProtocol"] = json!("openai");
    let scope = CloudRelayEditScope::Direct;
    let delta = edits::diff_provider(&app, &original, &draft, scope).unwrap();
    draft
        .meta
        .as_mut()
        .unwrap()
        .cloudrelay
        .as_mut()
        .unwrap()
        .local_edits = Some(delta);
    let effective = save::apply_projection(&app, original, &draft, scope, Some(base)).unwrap();
    assert_eq!(
        effective.settings_config["env"]["GOOGLE_GEMINI_BASE_URL"],
        base
    );
    assert_eq!(
        managed_meta(&effective).unwrap().protocol,
        Some(Protocol::Chat)
    );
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
    for (scope, protocol) in [
        (
            crate::provider::CloudRelayEditScope::Direct,
            Protocol::Responses,
        ),
        (crate::provider::CloudRelayEditScope::Route, Protocol::Chat),
    ] {
        let view = ProviderService::editor_view_with_meta_scoped(
            state,
            codex.clone(),
            &codex_route.settings_config,
            codex_route.category.as_deref(),
            Some(&id),
            codex_route.meta.as_ref(),
            Some(scope),
        )
        .unwrap();
        let scoped = view.cloudrelay_provider.unwrap();
        assert_eq!(managed_meta(&scoped).unwrap().protocol, Some(protocol));
        for secret in SECRETS {
            assert!(!view.settings.to_string().contains(secret));
            assert!(!scoped.settings_config.to_string().contains(secret));
        }
    }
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
