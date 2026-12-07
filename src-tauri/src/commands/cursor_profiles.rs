use crate::database::cursor_profiles::{
    CursorProfileDraft, ParsedProfile, ProfileBinding, ProfileDirectory,
};
use crate::services::cursor_tools::run_helper;
use crate::store::AppState;
use serde_json::{json, Value};
use tauri::{AppHandle, State};

const MAX_BYTES: usize = 1 << 20;
async fn parse(app: &AppHandle, content: &str) -> Result<ParsedProfile, String> {
    if content.len() > MAX_BYTES {
        return Err("profile_too_large".into());
    }
    if content.starts_with("SQLite format 3") {
        return Err("profile_database_archive".into());
    }
    let reply = run_helper(app, "preview", Value::String(content.to_owned()))
        .await
        .map_err(|e| e.to_string())?;
    if let Some(code) = reply["errorCode"].as_str() {
        return Err(match code {
            "profile_too_large"
            | "profile_database_archive"
            | "profile_account_archive"
            | "profile_contains_credentials"
            | "profile_unsupported_version"
            | "profile_unsafe_endpoint"
            | "profile_invalid_policy" => code,
            _ => "profile_invalid_envelope",
        }
        .into());
    }
    serde_json::from_value(reply).map_err(|_| "cursorProfileInvalidHelper".into())
}
#[tauri::command]
pub async fn cursor_preview_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    content: String,
) -> Result<Value, String> {
    let parsed = parse(&app, &content).await?;
    let candidates = state
        .db
        .cursor_profile_candidates(&ProfileDirectory::local(&state.cloudrelay))
        .map_err(|e| e.to_string())?;
    let mut result = json!(parsed);
    result["candidates"] = json!(candidates);
    Ok(result)
}
#[tauri::command]
pub async fn cursor_save_profile_draft(
    app: AppHandle,
    state: State<'_, AppState>,
    content: String,
    bindings: Vec<ProfileBinding>,
    include_routing: bool,
) -> Result<CursorProfileDraft, String> {
    let parsed = parse(&app, &content).await?;
    state
        .db
        .save_cursor_profile_draft(&parsed, &bindings, include_routing, || {
            ProfileDirectory::local(&state.cloudrelay)
        })
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub fn cursor_list_profile_drafts(
    state: State<'_, AppState>,
) -> Result<Vec<CursorProfileDraft>, String> {
    state.db.cursor_profile_drafts().map_err(|e| e.to_string())
}
