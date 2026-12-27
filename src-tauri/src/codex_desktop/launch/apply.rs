use super::*;
use crate::services::desktop_apps::prepare_selected;
use tauri::Manager;

#[tauri::command]
pub(crate) async fn apply_codex_desktop(
    window: tauri::WebviewWindow,
    installation_id: String,
    expected_instance: Option<String>,
) -> Result<Connection, String> {
    if window.label() != "main" {
        return Err("Open CR-Switch to manage the desktop.".into());
    }
    let id = installation_id;
    validate_installation_id(&id)?;
    let app = window.app_handle().clone();
    let guard = acquire_codex_action()?;
    management().check_target(&id)?;
    let managed = managed_launch(&crate::settings::get_settings());
    let selected = id.clone();
    let (guard, mut host) = tokio::task::spawn_blocking(move || {
        prepare_selected(&selected, expected_instance.as_deref()).map(|host| (guard, host))
    })
    .await
    .map_err(|e| e.to_string())??;
    let idle = {
        let mut state = management();
        let idle = state.retire(&id)?;
        crs_codex_connect::set_desktop_port(None);
        idle
    };
    let _ = app.emit("codex-desktop-connection", &idle);

    if let Some(record) = Instance::read().filter(|r| r.installation_id == id) {
        let released = async {
            while verified_socket(&host.installation, &record, None).await? {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Ok::<_, String>(())
        };
        tokio::time::timeout(Duration::from_secs(5), released)
            .await
            .map_err(|_| "The previous desktop port has not been released.")??;
    }
    crate::codex_desktop::enhancements::before_launch().await?;
    let selected = id.clone();
    let (guard, installation) = tokio::task::spawn_blocking(move || {
        host.verify_stopped(&selected)?;
        if !managed {
            host.open_ordinary()?;
        }
        Ok::<_, String>((guard, host.installation))
    })
    .await
    .map_err(|e| e.to_string())??;
    if !managed {
        return Ok(idle);
    }

    crate::codex_desktop::configure_connect_host(Some(installation.app_dir.clone()));
    let instance = activate::start(&installation, &id).await?;
    await_connection(app, id, installation, instance, guard).await
}

async fn await_connection(
    app: AppHandle,
    id: String,
    installation: CodexInstallation,
    instance: Instance,
    guard: CodexActionGuard,
) -> Result<Connection, String> {
    let (starting, session) = management().begin(&id, false);
    let Session {
        generation,
        mut focus,
    } = session.ok_or("Codex is already connecting")?;
    let _ = app.emit("codex-desktop-connection", starting);
    let (reply, result) = oneshot::channel();
    tauri::async_runtime::spawn(async move {
        let mut launch = Launch {
            guard: Some(guard),
            reply: Some(reply),
        };
        let end = maintain(
            &app,
            generation,
            &mut focus,
            installation,
            instance,
            &mut launch,
        )
        .await;
        launch.complete(finish(&app, generation, end));
    });
    result
        .await
        .map_err(|_| "The Codex connection worker stopped.")?
}
