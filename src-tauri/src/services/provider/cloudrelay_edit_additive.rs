//! 将累加式客户端文件与 CloudRelay 覆盖作为同一个可恢复操作发布。

use std::path::{Path, PathBuf};

use crate::app_config::AppType;
use crate::error::AppError;
use crate::live::engine::{digest, read_current, LiveFile};
use crate::live::patch::{Guarded, WholeFile};
use crate::mode::operation::{AppWrite, FileChange};
use crate::mode::state::PendingTarget;
use crate::provider::Provider;
use crate::services::cloudrelay::providers::{managed_meta, save::EditTarget};
use crate::store::AppState;

type RenderProvider = fn(&str, &Provider, &Provider) -> Result<String, AppError>;

pub(super) fn apply(
    state: &AppState,
    app: &AppType,
    _before: &Provider,
    _effective: &Provider,
    target: &EditTarget,
) -> Result<(), AppError> {
    let write = AppWrite::begin(&state.db, app.as_str())?;
    let Some((previous, next)) = target.native_pair(state, app)? else {
        return target.commit(&state.db, app);
    };
    // MCode's writer shares a filesystem lock with the running client.
    let mcode_config = (*app == AppType::Mcode)
        .then(|| crate::mcode_config::lock_config(&crate::mcode_config::config_path()))
        .transpose()?;
    let mut plans = Vec::new();
    if *app == AppType::Dsh {
        let profiles = crate::dsh_config::target_paths();
        let mut paths = vec![crate::dsh_config::credentials_path()];
        paths.extend(profiles.iter().cloned());
        let sources = paths
            .iter()
            .map(|path| read_text(path))
            .collect::<Result<Vec<_>, _>>()?;
        let texts = sources
            .iter()
            .map(|text| text.clone().unwrap_or_default())
            .collect::<Vec<_>>();
        let contents = crate::dsh_config::cloudrelay_edit_contents(&profiles, &texts, &next)?;
        for ((path, source), content) in paths.into_iter().zip(sources).zip(contents) {
            plans.extend(file_plan(path, source.as_deref(), content));
        }
    } else {
        let (path, render): (PathBuf, RenderProvider) = match app {
            AppType::OpenCode => (
                crate::opencode_config::get_opencode_config_path()?,
                crate::opencode_config::cloudrelay_edit_content,
            ),
            AppType::OpenClaw => (
                crate::openclaw_config::get_openclaw_config_path(),
                crate::openclaw_config::cloudrelay_edit_content,
            ),
            AppType::Pi => (
                crate::pi_config::get_pi_models_path()?,
                crate::pi_config::cloudrelay_edit_content,
            ),
            AppType::Omp => (
                crate::omp_config::get_omp_models_path()?,
                crate::omp_config::cloudrelay_edit_content,
            ),
            AppType::Mcode => (
                mcode_config.as_ref().expect("MCode config lock").0.clone(),
                crate::mcode_config::cloudrelay_edit_content,
            ),
            AppType::Kimi => (
                crate::kimi_config::config_path(),
                crate::kimi_config::cloudrelay_edit_content,
            ),
            AppType::Hermes => (
                crate::hermes_config::get_hermes_config_path(),
                crate::hermes_config::cloudrelay_edit_content,
            ),
            AppType::ZCode => (
                crate::zcode_config::get_zcode_provider_config_path(),
                crate::zcode_config::cloudrelay_edit_content,
            ),
            AppType::WorkBuddy => (
                crate::workbuddy_config::config_path(),
                crate::workbuddy_config::cloudrelay_edit_content,
            ),
            AppType::Codebuddy => (
                crate::codebuddy_config::config_path(),
                crate::codebuddy_config::cloudrelay_edit_content,
            ),
            AppType::Copilot => (
                crate::copilot_config::providers_path(),
                crate::copilot_config::cloudrelay_edit_content,
            ),
            _ => {
                return Err(AppError::Config(
                    "Unsupported CloudRelay native edit".into(),
                ))
            }
        };
        let source = read_text(&path)?;
        if *app == AppType::Omp && source.is_none() && path.with_file_name("models.json").exists() {
            return Err(AppError::Config("omp.errors.legacyModelsJson".into()));
        }
        let content = render(source.as_deref().unwrap_or_default(), &previous, &next)?;
        plans.extend(file_plan(path.clone(), source.as_deref(), content));
        if matches!(app, AppType::WorkBuddy | AppType::Codebuddy) {
            let settings = if *app == AppType::Codebuddy {
                crate::codebuddy_config::settings_path()
            } else {
                path.with_file_name("settings.json")
            };
            let old_id = managed_meta(&previous).and_then(|meta| meta.native_model.as_deref());
            let new_id = managed_meta(&next).and_then(|meta| meta.native_model.as_deref());
            if let (Some(old_id), Some(new_id)) = (old_id, new_id) {
                if old_id != new_id {
                    if let Some(source) = read_text(&settings)? {
                        let content = crate::codebuddy_config::model_selection_content(
                            &source, old_id, new_id,
                        )?;
                        plans.extend(file_plan(settings, Some(&source), content));
                    }
                }
            }
        }
    }
    let changes = plans
        .iter()
        .map(|(file, patch)| FileChange {
            file: file.clone(),
            patch,
        })
        .collect::<Vec<_>>();
    write.run(
        "cloudrelay-edit",
        &changes,
        PendingTarget {
            cloudrelay_edit: Some(
                serde_json::to_value(target)
                    .map_err(|source| AppError::JsonSerialize { source })?,
            ),
            ..Default::default()
        },
    )?;
    if *app == AppType::Copilot {
        crate::copilot_config::sync_vscode_after_cloudrelay_edit();
    }
    Ok(())
}

fn read_text(path: &Path) -> Result<Option<String>, AppError> {
    read_current(path)?
        .map(|bytes| {
            String::from_utf8(bytes).map_err(|_| {
                AppError::Config(format!("Client config must be UTF-8 ({})", path.display()))
            })
        })
        .transpose()
}

fn file_plan(path: PathBuf, source: Option<&str>, content: String) -> Option<(LiveFile, Guarded)> {
    if source == Some(content.as_str()) {
        return None;
    }
    Some((
        LiveFile::private(path),
        Guarded {
            expected_pre: digest(source.map(str::as_bytes)),
            then: WholeFile::Write(content.into_bytes()),
        },
    ))
}
