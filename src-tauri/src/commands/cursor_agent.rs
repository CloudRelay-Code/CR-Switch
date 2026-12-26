use crate::{services::cursor_agent as agent, AppState};
use tauri::{AppHandle, State};

#[tauri::command]
pub(crate) async fn cursor_agent_load(
    state: State<'_, AppState>,
) -> Result<Option<agent::Profile>, String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || agent::load(&state))
        .await
        .map_err(|_| "cursorAgentProfile")?
}

#[tauri::command]
pub(crate) async fn cursor_agent_save(
    app: AppHandle,
    state: State<'_, AppState>,
    profile: agent::Profile,
) -> Result<agent::Profile, String> {
    let state = state.inner().clone();
    if let Some(id) = profile.group_provider() {
        crate::services::cursor_tools::discover_agent_group(&app, &state, id).await;
    }
    tokio::task::spawn_blocking(move || agent::save(&state, profile))
        .await
        .map_err(|_| "cursorAgentProfile")?
}

#[tauri::command]
pub(crate) async fn cursor_agent_start(
    app: AppHandle,
    state: State<'_, AppState>,
    revision: u64,
    client: Option<String>,
) -> Result<agent::Status, String> {
    agent::start(app, state.inner().clone(), revision, client).await
}

#[tauri::command]
pub(crate) async fn cursor_agent_stop() -> Result<(), String> {
    agent::shutdown().await;
    Ok(())
}

#[tauri::command]
pub(crate) async fn cursor_agent_status() -> Result<agent::Status, String> {
    tokio::task::spawn_blocking(agent::status_with_clients)
        .await
        .map_err(|_| "cursorAgentLaunch".into())
}

#[tauri::command]
pub(crate) async fn cursor_agent_recent() -> Result<Vec<agent::Record>, String> {
    tokio::task::spawn_blocking(agent::recent)
        .await
        .map_err(|_| "cursorAgentJournal")?
}

#[tauri::command]
pub(crate) async fn cursor_agent_clear() -> Result<(), String> {
    tokio::task::spawn_blocking(agent::clear)
        .await
        .map_err(|_| "cursorAgentJournal")?
}
