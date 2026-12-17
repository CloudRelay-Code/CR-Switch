//! Desktop installs are device operations, independent of provider configuration.
use super::{catalog, download, platform, Artifact, DesktopAppId, Host, Installation, Release};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::oneshot;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DesktopAction {
    Install,
    Update,
    Recover,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    Queued,
    Downloading,
    Verifying,
    AwaitingExit,
    Installing,
    Rechecking,
    Completed,
    Failed,
    Cancelled,
}

impl Phase {
    fn active(self) -> bool {
        !matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Operation {
    id: String,
    product: DesktopAppId,
    installation_id: Option<String>,
    phase: Phase,
    sequence: u64,
    received: u64,
    total: Option<u64>,
    message: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopStatus {
    id: DesktopAppId,
    supported: bool,
    installations: Vec<Installation>,
    remote_version: Option<String>,
    remote_versions: HashMap<String, String>,
    updates: Vec<String>,
    unavailable: Vec<String>,
    user_managed: Vec<String>,
    error: Option<String>,
    error_code: Option<&'static str>,
    local_error: Option<String>,
    operation: Option<Operation>,
    recovery_pending: bool,
}

#[derive(Default)]
struct Tracker {
    sequence: u64,
    codex_action: bool,
    tasks: HashMap<DesktopAppId, Operation>,
    waiters: HashMap<String, oneshot::Sender<()>>,
    last_local: HashMap<DesktopAppId, Vec<Installation>>,
}

impl Tracker {
    fn begin(
        &mut self,
        product: DesktopAppId,
        installation_id: Option<String>,
    ) -> Result<Operation, String> {
        if (product == DesktopAppId::ChatgptDesktop && self.codex_action)
            || self.tasks.get(&product).is_some_and(|op| op.phase.active())
        {
            return Err("An operation for this desktop app is still running.".into());
        }
        self.sequence += 1;
        let operation = Operation {
            id: uuid::Uuid::new_v4().to_string(),
            product,
            installation_id,
            phase: Phase::Queued,
            sequence: self.sequence,
            received: 0,
            total: None,
            message: None,
        };
        self.tasks.insert(product, operation.clone());
        Ok(operation)
    }
    fn begin_codex_action(&mut self) -> Result<(), String> {
        if self.codex_action
            || self
                .tasks
                .get(&DesktopAppId::ChatgptDesktop)
                .is_some_and(|op| op.phase.active())
        {
            return Err("Another operation for ChatGPT Desktop is still running.".into());
        }
        self.codex_action = true;
        Ok(())
    }

    fn change(
        &mut self,
        id: DesktopAppId,
        token: &str,
        phase: Phase,
        received: u64,
        total: Option<u64>,
        message: Option<String>,
    ) -> Option<Operation> {
        let old = self.tasks.get_mut(&id)?;
        if old.id != token || !old.phase.active() {
            return None;
        }
        self.sequence += 1;
        old.phase = phase;
        old.sequence = self.sequence;
        // Keep the last byte count through phases that only report status.
        if phase == Phase::Downloading || total.is_some() {
            old.received = received;
            old.total = total;
        }
        old.message = message;
        if !phase.active() {
            self.waiters.remove(token);
        }
        Some(old.clone())
    }
}

static TRACKER: LazyLock<Mutex<Tracker>> = LazyLock::new(|| Mutex::new(Tracker::default()));
fn tracker() -> MutexGuard<'static, Tracker> {
    TRACKER.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) struct CodexActionGuard;

pub(crate) fn acquire_codex_action() -> Result<CodexActionGuard, String> {
    tracker().begin_codex_action()?;
    Ok(CodexActionGuard)
}

impl Drop for CodexActionGuard {
    fn drop(&mut self) {
        tracker().codex_action = false;
    }
}

fn emit(app: &AppHandle, op: &Operation) {
    let _ = app.emit("desktop-app-progress", op);
}

struct Job {
    app: AppHandle,
    id: DesktopAppId,
    token: String,
}

impl Job {
    fn report(&self, phase: Phase, received: u64, total: Option<u64>, message: Option<String>) {
        let op = tracker().change(self.id, &self.token, phase, received, total, message);
        if let Some(op) = op {
            emit(&self.app, &op);
        }
    }
    async fn wait_for_user(&self) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        let op = {
            let mut state = tracker();
            let op = state
                .change(self.id, &self.token, Phase::AwaitingExit, 0, None, None)
                .ok_or("The installation is no longer active.")?;
            state.waiters.insert(self.token.clone(), tx);
            op
        };
        emit(&self.app, &op);
        tokio::time::timeout(std::time::Duration::from_secs(1800), rx)
            .await
            .map_err(|_| "Waiting for the app to exit timed out. Start the operation again.")?
            .map_err(|_| "Waiting for the app to exit was interrupted.".to_owned())
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| "Could not run a native desktop operation.".to_owned())?
}

async fn probe(id: DesktopAppId) -> Result<Vec<Installation>, String> {
    let actual = blocking(move || platform::detect(id)).await?;
    tracker().last_local.insert(id, actual.clone());
    Ok(actual)
}

async fn protected_recovery_pending(id: DesktopAppId) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        blocking(move || platform::needs_protected_recovery(id)).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = id;
        Ok(false)
    }
}

fn install_host(id: DesktopAppId, installation: Option<&Installation>) -> Result<Host, String> {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        platform::host_for_install(id, installation)
    }
    #[cfg(target_os = "linux")]
    {
        let _ = installation;
        platform::host(id)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum UpdatePolicy {
    Mirror,
    UserManaged,
    Unavailable,
}

fn matches_mirror_channel(id: DesktopAppId, channel: &str) -> bool {
    matches!(
        (id, channel),
        (DesktopAppId::ClaudeDesktop, "claude-direct")
            | (DesktopAppId::ChatgptDesktop, "codex-stable")
    )
}

fn update_policy(os: &str, id: DesktopAppId, channel: &str) -> UpdatePolicy {
    use DesktopAppId::{ChatgptDesktop, ClaudeDesktop};
    match (os, id, channel) {
        ("windows", ClaudeDesktop, "claude-store") | ("linux", ChatgptDesktop, _) => {
            UpdatePolicy::UserManaged
        }
        _ if matches_mirror_channel(id, channel) => UpdatePolicy::Mirror,
        _ => UpdatePolicy::Unavailable,
    }
}

impl UpdatePolicy {
    fn require_mirror(self) -> Result<(), String> {
        match self {
            Self::Mirror => Ok(()),
            Self::UserManaged => Err(
                "This installation is managed by the user. Use its existing channel to update it."
                    .into(),
            ),
            Self::Unavailable => Err(
                "The approved mirror has no offline package matching this installation channel."
                    .into(),
            ),
        }
    }
}

fn installation_updates(
    os: &str,
    id: DesktopAppId,
    installations: &[Installation],
) -> (Vec<String>, bool) {
    let user_managed: Vec<_> = installations
        .iter()
        .filter(|i| update_policy(os, id, &i.channel) == UpdatePolicy::UserManaged)
        .map(|i| i.id.clone())
        .collect();
    let needs_catalog = installations.is_empty() || user_managed.len() < installations.len();
    (user_managed, needs_catalog)
}

async fn available_release(id: DesktopAppId, host: Host, force: bool) -> Result<Release, String> {
    let release = catalog::check(id, host, force).await?;
    #[cfg(target_os = "macos")]
    {
        let minimum = release.minimum_os.clone();
        blocking(move || platform::compatible(minimum.as_deref())).await?;
    }
    Ok(release)
}

pub(crate) async fn get_status(id: DesktopAppId, force: bool, local_only: bool) -> DesktopStatus {
    // Snapshot the operation before probing: a slow catalog request must not
    // attach a newer completion sequence to old installation data.
    let operation = tracker().tasks.get(&id).cloned();
    let (host, local, recovery) = tokio::join!(
        blocking(move || platform::host(id)),
        probe(id),
        protected_recovery_pending(id)
    );
    let local_error = local.as_ref().err().or(recovery.as_ref().err()).cloned();
    let installations =
        local.unwrap_or_else(|_| tracker().last_local.get(&id).cloned().unwrap_or_default());
    let os = std::env::consts::OS;
    let (user_managed, needs_catalog) = installation_updates(os, id, &installations);
    let mut result = DesktopStatus {
        id,
        supported: host.is_ok(),
        installations,
        remote_version: None,
        remote_versions: HashMap::new(),
        updates: Vec::new(),
        unavailable: Vec::new(),
        user_managed,
        error: None,
        error_code: None,
        local_error,
        operation,
        recovery_pending: recovery.unwrap_or(false),
    };
    if !needs_catalog {
        return result;
    }
    if result.recovery_pending || local_only {
        result.error = host.err();
        return result;
    }
    match host {
        Err(error) => result.error = Some(error),
        Ok(host) => {
            let primary = available_release(id, host, force).await;
            match &primary {
                Ok(release) => result.remote_version = Some(release.version.clone()),
                Err(error) => {
                    result.error = Some(error.clone());
                    if error == catalog::LINUX_PREVIEW {
                        result.error_code = Some("mirrorPackageUnavailable");
                    }
                }
            }
            for installation in &result.installations {
                match update_policy(os, id, &installation.channel) {
                    UpdatePolicy::UserManaged => continue,
                    UpdatePolicy::Unavailable => {
                        result.unavailable.push(installation.id.clone());
                        continue;
                    }
                    UpdatePolicy::Mirror => {}
                }
                let instance = installation.clone();
                let detected = blocking(move || install_host(id, Some(&instance))).await;
                let release = match detected {
                    Ok(instance_host) if instance_host == host => primary.clone(),
                    Ok(instance_host) => available_release(id, instance_host, force).await,
                    Err(err) => Err(err),
                };
                match release {
                    Ok(release) => {
                        let version = release.version.clone();
                        let instance = installation.clone();
                        match blocking(move || platform::compare(id, &instance, &release)).await {
                            Ok(order) => {
                                result
                                    .remote_versions
                                    .insert(installation.id.clone(), version);
                                if order == Ordering::Less {
                                    result.updates.push(installation.id.clone());
                                }
                            }
                            Err(error) => {
                                result.error.get_or_insert(error);
                                result.unavailable.push(installation.id.clone());
                            }
                        }
                    }
                    Err(error) => {
                        result.error.get_or_insert(error);
                        result.unavailable.push(installation.id.clone());
                    }
                }
            }
        }
    }
    result
}

pub(crate) fn start_action(
    app: AppHandle,
    id: DesktopAppId,
    action: DesktopAction,
    installation_id: Option<String>,
    expected_version: Option<String>,
) -> Result<Operation, String> {
    check_selection(
        action,
        installation_id.as_deref(),
        expected_version.as_deref(),
    )?;
    let op = tracker().begin(id, installation_id.clone())?;
    emit(&app, &op);
    let job = Job {
        app,
        id,
        token: op.id.clone(),
    };
    tauri::async_runtime::spawn(async move {
        let result = match expected_version {
            Some(version) => perform(&job, action, installation_id, &version).await,
            None => recover(&job).await,
        };
        let (phase, message) = match result {
            Ok(message) => (Phase::Completed, message),
            Err(error) if error == "cancelled" || error.starts_with("cancelled:") => {
                (Phase::Cancelled, Some(error))
            }
            Err(error) => (Phase::Failed, Some(error)),
        };
        job.report(phase, 0, None, message);
    });
    Ok(op)
}

fn check_selection(
    action: DesktopAction,
    selected: Option<&str>,
    version: Option<&str>,
) -> Result<(), String> {
    match (action, selected, version) {
        (DesktopAction::Recover, None, None) if cfg!(target_os = "macos") => Ok(()),
        (DesktopAction::Install, None, Some(v)) | (DesktopAction::Update, Some(_), Some(v))
            if !v.is_empty() =>
        {
            Ok(())
        }
        _ => Err("Refresh the desktop app and confirm the available operation.".into()),
    }
}

#[cfg(target_os = "macos")]
async fn recover(job: &Job) -> Result<Option<String>, String> {
    let id = job.id;
    if !protected_recovery_pending(id).await? {
        probe(id).await?;
        return Ok(Some("The previous update was already recovered.".into()));
    }
    let resources = job.app.path().resource_dir().map_err(|e| e.to_string())?;
    let restored = loop {
        job.report(Phase::Installing, 0, None, None);
        let resources = resources.clone();
        match blocking(move || platform::recover_protected(id, &resources)).await {
            Err(err) if err == "app_running" => job.wait_for_user().await?,
            result => break result?,
        }
    };
    job.report(Phase::Rechecking, 0, None, None);
    if protected_recovery_pending(id).await? || !probe(id).await?.contains(&restored) {
        return Err(
            "The recovered installation could not be confirmed. Check the app again.".into(),
        );
    }
    Ok(Some(
        "The previous update was recovered. The installed version has been checked.".into(),
    ))
}

#[cfg(not(target_os = "macos"))]
async fn recover(_: &Job) -> Result<Option<String>, String> {
    Err("This system has no macOS update to recover.".into())
}

pub(crate) fn continue_action(operation_id: &str) -> Result<Operation, String> {
    let mut state = tracker();
    let op = state
        .tasks
        .values()
        .find(|op| op.id == operation_id && op.phase == Phase::AwaitingExit)
        .cloned()
        .ok_or("The operation is no longer waiting for the app to exit.")?;
    let waiter = state
        .waiters
        .remove(operation_id)
        .ok_or("The operation is already continuing.")?;
    waiter
        .send(())
        .map_err(|_| "The operation is no longer available.")?;
    Ok(op)
}

fn choose_target(
    action: DesktopAction,
    local: &[Installation],
    selected: Option<&str>,
) -> Result<Option<Installation>, String> {
    match action {
        DesktopAction::Install if local.is_empty() => Ok(None),
        DesktopAction::Install => Err(
            "A desktop installation already exists. Refresh and choose it before updating.".into(),
        ),
        DesktopAction::Update => local
            .iter()
            .find(|item| Some(item.id.as_str()) == selected)
            .cloned()
            .map(Some)
            .ok_or_else(|| "The selected installation has moved or disappeared.".into()),
        DesktopAction::Recover => {
            Err("Recovery is handled by the recorded local transaction.".into())
        }
    }
}

fn same_installation<'a>(
    original: Option<&Installation>,
    local: &'a [Installation],
) -> Result<Option<&'a Installation>, String> {
    match original {
        Some(old) => local
            .iter()
            .find(|i| i.id == old.id && i.channel == old.channel && i.location == old.location)
            .map(Some)
            .ok_or_else(|| "The installation changed while preparing this operation. Refresh and try again.".into()),
        None if local.is_empty() => Ok(None),
        None => Err("The app was installed while preparing this operation. Refresh and review the detected installation.".into()),
    }
}

fn require_confirmed_version(confirmed: &str, available: &str) -> Result<(), String> {
    if confirmed != available {
        return Err(
            "The mirror version changed. Refresh and confirm the available version.".into(),
        );
    }
    Ok(())
}

fn already_at_target(order: Ordering) -> Result<bool, String> {
    match order {
        Ordering::Less => Ok(false),
        Ordering::Equal => Ok(true),
        Ordering::Greater => Err("The installed version is newer than the confirmed release. Refresh to see the installed version.".into()),
    }
}

async fn perform(
    job: &Job,
    action: DesktopAction,
    selected: Option<String>,
    expected_version: &str,
) -> Result<Option<String>, String> {
    let id = job.id;
    if protected_recovery_pending(id).await? {
        return Err(
            "Recover the interrupted system update before installing another version.".into(),
        );
    }
    let local = probe(id).await?;
    let installed = choose_target(action, &local, selected.as_deref())?;
    if let Some(i) = &installed {
        update_policy(std::env::consts::OS, id, &i.channel).require_mirror()?;
    }
    let instance = installed.clone();
    let host = blocking(move || install_host(id, instance.as_ref())).await?;
    let release = available_release(id, host, true).await?;
    require_confirmed_version(expected_version, &release.version)?;
    if let Some(i) = installed.as_ref() {
        let (local, remote) = (i.clone(), release.clone());
        if already_at_target(blocking(move || platform::compare(id, &local, &remote)).await?)? {
            return Ok(Some("The installed version is already current.".into()));
        }
    }
    let stage = tempfile::Builder::new()
        .prefix("cr-desktop-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let resources = job.app.path().resource_dir().map_err(|e| e.to_string())?;
    let delta = installed
        .as_ref()
        .and_then(|i| i.build.as_deref())
        .and_then(|base| {
            release
                .deltas
                .iter()
                .find(|(from, _)| from == base)
                .map(|(_, file)| file)
        });
    let candidates = delta
        .into_iter()
        .map(|d| (true, d))
        .chain(std::iter::once((false, &release.artifact)));
    for (is_delta, artifact) in candidates {
        let file = stage.path().join(&artifact.filename);
        job.report(Phase::Downloading, 0, Some(artifact.size), None);
        if let Err(err) = download::package(artifact, &file, |n| {
            job.report(Phase::Downloading, n, Some(artifact.size), None)
        })
        .await
        {
            if is_delta && download::permits_fallback(&err) {
                continue;
            }
            return Err(err);
        }
        job.report(Phase::Verifying, artifact.size, Some(artifact.size), None);
        loop {
            let now = probe(id).await?;
            if let Some(instance) = same_installation(installed.as_ref(), &now)? {
                let before = installed.as_ref().expect("selected update");
                if instance.version != before.version || instance.build != before.build {
                    let (local, remote) = (instance.clone(), release.clone());
                    if already_at_target(
                        blocking(move || platform::compare(id, &local, &remote)).await?,
                    )? {
                        return Ok(Some(
                            "The app was already updated by another process.".into(),
                        ));
                    }
                    return Err("The installed version changed. Refresh before updating.".into());
                }
            }
            let instance = installed.clone();
            if blocking(move || platform::running(id, instance.as_ref())).await? {
                job.wait_for_user().await?;
                continue;
            }
            job.report(Phase::Installing, artifact.size, Some(artifact.size), None);
            let result = native_install(
                id,
                installed.clone(),
                release.clone(),
                artifact.clone(),
                file.clone(),
                is_delta,
                &resources,
            )
            .await;
            match result {
                Err(err) if err == "app_running" => {
                    job.wait_for_user().await?;
                    continue;
                }
                Err(err) if is_delta && err.starts_with("delta_fallback:") => break,
                Err(err) => return Err(err),
                Ok(()) => return confirm_result(job, installed.as_ref(), &release).await,
            }
        }
    }
    Err("No verified installer remained for this release.".into())
}

async fn native_install(
    id: DesktopAppId,
    installed: Option<Installation>,
    release: Release,
    artifact: Artifact,
    file: PathBuf,
    is_delta: bool,
    resources: &Path,
) -> Result<(), String> {
    let resources = resources.to_owned();
    blocking(move || {
        platform::install(
            id,
            installed.as_ref(),
            &release,
            &artifact,
            &file,
            is_delta,
            &resources,
        )
    })
    .await
}

async fn confirm_result(
    job: &Job,
    original: Option<&Installation>,
    release: &Release,
) -> Result<Option<String>, String> {
    job.report(Phase::Rechecking, 0, None, None);
    let id = job.id;
    for attempt in 0..4 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        let local = probe(id).await?;
        for i in local.into_iter().filter(|i| {
            matches_mirror_channel(id, &i.channel)
                && original.is_none_or(|old| old.id == i.id && old.channel == i.channel)
        }) {
            let remote = release.clone();
            if blocking(move || platform::compare(id, &i, &remote)).await? == Ordering::Equal {
                return Ok(None);
            }
        }
    }
    Err("The system installer returned, but the selected package version was not found. Refresh the detected installations.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Installation {
        Installation {
            id: "one".into(),
            version: Some("1".into()),
            build: None,
            channel: "claude-direct".into(),
            location: "/one".into(),
        }
    }
    #[test]
    fn operations_hold_target_lock_and_reject_late_progress() {
        let mut state = Tracker::default();
        let id = DesktopAppId::ClaudeDesktop;
        let first = state.begin(id, None).unwrap();
        assert!(state.begin(id, None).is_err());
        assert!(state.begin(DesktopAppId::ChatgptDesktop, None).is_ok());
        let terminal = state
            .change(id, &first.id, Phase::Failed, 1, Some(2), None)
            .unwrap();
        assert!(terminal.sequence > first.sequence);
        let retry = state.begin(id, None).unwrap();
        assert!(retry.sequence > terminal.sequence);
        assert!(state
            .change(id, &first.id, Phase::Completed, 0, None, None)
            .is_none());
    }

    #[test]
    fn download_progress_survives_installation_checks_and_resets_on_fallback() {
        let mut state = Tracker::default();
        let id = DesktopAppId::ChatgptDesktop;
        let op = state.begin(id, None).unwrap();
        state.change(id, &op.id, Phase::Downloading, 10, Some(10), None);
        let waiting = state
            .change(id, &op.id, Phase::AwaitingExit, 0, None, None)
            .unwrap();
        assert_eq!((waiting.received, waiting.total), (10, Some(10)));

        let fallback = state
            .change(id, &op.id, Phase::Downloading, 0, Some(40), None)
            .unwrap();
        assert_eq!((fallback.received, fallback.total), (0, Some(40)));
        state.change(id, &op.id, Phase::Verifying, 40, Some(40), None);

        for phase in [Phase::Rechecking, Phase::Completed] {
            let status = state.change(id, &op.id, phase, 0, None, None).unwrap();
            assert_eq!((status.received, status.total), (40, Some(40)));
        }
    }

    #[test]
    fn codex_launch_and_update_exclude_each_other_until_completion() {
        let mut state = Tracker::default();
        let id = DesktopAppId::ChatgptDesktop;
        let update = state.begin(id, None).unwrap();
        assert!(state.begin_codex_action().is_err());
        state
            .change(id, &update.id, Phase::Completed, 0, None, None)
            .unwrap();
        state.begin_codex_action().unwrap();
        assert!(state.begin_codex_action().is_err());
        assert!(state.begin(id, None).is_err());
        assert!(state.begin(DesktopAppId::ClaudeDesktop, None).is_ok());
        state.codex_action = false;
        assert!(state.begin(id, None).is_ok());
    }

    #[test]
    fn a_new_mirror_version_requires_a_new_confirmation() {
        assert!(require_confirmed_version("6.1", "6.2").is_err());
        assert!(require_confirmed_version("6.2", "6.2").is_ok());
    }

    #[test]
    fn a_newer_local_version_can_never_complete_the_older_confirmed_update() {
        assert!(!already_at_target(Ordering::Less).unwrap());
        assert!(already_at_target(Ordering::Equal).unwrap());
        assert!(already_at_target(Ordering::Greater).is_err());
    }
    #[test]
    fn recovery_never_takes_a_remote_version_or_a_user_chosen_installation() {
        assert!(check_selection(DesktopAction::Recover, Some("one"), None).is_err());
        assert!(check_selection(DesktopAction::Recover, None, Some("1.0")).is_err());
        assert!(check_selection(DesktopAction::Update, Some("one"), None).is_err());
        assert!(check_selection(DesktopAction::Install, None, Some("1.0")).is_ok());
        assert_eq!(
            check_selection(DesktopAction::Recover, None, None).is_ok(),
            cfg!(target_os = "macos")
        );
    }
    #[test]
    fn installed_user_managed_channels_cannot_start_a_mirror_update() {
        use DesktopAppId::{ChatgptDesktop, ClaudeDesktop};
        for (platform, product, channel) in [
            ("windows", ClaudeDesktop, "claude-store"),
            ("linux", ChatgptDesktop, "codex-stable"),
        ] {
            let policy = update_policy(platform, product, channel);
            assert_eq!(policy, UpdatePolicy::UserManaged);
            assert!(policy.require_mirror().is_err());
        }
        for (platform, product, channel) in [
            ("windows", ClaudeDesktop, "claude-direct"),
            ("windows", ChatgptDesktop, "codex-stable"),
            ("macos", ChatgptDesktop, "codex-stable"),
            ("linux", ClaudeDesktop, "claude-direct"),
        ] {
            assert!(update_policy(platform, product, channel)
                .require_mirror()
                .is_ok());
        }
        assert_eq!(
            update_policy("windows", ClaudeDesktop, "legacy"),
            UpdatePolicy::Unavailable
        );
        // Maintenance ownership is independent of the verified identity of a new Linux package.
        assert!(matches_mirror_channel(ChatgptDesktop, "codex-stable"));
        assert!(!matches_mirror_channel(ClaudeDesktop, "claude-store"));
    }

    #[test]
    fn user_managed_instances_skip_the_catalog_but_first_installs_and_mixed_channels_check() {
        let mut store = sample();
        store.id = "store".into();
        store.channel = "claude-store".into();
        let website = sample();
        assert_eq!(
            installation_updates(
                "windows",
                DesktopAppId::ClaudeDesktop,
                std::slice::from_ref(&store)
            ),
            (vec![store.id.clone()], false)
        );
        assert_eq!(
            installation_updates(
                "windows",
                DesktopAppId::ClaudeDesktop,
                &[store.clone(), website]
            ),
            (vec![store.id.clone()], true)
        );
        assert_eq!(
            installation_updates("linux", DesktopAppId::ChatgptDesktop, &[]),
            (vec![], true)
        );
        let mut linux = sample();
        linux.id = "chatgpt:arm64".into();
        linux.channel = "codex-stable".into();
        assert_eq!(
            installation_updates(
                "linux",
                DesktopAppId::ChatgptDesktop,
                std::slice::from_ref(&linux)
            ),
            (vec![linux.id.clone()], false)
        );
    }

    #[test]
    fn never_converts_a_store_package_to_the_website_package() {
        let mut installed = sample();
        installed.channel = "claude-store".into();
        assert_eq!(
            update_policy("windows", DesktopAppId::ClaudeDesktop, &installed.channel),
            UpdatePolicy::UserManaged
        );
        assert!(choose_target(DesktopAction::Install, &[installed.clone()], None).is_err());
        assert!(same_installation(Some(&installed), &[sample()]).is_err());
        assert!(same_installation(None, &[installed]).is_err());
    }
}
