use crate::{services::cursor, AppState, AppType, Provider};
use tauri::State;

#[tauri::command]
pub async fn cursor_add_backup_key(
    state: State<'_, AppState>,
    provider_id: String,
    label: String,
    api_key: String,
) -> Result<String, String> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        cursor::add_backup(&db, &provider_id, &label, &api_key).map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "cursorSaveFailed".to_owned())?
}

#[tauri::command]
pub async fn cursor_remove_backup_key(
    state: State<'_, AppState>,
    provider_id: String,
    slot_id: String,
) -> Result<(), String> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        cursor::remove_backup(&db, &provider_id, &slot_id).map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "cursorSaveFailed".to_owned())?
}

#[tauri::command]
pub async fn cursor_save_provider(
    state: State<'_, AppState>,
    mut provider: Provider,
    api_key: Option<String>,
) -> Result<(), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if !provider.settings_config.is_object() {
            return Err("cursorInvalidCard".to_string());
        }
        if let Some(key) = api_key {
            provider.settings_config["apiKey"] = serde_json::Value::String(key);
        }
        let original = state
            .db
            .get_provider_by_id(&provider.id, &AppType::Cursor)
            .map_err(|e| e.to_string())?
            .map(|p| p.id);
        cursor::save_provider(&state, provider, original.as_deref())
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "cursorSaveFailed".to_string())?
}

#[tauri::command]
pub async fn cursor_copy_provider_key(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<(), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let card = state
            .db
            .get_provider_by_id(&provider_id, &AppType::Cursor)
            .map_err(|e| e.to_string())?
            .ok_or("cursorCardNotFound")?;
        let key = cursor::authorized_key(&state, &card, "primary").map_err(|e| e.to_string())?;
        cursor::copy_to_clipboard(key).map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "clipboardUnavailable".to_string())?
}
