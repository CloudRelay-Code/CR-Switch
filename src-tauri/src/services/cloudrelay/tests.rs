use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::{Form, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde_json::{json, Value};
use tempfile::TempDir;

use super::{CloudRelayError, CloudRelayPhase, CloudRelayService, CredentialStore};

#[derive(Default)]
pub(super) struct Vault {
    entries: Mutex<HashMap<String, String>>,
    unavailable: AtomicBool,
}

impl CredentialStore for Vault {
    fn load(&self, reference: &str) -> Result<Option<String>, CloudRelayError> {
        Ok(self.entries.lock().unwrap().get(reference).cloned())
    }

    fn store(&self, reference: &str, value: &str) -> Result<(), CloudRelayError> {
        if self.unavailable.load(Ordering::SeqCst) {
            return Err(CloudRelayError::CredentialStoreUnavailable);
        }
        self.entries
            .lock()
            .unwrap()
            .insert(reference.into(), value.into());
        Ok(())
    }

    fn remove(&self, reference: &str) -> Result<(), CloudRelayError> {
        self.entries.lock().unwrap().remove(reference);
        Ok(())
    }
}

#[derive(Default)]
struct Mock {
    refreshes: AtomicUsize,
    account: AtomicUsize,
    enforce_refresh: AtomicBool,
    bad_second_page: AtomicBool,
    alternate_model_base: AtomicBool,
    profile_unavailable: AtomicBool,
    console_enabled: AtomicBool,
    group_only: AtomicBool,
    availability_missing: AtomicBool,
    browser_revocations: AtomicUsize,
    browser_refreshes: AtomicUsize,
    browser_expired: AtomicBool,
    first_key_group: AtomicUsize,
    group_updates: AtomicUsize,
}

struct Fixture {
    _device: TempDir,
    server: tokio::task::JoinHandle<()>,
    origin: String,
    mock: Arc<Mock>,
    vault: Arc<Vault>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Fixture {
    async fn new() -> Self {
        let mock = Arc::new(Mock::default());
        mock.account.store(1, Ordering::SeqCst);
        let server = Router::new()
            .route("/api/v1/settings/public", get(public_settings))
            .route("/api/v1/auth/register", post(login))
            .route(
                "/api/v1/channel-monitors/group-status",
                get(|Query(params): Query<HashMap<String, String>>| async move {
                    assert_eq!(params.get("range").map(String::as_str), Some("24h"));
                    ok(
                        json!({"range":"24h", "groups":[{"id":7, "platform":"openai",
                        "output_tps":68.2, "success_rate":0.998, "ttft_p50_ms":430}]}),
                    )
                }),
            )
            .route(
                "/api/v1/user/profile",
                get(|| async { ok(json!({"balance":7})) }),
            )
            .route(
                "/api/v1/desktop/console/user/profile",
                get(|headers: HeaderMap| async move {
                    assert_eq!(headers["authorization"], "Bearer desktop-access");
                    ok(json!({"balance":12}))
                }),
            )
            .route("/api/v1/auth/login", post(login))
            .route("/api/v1/auth/login/2fa", post(verify_totp))
            .route("/api/v1/auth/me", get(profile))
            .route("/api/v1/auth/refresh", post(refresh))
            .route("/api/v1/auth/logout", post(|| async { ok(json!({})) }))
            .route("/api/v1/keys", get(keys))
            .route("/api/v1/keys/:id", put(set_group))
            .route("/api/v1/groups/available", get(available_groups))
            .route("/api/v1/desktop/keys", get(desktop_keys))
            .route(
                "/api/v1/desktop/groups/availability",
                get(group_availability),
            )
            .route("/api/v1/desktop/oauth/token", post(browser_token))
            .route("/api/v1/desktop/oauth/revoke", post(browser_revoke))
            .with_state(mock.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        Self {
            _device: tempfile::tempdir().unwrap(),
            server: tokio::spawn(async move { axum::serve(listener, server).await.unwrap() }),
            origin,
            mock,
            vault: Arc::new(Vault::default()),
        }
    }

    fn service(&self) -> CloudRelayService {
        CloudRelayService::for_test(
            &self.origin,
            self._device.path().join("cloudrelay-state.json"),
            self.vault.clone(),
        )
    }

    fn disk(&self) -> String {
        std::fs::read_to_string(self._device.path().join("cloudrelay-state.json"))
            .unwrap_or_default()
    }
}

fn ok(data: Value) -> Json<Value> {
    Json(json!({ "code": 0, "data": data }))
}

async fn public_settings(State(mock): State<Arc<Mock>>, headers: HeaderMap) -> Json<Value> {
    let model_base = if mock.alternate_model_base.load(Ordering::SeqCst) {
        let host = headers.get("host").unwrap().to_str().unwrap();
        format!("http://{host}/model-gateway")
    } else {
        String::new()
    };
    let console = mock.console_enabled.load(Ordering::SeqCst);
    ok(
        json!({ "api_base_url": model_base, "desktop_keys_export_enabled": true, "desktop_key_group_edit_enabled":console || mock.group_only.load(Ordering::SeqCst), "desktop_console_enabled":console }),
    )
}

#[tokio::test]
async fn cloudrelay_sync_refreshes_the_site_model_base() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    service
        .login_password("fixture@example.test", "password")
        .await
        .unwrap();
    assert_eq!(
        service.catalog().model_base_url.as_deref(),
        Some(fixture.origin.as_str())
    );

    fixture
        .mock
        .alternate_model_base
        .store(true, Ordering::SeqCst);
    service.sync_keys().await.unwrap();
    assert_eq!(
        service.catalog().model_base_url,
        Some(format!("{}/model-gateway", fixture.origin))
    );
}

fn account(mock: &Mock) -> Value {
    json!({"id": mock.account.load(Ordering::SeqCst), "email": "fixture@example.test"})
}

async fn login(State(mock): State<Arc<Mock>>, Json(data): Json<Value>) -> Json<Value> {
    if data["email"] == "totp@example.test" {
        return ok(json!({"requires_2fa": true, "temp_token": "fixture-temp-token"}));
    }
    ok(
        json!({ "access_token": "old-access", "refresh_token": "old-refresh", "expires_in": 3600, "user": account(&mock) }),
    )
}

async fn verify_totp(State(mock): State<Arc<Mock>>, Json(data): Json<Value>) -> Json<Value> {
    assert_eq!(data["temp_token"], "fixture-temp-token");
    assert_eq!(data["totp_code"], "010203");
    ok(
        json!({ "access_token": "old-access", "refresh_token": "old-refresh", "expires_in": 3600, "user": account(&mock) }),
    )
}

async fn profile(State(mock): State<Arc<Mock>>) -> Response {
    if mock.profile_unavailable.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    ok(account(&mock)).into_response()
}

async fn refresh(State(mock): State<Arc<Mock>>, Json(data): Json<Value>) -> Response {
    if data["refresh_token"] != "old-refresh" && data["refresh_token"] != "rotated-refresh" {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    mock.refreshes.fetch_add(1, Ordering::SeqCst);
    ok(json!({ "access_token": "new-access", "refresh_token": "rotated-refresh", "expires_in": 3600 })).into_response()
}

async fn keys(
    State(mock): State<Arc<Mock>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let page: usize = query["page"].parse().unwrap();
    assert_eq!(query["page_size"], "100");
    assert_eq!(query["sort_by"], "id");
    assert_eq!(query["sort_order"], "asc");
    if mock.enforce_refresh.load(Ordering::SeqCst)
        && headers.get("authorization").unwrap() != "Bearer new-access"
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if page == 2 && mock.bad_second_page.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    key_page(&mock, page, false).into_response()
}

async fn desktop_keys(
    State(mock): State<Arc<Mock>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        != Some("Bearer desktop-access")
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let page: usize = query["page"].parse().unwrap();
    key_page(&mock, page, true).into_response()
}

fn key_page(mock: &Mock, page: usize, desktop: bool) -> Json<Value> {
    let owner = mock.account.load(Ordering::SeqCst);
    let items: Vec<_> = ((page-1)*100+1..=(page*100).min(205)).map(|id| json!({
        "id": id, "user_id": owner, "name": format!("Key {id}"), "key": format!("fixture-unredacted-key-{owner}-{id}"),
        "status": if id == 3 { "inactive" } else { "active" },
        "group": (id != 2).then(|| {
            let changed = id == 1 && mock.first_key_group.load(Ordering::SeqCst) == 2;
            json!({"id": if changed { 2 } else { 1 }, "name": if changed { "New group" } else { "Fixture group" }, "platform": "openai", "rate_multiplier": 0})
        }),
    })).collect();
    ok(
        json!({"page":page,"page_size":100,"pages":3,"total":205,"items":items,"account":desktop.then(|| account(mock))}),
    )
}

async fn group_availability(State(mock): State<Arc<Mock>>, headers: HeaderMap) -> Response {
    assert_eq!(headers["authorization"], "Bearer desktop-access");
    if mock.availability_missing.load(Ordering::SeqCst) {
        return StatusCode::NOT_FOUND.into_response();
    }
    ok(json!({"groups":[{"group_id":2,"platform":"openai","success_rate":0.0,"bars":["down"]}]}))
        .into_response()
}

async fn available_groups() -> Json<Value> {
    ok(json!([{"id": 2, "name": "New group", "platform": "openai", "rate_multiplier": 0}]))
}

async fn set_group(
    State(mock): State<Arc<Mock>>,
    Path(id): Path<u64>,
    Json(data): Json<Value>,
) -> Json<Value> {
    assert_eq!(id, 1);
    assert_eq!(data, json!({"group_id": 2}));
    mock.first_key_group.store(2, Ordering::SeqCst);
    mock.group_updates.fetch_add(1, Ordering::SeqCst);
    ok(json!({"group_id": 2}))
}

#[tokio::test]
async fn cloudrelay_group_update_can_retry_catalog_sync_without_another_write() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    service
        .login_password("fixture@example.test", "fixture-password")
        .await
        .unwrap();
    let generation = service.status().generation;
    assert!(service.status().can_change_group);
    let groups = service.available_groups(generation, "1").await.unwrap();
    assert_eq!(groups[0].id, "2");
    assert_eq!(groups[0].rate_multiplier, "0");
    fixture.mock.bad_second_page.store(true, Ordering::SeqCst);
    assert!(!service.change_group(generation, "1", "2").await.unwrap());
    assert_eq!(service.catalog().keys[0].group_id.as_deref(), Some("1"));
    fixture.mock.bad_second_page.store(false, Ordering::SeqCst);
    service.sync_keys().await.unwrap();
    assert_eq!(service.catalog().keys[0].group_id.as_deref(), Some("2"));
    assert_eq!(fixture.mock.group_updates.load(Ordering::SeqCst), 1);
    assert_eq!(
        service
            .change_group(generation, "1", "2")
            .await
            .unwrap_err(),
        CloudRelayError::StaleSession
    );
}

async fn browser_token(
    State(mock): State<Arc<Mock>>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    assert_eq!(form["client_id"], "cr-switch-desktop");
    assert!(form["resource"].ends_with("/api/v1/desktop/keys"));
    if form["grant_type"] == "authorization_code" {
        assert_eq!(form["code"], "fixture-code");
        assert!(form["redirect_uri"].starts_with("http://127.0.0.1:"));
        assert!(form["code_verifier"].len() >= 43);
    } else {
        assert_eq!(form["grant_type"], "refresh_token");
        assert_eq!(form["refresh_token"], "desktop-refresh");
        mock.browser_refreshes.fetch_add(1, Ordering::SeqCst);
        if mock.browser_expired.load(Ordering::SeqCst) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
    }
    let scope = if mock.console_enabled.load(Ordering::SeqCst) {
        "keys:export keys:group console:manage"
    } else if mock.group_only.load(Ordering::SeqCst) {
        "keys:export keys:group"
    } else {
        "keys:export"
    };
    Json(json!({"access_token":"desktop-access","refresh_token":"desktop-refresh","expires_in":600,"token_type":"Bearer","scope":scope})).into_response()
}

async fn browser_revoke(
    State(mock): State<Arc<Mock>>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    assert_eq!(form["token"], "desktop-refresh");
    assert_eq!(form["client_id"], "cr-switch-desktop");
    mock.browser_revocations.fetch_add(1, Ordering::SeqCst);
    StatusCode::OK.into_response()
}

#[tokio::test]
async fn cloudrelay_password_login_returns_pending_totp_without_persisting_password() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    service
        .login_password("totp@example.test", "fixture-password")
        .await
        .unwrap();
    assert_eq!(service.status().phase, CloudRelayPhase::TotpRequired);
    assert!(fixture.vault.entries.lock().unwrap().is_empty());
    service.verify_totp("010203").await.unwrap();
    assert_eq!(service.status().phase, CloudRelayPhase::SignedIn);
    let disk = fixture.disk();
    assert!(!disk.contains("fixture-password"));
    assert!(!disk.contains("fixture-temp-token"));
    assert!(!disk.contains("010203"));
}

#[tokio::test]
async fn cloudrelay_sync_paginates_all_and_preserves_zero() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    service
        .login_password("fixture@example.test", "fixture-password")
        .await
        .unwrap();
    let catalog = service.catalog();
    assert_eq!(catalog.keys.len(), 205);
    assert_eq!(catalog.keys[0].group_rate_multiplier.as_deref(), Some("0"));
    assert_eq!(catalog.keys[1].group_name, None);
    assert_eq!(catalog.keys[2].status, "inactive");
    assert!(!serde_json::to_string(&service.status())
        .unwrap()
        .contains("fixture-unredacted-key"));
    assert!(!fixture.disk().contains("fixture-unredacted-key"));
}

#[tokio::test]
async fn cloudrelay_restore_refreshes_once_and_commits_rotated_refresh() {
    let fixture = Fixture::new().await;
    {
        let service = fixture.service();
        service
            .login_password("fixture@example.test", "fixture-password")
            .await
            .unwrap();
    }
    fixture.mock.enforce_refresh.store(true, Ordering::SeqCst);
    let service = fixture.service();
    let _ = tokio::join!(service.restore(), service.restore());
    assert_eq!(fixture.mock.refreshes.load(Ordering::SeqCst), 1);
    assert_eq!(service.status().phase, CloudRelayPhase::SignedIn);
    let vault = fixture.vault.entries.lock().unwrap();
    assert!(vault.values().any(|value| value == "rotated-refresh"));
    assert!(!vault.values().any(|value| value == "old-refresh"));
}

#[tokio::test]
async fn cloudrelay_parallel_recovery_keeps_the_newly_restored_session() {
    let fixture = Fixture::new().await;
    fixture
        .service()
        .login_password("fixture@example.test", "fixture-password")
        .await
        .unwrap();
    fixture
        .mock
        .profile_unavailable
        .store(true, Ordering::SeqCst);
    let service = fixture.service();
    assert!(service.restore().await);
    assert_eq!(service.status().phase, CloudRelayPhase::Offline);
    fixture
        .mock
        .profile_unavailable
        .store(false, Ordering::SeqCst);
    let (first, second) = tokio::join!(service.sync_keys(), service.sync_keys());
    first.unwrap();
    second.unwrap();
    assert_eq!(fixture.mock.refreshes.load(Ordering::SeqCst), 2);
    assert_eq!(service.status().phase, CloudRelayPhase::SignedIn);
    assert_eq!(service.catalog().keys.len(), 205);
}

#[tokio::test]
async fn cloudrelay_page_error_keeps_last_complete_snapshot() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    service
        .login_password("fixture@example.test", "fixture-password")
        .await
        .unwrap();
    let generation = service.catalog().generation;
    fixture.mock.bad_second_page.store(true, Ordering::SeqCst);
    assert!(service.sync_keys().await.is_err());
    assert_eq!(service.catalog().generation, generation);
    assert_eq!(service.catalog().keys.len(), 205);
}

#[tokio::test]
async fn cloudrelay_missing_keychain_keeps_session_in_memory() {
    let fixture = Fixture::new().await;
    fixture.vault.unavailable.store(true, Ordering::SeqCst);
    let service = fixture.service();
    service
        .login_password("fixture@example.test", "fixture-password")
        .await
        .unwrap();
    let catalog = service.catalog();
    assert_eq!(catalog.keys.len(), 205);
    assert!(!catalog.persistent);
    assert!(matches!(
        service.key_for_activation(catalog.generation, "1"),
        Err(CloudRelayError::CredentialStoreUnavailable)
    ));
    assert_eq!(
        service
            .key_for_model_catalog(catalog.generation, "1")
            .unwrap()
            .secret,
        "fixture-unredacted-key-1-1"
    );
    assert!(!service.status().session_restorable);
    fixture.vault.unavailable.store(false, Ordering::SeqCst);
    service.sync_keys().await.unwrap();
    assert!(service.status().session_restorable);
    drop(service);
    let restarted = fixture.service();
    restarted.restore().await;
    assert_eq!(restarted.status().phase, CloudRelayPhase::SignedIn);
}

async fn authorize_browser(service: &CloudRelayService) {
    let flow = service.prepare_browser().await.unwrap();
    let params: HashMap<_, _> = flow.url.query_pairs().into_owned().collect();
    let callback = format!(
        "{}?code=fixture-code&state={}",
        params["redirect_uri"], params["state"]
    );
    let (result, response) = tokio::join!(service.complete_browser(flow), reqwest::get(callback));
    assert!(response.unwrap().status().is_success());
    result.unwrap();
}

#[tokio::test]
async fn cloudrelay_quick_switch_survives_restart_and_isolates_grants_and_keys() {
    let fixture = Fixture::new().await;
    let first = fixture.service();
    authorize_browser(&first).await;
    let old = first.status().generation;
    first.switch_account(old, None).await.unwrap();
    let picker = first.status();
    assert_eq!(picker.phase, CloudRelayPhase::SignedOut);
    assert!(picker.account.is_none() && picker.keys.is_empty());
    assert_eq!(picker.remembered_accounts[0].id, "1");
    assert!(!picker.session_restorable);
    let public = serde_json::to_string(&picker).unwrap();
    assert!(!public.contains("refresh") && !public.contains("desktop-access"));
    assert!(!fixture.disk().contains("desktop-refresh"));
    assert_eq!(fixture.mock.browser_revocations.load(Ordering::SeqCst), 0);
    fixture.mock.account.store(2, Ordering::SeqCst);
    first
        .login_password("other@example.test", "fixture-password")
        .await
        .unwrap();
    assert_eq!(first.status().account.unwrap().id, "2");
    drop(first);

    let service = fixture.service();
    service.restore().await;
    let second = service.status();
    assert_eq!(second.account.unwrap().id, "2");
    assert_eq!(second.remembered_accounts[0].id, "1");
    assert_eq!(fixture.mock.browser_refreshes.load(Ordering::SeqCst), 0);
    fixture.mock.account.store(1, Ordering::SeqCst);
    service
        .switch_account(second.generation, Some("1"))
        .await
        .unwrap();
    let current = service.status();
    assert_eq!(current.phase, CloudRelayPhase::SignedIn);
    assert_eq!(current.account.unwrap().id, "1");
    assert!(!current.can_use_console);
    assert_eq!(current.remembered_accounts[0].id, "2");
    assert_eq!(fixture.mock.browser_refreshes.load(Ordering::SeqCst), 1);
    assert!(service.key_for_activation(second.generation, "1").is_err());
    assert_eq!(
        service
            .key_for_activation(current.generation, "1")
            .unwrap()
            .secret,
        "fixture-unredacted-key-1-1"
    );
    assert_eq!(
        service.switch_account(second.generation, Some("2")).await,
        Err(CloudRelayError::StaleSession)
    );
    assert_eq!(
        service
            .switch_account(current.generation, Some("999"))
            .await,
        Err(CloudRelayError::StaleSession)
    );
    assert_eq!(service.status().account.unwrap().id, "1");

    service.logout().await.unwrap();
    assert_eq!(fixture.mock.browser_revocations.load(Ordering::SeqCst), 1);
    drop(service);
    let picker = fixture.service();
    picker.restore().await;
    assert_eq!(picker.status().phase, CloudRelayPhase::SignedOut);
    assert_eq!(picker.status().remembered_accounts[0].id, "2");
    assert_eq!(
        picker
            .switch_account(picker.status().generation, Some("1"))
            .await,
        Err(CloudRelayError::StaleSession)
    );
    fixture.mock.account.store(2, Ordering::SeqCst);
    picker
        .switch_account(picker.status().generation, Some("2"))
        .await
        .unwrap();
    assert_eq!(picker.status().account.unwrap().id, "2");
    assert!(picker.status().remembered_accounts.is_empty());
}

#[tokio::test]
async fn cloudrelay_switch_only_commits_when_the_device_can_retain_the_account() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    authorize_browser(&service).await;
    let current = service.status();
    service.state().device_writable = false;
    assert_eq!(
        service.switch_account(current.generation, None).await,
        Err(CloudRelayError::CredentialStoreUnavailable)
    );
    assert_eq!(service.status().account, current.account);
    assert_eq!(service.status().generation, current.generation);
    assert!(service.status().remembered_accounts.is_empty());
    assert_eq!(fixture.mock.browser_revocations.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn cloudrelay_signing_out_after_memory_only_reauthorization_removes_old_login() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    authorize_browser(&service).await;
    service
        .switch_account(service.status().generation, None)
        .await
        .unwrap();
    fixture.vault.unavailable.store(true, Ordering::SeqCst);
    authorize_browser(&service).await;
    assert!(!service.status().session_restorable);
    service.logout().await.unwrap();
    drop(service);
    fixture.vault.unavailable.store(false, Ordering::SeqCst);
    let restarted = fixture.service();
    restarted.restore().await;
    assert!(restarted.status().remembered_accounts.is_empty());
    assert_eq!(restarted.status().phase, CloudRelayPhase::SignedOut);
}

#[tokio::test]
async fn cloudrelay_forgetting_inactive_account_revokes_only_its_grant() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    authorize_browser(&service).await;
    service
        .switch_account(service.status().generation, None)
        .await
        .unwrap();
    fixture.mock.account.store(2, Ordering::SeqCst);
    service
        .login_password("other@example.test", "fixture-password")
        .await
        .unwrap();
    let current = service.status();
    assert_eq!(
        service.forget_account(current.generation, "2").await,
        Err(CloudRelayError::StaleSession)
    );
    service
        .forget_account(current.generation, "1")
        .await
        .unwrap();
    assert_eq!(fixture.mock.browser_revocations.load(Ordering::SeqCst), 1);
    assert_eq!(service.status().account.unwrap().id, "2");
    assert_eq!(service.status().keys.len(), current.keys.len());
    assert!(service.status().remembered_accounts.is_empty());
    assert!(!fixture
        .vault
        .entries
        .lock()
        .unwrap()
        .values()
        .any(|v| v == "desktop-refresh"));
}

#[tokio::test]
async fn cloudrelay_expired_quick_login_does_not_reopen_browser_or_expose_another_account() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    authorize_browser(&service).await;
    service
        .switch_account(service.status().generation, None)
        .await
        .unwrap();
    fixture.mock.account.store(2, Ordering::SeqCst);
    service
        .login_password("other@example.test", "fixture-password")
        .await
        .unwrap();
    fixture.mock.browser_expired.store(true, Ordering::SeqCst);
    service
        .switch_account(service.status().generation, Some("1"))
        .await
        .unwrap();
    let expired = service.status();
    assert_eq!(expired.phase, CloudRelayPhase::SignedOut);
    assert_eq!(expired.error, Some(CloudRelayError::SessionExpired));
    assert!(expired.account.is_none() && expired.keys.is_empty());
    assert_eq!(expired.remembered_accounts.len(), 1);
    assert_eq!(expired.remembered_accounts[0].id, "2");
    service
        .switch_account(expired.generation, Some("2"))
        .await
        .unwrap();
    assert_eq!(service.status().account.unwrap().id, "2");
}

#[tokio::test]
async fn cloudrelay_quick_login_rechecks_identity_and_removes_duplicate_authorizations() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    authorize_browser(&service).await;
    service
        .switch_account(service.status().generation, None)
        .await
        .unwrap();
    authorize_browser(&service).await;
    assert!(service.status().remembered_accounts.is_empty());
    service
        .switch_account(service.status().generation, None)
        .await
        .unwrap();
    fixture.mock.account.store(9, Ordering::SeqCst);
    service
        .switch_account(service.status().generation, Some("1"))
        .await
        .unwrap();
    assert_eq!(
        service.status().error,
        Some(CloudRelayError::SessionExpired)
    );
    assert!(service.status().account.is_none());
    assert!(service.status().keys.is_empty());
    assert!(service.status().remembered_accounts.is_empty());
}

#[tokio::test]
async fn cloudrelay_same_id_two_accounts_and_pinned_placement_remain_isolated() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    service
        .login_password("first@example.test", "fixture-password")
        .await
        .unwrap();
    let old = service
        .key_for_activation(service.catalog().generation, "1")
        .unwrap();
    service.pin_key("claude:direct", &old).unwrap();
    service.logout().await.unwrap();
    assert!(service.catalog().keys.is_empty());
    assert!(service
        .key_for_model_catalog(service.catalog().generation, "1")
        .is_err());
    fixture.mock.account.store(2, Ordering::SeqCst);
    service
        .login_password("second@example.test", "fixture-password")
        .await
        .unwrap();
    let new = service
        .key_for_activation(service.catalog().generation, "1")
        .unwrap();
    assert_ne!(old.reference, new.reference);
    assert_eq!(old.account_id, "1");
    assert_eq!(new.account_id, "2");
    assert!(matches!(
        service.copy_key(old.generation, "1", None),
        Err(CloudRelayError::StaleSession)
    ));
    assert_eq!(
        service
            .pinned_key(&old.reference, &old.model_base_url)
            .unwrap(),
        old.secret
    );
    assert!(service
        .pinned_key(&old.reference, "https://wrong.example.test")
        .is_err());
    service.unpin_key("claude:direct").unwrap();
    service.collect_unused_credentials();
    assert!(service
        .pinned_key(&old.reference, &old.model_base_url)
        .is_err());
}

#[tokio::test]
async fn cloudrelay_browser_pkce_callback_and_same_key_catalog() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    let flow = service.prepare_browser().await.unwrap();
    let query: HashMap<_, _> = flow.url.query_pairs().into_owned().collect();
    assert_eq!(query["scope"], "keys:export");
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(
        query["resource"],
        format!("{}/api/v1/desktop/keys", fixture.origin)
    );
    let redirect = &query["redirect_uri"];
    let state = &query["state"];
    let client = reqwest::Client::new();
    let response = client
        .get(format!("{redirect}?code=fixture-code&state=wrong"))
        .send();
    let valid = async {
        let invalid = response.await.unwrap();
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        assert!(invalid.text().await.unwrap().contains("登录链接无效"));
        client
            .get(format!("{redirect}?code=fixture-code&state={state}"))
            .send()
            .await
            .unwrap()
    };
    let (result, response) = tokio::join!(service.complete_browser(flow), valid);
    result.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-type"],
        "text/html; charset=utf-8"
    );
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    let html = response.text().await.unwrap();
    assert!(html.contains("CloudRelay") && html.contains("已收到授权"));
    assert!(html.contains("Authorization received") && html.contains("CR-Switch"));
    assert!(!html.contains("fixture-code") && !html.contains(state));
    assert!(!html.contains("{{"));
    assert_eq!(service.catalog().keys.len(), 205);
    assert!(!service.status().can_use_console);
    assert_eq!(
        service
            .console_request(
                service.status().generation,
                "1",
                "GET",
                "/user/profile",
                &json!({})
            )
            .await,
        Err(CloudRelayError::PermissionDenied)
    );
    assert!(!fixture.disk().contains("desktop-access"));
    assert!(!fixture.disk().contains("desktop-refresh"));
    drop(service);
    let restored = fixture.service();
    restored.restore().await;
    assert_eq!(restored.catalog().keys.len(), 205);
    restored.logout().await.unwrap();
    assert_eq!(fixture.mock.browser_revocations.load(Ordering::SeqCst), 1);
    assert!(restored.catalog().keys.is_empty());
}

#[tokio::test]
async fn cloudrelay_browser_denial_and_repeated_callback_show_distinct_pages() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    let flow = service.prepare_browser().await.unwrap();
    let query: HashMap<_, _> = flow.url.query_pairs().into_owned().collect();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let request = || {
        client
            .get(&query["redirect_uri"])
            .query(&[
                ("state", query["state"].as_str()),
                ("error", "access_denied"),
            ])
            .send()
    };
    let denied = request().await.unwrap();
    assert_eq!(denied.status(), StatusCode::OK);
    assert!(denied.text().await.unwrap().contains("授权已取消"));
    let repeated = request().await.unwrap();
    assert_eq!(repeated.status(), StatusCode::GONE);
    assert!(repeated.text().await.unwrap().contains("本次登录已结束"));
    assert!(matches!(
        service.complete_browser(flow).await,
        Err(CloudRelayError::BrowserDenied)
    ));
}

#[tokio::test]
async fn cloudrelay_browser_cancel_discards_an_unconsumed_attempt() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    let flow = service.prepare_browser().await.unwrap();
    assert_eq!(service.status().phase, CloudRelayPhase::BrowserPending);
    service.cancel_login();
    assert!(matches!(
        service.complete_browser(flow).await,
        Err(CloudRelayError::StaleSession)
    ));
    assert_eq!(service.status().phase, CloudRelayPhase::SignedOut);
}

#[tokio::test]
async fn cloudrelay_cursor_binding_tracks_the_reference_and_rechecks_expiry_before_copy() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    service
        .login_password("user@example.test", "fixture-password")
        .await
        .unwrap();
    let (catalog, _) = service.cursor_binding_catalog();
    let account = catalog.account.unwrap();
    let origin = service.account_origin();
    let id = super::providers::card_id(origin, &account.id, "1");
    let wrong_id = super::providers::card_id(origin, "other-account", "1");
    assert!(service.cursor_key_binding(&wrong_id, "1").is_err());
    assert!(matches!(
        service.copy_key(catalog.generation, "1", Some(&wrong_id)),
        Err(CloudRelayError::StaleSession)
    ));
    let original = service.cursor_key_binding(&id, "1").unwrap().1;
    let inactive_id = super::providers::card_id(origin, &account.id, "3");
    assert!(service.cursor_key_binding(&inactive_id, "3").is_err());
    assert!(matches!(
        service.copy_key(catalog.generation, "3", Some(&inactive_id)),
        Err(CloudRelayError::StaleSession)
    ));
    let revision = service.state().revision;
    let mut key = catalog.keys.into_iter().find(|key| key.id == "1").unwrap();
    let current = "fixture-unredacted-key-1-1";
    service
        .publish_catalog(revision, &account, vec![(key.clone(), current.into())])
        .unwrap();
    assert_eq!(service.cursor_key_binding(&id, "1").unwrap().1, original);
    service
        .publish_catalog(
            revision,
            &account,
            vec![(key.clone(), "rotated-fixture".into())],
        )
        .unwrap();
    let rotated = service.cursor_key_binding(&id, "1").unwrap().1;
    assert_ne!(rotated, original);
    assert_eq!(service.cursor_binding_catalog().1["1"], rotated);
    key.expires_at = Some("2000-01-01T00:00:00Z".into());
    service
        .publish_catalog(revision, &account, vec![(key, "rotated-fixture".into())])
        .unwrap();
    let (expired, versions) = service.cursor_binding_catalog();
    assert!(!versions.contains_key("1"));
    assert!(service.cursor_key_binding(&id, "1").is_err());
    assert!(matches!(
        service.copy_key(expired.generation, "1", Some(&id)),
        Err(CloudRelayError::StaleSession)
    ));
}

#[tokio::test]
async fn cloudrelay_explicit_console_consent_uses_desktop_routes_and_survives_refresh() {
    let fixture = Fixture::new().await;
    fixture.mock.console_enabled.store(true, Ordering::SeqCst);
    let service = fixture.service();
    let flow = service.prepare_browser().await.unwrap();
    let params: HashMap<_, _> = flow.url.query_pairs().into_owned().collect();
    assert_eq!(params["scope"], "keys:export keys:group console:manage");
    let redirect = format!(
        "{}?code=fixture-code&state={}",
        params["redirect_uri"], params["state"]
    );
    let (result, callback) = tokio::join!(service.complete_browser(flow), reqwest::get(redirect));
    result.unwrap();
    assert!(callback.unwrap().status().is_success());
    assert!(service.status().can_use_console);
    drop(service);
    let restored = fixture.service();
    restored.restore().await;
    assert!(restored.status().can_change_group);
    let profile = restored
        .console_request(
            restored.status().generation,
            "1",
            "GET",
            "/user/profile",
            &json!({}),
        )
        .await
        .unwrap();
    assert_eq!(profile["balance"], 12);
    assert!(!restored.status().can_read_group_status);
    assert_eq!(
        restored
            .console_request(
                restored.status().generation,
                "1",
                "GET",
                "/channel-monitors/group-status",
                &json!({"range":"24h"})
            )
            .await,
        Err(CloudRelayError::PermissionDenied)
    );
}

#[tokio::test]
async fn cloudrelay_group_editor_reads_only_the_scoped_availability_snapshot() {
    let fixture = Fixture::new().await;
    fixture.mock.group_only.store(true, Ordering::SeqCst);
    let service = fixture.service();
    let flow = service.prepare_browser().await.unwrap();
    let params: HashMap<_, _> = flow.url.query_pairs().into_owned().collect();
    assert_eq!(params["scope"], "keys:export keys:group");
    let redirect = format!(
        "{}?code=fixture-code&state={}",
        params["redirect_uri"], params["state"]
    );
    let (result, callback) = tokio::join!(service.complete_browser(flow), reqwest::get(redirect));
    result.unwrap();
    assert!(callback.unwrap().status().is_success());
    let status = service.status();
    assert!(status.can_change_group && !status.can_use_console);
    let path = "/channel-monitors/group-availability";
    let data = service
        .console_request(status.generation, "1", "GET", path, &json!({}))
        .await
        .unwrap();
    assert_eq!(data["groups"][0]["success_rate"], 0.0);
    fixture
        .mock
        .availability_missing
        .store(true, Ordering::SeqCst);
    assert_eq!(
        service
            .console_request(status.generation, "1", "GET", path, &json!({}))
            .await,
        Err(CloudRelayError::GroupAvailabilityUnavailable)
    );
    assert_eq!(service.status().phase, CloudRelayPhase::SignedIn);
    for (endpoint, query) in [
        (path, json!({"other":1})),
        ("/channel-monitors/group-status", json!({"range":"24h"})),
        ("/user/profile", json!({})),
        ("/usage", json!({})),
    ] {
        assert_eq!(
            service
                .console_request(status.generation, "1", "GET", endpoint, &query)
                .await,
            Err(CloudRelayError::PermissionDenied)
        );
    }
}

#[tokio::test]
async fn cloudrelay_user_route_metrics_are_limited_to_the_24h_snapshot() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    service
        .login_password("fixture@example.test", "fixture-password")
        .await
        .unwrap();
    let status = service.status();
    assert!(status.can_read_group_status);
    let path = "/channel-monitors/group-status";
    let snapshot = service
        .console_request(status.generation, "1", "GET", path, &json!({"range":"24h"}))
        .await
        .unwrap();
    assert_eq!(snapshot["groups"][0]["output_tps"], 68.2);
    for query in [
        json!({}),
        json!({"range":"90m"}),
        json!({"range":"24h", "group_id":7}),
    ] {
        assert_eq!(
            service
                .console_request(status.generation, "1", "GET", path, &query)
                .await,
            Err(CloudRelayError::InvalidResponse)
        );
    }
    assert_eq!(
        service
            .console_request(status.generation, "2", "GET", path, &json!({"range":"24h"}))
            .await,
        Err(CloudRelayError::StaleSession)
    );
}

#[tokio::test]
async fn cloudrelay_registration_creates_scoped_console_session() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    service
        .register(&json!({"email":"fixture@example.test", "password":"fixture-password"}))
        .await
        .unwrap();
    let generation = service.status().generation;
    assert!(service.status().can_use_console);
    let profile = service
        .console_request(generation, "1", "GET", "/user/profile", &json!({}))
        .await
        .unwrap();
    assert_eq!(profile["balance"], 7);
    assert!(!fixture.disk().contains("fixture-password"));
    assert_eq!(
        service
            .console_request(generation, "2", "GET", "/user/profile", &json!({}))
            .await,
        Err(CloudRelayError::StaleSession)
    );
    assert_eq!(
        service
            .public_request("GET", "/user/profile", &json!({}))
            .await,
        Err(CloudRelayError::UntrustedEndpoint)
    );
    service.logout().await.unwrap();
    assert_eq!(
        service
            .console_request(generation, "1", "GET", "/user/profile", &json!({}))
            .await,
        Err(CloudRelayError::StaleSession)
    );
}

#[tokio::test]
#[serial_test::serial(cursor_agent_session)]
async fn cursor_agent_rejects_a_changed_account_even_with_the_same_cloudrelay_key_id() {
    use crate::{database::Database, services::cursor_agent, AppState, AppType};
    let fixture = Fixture::new().await;
    let mut state = AppState::new(Arc::new(Database::memory().unwrap()));
    state.cloudrelay = Arc::new(fixture.service());
    let service = &state.cloudrelay;
    let mut previous = None;
    for account in [1, 2] {
        fixture.mock.account.store(account, Ordering::SeqCst);
        service
            .login_password("user@example.test", "fixture-password")
            .await
            .unwrap();
        // Keep the trusted model endpoint constant while the local login fixture changes
        // accounts. No request to a model service is needed to validate an Agent profile.
        let host = "https://relay.example.test";
        {
            let mut current = service.state();
            current.capabilities.model_base_url = Some(host.into());
            current.device.snapshot.as_mut().unwrap().model_base_url = Some(host.into());
        }
        if let Some(old) = previous.take() {
            assert!(cursor_agent::save(&state, old).is_err());
        }
        let id = super::providers::card_id(service.account_origin(), &account.to_string(), "1");
        let mut card: crate::provider::Provider = serde_json::from_value(json!({
            "id":id,"name":"Managed card","meta":{"cloudrelay":{"keyId":"1"}},
            "settingsConfig":{"baseUrl":format!("{host}/v1"),"upstreamProtocol":"responses","model":"fixture"}
        })).unwrap();
        state.db.save_provider(&AppType::Cursor, &card).unwrap();
        let profile: cursor_agent::Profile = serde_json::from_value(json!({
            "revision":account-1, "control":"native", "strategy":"manual", "retries":1,
            "rows":[{"id":"","providerId":id,"model":"fixture","auto":false,"slotIds":["primary"]}]
        }))
        .unwrap();
        let saved = cursor_agent::save(&state, profile).unwrap();
        card.settings_config["baseUrl"] = json!("https://different.example.test/v1");
        state.db.save_provider(&AppType::Cursor, &card).unwrap();
        assert!(cursor_agent::save(&state, saved.clone()).is_err());
        card.settings_config["baseUrl"] = json!(format!("{host}/v1"));
        state.db.save_provider(&AppType::Cursor, &card).unwrap();
        previous = Some(saved);
        service.logout().await.unwrap();
    }
}
