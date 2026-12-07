use crate::{services::cursor_tools as tools, AppState};
use tauri::{AppHandle, State};
type Reply = Result<tools::ModelState, String>;

#[tauri::command]
pub async fn cursor_model_tools_state(
    app: AppHandle,
    state: State<'_, AppState>,
    provider_id: String,
) -> Reply {
    tools::catalog(&app, &state, &provider_id, None, false, false)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn cursor_model_catalog(
    app: AppHandle,
    state: State<'_, AppState>,
    provider_id: String,
    version: String,
    force: bool,
    batch: String,
) -> Reply {
    tools::fetch_catalog(&app, &state, &provider_id, &version, force, &batch)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn cursor_probe_models(
    app: AppHandle,
    state: State<'_, AppState>,
    provider_id: String,
    version: String,
    batch: String,
    models: Vec<String>,
) -> Reply {
    tools::probe(&app, &state, &provider_id, &version, &batch, models)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub fn cursor_cancel_probe(provider_id: String, batch: String) -> Result<(), String> {
    tools::cancel(&provider_id, &batch).map_err(|e| e.to_string())
}
#[tauri::command]
pub fn cursor_set_model_enabled(
    state: State<'_, AppState>,
    provider_id: String,
    version: String,
    model: String,
    enabled: bool,
) -> Reply {
    tools::set_enabled(&state, &provider_id, &version, &model, enabled).map_err(|e| e.to_string())
}
#[tauri::command]
pub fn cursor_set_auto_disable(
    state: State<'_, AppState>,
    provider_id: String,
    enabled: bool,
) -> Reply {
    tools::set_auto_disable(&state, &provider_id, enabled).map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn cursor_save_model(
    app: AppHandle,
    state: State<'_, AppState>,
    provider_id: String,
    version: String,
    model: String,
    configured_window: u32,
) -> Reply {
    tools::save_model(&state, &provider_id, &version, &model, configured_window)
        .map_err(|e| e.to_string())?;
    tools::saved_model_state(&app, &state, &provider_id, &model)
        .await
        .map_err(|e| e.to_string())
}
