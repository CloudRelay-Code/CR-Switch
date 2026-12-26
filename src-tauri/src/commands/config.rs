use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::app_config::AppType;
use crate::codex_config;
use crate::config::{self, ConfigStatus};
use crate::store::AppState;

use std::str::FromStr;

#[tauri::command]
pub async fn get_config_status(
    state: State<'_, AppState>,
    app: String,
) -> Result<ConfigStatus, String> {
    match AppType::from_str(&app)? {
        AppType::Claude => Ok(config::get_claude_config_status()),
        AppType::Cursor => Err(crate::services::provider::cursor_manual_setup_error().to_string()),
        AppType::ClaudeDesktop => {
            let status = crate::claude_desktop_config::get_status(
                state.db.as_ref(),
                state.proxy_service.is_running().await,
            )?;
            Ok(ConfigStatus {
                exists: status.configured,
                path: status.config_library_path.unwrap_or_default(),
            })
        }
        AppType::Codex => {
            let auth_path = codex_config::get_codex_auth_path();
            let config_text = codex_config::read_codex_config_text().unwrap_or_default();
            let exists = auth_path.exists() || !config_text.trim().is_empty();
            let path = codex_config::get_codex_config_dir()
                .to_string_lossy()
                .to_string();

            Ok(ConfigStatus { exists, path })
        }
        AppType::Gemini => {
            let env_path = crate::gemini_config::get_gemini_env_path();
            let exists = env_path.exists();
            let path = crate::gemini_config::get_gemini_dir()
                .to_string_lossy()
                .to_string();

            Ok(ConfigStatus { exists, path })
        }
        AppType::GrokBuild => {
            let config_path = crate::grok_config::get_grok_config_path();
            let exists = config_path.exists();
            let path = crate::grok_config::get_grok_config_dir()
                .to_string_lossy()
                .to_string();

            Ok(ConfigStatus { exists, path })
        }
        AppType::OpenCode => {
            let config_path = crate::opencode_config::get_opencode_config_path()?;
            let exists = config_path.try_exists().map_err(|e| e.to_string())?;
            let path = crate::opencode_config::get_opencode_dir()
                .to_string_lossy()
                .to_string();

            Ok(ConfigStatus { exists, path })
        }
        AppType::OpenClaw => {
            let config_path = crate::openclaw_config::get_openclaw_config_path();
            let exists = config_path.exists();
            let path = crate::openclaw_config::get_openclaw_dir()
                .to_string_lossy()
                .to_string();

            Ok(ConfigStatus { exists, path })
        }
        AppType::Hermes => {
            let config_path = crate::hermes_config::get_hermes_config_path();
            let exists = config_path.exists();
            let path = crate::hermes_config::get_hermes_dir()
                .to_string_lossy()
                .to_string();

            Ok(ConfigStatus { exists, path })
        }
        AppType::Dsh => {
            let file = crate::dsh_config::config_path();
            Ok(ConfigStatus {
                exists: file.exists(),
                path: file.to_string_lossy().to_string(),
            })
        }
        AppType::Kimi => {
            let file = crate::kimi_config::config_path();
            Ok(ConfigStatus {
                exists: file.exists(),
                path: file.to_string_lossy().to_string(),
            })
        }
        AppType::Mcode => {
            let file = crate::mcode_config::config_path();
            Ok(ConfigStatus {
                exists: file.exists(),
                path: file.parent().unwrap().to_string_lossy().into_owned(),
            })
        }
        AppType::Pi => {
            let config_path = crate::pi_config::get_pi_models_path()?;
            let path = crate::pi_config::get_pi_agent_dir()?
                .to_string_lossy()
                .to_string();
            Ok(ConfigStatus {
                exists: config_path.exists(),
                path,
            })
        }
        AppType::Agy => Ok(crate::agy_config::config_status()),
        AppType::Omp => {
            let config_path = crate::omp_config::get_omp_models_path()?;
            let path = crate::omp_config::get_omp_agent_dir()?
                .to_string_lossy()
                .to_string();
            Ok(ConfigStatus {
                exists: config_path.exists(),
                path,
            })
        }
        AppType::Copilot => {
            let dir = crate::copilot_config::copilot_dir();
            Ok(ConfigStatus {
                exists: dir.exists(),
                path: dir.to_string_lossy().into_owned(),
            })
        }
        AppType::WorkBuddy => Ok(ConfigStatus {
            exists: crate::workbuddy_config::config_path().exists(),
            path: crate::workbuddy_config::data_dir()
                .to_string_lossy()
                .into_owned(),
        }),
        AppType::Codebuddy => Ok(ConfigStatus {
            exists: crate::codebuddy_config::config_path().exists()
                || crate::codebuddy_config::settings_path().exists(),
            path: crate::codebuddy_config::data_dir()
                .to_string_lossy()
                .into_owned(),
        }),
        AppType::ZCode => {
            let provider_config = crate::zcode_config::get_zcode_provider_config_path();
            Ok(ConfigStatus {
                exists: provider_config.exists(),
                path: crate::zcode_config::get_zcode_dir()
                    .to_string_lossy()
                    .into_owned(),
            })
        }
    }
}

#[tauri::command]
pub async fn get_agy_desktop_status() -> Result<crate::agy_config::AgyDesktopStatus, String> {
    tokio::task::spawn_blocking(crate::agy_config::desktop_status)
        .await
        .map_err(|e| format!("检测 Antigravity 桌面应用失败: {e}"))
}

#[tauri::command]
pub async fn get_config_dir(app: String) -> Result<String, String> {
    Ok(app_config_dir(&app)?.to_string_lossy().to_string())
}

/// 每个应用的配置目录：设置页显示的路径和「打开文件夹」打开的是同一个。
fn app_config_dir(app: &str) -> Result<std::path::PathBuf, String> {
    let dir = match AppType::from_str(app)? {
        AppType::Claude => config::get_claude_config_dir(),
        AppType::ClaudeDesktop => crate::claude_desktop_config::get_config_library_path()?,
        AppType::Codex => codex_config::get_codex_config_dir(),
        AppType::Gemini => crate::gemini_config::get_gemini_dir(),
        AppType::GrokBuild => crate::grok_config::get_grok_config_dir(),
        AppType::OpenCode => crate::opencode_config::get_opencode_dir(),
        AppType::OpenClaw => crate::openclaw_config::get_openclaw_dir(),
        AppType::Hermes => crate::hermes_config::get_hermes_dir(),
        AppType::Pi => crate::pi_config::get_pi_agent_dir()?,
        AppType::Dsh => crate::dsh_config::data_dir(),
        AppType::Kimi => crate::kimi_config::data_dir(),
        AppType::Omp => crate::omp_config::get_omp_agent_dir()?,
        AppType::Mcode => crate::mcode_config::config_path()
            .parent()
            .unwrap()
            .to_path_buf(),
        AppType::Agy => crate::agy_config::effective_config_dir(),
        AppType::Copilot => crate::copilot_config::copilot_dir(),
        AppType::WorkBuddy => crate::workbuddy_config::data_dir(),
        AppType::Codebuddy => crate::codebuddy_config::data_dir(),
        AppType::ZCode => crate::zcode_config::get_zcode_dir(),
        AppType::Cursor => {
            return Err(crate::services::provider::cursor_manual_setup_error().to_string())
        }
    };

    Ok(dir)
}

#[tauri::command]
pub async fn open_config_folder(handle: AppHandle, app: String) -> Result<bool, String> {
    let config_dir = app_config_dir(&app)?;

    if !config_dir.exists() {
        std::fs::create_dir_all(&config_dir).map_err(|e| format!("创建目录失败: {e}"))?;
    }

    crate::host_open::open_path(&handle, &config_dir)
        .map_err(|e| format!("打开文件夹失败: {e}"))?;

    Ok(true)
}

#[tauri::command]
pub async fn pick_directory(
    app: AppHandle,
    #[allow(non_snake_case)] defaultPath: Option<String>,
) -> Result<Option<String>, String> {
    let initial = defaultPath
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty());

    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut builder = app.dialog().file();
        if let Some(path) = initial {
            builder = builder.set_directory(path);
        }
        builder.blocking_pick_folder()
    })
    .await
    .map_err(|e| format!("弹出目录选择器失败: {e}"))?;

    match result {
        Some(file_path) => {
            let resolved = file_path
                .simplified()
                .into_path()
                .map_err(|e| format!("解析选择的目录失败: {e}"))?;
            Ok(Some(resolved.to_string_lossy().to_string()))
        }
        None => Ok(None),
    }
}

#[tauri::command]
pub async fn open_app_config_folder(handle: AppHandle) -> Result<bool, String> {
    let config_dir = config::get_app_config_dir();

    if !config_dir.exists() {
        std::fs::create_dir_all(&config_dir).map_err(|e| format!("创建目录失败: {e}"))?;
    }

    crate::host_open::open_path(&handle, &config_dir)
        .map_err(|e| format!("打开文件夹失败: {e}"))?;

    Ok(true)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecoveryFolder {
    Source,
    Target,
    Original,
}

#[tauri::command]
pub async fn open_startup_database_folder(
    handle: AppHandle,
    side: RecoveryFolder,
) -> Result<(), String> {
    let issue = crate::init_status::get_init_error().ok_or("No database recovery in progress")?;
    crate::host_open::open_path(&handle, recovery_directory(&issue, side)?)
}

fn recovery_directory(
    issue: &crate::init_status::InitErrorPayload,
    side: RecoveryFolder,
) -> Result<&std::path::Path, &'static str> {
    if !issue.is_database_recovery() && issue.kind.as_deref() != Some("database_warning") {
        return Err("No database recovery in progress");
    }
    let file = match side {
        RecoveryFolder::Original => Some(issue.path.as_str()),
        RecoveryFolder::Source => issue.source_path.as_deref(),
        RecoveryFolder::Target => issue.target_path.as_deref().or_else(|| {
            (issue.kind.as_deref() == Some("db_version_too_new")).then_some(issue.path.as_str())
        }),
    }
    .ok_or("No database path recorded")?;
    std::path::Path::new(file)
        .parent()
        .filter(|dir| dir.is_absolute() && dir.is_dir())
        .ok_or("Database directory is unavailable")
}

#[cfg(test)]
mod recovery_tests {
    use super::{recovery_directory, RecoveryFolder};
    use crate::init_status::InitErrorPayload;

    #[test]
    fn folder_selection_uses_the_recorded_source_and_existing_target_only() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("CC");
        let target = root.path().join("CRS");
        std::fs::create_dir(&source).unwrap();
        let mut issue = InitErrorPayload {
            kind: Some("database_recovery".into()),
            source_path: Some(source.join("cc-switch.db").display().to_string()),
            target_path: Some(target.join("cc-switch.db").display().to_string()),
            ..Default::default()
        };
        assert_eq!(
            recovery_directory(&issue, RecoveryFolder::Source),
            Ok(source.as_path())
        );
        assert!(recovery_directory(&issue, RecoveryFolder::Target).is_err());
        std::fs::create_dir(&target).unwrap();
        assert_eq!(
            recovery_directory(&issue, RecoveryFolder::Target),
            Ok(target.as_path())
        );
        issue.kind = None;
        assert!(recovery_directory(&issue, RecoveryFolder::Source).is_err());
    }
}

/// 在文件管理器中定位应用诊断日志 cc-switch.log；文件还没生成时打开日志目录
#[tauri::command]
pub async fn reveal_app_log_file() -> Result<bool, String> {
    let log_dir = crate::panic_hook::get_log_dir();
    let log_file = log_dir.join("cc-switch.log");

    let target = if log_file.exists() {
        log_file
    } else {
        std::fs::create_dir_all(&log_dir).map_err(|e| format!("创建目录失败: {e}"))?;
        log_dir
    };

    tauri_plugin_opener::reveal_item_in_dir(&target).map_err(|e| format!("打开文件夹失败: {e}"))?;

    Ok(true)
}
