use tauri::{AppHandle, Emitter, State};

use crate::app_config::AppType;
use crate::services::cloudrelay::{
    providers, provision, CloudRelayError, CloudRelayGroup, CloudRelayStatus,
};
use crate::store::AppState;

#[tauri::command]
pub async fn cloudrelay_get_provider_models(
    state: State<'_, AppState>,
    app: String,
    provider_id: String,
) -> Result<Vec<crate::services::model_fetch::FetchedModel>, String> {
    let app = app.parse::<AppType>()?;
    providers::editor_models(state.inner(), &app, &provider_id)
        .await
        .map_err(|error| error.to_string())
}

pub(crate) fn public_status(state: &AppState) -> CloudRelayStatus {
    let mut status = state.cloudrelay.status();
    let catalog = state.cloudrelay.catalog();
    if status.generation == catalog.generation && !status.keys.is_empty() {
        let routing_flags = crate::mode::current::proxy_flags(AppType::ALL);
        // 读取失败时保留未知，只有成功读取且没有绑定时才返回空列表。
        let placed_apps = providers::placed_apps_by_provider().ok();
        for key in &mut status.keys {
            key.provider_id = catalog.account.as_ref().map(|account| {
                providers::card_id(state.cloudrelay.account_origin(), &account.id, &key.id)
            });
            key.used_by_apps = key
                .provider_id
                .as_ref()
                .zip(placed_apps.as_ref())
                .map(|(id, apps)| apps.get(id).cloned().unwrap_or_default());
            key.clients = providers::key_compatibility(state, &catalog, key, routing_flags);
        }
    }
    status
}

async fn reconcile(state: &AppState) -> CloudRelayStatus {
    let mut status = if providers::reconcile(state).await.is_err() {
        let mut status = public_status(state);
        if status.error.is_none() {
            status.error = Some(CloudRelayError::SyncFailed);
        }
        return status;
    } else {
        public_status(state)
    };
    if status.phase == crate::services::cloudrelay::CloudRelayPhase::Checking {
        status.syncing = true;
    }
    status
}

fn notify(app: &AppHandle) {
    let _ = app.emit("cloudrelay-status-changed", ());
}

#[tauri::command]
pub async fn cloudrelay_get_status(state: State<'_, AppState>) -> Result<CloudRelayStatus, String> {
    if state.cloudrelay.restore().await {
        return Ok(reconcile(state.inner()).await);
    }
    Ok(public_status(state.inner()))
}

#[tauri::command]
pub async fn cloudrelay_acknowledge_startup_prompt(
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.cloudrelay.acknowledge_startup_prompt();
    Ok(())
}

#[tauri::command]
pub async fn cloudrelay_login_password(
    state: State<'_, AppState>,
    email: String,
    password: String,
) -> Result<CloudRelayStatus, String> {
    state
        .cloudrelay
        .login_password(&email, &password)
        .await
        .map_err(|error| error.to_string())?;
    if state.cloudrelay.catalog().account.is_some() {
        Ok(reconcile(state.inner()).await)
    } else {
        Ok(public_status(state.inner()))
    }
}

#[tauri::command]
pub async fn cloudrelay_verify_totp(
    state: State<'_, AppState>,
    totp_code: String,
) -> Result<CloudRelayStatus, String> {
    state
        .cloudrelay
        .verify_totp(&totp_code)
        .await
        .map_err(|error| error.to_string())?;
    Ok(reconcile(state.inner()).await)
}

#[tauri::command]
pub async fn cloudrelay_start_browser_login(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<CloudRelayStatus, String> {
    let flow = state
        .cloudrelay
        .prepare_browser()
        .await
        .map_err(|error| error.to_string())?;
    if crate::host_open::open_url(&app, flow.url.as_str()).is_err() {
        state.cloudrelay.browser_open_failed(flow.revision);
        return Err(CloudRelayError::BrowserUnavailable.to_string());
    }
    let pending = public_status(state.inner());
    let state = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        if state.cloudrelay.complete_browser(flow).await.is_ok() {
            let _ = reconcile(&state).await;
        }
        notify(&app);
    });
    Ok(pending)
}

#[tauri::command]
pub async fn cloudrelay_cancel_login(
    state: State<'_, AppState>,
) -> Result<CloudRelayStatus, String> {
    state.cloudrelay.cancel_login();
    Ok(public_status(state.inner()))
}

#[tauri::command]
pub async fn cloudrelay_sync_keys(state: State<'_, AppState>) -> Result<CloudRelayStatus, String> {
    let result = state.cloudrelay.sync_keys().await;
    if result.is_ok() || state.cloudrelay.catalog().account.is_none() {
        Ok(reconcile(state.inner()).await)
    } else {
        Ok(public_status(state.inner()))
    }
}

#[tauri::command]
pub async fn cloudrelay_prepare_route(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    app: String,
    account_id: String,
    generation: u64,
) -> Result<CloudRelayStatus, String> {
    let app = app
        .parse::<AppType>()
        .map_err(|_| CloudRelayError::InvalidResponse.to_string())?;
    let result = provision::prepare(state.inner(), &app, &account_id, generation).await;
    notify(&app_handle);
    let generation = result.map_err(|error| error.to_string())?;
    let status = public_status(state.inner());
    if status.generation != generation
        || status
            .account
            .as_ref()
            .is_none_or(|account| account.id != account_id)
    {
        return Err(CloudRelayError::StaleSession.to_string());
    }
    Ok(status)
}

#[tauri::command]
pub async fn cloudrelay_list_key_groups(
    state: State<'_, AppState>,
    generation: u64,
    key_id: String,
) -> Result<Vec<CloudRelayGroup>, String> {
    state
        .cloudrelay
        .available_groups(generation, &key_id)
        .await
        .map_err(|error| error.to_string())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupChangeResult {
    status: CloudRelayStatus,
    synchronized: bool,
}

#[tauri::command]
pub async fn cloudrelay_change_key_group(
    state: State<'_, AppState>,
    generation: u64,
    key_id: String,
    group_id: String,
) -> Result<GroupChangeResult, String> {
    let refreshed = state
        .cloudrelay
        .change_group(generation, &key_id, &group_id)
        .await
        .map_err(|error| error.to_string())?;
    let status = if refreshed {
        reconcile(state.inner()).await
    } else {
        public_status(state.inner())
    };
    let synchronized = refreshed
        && status.error.is_none()
        && status
            .keys
            .iter()
            .any(|key| key.id == key_id && key.group_id.as_deref() == Some(group_id.as_str()));
    Ok(GroupChangeResult {
        status,
        synchronized,
    })
}

#[tauri::command]
pub async fn cloudrelay_switch_account(
    app: AppHandle,
    state: State<'_, AppState>,
    generation: u64,
    account_id: Option<String>,
) -> Result<CloudRelayStatus, String> {
    state
        .cloudrelay
        .switch_account(generation, account_id.as_deref())
        .await
        .map_err(|error| error.to_string())?;
    let status = reconcile(state.inner()).await;
    notify(&app);
    Ok(status)
}

#[tauri::command]
pub async fn cloudrelay_forget_account(
    app: AppHandle,
    state: State<'_, AppState>,
    generation: u64,
    account_id: String,
) -> Result<CloudRelayStatus, String> {
    let result = state
        .cloudrelay
        .forget_account(generation, &account_id)
        .await;
    notify(&app);
    result.map_err(|error| error.to_string())?;
    Ok(public_status(state.inner()))
}

#[tauri::command]
pub async fn cloudrelay_logout(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<CloudRelayStatus, String> {
    let _ = state.cloudrelay.logout().await;
    let status = reconcile(state.inner()).await;
    notify(&app);
    Ok(status)
}

#[tauri::command]
pub async fn cloudrelay_copy_key(
    state: State<'_, AppState>,
    generation: u64,
    key_id: String,
    cursor_provider_id: Option<String>,
) -> Result<(), String> {
    let cloudrelay = state.cloudrelay.clone();
    tauri::async_runtime::spawn_blocking(move || {
        cloudrelay.copy_key(generation, &key_id, cursor_provider_id.as_deref())
    })
    .await
    .map_err(|_| CloudRelayError::ClipboardUnavailable.to_string())?
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn cloudrelay_console_request(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: String,
    generation: u64,
    method: String,
    path: String,
    data: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let response = state
        .cloudrelay
        .console_request(generation, &account_id, &method, &path, &data)
        .await;
    if matches!(
        response,
        Err(CloudRelayError::StaleSession
            | CloudRelayError::SessionExpired
            | CloudRelayError::RefreshUncertain)
    ) {
        notify(&app);
    }
    response.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn cloudrelay_public_request(
    state: State<'_, AppState>,
    method: String,
    path: String,
    data: serde_json::Value,
) -> Result<serde_json::Value, String> {
    state
        .cloudrelay
        .public_request(&method, &path, &data)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn cloudrelay_register(
    app: AppHandle,
    state: State<'_, AppState>,
    data: serde_json::Value,
) -> Result<(), String> {
    let result = provision::register(state.inner(), &data).await;
    notify(&app);
    result.map_err(|error| error.to_string())
}
