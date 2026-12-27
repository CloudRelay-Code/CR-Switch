//! Explicit current-user activation and lifetime of the selected native Codex window.
mod activate;
#[cfg(target_os = "windows")]
pub(crate) use activate::activate_packaged;
mod apply;
pub(crate) use apply::*;
mod catalog;
mod identity;
mod protocol;

use crate::services::desktop_apps::{
    acquire_codex_action, codex_installation, codex_is_running, codex_native_probe,
    validate_installation_id, CodexActionGuard, CodexInstallation, NativeDesktopProbe,
};
use identity::{verified_socket, Instance};
use serde::Serialize;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, MutexGuard, OnceLock,
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    Idle,
    Starting,
    Connected,
    NeedsRestart,
    Disconnected,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Connection {
    installation_id: String,
    phase: Phase,
    message: Option<String>,
    revision: u64,
}

struct Active {
    generation: u64,
    connection: Connection,
    focus: mpsc::Sender<()>,
}

struct Session {
    generation: u64,
    focus: mpsc::Receiver<()>,
}

#[derive(Default)]
struct Management {
    revision: u64,
    active: Option<Active>,
    last: Option<Connection>,
}

impl Management {
    fn current(&self, id: &str) -> Connection {
        self.active
            .as_ref()
            .map(|active| &active.connection)
            .filter(|c| c.installation_id == id)
            .or_else(|| self.last.as_ref().filter(|c| c.installation_id == id))
            .cloned()
            .unwrap_or_else(|| Connection {
                installation_id: id.to_owned(),
                phase: Phase::Idle,
                message: None,
                revision: self.revision,
            })
    }

    fn check_target(&self, id: &str) -> Result<(), String> {
        if self
            .active
            .as_ref()
            .is_some_and(|a| a.connection.installation_id != id)
        {
            return Err(
                "Another Codex installation is connected. Close it before changing installations."
                    .into(),
            );
        }
        Ok(())
    }

    fn retire(&mut self, id: &str) -> Result<Connection, String> {
        self.check_target(id)?;
        self.active = None;
        self.last = None;
        self.revision += 1;
        Ok(self.current(id))
    }

    fn begin(&mut self, id: &str, explicit: bool) -> (Connection, Option<Session>) {
        if let Some(active) = &self.active {
            if active.connection.installation_id == id {
                if explicit {
                    let _ = active.focus.try_send(());
                }
                return (active.connection.clone(), None);
            }
            self.revision += 1;
            let blocked = Connection {
                installation_id: id.to_owned(),
                phase: Phase::NeedsRestart,
                revision: self.revision,
                message: Some("Another selected Codex desktop is still connected. Finish active tasks and close that window before changing installations.".into()),
            };
            return (blocked, None);
        }
        self.revision += 1;
        let (front, focus) = mpsc::channel(1);
        let generation = self.revision;
        let connection = Connection {
            installation_id: id.into(),
            phase: Phase::Starting,
            message: None,
            revision: generation,
        };
        self.active = Some(Active {
            generation,
            connection: connection.clone(),
            focus: front,
        });
        (connection, Some(Session { generation, focus }))
    }

    fn update(
        &mut self,
        generation: u64,
        phase: Phase,
        message: Option<String>,
        finished: bool,
    ) -> Option<Connection> {
        let active = self
            .active
            .as_mut()
            .filter(|a| a.generation == generation)?;
        self.revision += 1;
        active.connection.phase = phase;
        active.connection.message = message;
        active.connection.revision = self.revision;
        let snapshot = active.connection.clone();
        if finished {
            self.last = Some(snapshot.clone());
            self.active = None;
        }
        Some(snapshot)
    }
}

fn management() -> MutexGuard<'static, Management> {
    static MANAGER: OnceLock<Mutex<Management>> = OnceLock::new();
    MANAGER
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn publish(
    app: &AppHandle,
    generation: u64,
    phase: Phase,
    message: Option<String>,
    binding: Option<(&CodexInstallation, &Instance, String)>,
    finished: bool,
) -> Result<Connection, String> {
    let connection = {
        let mut manager = management();
        if let Some((_, instance, _)) = &binding {
            if manager.active.as_ref().map(|a| a.generation) != Some(generation) {
                return Err("The Codex activation was superseded".into());
            }
            instance.remember()?;
        }
        let connection = manager
            .update(generation, phase, message, finished)
            .ok_or("The Codex activation was superseded")?;
        // CDP observes a port only after a round trip on the attested native document.
        if let Some((installation, instance, target_id)) = binding {
            let (installation, instance) = (installation.clone(), instance.clone());
            crs_codex_connect::bind_desktop_target(
                instance.port,
                target_id,
                std::sync::Arc::new(move |peer| {
                    identity::owns_cdp_peer(&installation, &instance, peer)
                }),
            );
        } else {
            crs_codex_connect::set_desktop_port(None);
        }
        connection
    };
    let _ = app.emit("codex-desktop-connection", &connection);
    Ok(connection)
}

fn managed_launch(settings: &crate::settings::AppSettings) -> bool {
    super::enhancements::enabled(settings, "enhancementsEnabled")
}

#[tauri::command]
pub(crate) fn get_codex_desktop_connection(installation_id: String) -> Connection {
    management().current(&installation_id)
}

#[tauri::command]
pub(crate) async fn start_codex_desktop(
    app: AppHandle,
    installation_id: String,
) -> Result<Connection, String> {
    validate_installation_id(&installation_id)?;
    Ok(schedule(&app, installation_id, true))
}

pub(crate) fn restore(app: &AppHandle) {
    if !managed_launch(&crate::settings::get_settings()) {
        return;
    }
    if let Some(instance) = Instance::read() {
        schedule(app, instance.installation_id, false);
    }
}

pub(crate) fn shutdown() {
    let mut manager = management();
    manager.active = None; // Closing the command channel politely releases the isolated world.
    crs_codex_connect::set_desktop_port(None);
}

fn schedule(app: &AppHandle, installation_id: String, explicit: bool) -> Connection {
    let (snapshot, session) = management().begin(&installation_id, explicit);
    if let Some(Session {
        generation,
        mut focus,
    }) = session
    {
        let _ = app.emit("codex-desktop-connection", &snapshot);
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let end = manage(&app, &installation_id, explicit, generation, &mut focus).await;
            let _ = finish(&app, generation, end);
        });
    }
    snapshot
}

struct End {
    phase: Phase,
    message: Option<String>,
}
impl From<String> for End {
    fn from(message: String) -> Self {
        Self {
            phase: Phase::Disconnected,
            message: Some(message),
        }
    }
}

fn finish(app: &AppHandle, generation: u64, end: Result<(), End>) -> Result<Connection, String> {
    let (phase, message) = match end {
        Ok(()) => (Phase::Disconnected, None),
        Err(end) => (end.phase, end.message),
    };
    let connection = publish(app, generation, phase, message, None, true)?;
    if phase == Phase::NeedsRestart {
        Ok(connection)
    } else {
        Err(connection
            .message
            .unwrap_or_else(|| "The selected Codex desktop closed.".into()))
    }
}

async fn is_running(installation: &CodexInstallation) -> Result<bool, String> {
    let selected = installation.clone();
    tokio::task::spawn_blocking(move || codex_is_running(&selected))
        .await
        .map_err(|e| e.to_string())?
}

async fn manage(
    app: &AppHandle,
    id: &str,
    explicit: bool,
    generation: u64,
    focus: &mut mpsc::Receiver<()>,
) -> Result<(), End> {
    // Serialize an explicit startup with native restart and package updates. A
    // connected desktop releases the guard so the user can restart it normally.
    let launch_guard = explicit.then(acquire_codex_action).transpose()?;
    let selected = id.to_owned();
    let installation = tokio::task::spawn_blocking(move || codex_installation(&selected))
        .await
        .map_err(|e| e.to_string())??;
    if focus.is_closed() {
        return Ok(());
    }
    super::configure_connect_host(Some(installation.app_dir.clone()));
    let saved = Instance::read().filter(|i| i.installation_id == id);
    let owns_previous = match &saved {
        Some(record) => verified_socket(&installation, record, None).await?,
        None => false,
    };
    let instance = match saved {
        Some(record) if owns_previous => record,
        _ if !explicit => return Ok(()), // Restoring a previous authorization never starts an app.
        _ => {
            if is_running(&installation).await? {
                return Err(End {
                    phase: Phase::NeedsRestart,
                    message: None,
                });
            }
            if focus.is_closed() {
                return Ok(());
            }
            super::enhancements::before_launch().await?;
            if focus.is_closed() {
                return Ok(());
            }
            activate::start(&installation, id).await?
        }
    };
    let mut launch = Launch {
        guard: launch_guard,
        reply: None,
    };
    maintain(app, generation, focus, installation, instance, &mut launch).await
}

// A reply belongs to exactly one generation, even if the renderer disconnects
// and a new activation begins before the caller resumes.
struct Launch {
    guard: Option<CodexActionGuard>,
    reply: Option<oneshot::Sender<Result<Connection, String>>>,
}

impl Launch {
    fn complete(&mut self, result: Result<Connection, String>) {
        self.guard.take();
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(result);
        }
    }
}

fn connection_failure(probe: NativeDesktopProbe, pid: u32, reason: Option<String>) -> End {
    match probe {
        NativeDesktopProbe::Running(process) if process.pid == pid => {
            End {
                phase: Phase::NeedsRestart,
                message: Some(reason.unwrap_or_else(|| {
                    "Codex did not confirm the desktop connection in time.".into()
                })),
            }
        }
        NativeDesktopProbe::Stopped => {
            End::from("The selected Codex desktop closed before connecting.".to_owned())
        }
        _ => End::from("Cannot verify the selected Codex process after launch.".to_owned()),
    }
}

// The protocol owns one future for both the first round trip and the entire
// session. A successful round trip removes the deadline without dropping it.
async fn serve_until_ready(
    deadline: Instant,
    ready: &AtomicBool,
    session: impl std::future::Future<Output = Result<(), String>>,
) -> Option<Result<(), String>> {
    tokio::pin!(session);
    match tokio::time::timeout_at(deadline, &mut session).await {
        Ok(result) => Some(result),
        Err(_) if ready.load(Ordering::Relaxed) => Some(session.await),
        Err(_) => None,
    }
}

async fn maintain(
    app: &AppHandle,
    generation: u64,
    focus: &mut mpsc::Receiver<()>,
    installation: CodexInstallation,
    mut instance: Instance,
    launch: &mut Launch,
) -> Result<(), End> {
    // The final main-process query can take up to eight seconds on Windows.
    // Include it in the same 90-second first-connection budget.
    let until = Instant::now() + Duration::from_secs(90);
    let mut deadline = until - Duration::from_secs(8);
    let source = super::renderer();
    let mut confirmed = false;
    let mut reason = None;
    while Instant::now() < deadline {
        if focus.is_closed() {
            return Ok(());
        }
        let attempt = deadline.min(Instant::now() + Duration::from_secs(30));
        let attached =
            match tokio::time::timeout_at(attempt, protocol::attach(&installation, &mut instance))
                .await
            {
                Ok(result) => result,
                Err(_) if attempt == deadline && reason.is_some() => break,
                Err(_) => Err("Codex attachment timed out".into()),
            };
        if focus.is_closed() {
            return Ok(());
        }
        let result = match attached {
            Err(error) => Err(error),
            Ok(renderer) => {
                let accepted = AtomicBool::new(false);
                let target_id = renderer.target_id.clone();
                let session = protocol::serve(
                    renderer,
                    &source,
                    focus,
                    |route, payload| {
                        let app = app.clone();
                        async move { super::dispatch(&app, &route, payload).await }
                    },
                    || {
                        let snapshot = publish(
                            app,
                            generation,
                            Phase::Connected,
                            None,
                            Some((&installation, &instance, target_id.clone())),
                            false,
                        )?;
                        accepted.store(true, Ordering::Relaxed);
                        launch.complete(Ok(snapshot));
                        Ok(())
                    },
                );
                let Some(session) = serve_until_ready(deadline, &accepted, session).await else {
                    break;
                };
                if accepted.load(Ordering::Relaxed) {
                    confirmed = true;
                    publish(app, generation, Phase::Disconnected, None, None, false)?;
                    deadline = Instant::now() + Duration::from_secs(12);
                }
                session
            }
        };
        if let Err(error) = result {
            reason = Some(error);
        }
        if confirmed {
            match tokio::time::timeout_at(deadline, verified_socket(&installation, &instance, None))
                .await
            {
                Ok(Ok(true)) => (),
                Ok(Ok(false)) => return Ok(()),
                Ok(Err(error)) => return Err(error.into()),
                Err(_) => break,
            }
        }
        tokio::time::sleep_until(deadline.min(Instant::now() + Duration::from_millis(400))).await;
    }
    if confirmed {
        return Err(End {
            phase: Phase::Disconnected,
            message: reason,
        });
    }
    let probe = tokio::task::spawn_blocking(move || codex_native_probe(&installation));
    let observed = tokio::time::timeout_at(until, probe)
        .await
        .map_err(|_| "Checking the selected Codex process timed out.".to_owned())?
        .map_err(|e| e.to_string())??;
    Err(connection_failure(observed, instance.pid, reason))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn an_unconfirmed_handshake_expires_but_a_confirmed_session_keeps_serving() {
        let ready = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(2);
        let pending = std::future::pending::<Result<(), String>>();
        assert!(serve_until_ready(deadline, &ready, pending).await.is_none());
        assert_eq!(Instant::now(), deadline);
        let deadline = Instant::now() + Duration::from_secs(2);
        let session = async {
            ready.store(true, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(())
        };
        assert_eq!(
            serve_until_ready(deadline, &ready, session).await,
            Some(Ok(()))
        );
    }

    #[test]
    fn only_the_launched_main_process_can_report_a_partial_success() {
        use crate::services::desktop_apps::DesktopProcessKey;
        let reason = "The native document rejected the handshake";
        let running = NativeDesktopProbe::Running(DesktopProcessKey {
            pid: 300,
            birth: "first".into(),
        });
        let partial = connection_failure(running.clone(), 300, Some(reason.into()));
        assert_eq!(partial.phase, Phase::NeedsRestart);
        assert_eq!(partial.message.as_deref(), Some(reason));
        for probe in [
            running,
            NativeDesktopProbe::Stopped,
            NativeDesktopProbe::Ambiguous,
        ] {
            let failure = connection_failure(probe, 301, Some(reason.into()));
            assert_eq!(failure.phase, Phase::Disconnected);
            assert!(failure.message.is_some());
        }
    }

    #[test]
    fn first_result_releases_the_action_before_notifying_the_caller() {
        let guard = acquire_codex_action().unwrap();
        let (reply, mut result) = tokio::sync::oneshot::channel();
        let mut launch = Launch {
            guard: Some(guard),
            reply: Some(reply),
        };
        let mut manager = Management::default();
        let (first, _session) = manager.begin("selected", false);
        let connected = manager
            .update(first.revision, Phase::Connected, None, false)
            .unwrap();
        assert!(acquire_codex_action().is_err());
        launch.complete(Ok(connected));
        let _next = acquire_codex_action().unwrap();
        launch.complete(Err("later disconnect".into()));
        assert_eq!(result.try_recv().unwrap().unwrap().phase, Phase::Connected);
    }

    #[test]
    fn explicit_replacement_retires_only_the_selected_connection() {
        let mut m = Management::default();
        let (_, first) = m.begin("selected", true);
        let mut first = first.unwrap();
        assert!(m.retire("other").is_err());
        assert!(!first.focus.is_closed());
        let idle = m.retire("selected").unwrap();
        assert_eq!(idle.phase, Phase::Idle);
        assert!(first.focus.is_closed());
        let (next, _) = m.begin("selected", false);
        assert!(next.revision > idle.revision);
        assert!(m
            .update(first.generation, Phase::Connected, None, false)
            .is_none());
        assert!(first.focus.try_recv().is_err());
    }

    #[test]
    fn the_existing_master_switch_selects_one_launch_path() {
        let mut s = crate::settings::AppSettings::default();
        assert!(managed_launch(&s));
        s.codex_desktop_enhancements
            .insert("enhancementsEnabled".into(), false.into());
        assert!(!managed_launch(&s));
    }

    #[test]
    fn repeated_activation_focuses_the_same_installation_and_protects_other_active_work() {
        let mut manager = Management::default();
        let (first, session) = manager.begin("codex-a", true);
        let mut session = session.unwrap();
        let (same, duplicate) = manager.begin("codex-a", true);
        assert!(duplicate.is_none());
        assert_eq!(same.revision, first.revision);
        assert_eq!(session.focus.try_recv(), Ok(()));
        let (other, duplicate) = manager.begin("codex-b", true);
        assert!(duplicate.is_none());
        assert_eq!(other.phase, Phase::NeedsRestart);
        assert_eq!(manager.current("codex-a").phase, Phase::Starting);
    }

    #[test]
    fn a_late_result_cannot_mark_a_replacement_session_connected() {
        let mut manager = Management::default();
        let (_, first) = manager.begin("codex", true);
        let old = first.unwrap().generation;
        let terminal = manager
            .update(old, Phase::Disconnected, None, true)
            .unwrap();
        let (new, session) = manager.begin("codex", true);
        assert!(new.revision > terminal.revision);
        assert!(manager.update(old, Phase::Connected, None, false).is_none());
        assert_eq!(manager.current("codex").phase, Phase::Starting);
        assert_eq!(
            manager
                .update(session.unwrap().generation, Phase::Connected, None, false)
                .unwrap()
                .phase,
            Phase::Connected
        );
    }
}
