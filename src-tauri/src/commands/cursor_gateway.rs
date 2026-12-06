use crate::services::cursor_gateway::{self as gateway, Gateway, Selection};
use crate::AppState;
use serde_json::Value;
use std::collections::BTreeMap;
use tauri::State;

#[tauri::command]
pub(crate) fn cursor_gateway_list(state: State<'_, AppState>) -> Result<Vec<Gateway>, String> {
    gateway::list(&state).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn cursor_gateway_connect(
    state: State<'_, AppState>,
    address: String,
    name: String,
    admin_token: String,
    chat_token: Option<String>,
) -> Result<Gateway, String> {
    gateway::connect(&state, address, name, admin_token, chat_token)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn cursor_gateway_disconnect(
    state: State<'_, AppState>,
    gateway_id: String,
) -> Result<(), String> {
    gateway::disconnect(&state, &gateway_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn cursor_gateway_copy_chat(
    state: State<'_, AppState>,
    gateway_id: String,
) -> Result<(), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        gateway::copy_chat(&state, &gateway_id).map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "clipboardUnavailable".to_owned())?
}

#[tauri::command]
pub(crate) async fn cursor_gateway_metadata(
    state: State<'_, AppState>,
    gateway_id: String,
    kind: String,
    filter: Option<BTreeMap<String, String>>,
) -> Result<Value, String> {
    gateway::metadata(&state, &gateway_id, &kind, filter)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub(crate) async fn cursor_gateway_balance(
    state: State<'_, AppState>,
    gateway_id: String,
    provider_id: String,
    model: String,
    slot_id: String,
) -> Result<Value, String> {
    gateway::balance(&state, &gateway_id, &provider_id, &model, &slot_id)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub(crate) async fn cursor_gateway_preview_route(
    state: State<'_, AppState>,
    gateway_id: String,
    model: String,
) -> Result<Value, String> {
    gateway::preview_route(&state, &gateway_id, &model)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub(crate) async fn cursor_gateway_prepare(
    state: State<'_, AppState>,
    gateway_id: String,
    selections: Vec<Selection>,
    policy: Option<Value>,
    draft_id: Option<String>,
) -> Result<Value, String> {
    gateway::prepare(&state, &gateway_id, selections, policy, draft_id)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub(crate) async fn cursor_gateway_publish(
    state: State<'_, AppState>,
    gateway_id: String,
    operation_id: String,
) -> Result<Value, String> {
    gateway::publish(&state, &gateway_id, &operation_id)
        .await
        .map_err(|e| e.to_string())
}
