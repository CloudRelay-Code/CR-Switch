//! Explicit current-user activation and lifetime of the selected native Codex window.
mod activate;
#[cfg(target_os = "windows")]
pub(crate) use activate::activate_packaged;
mod catalog;
mod identity;
mod protocol;

use crate::services::desktop_apps::{
    acquire_codex_action, codex_installation, codex_is_running, validate_installation_id,
    CodexInstallation,
};
use identity::{verified_socket, Instance};
use serde::Serialize;
use std::{
    sync::{Mutex, MutexGuard, OnceLock},
    time::Duration,
};
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;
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
) -> Result<(), String> {
    let connection = {
        let mut manager = management();
        let connection = manager
            .update(generation, phase, message, finished)
            .ok_or("The Codex activation was superseded")?;
        // The mirror observes a port only after a round trip on the attested native document.
        if let Some((installation, instance, target_id)) = binding {
            let (installation, instance) = (installation.clone(), instance.clone());
            crs_codex_connect::bind_desktop_target(
                instance.port,
                target_id,
                std::sync::Arc::new(move |peer| {
                    identity::owns_mirror_peer(&installation, &instance, peer)
                }),
            );
        } else {
            crs_codex_connect::set_desktop_port(None);
        }
        connection
    };
    let _ = app.emit("codex-desktop-connection", connection);
    Ok(())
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
            let (phase, message) = match end {
                Ok(()) => (Phase::Disconnected, None),
                Err(end) => (end.phase, end.message),
            };
            let _ = publish(&app, generation, phase, message, None, true);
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
    let mut launch_guard = explicit.then(acquire_codex_action).transpose()?;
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
    let mut instance = match saved {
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
    let source = super::renderer();
    let mut deadline = Instant::now() + Duration::from_secs(25);
    let mut confirmed = false;
    loop {
        if focus.is_closed() {
            return Ok(());
        }
        let result = match protocol::attach(&installation, &mut instance).await {
            Err(error) => Err(error),
            Ok(renderer) => {
                let mut accepted = false;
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
                        instance.remember()?;
                        publish(
                            app,
                            generation,
                            Phase::Connected,
                            None,
                            Some((&installation, &instance, target_id.clone())),
                            false,
                        )?;
                        launch_guard.take();
                        accepted = true;
                        Ok(())
                    },
                )
                .await;
                if accepted {
                    confirmed = true;
                    publish(app, generation, Phase::Disconnected, None, None, false)?;
                    deadline = Instant::now() + Duration::from_secs(12);
                }
                session
            }
        };
        if confirmed && !verified_socket(&installation, &instance, None).await? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            let reason = result.err();
            let phase = if !confirmed && is_running(&installation).await? {
                Phase::NeedsRestart
            } else {
                Phase::Disconnected
            };
            return Err(End {
                phase,
                message: reason,
            });
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
