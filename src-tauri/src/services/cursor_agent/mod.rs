//! One explicitly started desktop session, independent of the personal gateway.
mod journal;
mod launch;
#[cfg(test)]
mod launch_tests;
mod peer;
mod pipe;
mod profile;
#[cfg(test)]
mod session_tests;

pub(crate) use journal::{clear, recent, Record};
pub(crate) use profile::{load, Profile};

use crate::{services::cursor_tools, AppState};
use std::{
    future::Future,
    path::Path,
    sync::{LazyLock, RwLock},
    time::Duration,
};
use tauri::Manager;
use tokio::{
    sync::{oneshot, watch, Mutex},
    task::{spawn_blocking, JoinHandle},
};
use uuid::Uuid;

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    phase: &'static str,
    protocol: Option<&'static str>,
    catalog_requested: bool,
    code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clients: Option<Vec<launch::Client>>,
}
impl Status {
    fn new(phase: &'static str) -> Self {
        Self {
            phase,
            protocol: None,
            catalog_requested: false,
            code: None,
            last_request_id: None,
            clients: None,
        }
    }
}

struct Session {
    generation: Uuid,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
    state: watch::Receiver<Status>,
}

static SESSION: Mutex<Option<Session>> = Mutex::const_new(None);
static STATUS: LazyLock<RwLock<(Uuid, Status)>> =
    LazyLock::new(|| RwLock::new((Uuid::nil(), Status::new("stopped"))));

pub(crate) fn status() -> Status {
    STATUS.read().unwrap_or_else(|e| e.into_inner()).1.clone()
}

pub(crate) fn save(state: &AppState, profile: Profile) -> Result<Profile, String> {
    let saved = profile::save(state, profile)?;
    let mut current = STATUS.write().unwrap_or_else(|e| e.into_inner());
    // A successful turn for the old key is not evidence for the new group.
    if matches!(current.1.phase, "waiting" | "connected") {
        current.1 = Status::new("waiting");
    }
    if matches!(
        current.1.code.as_deref(),
        Some("cursorAgentBinding" | "cursorAgentRevision")
    ) {
        current.1.code = None;
        if current.1.phase == "failed" {
            current.1.phase = "stopped";
        }
    }
    Ok(saved)
}

pub(crate) fn status_with_clients() -> Status {
    let clients = launch::clients();
    Status {
        clients: Some(clients),
        ..status()
    }
}

#[derive(Clone)]
struct Progress {
    generation: Uuid,
    state: watch::Sender<Status>,
}
impl Progress {
    fn publish(&self, phase: &'static str, protocol: Option<&'static str>, code: Option<String>) {
        self.update(phase, protocol, code, None);
    }

    fn update(
        &self,
        phase: &'static str,
        protocol: Option<&'static str>,
        code: Option<String>,
        last_request_id: Option<String>,
    ) {
        let mut current = STATUS.write().unwrap_or_else(|e| e.into_inner());
        if current.0 == self.generation {
            current.1 = Status {
                phase,
                protocol,
                catalog_requested: current.1.catalog_requested
                    && matches!(phase, "waiting" | "connected"),
                code,
                last_request_id,
                clients: None,
            };
            self.state.send_replace(current.1.clone());
        }
    }

    fn catalog_requested(&self) {
        let mut current = STATUS.write().unwrap_or_else(|e| e.into_inner());
        let status = &current.1;
        if current.0 == self.generation && status.phase == "waiting" && !status.catalog_requested {
            current.1.catalog_requested = true;
            self.state.send_replace(current.1.clone());
        }
    }

    fn rejected(&self, code: &'static str) {
        if status().code.as_deref() != Some("cursorAgentBinding") {
            self.publish("waiting", None, Some(code.into()));
        }
    }

    fn binding_error(&self) {
        let s = status();
        self.update(
            s.phase,
            s.protocol,
            Some("cursorAgentBinding".into()),
            s.last_request_id,
        );
    }
}

async fn register<F, Fut>(run: F) -> Result<Status, String>
where
    F: FnOnce(Progress, oneshot::Receiver<()>) -> Fut + Send + 'static,
    Fut: Future<Output = Result<(), String>> + Send + 'static,
{
    let mut active = SESSION.lock().await;
    if active
        .as_ref()
        .is_some_and(|session| !session.task.is_finished())
    {
        return Err("cursorAgentBusy".into());
    }
    let generation = Uuid::new_v4();
    let starting = Status::new("starting");
    *STATUS.write().unwrap_or_else(|e| e.into_inner()) = (generation, starting.clone());
    let (tx, mut state) = watch::channel(starting);
    let progress = Progress {
        generation,
        state: tx,
    };
    let (stop, stop_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        // Publish a terminal status only after the child, port and temporary trust are gone.
        match run(progress.clone(), stop_rx).await {
            Ok(()) => progress.publish("stopped", None, None),
            Err(code) => progress.publish("failed", None, Some(code)),
        }
    });
    *active = Some(Session {
        generation,
        task,
        stop: Some(stop),
        state: state.clone(),
    });
    drop(active);
    state.changed().await.map_err(|_| "cursorAgentLaunch")?;
    let snapshot = state.borrow().clone();
    match snapshot.phase {
        "failed" => Err(snapshot.code.unwrap_or_else(|| "cursorAgentLaunch".into())),
        _ => Ok(snapshot),
    }
}

pub(crate) async fn shutdown() {
    let (generation, mut state, task) = {
        let mut active = SESSION.lock().await;
        let Some(session) = active.as_mut() else {
            return;
        };
        if let Some(stop) = session.stop.take() {
            let _ = stop.send(());
        }
        (
            session.generation,
            session.state.clone(),
            session.task.abort_handle(),
        )
    };
    // Each stop caller waits on the same completion. Do not hold the session lock while
    // waiting, and do not let a late caller clear the status of a subsequent generation.
    let finished = async { while state.changed().await.is_ok() {} };
    if tokio::time::timeout(Duration::from_secs(3), finished)
        .await
        .is_err()
    {
        task.abort();
        while state.changed().await.is_ok() {}
    }
    let mut active = SESSION.lock().await;
    if active
        .as_ref()
        .is_some_and(|session| session.generation == generation)
    {
        active.take();
        *STATUS.write().unwrap_or_else(|e| e.into_inner()) = (Uuid::nil(), Status::new("stopped"));
    }
}

// Never close an editor with unsaved work. Only wait after an explicit start,
// before opening a port or creating any temporary certificate material.
async fn wait_for_exit(
    progress: &Progress,
    running: impl Fn() -> Result<bool, String> + Send + Copy + 'static,
) -> Result<bool, String> {
    let mut waited = false;
    while spawn_blocking(running)
        .await
        .map_err(|_| "cursorAgentLaunch")??
    {
        if !waited {
            progress.publish("waitingForExit", None, None);
            waited = true;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    if waited {
        progress.publish("starting", None, None);
    }
    Ok(waited)
}

pub(crate) async fn start(
    app: tauri::AppHandle,
    state: AppState,
    revision: u64,
    client: Option<String>,
) -> Result<Status, String> {
    let resources = app.path().resource_dir().ok();
    register(move |progress, mut stop| async move {
        let starting = spawn_blocking(move || {
            profile::validate(&state, revision)?;
            let helper = cursor_tools::helper_binary(resources.as_deref())
                .map_err(|_| "cursorHelperUnavailable")?;
            let client = launch::choose(client.as_deref())?;
            launch::preflight()?;
            Ok::<_, String>((helper, client, state, crate::config::device_dir()))
        });
        let (exe, client, state, base) = tokio::select! {
            biased;
            _ = &mut stop => return Ok(()),
            result = starting => result.map_err(|_| "cursorAgentLaunch")??,
        };
        let waited = tokio::select! {
            biased;
            _ = &mut stop => return Ok(()),
            _ = tokio::time::sleep(Duration::from_secs(120)) => return Err("cursorAlreadyRunning".into()),
            result = wait_for_exit(&progress, peer::running) => result?,
        };
        let client = if waited {
            spawn_blocking(move || launch::choose(Some(&client.id)))
                .await.map_err(|_| "cursorAgentLaunch")??
        } else {
            client
        };
        // Cleanup must stay within this generation. A detached blocking task could
        // otherwise remove certificates belonging to a later launch after cancellation.
        launch::clean_stale(&base);
        let mut helper = pipe::Helper::spawn(&exe)?;
        let result = tokio::select! {
            biased;
            _ = stop => Ok(()),
            result = run(&mut helper, client, &base, None, Some((&state, revision)), Some(&progress)) => result.map(|_| ()),
        };
        helper.close().await;
        result
    }).await
}

/// The check-only probe uses the same launch and peer checks, with no application state.
async fn run(
    helper: &mut pipe::Helper,
    client: launch::Client,
    base: &Path,
    workspace: Option<(&Path, pipe::Mode)>,
    state: Option<(&AppState, u64)>,
    progress: Option<&Progress>,
) -> Result<pipe::Seen, String> {
    let mode = workspace.map_or(pipe::Mode::Start, |(_, mode)| mode);
    if (mode == pipe::Mode::Start) != state.is_some() {
        return Err("cursorHelperPipe".into());
    }
    let ready = helper.ready(mode).await?;
    let port = ready.port;
    let base = base.to_path_buf();
    let exe = client.exe;
    let latest = state.map(|(s, revision)| (s.clone(), revision));
    let (trust, mut cmd, exe) = spawn_blocking(move || {
        let running = peer::running()?;
        if let Some((state, revision)) = latest {
            profile::validate(&state, revision)?;
        }
        let extra = std::env::var_os("NODE_EXTRA_CA_CERTS")
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from);
        let trust = launch::trust(&base, &ready.cert_pem, extra.as_deref())?;
        let cmd = launch::command(&exe, port, trust.path(), running)?;
        Ok::<_, String>((trust, cmd, exe))
    })
    .await
    .map_err(|_| "cursorAgentLaunch")??;
    if let Some((workspace, _)) = workspace {
        cmd.arg(workspace);
    }
    // Never enable kill_on_drop for the client. The user may have unsaved work.
    let mut child = tokio::process::Command::from(cmd)
        .spawn()
        .map_err(|_| "cursorAgentLaunch")?;
    let pid = child.id().ok_or("cursorAgentLaunch")?;
    let root = spawn_blocking(move || peer::identify(pid, &exe))
        .await
        .map_err(|_| "cursorAgentLaunch")?
        .ok_or("cursorAgentLaunch")?;
    // A duplicate Electron instance commonly hands off and exits immediately.
    tokio::select! {
        _=child.wait()=>return Err("cursorAgentClientExited".into()),
        _=tokio::time::sleep(Duration::from_millis(350))=>{}
    }
    if let Some(progress) = progress {
        progress.publish("waiting", None, None);
    }
    let result = pipe::serve(
        helper,
        &mut child,
        root,
        port,
        state.map(|(s, _)| s),
        progress,
    )
    .await;
    drop(trust);
    result
}
