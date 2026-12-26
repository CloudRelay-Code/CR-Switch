use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serial_test::serial;
use tokio::sync::Notify;

use super::*;
use crate::database::Database;
use crate::services::cloudrelay::{tests::Vault, CloudRelayService};
use crate::test_support::TestHome;

#[test]
fn cloudrelay_provision_selects_only_compatible_groups_in_site_order() {
    let groups: Vec<Group> = serde_json::from_value(json!([
        {"id":0,"platform":"openai"},
        {"id":1,"platform":"typesafe"},
        {"id":2,"platform":"anthropic","status":"inactive"},
        {"id":3,"platform":"openai","claude_code_only":true},
        {"id":4,"platform":"antigravity"},
        {"id":"5","platform":"openai","claude_code_only":true,"fallback_group_id":"7"},
        {"id":6,"platform":"openai"},
        {"id":7,"platform":"anthropic","status":"active","claude_code_only":true},
        {"id":8,"platform":"gemini","subscription_type":"subscription"}
    ]))
    .unwrap();
    assert_eq!(select_group(&groups, &AppType::Claude, false), Some(7));
    assert_eq!(select_group(&groups, &AppType::Codex, false), Some(5));
    assert_eq!(select_group(&groups, &AppType::Gemini, false), Some(8));
    assert_eq!(select_group(&groups[..4], &AppType::Codex, false), None);
    assert_eq!(select_group(&groups[..4], &AppType::Claude, false), None);
    assert_eq!(select_group(&groups[..5], &AppType::Gemini, false), Some(4));
    assert_eq!(select_group(&groups, &AppType::Cursor, true), None);

    let openai: Vec<Group> = serde_json::from_value(json!([
        {"id":9,"platform":"openai"},
        {"id":10,"platform":"openai","allow_messages_dispatch":true}
    ]))
    .unwrap();
    assert_eq!(select_group(&openai, &AppType::Claude, true), Some(10));
    assert_eq!(select_group(&openai[..1], &AppType::Claude, false), None);
}

fn groups() -> Vec<Value> {
    vec![
        json!({"id":1, "platform":"anthropic", "name":"Messages", "rate_multiplier":1}),
        json!({"id":2, "platform":"openai", "name":"Responses", "rate_multiplier":0}),
        json!({"id":3, "platform":"gemini", "name":"Gemini", "rate_multiplier":1}),
    ]
}

fn key(id: usize, name: &str, group: &Value) -> Value {
    json!({
        "id":id, "user_id":1, "name":name, "group":group, "status":"active",
        "key":format!("synthetic-provision-{}-{id}", group["platform"].as_str().unwrap())
    })
}

#[derive(Default)]
struct Site {
    groups: Vec<Value>,
    keys: Mutex<Vec<Value>>,
    posts: Mutex<Vec<Value>>,
    rejected_group: AtomicU64,
    fail_readback: AtomicBool,
    expire_session: AtomicBool,
    pause_groups: AtomicBool,
    reading_groups: Notify,
    resume: Notify,
}

fn ok(data: Value) -> Json<Value> {
    Json(json!({"code":0, "data":data}))
}

async fn login() -> Json<Value> {
    ok(json!({
        "access_token":"synthetic-provision-session",
        "user":{"id":1,"email":"fixture@example.test"}
    }))
}

async fn list(State(site): State<Arc<Site>>) -> Response {
    let keys = site.keys.lock().unwrap();
    if !keys.is_empty() && site.fail_readback.swap(false, Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    ok(json!({"items":*keys,"total":keys.len(),"page":1,"page_size":100,"pages":1})).into_response()
}

async fn available(State(site): State<Arc<Site>>) -> Response {
    if site.expire_session.load(Ordering::SeqCst) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if site.pause_groups.load(Ordering::SeqCst) {
        site.reading_groups.notify_one();
        site.resume.notified().await;
    }
    ok(json!(site.groups)).into_response()
}

async fn create(State(site): State<Arc<Site>>, Json(body): Json<Value>) -> Response {
    site.posts.lock().unwrap().push(body.clone());
    if body["group_id"] == site.rejected_group.load(Ordering::SeqCst) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let group = site
        .groups
        .iter()
        .find(|g| g["id"] == body["group_id"])
        .unwrap();
    let mut keys = site.keys.lock().unwrap();
    let created = key(keys.len() + 1, body["name"].as_str().unwrap(), group);
    keys.push(created.clone());
    ok(created).into_response()
}

async fn models(headers: HeaderMap) -> Json<Value> {
    let header = headers
        .get("authorization")
        .or_else(|| headers.get("x-goog-api-key"))
        .unwrap()
        .to_str()
        .unwrap();
    let protocols = if header.contains("missing-models") {
        json!([])
    } else if header.contains("anthropic") {
        json!(["anthropic-messages"])
    } else if header.contains("openai") {
        json!(["openai-responses"])
    } else if header.contains("composite") {
        json!(["openai-responses", "anthropic-messages", "gemini"])
    } else {
        json!(["gemini"])
    };
    Json(json!({"data":[{"id":"fixture-model","supported_endpoint_types":protocols}]}))
}

struct Fixture {
    state: AppState,
    site: Arc<Site>,
    server: tokio::task::JoinHandle<()>,
    home: TestHome,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Fixture {
    async fn new(groups: Vec<Value>) -> Self {
        let home = TestHome::new();
        let site = Arc::new(Site {
            groups,
            ..Default::default()
        });
        let router = Router::new()
            .route("/api/v1/settings/public", get(|| async { ok(json!({})) }))
            .route("/api/v1/auth/register", post(login))
            .route("/api/v1/auth/login", post(login))
            .route("/api/v1/groups/available", get(available))
            .route("/api/v1/keys", get(list).post(create))
            .route("/v1/models", get(models))
            .route("/v1beta/models", get(models))
            .with_state(site.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let mut state = AppState::new(Arc::new(Database::memory().unwrap()));
        state.cloudrelay = Arc::new(CloudRelayService::for_test(
            &origin,
            home.path().join("provision.json"),
            Arc::new(Vault::default()),
        ));
        Self {
            state,
            site,
            server,
            home,
        }
    }

    async fn sign_in(&self) {
        self.state
            .cloudrelay
            .login_password("fixture@example.test", "fixture-password")
            .await
            .unwrap();
    }

    fn generation(&self) -> u64 {
        self.state.cloudrelay.status().generation
    }

    fn posts(&self) -> Vec<Value> {
        self.site.posts.lock().unwrap().clone()
    }
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_registration_creates_three_managed_providers_without_secrets() {
    let fixture = Fixture::new(groups()).await;
    let state = &fixture.state;
    register(state, &json!({"email":"fixture@example.test"}))
        .await
        .unwrap();
    assert_eq!(
        fixture.posts(),
        [
            json!({"name":"Claude Code","group_id":1}),
            json!({"name":"Codex","group_id":2}),
            json!({"name":"Gemini CLI","group_id":3}),
        ]
    );
    let status = crate::commands::public_status(state);
    assert_eq!(status.phase, CloudRelayPhase::SignedIn);
    assert_eq!(status.error, None);
    assert_eq!(status.keys.len(), 3);
    for (app, key) in APPS.iter().zip(&status.keys) {
        let id = key.provider_id.as_deref().unwrap();
        let provider = state.db.get_provider_by_id(id, app).unwrap().unwrap();
        assert_eq!(
            providers::managed_meta(&provider)
                .unwrap()
                .key_id
                .as_deref(),
            Some(key.id.as_str())
        );
        assert!(key
            .clients
            .iter()
            .any(|client| client.app_id == app.as_str() && client.compatible));
    }
    for text in [
        serde_json::to_string(&status).unwrap(),
        std::fs::read_to_string(fixture.home.path().join("provision.json")).unwrap(),
        state.db.export_sql_string().unwrap(),
    ] {
        assert!(!text.contains("synthetic-provision-"));
    }
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_registration_preserves_partial_success_and_retries_only_one_app() {
    let fixture = Fixture::new(groups()).await;
    let state = &fixture.state;
    // Gemini requires its native protocol. Codex can reuse a Messages route.
    fixture.site.rejected_group.store(3, Ordering::SeqCst);
    register(state, &json!({})).await.unwrap();
    let status = state.cloudrelay.status();
    assert_eq!(status.phase, CloudRelayPhase::SignedIn);
    assert_eq!(status.error, Some(Error::PermissionDenied));
    assert!(!status.syncing);
    assert_eq!(status.keys.len(), 2);
    for app in [AppType::Claude, AppType::Codex] {
        assert!(providers::has_usable_provider(state, &state.cloudrelay.catalog(), &app).unwrap());
    }
    fixture.site.rejected_group.store(0, Ordering::SeqCst);
    let generation = prepare(state, &AppType::Gemini, "1", status.generation)
        .await
        .unwrap();
    assert_eq!(generation, fixture.generation());
    assert_eq!(state.cloudrelay.status().error, None);
    assert_eq!(fixture.posts().len(), 4);
    assert_eq!(
        fixture.posts()[3],
        json!({"name":"Gemini CLI","group_id":3})
    );
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_reuses_a_route_even_when_the_client_is_direct() {
    let fixture = Fixture::new(groups()).await;
    let shared = key(1, "Existing", &groups()[0]);
    fixture.site.keys.lock().unwrap().push(shared);
    fixture.sign_in().await;
    let state = &fixture.state;
    prepare(state, &AppType::Codex, "1", fixture.generation())
        .await
        .unwrap();
    let status = crate::commands::public_status(state);
    assert!(status.error.is_none());
    assert!(fixture.posts().is_empty());
    assert!(status.keys[0].clients.iter().any(|client| {
        client.app_id == "codex"
            && !client.compatible
            && client.reason == Some(compatibility::Reason::RequiresRouting)
    }));
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_reuses_an_existing_cross_platform_provider_without_writes() {
    let fixture = Fixture::new(groups()).await;
    fixture.sign_in().await;
    assert!(fixture.posts().is_empty());
    // Created by the user elsewhere since the last sync.
    let shared = json!({"id":4,"platform":"composite","name":"Shared","rate_multiplier":1});
    let existing = key(1, "My connection", &shared);
    fixture.site.keys.lock().unwrap().push(existing.clone());
    for app in APPS {
        prepare(&fixture.state, &app, "1", fixture.generation())
            .await
            .unwrap();
        assert_eq!(fixture.state.cloudrelay.status().error, None);
    }
    assert_eq!(*fixture.site.keys.lock().unwrap(), [existing]);
    assert!(fixture.posts().is_empty());
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_shares_one_group_and_preserves_inactive_keys() {
    let group = json!({"id":4,"platform":"composite","name":"Shared","rate_multiplier":1});
    let fixture = Fixture::new(vec![group.clone()]).await;
    let mut inactive = key(1, "Disabled", &group);
    inactive["status"] = json!("inactive");
    let mut expired = key(2, "Expired", &group);
    expired["expires_at"] = json!("2000-01-01T00:00:00Z");
    fixture
        .site
        .keys
        .lock()
        .unwrap()
        .extend([inactive.clone(), expired.clone()]);
    register(&fixture.state, &json!({})).await.unwrap();
    assert_eq!(fixture.state.cloudrelay.status().error, None);
    assert_eq!(fixture.posts().len(), 1);
    let keys = fixture.site.keys.lock().unwrap();
    assert_eq!(keys[..2], [inactive, expired]);
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_never_duplicates_a_group_when_models_are_unusable() {
    let fixture = Fixture::new(groups()).await;
    let mut group = groups()[1].clone();
    group.as_object_mut().unwrap().remove("id");
    let mut old = key(1, "Personal", &group);
    old["key"] = json!("synthetic-provision-missing-models");
    fixture.site.keys.lock().unwrap().push(old);
    fixture.sign_in().await;
    let state = &fixture.state;
    prepare(state, &AppType::Codex, "1", fixture.generation())
        .await
        .unwrap();
    assert_eq!(state.cloudrelay.status().error, Some(Error::SyncFailed));
    assert!(fixture.posts().is_empty());
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_skips_all_writes_when_registration_cannot_sync() {
    let fixture = Fixture::new(groups()).await;
    let existing = key(1, "Already present", &groups()[0]);
    fixture.site.keys.lock().unwrap().push(existing);
    fixture.site.fail_readback.store(true, Ordering::SeqCst);
    register(&fixture.state, &json!({})).await.unwrap();
    let status = fixture.state.cloudrelay.status();
    assert_eq!(status.account.unwrap().id, "1");
    assert_eq!(status.error, Some(Error::Network));
    assert!(!status.syncing);
    assert!(fixture.posts().is_empty());
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_one_click_checks_identity_and_serializes_duplicate_requests() {
    let fixture = Fixture::new(groups()).await;
    fixture.sign_in().await;
    let state = &fixture.state;
    let generation = fixture.generation();
    for (app, id, version, error) in [
        (AppType::Claude, "2", generation, Error::StaleSession),
        (AppType::Claude, "1", generation - 1, Error::StaleSession),
        (AppType::Cursor, "1", generation, Error::InvalidResponse),
    ] {
        assert_eq!(prepare(state, &app, id, version).await, Err(error));
    }
    assert!(fixture.posts().is_empty());
    let click = || prepare(state, &AppType::Gemini, "1", generation);
    let (first, second) = tokio::join!(click(), click());
    assert!(matches!(
        (first, second),
        (Ok(_), Err(Error::StaleSession)) | (Err(Error::StaleSession), Ok(_))
    ));
    assert_eq!(fixture.posts(), [json!({"name":"Gemini CLI","group_id":3})]);
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_retries_readback_without_repeating_post() {
    let fixture = Fixture::new(groups()).await;
    fixture.site.fail_readback.store(true, Ordering::SeqCst);
    fixture.sign_in().await;
    let state = &fixture.state;
    let generation = prepare(state, &AppType::Claude, "1", fixture.generation())
        .await
        .unwrap();
    assert_eq!(state.cloudrelay.status().error, Some(Error::Network));
    prepare(state, &AppType::Claude, "1", generation)
        .await
        .unwrap();
    assert_eq!(state.cloudrelay.status().error, None);
    assert!(
        providers::has_usable_provider(state, &state.cloudrelay.catalog(), &AppType::Claude)
            .unwrap()
    );
    assert_eq!(fixture.posts().len(), 1);
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_preserves_session_expiry_during_preparation() {
    let fixture = Fixture::new(groups()).await;
    fixture.sign_in().await;
    fixture.site.expire_session.store(true, Ordering::SeqCst);
    let state = &fixture.state;
    let result = prepare(state, &AppType::Claude, "1", fixture.generation()).await;
    assert_eq!(result, Err(Error::SessionExpired));
    let status = state.cloudrelay.status();
    assert_eq!(status.phase, CloudRelayPhase::SignedOut);
    assert_eq!(status.error, Some(Error::SessionExpired));
    assert!(!status.syncing);
    assert!(fixture.posts().is_empty());
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_rejects_late_group_response_after_logout() {
    let fixture = Fixture::new(groups()).await;
    fixture.sign_in().await;
    fixture.site.pause_groups.store(true, Ordering::SeqCst);
    let state = &fixture.state;
    let logout = async {
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            fixture.site.reading_groups.notified(),
        )
        .await
        .unwrap();
        assert!(state.cloudrelay.status().syncing);
        state.cloudrelay.logout().await.unwrap();
        fixture.site.resume.notify_one();
    };
    let (result, ()) = tokio::join!(
        prepare(state, &AppType::Claude, "1", fixture.generation()),
        logout
    );
    assert_eq!(result, Err(Error::StaleSession));
    assert_eq!(state.cloudrelay.status().phase, CloudRelayPhase::SignedOut);
    assert!(fixture.posts().is_empty());
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_does_not_write_without_a_grant_or_an_available_group() {
    let fixture = Fixture::new(Vec::new()).await;
    fixture.sign_in().await;
    let state = &fixture.state;
    let generation = prepare(state, &AppType::Codex, "1", fixture.generation())
        .await
        .unwrap();
    assert_eq!(
        state.cloudrelay.status().error,
        Some(Error::NoAvailableGroup)
    );
    state
        .cloudrelay
        .state()
        .session
        .as_mut()
        .unwrap()
        .can_use_console = false;
    prepare(state, &AppType::Codex, "1", generation)
        .await
        .unwrap();
    assert_eq!(
        state.cloudrelay.status().error,
        Some(Error::PermissionDenied)
    );
    assert!(fixture.posts().is_empty());
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_registration_to_first_live_write_keeps_the_original() {
    use crate::services::provider::ProviderService;
    use crate::test_support::EnvVars;
    use std::fs;

    let fixture = Fixture::new(groups()).await;
    let _env = EnvVars::new()
        .set("HOME", fixture.home.path())
        .set("USERPROFILE", fixture.home.path())
        .remove("CLAUDE_CONFIG_DIR")
        .remove("CODEX_HOME");
    let path = crate::config::get_claude_settings_path();
    assert!(path.starts_with(fixture.home.path()));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let original = br#"{"env":{"KEEP_ME":"local"},"theme":"dark"}"#;
    fs::write(&path, original).unwrap();
    register(&fixture.state, &json!({})).await.unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
    let status = crate::commands::public_status(&fixture.state);
    for (app, key) in APPS.iter().zip(&status.keys) {
        let id = key.provider_id.as_deref().unwrap();
        let state = fixture.state.clone();
        let app = app.clone();
        let target = id.to_owned();
        let selected = tokio::task::spawn_blocking(move || {
            ProviderService::switch(&state, app.clone(), &target).unwrap();
            crate::mode::controller::direct_provider_id(&state, &app).unwrap()
        })
        .await
        .unwrap();
        assert_eq!(selected.as_deref(), Some(id));
    }
    let actual: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(actual["env"]["KEEP_ME"], "local");
    assert_eq!(actual["theme"], "dark");
    assert!(actual.to_string().contains("synthetic-provision-anthropic"));
    let backups = crate::live::engine::DeviceStore::for_device().first_write_backup_dir();
    assert!(fs::read_dir(backups)
        .unwrap()
        .flatten()
        .any(|entry| { fs::read(entry.path()).is_ok_and(|bytes| bytes == original) }));
}

#[tokio::test]
#[serial]
async fn cloudrelay_provision_routes_clients_and_restores_direct_without_exposing_keys() {
    use crate::mode::controller::{app_mode_view, enter_with_route, exit, set_route};
    use crate::test_support::EnvVars;
    use std::fs;

    let fixture = Fixture::new(groups()).await;
    let _env = EnvVars::new()
        .set("HOME", fixture.home.path())
        .set("USERPROFILE", fixture.home.path())
        .remove("CLAUDE_CONFIG_DIR")
        .remove("CODEX_HOME");
    let state = &fixture.state;
    let mut local = state.db.get_global_proxy_config().await.unwrap();
    local.listen_port = 0;
    state.db.update_global_proxy_config(local).await.unwrap();
    let path = crate::config::get_claude_settings_path();
    assert!(path.starts_with(fixture.home.path()));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let original = br#"{"env":{"KEEP_ME":"local"},"theme":"dark"}"#;
    fs::write(&path, original).unwrap();

    register(state, &json!({})).await.unwrap();
    let status = crate::commands::public_status(state);
    assert_eq!(status.keys.len(), APPS.len());
    assert_eq!(fs::read(&path).unwrap(), original);
    for (app, key) in APPS.iter().zip(&status.keys) {
        let id = key.provider_id.as_deref().unwrap();
        let before = app_mode_view(state, app).unwrap();
        enter_with_route(state, app, false, Some(id)).await.unwrap();
        let selected = app_mode_view(state, app).unwrap();
        assert!(selected.attached);
        assert_eq!(selected.mode, "route");
        assert_eq!(selected.route_provider_id.as_deref(), Some(id));
        assert_eq!(selected.direct_provider_id, before.direct_provider_id);
    }
    let live = fs::read_to_string(&path).unwrap();
    assert!(live.contains("127.0.0.1"));
    assert!(!live.contains("synthetic-provision-"));
    let alternate = status.keys[1].provider_id.as_deref().unwrap();
    set_route(state, &AppType::Claude, alternate).await.unwrap();
    assert_eq!(
        app_mode_view(state, &AppType::Claude)
            .unwrap()
            .route_provider_id
            .as_deref(),
        Some(alternate)
    );
    for app in APPS {
        exit(state, &app).await.unwrap();
        let restored = app_mode_view(state, &app).unwrap();
        assert_eq!(restored.mode, "direct");
        assert!(!restored.attached);
    }
    assert!(!state.proxy_service.is_running().await);
    crate::services::provider::claude_direct::settle_tombstones();
    let actual: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(actual["env"]["KEEP_ME"], "local");
    assert_eq!(actual["theme"], "dark");
    assert!(!actual.to_string().contains("127.0.0.1"));
}
