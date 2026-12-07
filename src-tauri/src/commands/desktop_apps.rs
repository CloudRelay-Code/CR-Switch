use crate::services::desktop_apps::{
    self, DesktopAction, DesktopAppId, DesktopStatus, NativeDesktopAction, NativeDesktopStatus,
    Operation,
};

#[tauri::command]
pub(crate) async fn get_desktop_app_status(
    id: DesktopAppId,
    force: bool,
    local_only: Option<bool>,
) -> Result<DesktopStatus, String> {
    Ok(desktop_apps::get_status(id, force, local_only.unwrap_or(false)).await)
}

#[tauri::command]
pub(crate) async fn start_desktop_app_action(
    app: tauri::AppHandle,
    id: DesktopAppId,
    action: DesktopAction,
    installation_id: Option<String>,
    expected_version: Option<String>,
) -> Result<Operation, String> {
    desktop_apps::start_action(app, id, action, installation_id, expected_version)
}

#[tauri::command]
pub(crate) async fn continue_desktop_app_action(operation_id: String) -> Result<Operation, String> {
    desktop_apps::continue_action(&operation_id)
}

#[tauri::command]
pub(crate) async fn get_codex_desktop_status(
    installation_id: String,
) -> Result<NativeDesktopStatus, String> {
    desktop_apps::native_status(installation_id).await
}

#[tauri::command]
pub(crate) async fn open_native_codex_desktop(
    installation_id: String,
) -> Result<NativeDesktopStatus, String> {
    desktop_apps::native_action(installation_id, NativeDesktopAction::Open).await
}

#[tauri::command]
pub(crate) async fn restart_codex_desktop(
    installation_id: String,
) -> Result<NativeDesktopStatus, String> {
    desktop_apps::native_action(installation_id, NativeDesktopAction::Restart).await
}
