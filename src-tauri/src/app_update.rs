use serde::Serialize;
use std::time::{Duration, Instant};
use tauri::ipc::Channel;
use tauri::utils::{config::BundleType, platform::bundle_type};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::Mutex;

const STATUS_EVENT: &str = "app-update-status";
const KR_DOWNLOAD_HOST: &str = "cr-switch-download.cloudrelay.cn";

fn mirror_download_url(source: &reqwest::Url) -> Option<reqwest::Url> {
    if source.scheme() != "https"
        || source.host_str() != Some("downloads.vpsairobot.com")
        || source.port().is_some()
        || !source.path().starts_with("/cr-switch/releases/")
    {
        return None;
    }
    let mut mirror = source.clone();
    mirror.set_host(Some(KR_DOWNLOAD_HOST)).ok()?;
    Some(mirror)
}

#[derive(Default)]
pub struct AppUpdates {
    checking: Mutex<()>,
    installing: Mutex<()>,
    version: std::sync::Mutex<Option<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateStatus {
    version: Option<String>,
    can_install: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "stage")]
pub enum InstallProgress {
    Downloading { downloaded: u64, total: Option<u64> },
    Installing,
}

fn can_install() -> bool {
    if cfg!(debug_assertions)
        || crate::commands::portable_mode()
        || std::env::var_os("FLATPAK_ID").is_some()
    {
        return false;
    }
    match bundle_type() {
        Some(BundleType::AppImage) => std::env::var_os("APPIMAGE").is_some(),
        Some(
            BundleType::Msi
            | BundleType::Nsis
            | BundleType::App
            | BundleType::Deb
            | BundleType::Rpm,
        ) => true,
        _ => false,
    }
}

#[tauri::command]
pub fn get_app_update_status(updates: State<'_, AppUpdates>) -> AppUpdateStatus {
    use crate::sync_utils::MutexExt;
    AppUpdateStatus {
        version: updates.version.lock_recover().clone(),
        can_install: can_install(),
    }
}

async fn check(app: &AppHandle) -> Result<Option<Update>, String> {
    use crate::sync_utils::MutexExt;
    let updates = app.state::<AppUpdates>();
    let _checking = updates.checking.lock().await;
    let update = app
        .updater_builder()
        .timeout(Duration::from_secs(25))
        .configure_client(|client| {
            client
                .connect_timeout(Duration::from_secs(4))
                .read_timeout(Duration::from_secs(15))
        })
        .build()
        .map_err(|error| error.to_string())?
        .check()
        .await
        .map_err(|error| error.to_string())?;

    let version = update.as_ref().map(|update| update.version.clone());
    let previous = std::mem::replace(&mut *updates.version.lock_recover(), version.clone());
    if previous != version {
        let _ = app.emit(
            STATUS_EVENT,
            AppUpdateStatus {
                version,
                can_install: can_install(),
            },
        );
    }
    Ok(update)
}

#[tauri::command]
pub async fn check_app_update(app: AppHandle) -> Result<AppUpdateStatus, String> {
    check(&app).await?;
    Ok(get_app_update_status(app.state()))
}

pub fn start_background_checks(app: AppHandle) {
    if cfg!(debug_assertions) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(10)).await;
        loop {
            if let Err(error) = check(&app).await {
                log::warn!("CR-Switch update check failed: {error}");
            }
            tokio::time::sleep(Duration::from_secs(6 * 60 * 60)).await;
        }
    });
}

async fn download_update(
    update: &Update,
    progress: &Channel<InstallProgress>,
) -> Result<Vec<u8>, String> {
    let mut downloaded = 0_u64;
    let mut last_progress = Instant::now();
    let _ = progress.send(InstallProgress::Downloading {
        downloaded,
        total: None,
    });
    update
        .download(
            |chunk_size, total| {
                downloaded += chunk_size as u64;
                if last_progress.elapsed() >= Duration::from_millis(200) {
                    let _ = progress.send(InstallProgress::Downloading { downloaded, total });
                    last_progress = Instant::now();
                }
            },
            || {},
        )
        .await
        .map_err(|error| error.to_string())
}

async fn download_with_fallback(
    update: &mut Update,
    progress: &Channel<InstallProgress>,
) -> Result<Vec<u8>, String> {
    if let Some(mirror) = mirror_download_url(&update.download_url) {
        let r2 = std::mem::replace(&mut update.download_url, mirror);
        let result = download_update(update, progress).await;
        update.download_url = r2;
        match result {
            Ok(bytes) => return Ok(bytes),
            Err(error) => log::warn!("KR update download failed, retrying R2: {error}"),
        }
    }
    download_update(update, progress).await
}

#[tauri::command]
pub async fn install_app_update(
    app: AppHandle,
    version: String,
    progress: Channel<InstallProgress>,
) -> Result<bool, String> {
    if !can_install() {
        return Err("This installation does not support in-app updates".into());
    }
    let updates = app.state::<AppUpdates>();
    let _installing = updates
        .installing
        .try_lock()
        .map_err(|_| "An update is already being installed")?;

    // Check again so a newer or withdrawn release cannot replace the one the user chose.
    let Some(mut update) = check(&app)
        .await?
        .filter(|update| update.version == version)
    else {
        return Ok(false);
    };
    update.timeout = Some(Duration::from_secs(15 * 60));
    let bytes = download_with_fallback(&mut update, &progress).await?;
    let _ = progress.send(InstallProgress::Installing);

    // Windows starts msiexec and exits inside the plugin. Stop the bundled
    // gateway and release the single-instance lock before MSI replaces the files.
    #[cfg(target_os = "windows")]
    {
        crate::save_window_state_before_exit(&app);
        crate::cleanup_before_exit(&app).await;
        crate::remove_tray_icon_before_exit(&app);
        crate::destroy_single_instance_lock(&app);
    }

    tokio::task::spawn_blocking(move || update.install(bytes))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;

    // macOS and Linux return after replacing the installation.
    #[cfg(not(target_os = "windows"))]
    {
        crate::save_window_state_before_exit(&app);
        crate::cleanup_before_exit(&app).await;
        crate::restart_process(&app);
    }
    #[cfg(target_os = "windows")]
    Ok(true)
}
