//! Release only proven contracts of the outgoing, running database generation.
//! Both directions are staged before SQLite replacement, so a failed swap can
//! put back just the files still containing this operation's direct projection.

use super::{contract, current, ownership, state};
use crate::app_config::AppType;
use crate::config::{stage_write, StagedWrite};
use crate::database::Database;
use crate::error::AppError;
use crate::live::engine::{read_current, DeviceStore, LiveFile};
use crate::live::patch::{json, LivePatch};
use crate::live::project::claude::{direct_patch, ClaudeProjection, CLAUDE_HOT_UNSET_ENV};
use crate::services::{
    cloudrelay::providers,
    provider::{claude_direct, claude_official},
    ProxyService,
};
use crate::store::AppState;
use std::{fs, path::Path, sync::Arc};

pub(crate) struct ReleaseFile {
    pub(crate) file: LiveFile,
    pub(crate) current: Option<Vec<u8>>,
    pub(crate) direct: Option<Vec<u8>>,
}

pub(crate) fn cannot_release(app: &AppType) -> AppError {
    AppError::localized(
        "backup.route_release_required",
        format!("无法安全释放 {} 的旧路由，请先切回直连，再重试还原。", app.as_str()),
        format!("Could not safely release the old route for {}. Switch this client to direct mode and retry the restore.", app.as_str()),
    )
}

pub(crate) fn same_origin(value: &str, old_origin: &str) -> bool {
    let (Ok(actual), Ok(old)) = (url::Url::parse(value.trim()), url::Url::parse(old_origin)) else {
        return false;
    };
    actual.origin() == old.origin()
        || (actual.scheme() == old.scheme()
            && actual.port_or_known_default() == old.port_or_known_default()
            && crate::proxy::http_client::is_loopback_url(actual.as_str())
            && crate::proxy::http_client::is_loopback_url(old.as_str()))
}

fn claude_plan(
    db: &Database,
    mode: &state::ModeState,
    old_origin: &str,
) -> Result<Option<Vec<ReleaseFile>>, AppError> {
    let app = AppType::Claude;
    let file = claude_direct::settings_file();
    let current = read_current(&file.path)?;
    let Some(bytes) = current.as_deref() else {
        return Ok(None);
    };
    let (live, _) = json::parse(&file.path, Some(bytes))?;
    let mut prior = ClaudeProjection::of(&live);
    let points_to_listener = prior
        .env
        .get("ANTHROPIC_BASE_URL")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|url| same_origin(url, old_origin));
    let unverified = || {
        if points_to_listener {
            Err(cannot_release(&app))
        } else {
            Ok(None)
        }
    };
    let Some(recorded) = &mode.contract else {
        return unverified();
    };
    // Only exclusive fields installed by the old card belong to its contract.
    prior
        .exclusive
        .retain(|key, _| recorded.exclusive.contains_key(key));
    if contract::claude(&prior).key != recorded.key {
        // An active Claude Code session may still have the engine's empty tombstones.
        prior.env.retain(|key, value| {
            !(CLAUDE_HOT_UNSET_ENV.contains(&key.as_str()) && value.as_str() == Some(""))
        });
        if contract::claude(&prior).key != recorded.key {
            return unverified();
        }
    }

    let provider = current::direct_provider(db, &app)?.ok_or_else(|| cannot_release(&app))?;
    let provider =
        if providers::reserved_id(&provider.id) || providers::managed_meta(&provider).is_some() {
            let state = AppState::new(Arc::new(db.clone()));
            providers::live_provider(&state, &app, &provider)?.unwrap_or(provider)
        } else {
            provider
        };
    let target = ClaudeProjection::of(&provider.settings_config);
    if ProxyService::config_has_proxy_placeholder(&app, &provider.settings_config)
        || target
            .env
            .get("ANTHROPIC_BASE_URL")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|url| same_origin(url, old_origin))
    {
        return Err(cannot_release(&app));
    }
    let mut patch = direct_patch(Some(&prior), &target);
    claude_official::strip_from_patch(&mut patch);
    let direct =
        claude_direct::for_live(state::op::DETACH, &patch).apply_file(&file.path, Some(bytes))?;
    Ok(Some(vec![ReleaseFile {
        file,
        current,
        direct,
    }]))
}

struct PreparedFile {
    plan: ReleaseFile,
    forward: Option<StagedWrite>,
    undo: Option<StagedWrite>,
    #[cfg(unix)]
    original_permissions: Option<fs::Permissions>,
    published: bool,
}

impl PreparedFile {
    fn new(plan: ReleaseFile) -> Result<Self, AppError> {
        let mut file = Self {
            plan,
            forward: None,
            undo: None,
            #[cfg(unix)]
            original_permissions: None,
            published: false,
        };
        if file.plan.current != file.plan.direct {
            let staged = |bytes: &Option<Vec<u8>>, mode| {
                bytes
                    .as_ref()
                    .map(|data| stage_write(&file.plan.file.path, data, mode, true))
                    .transpose()
            };
            file.forward = staged(&file.plan.direct, file.plan.file.private.then_some(0o600))?;
            // A temporary copy may contain a native login. Keep it private even if
            // the original file was more broadly readable, then restore its mode if rolled back.
            #[cfg(unix)]
            if file.plan.current.is_some() {
                file.original_permissions = Some(
                    fs::metadata(&file.plan.file.path)
                        .map_err(|err| AppError::io(&file.plan.file.path, err))?
                        .permissions(),
                );
            }
            file.undo = staged(&file.plan.current, Some(0o600))?;
        }
        Ok(file)
    }

    fn check_current(&self) -> Result<(), AppError> {
        if read_current(&self.plan.file.path)? != self.plan.current {
            return Err(AppError::localized(
                "backup.route_changed",
                format!(
                    "{} 在还原准备期间发生变化，请重试。",
                    self.plan.file.path.display()
                ),
                format!(
                    "{} changed while preparing the restore. Please retry.",
                    self.plan.file.path.display()
                ),
            ));
        }
        Ok(())
    }

    fn publish(&mut self) -> Result<(), AppError> {
        self.check_current()?;
        if self.plan.current != self.plan.direct {
            Self::replace(&self.plan.file.path, self.forward.take())?;
            self.published = true;
        }
        Ok(())
    }

    fn replace(path: &Path, staged: Option<StagedWrite>) -> Result<(), AppError> {
        match staged {
            Some(write) => write.commit(),
            None => fs::remove_file(path).map_err(|err| AppError::io(path, err)),
        }
    }

    fn rollback(&mut self) -> Result<(), AppError> {
        if self.published && read_current(&self.plan.file.path)? == self.plan.direct {
            Self::replace(&self.plan.file.path, self.undo.take())?;
            #[cfg(unix)]
            if let Some(permissions) = self.original_permissions.take() {
                fs::set_permissions(&self.plan.file.path, permissions)
                    .map_err(|err| AppError::io(&self.plan.file.path, err))?;
            }
        }
        self.published = false;
        Ok(())
    }
}

impl Drop for PreparedFile {
    fn drop(&mut self) {
        for staged in [self.forward.take(), self.undo.take()]
            .into_iter()
            .flatten()
        {
            staged.discard();
        }
    }
}

#[derive(Default)]
pub(crate) struct ClientReleases {
    files: Vec<PreparedFile>,
    committed: bool,
}

impl ClientReleases {
    pub(crate) fn prepare(db: &Database, old_origin: &str) -> Result<Self, AppError> {
        let scoped = ownership::scoped(db);
        let store = DeviceStore::with_generation(
            crate::config::device_dir(),
            scoped.as_ref().map(|r| r.nonce.as_str()),
        );
        let live = state::load(&store)?;
        let mut releases = Self::default();
        for app in AppType::all().filter(|app| app.spec().route_mode) {
            let Some(entry) = live.apps.get(app.as_str()) else {
                continue;
            };
            if !entry.attached || (scoped.is_some() && !entry.route_claimed) {
                continue;
            }
            let mode = entry.mode_state();
            let files = if app == AppType::Claude {
                match claude_plan(db, &mode, old_origin) {
                    Ok(plan) => plan,
                    Err(error) => {
                        // If the saved direct card cannot be materialized, an exact
                        // authenticated before-image of this process's claim can still release it.
                        let Ok(Some(original)) =
                            super::route_files::plan(db, &app, &mode, old_origin)
                        else {
                            return Err(error);
                        };
                        Some(original)
                    }
                }
            } else {
                super::route_files::plan(db, &app, &mode, old_origin)?
            };
            if let Some(files) = files {
                for file in files {
                    releases.files.push(PreparedFile::new(file)?);
                }
            }
        }
        Ok(releases)
    }

    pub(crate) fn publish(&mut self) -> Result<(), AppError> {
        // Check the whole group, including an unchanged auth file, before the first replacement.
        for file in &self.files {
            file.check_current()?;
        }
        for file in &mut self.files {
            file.publish()?;
        }
        Ok(())
    }

    pub(crate) fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for ClientReleases {
    fn drop(&mut self) {
        if !self.committed {
            for file in self.files.iter_mut().rev() {
                if let Err(error) = file.rollback() {
                    log::error!(
                        "Failed to restore the outgoing route in {}: {error}",
                        file.plan.file.path.display()
                    );
                }
            }
        }
    }
}
