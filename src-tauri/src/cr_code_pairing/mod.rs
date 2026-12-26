mod bridge;
mod envelope;
mod gateway;
#[cfg(test)]
mod tests;
mod update;

use crate::{services::cloudrelay::CloudRelayService, AppState};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::{sync::Arc, time::Duration};
use tauri::{AppHandle, Manager, State};
use tokio::sync::{watch, Mutex};
use uuid::Uuid;

use self::bridge::{Bridge, Desktop};
use self::gateway::Session;

#[derive(Serialize)]
pub struct Status {
    running: bool,
}

pub struct MobileControl {
    session: Mutex<Option<Session>>,
    closing: watch::Sender<bool>,
}

impl Default for MobileControl {
    fn default() -> Self {
        Self {
            session: Mutex::default(),
            closing: watch::channel(false).0,
        }
    }
}

impl MobileControl {
    async fn start(
        &self,
        path: PathBuf,
        home: PathBuf,
        desktop: Desktop,
    ) -> Result<Status, String> {
        let cancel = self.closing.subscribe();
        let mut slot = self.session.lock().await;
        if *cancel.borrow() || cancel.has_changed().unwrap_or(true) {
            return Err("手机控制启动已取消".into());
        }
        if let Some(session) = slot.as_ref() {
            if session.running().await {
                return Ok(Status { running: true });
            }
        }
        if let Some(previous) = slot.take() {
            previous.stop().await;
        }
        let bridge = Bridge::bind(desktop).await?;
        *slot = Some(Session::start(path, home, bridge, cancel).await?);
        Ok(Status { running: true })
    }

    async fn stop(&self) {
        // Also wake a foreground launch that is still waiting for its runtime descriptor.
        self.closing.send_modify(|_| {});
        let mut slot = self.session.lock().await;
        if let Some(session) = slot.take() {
            session.stop().await;
        }
    }
}

const BASE: &str = "https://vpsairobot.com/cr-code/rendezvous/v1/account";
type Login = (u64, String, bool);
type Error = &'static str;
const STALE: Error = "手机控制状态已改变，请重试";

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    Disabled,
    Starting,
    Unavailable,
    Online,
    Consent,
    Manual,
}

#[derive(Serialize)]
pub struct PairingStatus {
    phase: Phase,
    computer: String,
    devices: Vec<gateway::Device>,
}

#[derive(Deserialize)]
struct Poll {
    requests: Vec<envelope::Request>,
}

pub struct Service {
    control: MobileControl,
    cloud: Arc<CloudRelayService>,
    root: Option<PathBuf>,
    phase: watch::Sender<Option<(Login, Phase)>>,
    changes: watch::Sender<()>,
    settings: Mutex<()>,
}

impl Service {
    fn login(&self, revision: u64) -> Result<Login, Error> {
        self.cloud
            .pairing_session()
            .filter(|login| login.0 == revision)
            .ok_or(STALE)
    }

    // Opt-in is local to the machine and the account. Never infer permission from a
    // legacy database, the presence of a cached login or a synchronized profile.
    fn home(&self, login: &Login) -> Result<PathBuf, Error> {
        Ok(self
            .root
            .as_ref()
            .ok_or(STALE)?
            .join(format!("account-{}", login.1)))
    }

    fn allowed(&self, login: &Login) -> bool {
        self.home(login)
            .is_ok_and(|home| home.join("enabled").is_file())
    }

    fn state(&self, login: &Login) -> Phase {
        if !self.allowed(login) {
            return Phase::Disabled;
        }
        self.phase
            .borrow()
            .as_ref()
            .filter(|(owner, _)| owner == login)
            .map_or(Phase::Starting, |(_, phase)| *phase)
    }

    fn report(&self, login: &Login, phase: Phase) {
        self.phase.send_replace(Some((login.clone(), phase)));
    }

    fn active(&self, login: &Login) -> bool {
        self.cloud.pairing_session().as_ref() == Some(login)
            && !*self.control.closing.borrow()
            && matches!(
                self.state(login),
                Phase::Online | Phase::Manual | Phase::Consent
            )
    }

    async fn endpoint(&self, login: &Login) -> Result<Arc<gateway::Endpoint>, Error> {
        let slot = self.control.session.lock().await;
        if !self.active(login) {
            return Err(STALE);
        }
        slot.as_ref()
            .map(|session| session.endpoint.clone())
            .ok_or(STALE)
    }

    async fn run(&self, app: AppHandle) {
        let mut changes = self.changes.subscribe();

        self.cloud.restore().await;
        loop {
            if *self.control.closing.borrow() {
                return;
            }
            changes.borrow_and_update();
            let Some(login) = self.cloud.pairing_session().filter(|l| self.allowed(l)) else {
                tokio::select! {
                    _ = changes.changed() => {},
                    _ = tokio::time::sleep(Duration::from_millis(750)) => {},
                }
                continue;
            };
            self.report(&login, Phase::Starting);
            let host_key = Uuid::new_v4().simple().to_string();
            let mut access = String::new();
            let ended = async {
                while self.cloud.pairing_session().as_ref() == Some(&login) {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            };
            let http = Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(12))
                .build();
            tokio::select! {
                biased;
                _ = changes.changed() => {},
                _ = ended => {},
                _ = async {
                    if let Ok(http) = &http {
                        self.serve(&app, http, &login, &host_key, &mut access).await;
                    }
                    self.report(&login, Phase::Unavailable);
                    self.control.stop().await;
                    tokio::time::sleep(Duration::from_secs(30)).await;
                } => {},
            }
            self.phase.send_replace(None);
            self.control.stop().await;
            if let Ok(http) = http {
                if !access.is_empty() && !*self.control.closing.borrow() {
                    let _ = http
                        .post(format!("{BASE}/leave"))
                        .bearer_auth(access)
                        .timeout(Duration::from_secs(2))
                        .json(&serde_json::json!({"host_key":host_key}))
                        .send()
                        .await;
                }
            }
        }
    }

    async fn serve(
        &self,
        app: &AppHandle,
        http: &Client,
        login: &Login,
        host_key: &str,
        access: &mut String,
    ) {
        let Ok(home) = self.home(login) else {
            return;
        };
        let Some(root) = &self.root else {
            return;
        };
        let runtime = update::Runtime::new(root.join("runtime"));
        let mut started = false;
        for candidate in runtime.candidates().await {
            if !self.allowed(login) || self.cloud.pairing_session().as_ref() != Some(login) {
                return;
            }
            if self
                .control
                .start(
                    candidate.path.clone(),
                    home.clone(),
                    Desktop::from_app(app.clone()),
                )
                .await
                .is_ok()
            {
                runtime.accept(&candidate);
                started = true;
                break;
            }
        }
        if !started {
            return;
        }
        // Automatic discovery may fail independently of an already paired phone or
        // the QR fallback. Never tear down a healthy gateway on a poll failure.
        self.report(
            login,
            if login.2 {
                Phase::Manual
            } else {
                Phase::Consent
            },
        );
        let Ok(endpoint) = self.endpoint(login).await else {
            return;
        };
        let monitor = async {
            let mut failures = 0;
            loop {
                tokio::time::sleep(Duration::from_secs(8)).await;
                if endpoint.verified().await {
                    failures = 0;
                } else {
                    failures += 1;
                    if failures >= 3 {
                        return;
                    }
                }
            }
        };
        tokio::select! {
            _ = monitor => {},
            _ = runtime.background() => {},
            _ = self.advertise(http, login, host_key, access, &endpoint), if login.2 => {},
        }
    }

    async fn advertise(
        &self,
        http: &Client,
        login: &Login,
        host_key: &str,
        access: &mut String,
        endpoint: &gateway::Endpoint,
    ) {
        let payload = serde_json::json!({"host_key":host_key, "name":computer_name()});
        loop {
            let ready = async {
                *access = self.cloud.current_access_token().await.map_err(|_| ())?;
                if !self.active(login) {
                    return Err(());
                }
                let reply = http
                    .post(format!("{BASE}/poll"))
                    .bearer_auth(&*access)
                    .json(&payload)
                    .send()
                    .await
                    .map_err(|_| ())?;
                if reply.status() == StatusCode::UNAUTHORIZED {
                    let _ = self.cloud.force_refresh_access_token().await;
                    return Err(());
                }
                if reply.status() != StatusCode::OK {
                    return Err(());
                }
                let poll: Poll = reply.json().await.map_err(|_| ())?;
                for req in poll.requests.into_iter().take(4) {
                    if !self.active(login) {
                        return Err(());
                    }
                    let token = endpoint.pair().await.map_err(|_| ())?;
                    let encrypted = req.seal(host_key, &token.token).map_err(|_| ())?;
                    if !self.active(login) {
                        return Err(());
                    }
                    let reply = http
                        .post(format!("{BASE}/answer"))
                        .bearer_auth(&*access)
                        .json(&encrypted)
                        .send()
                        .await
                        .map_err(|_| ())?;
                    if !reply.status().is_success()
                        && !matches!(reply.status(), StatusCode::NOT_FOUND | StatusCode::CONFLICT)
                    {
                        return Err(());
                    }
                }
                Ok::<(), ()>(())
            }
            .await;
            self.report(
                login,
                if ready.is_ok() {
                    Phase::Online
                } else {
                    Phase::Manual
                },
            );
            tokio::time::sleep(Duration::from_secs(if ready.is_ok() { 8 } else { 15 })).await;
        }
    }
}

fn computer_name() -> String {
    let name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    let name: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || "-_ .()".contains(*c))
        .take(48)
        .collect();
    if name.trim().is_empty() {
        format!("CR-Switch ({})", std::env::consts::OS)
    } else {
        name
    }
}

pub fn install(app: &AppHandle) {
    let service = Arc::new(Service {
        cloud: app.state::<AppState>().cloudrelay.clone(),
        root: gateway::runtime_home(|| app.path().app_local_data_dir()).ok(),
        control: MobileControl::default(),
        phase: watch::channel(None).0,
        changes: watch::channel(()).0,
        settings: Mutex::new(()),
    });
    app.manage(service.clone());
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        service.run(app).await;
    });
}

pub async fn shutdown(app: &AppHandle) {
    if let Some(service) = app.try_state::<Arc<Service>>() {
        service.control.closing.send_replace(true);
        service.changes.send_replace(());
        service.control.stop().await;
    }
}

#[tauri::command]
pub async fn cr_code_status(
    service: State<'_, Arc<Service>>,
    session_revision: u64,
) -> Result<PairingStatus, Error> {
    let login = service.login(session_revision)?;
    let phase = service.state(&login);
    let devices = if service.active(&login) {
        let devices = service.endpoint(&login).await?.devices().await?;
        if !service.active(&login) {
            return Err(STALE);
        }
        devices
    } else {
        Vec::new()
    };
    service.login(session_revision)?;
    Ok(PairingStatus {
        phase,
        computer: computer_name(),
        devices,
    })
}

#[tauri::command]
pub async fn cr_code_set_enabled(
    service: State<'_, Arc<Service>>,
    session_revision: u64,
    enabled: bool,
) -> Result<PairingStatus, Error> {
    let _lock = service.settings.lock().await;
    let login = service.login(session_revision)?;
    let home = service.home(&login)?;
    let path = home.join("enabled");
    if enabled {
        let phase = service.state(&login);
        if matches!(phase, Phase::Online | Phase::Consent | Phase::Manual) {
            return Err(STALE);
        }
        gateway::private_home(&home)?;
        crate::config::atomic_write_private(&path, b"1").map_err(|_| "无法保存手机控制设置")?;
    } else {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("无法保存手机控制设置"),
        }
    }
    service.phase.send_replace(None);
    service.changes.send_replace(());
    if !enabled {
        service.control.stop().await;
    }
    Ok(PairingStatus {
        phase: if enabled {
            Phase::Starting
        } else {
            Phase::Disabled
        },
        computer: computer_name(),
        devices: Vec::new(),
    })
}

#[tauri::command]
pub async fn cr_code_invite(
    service: State<'_, Arc<Service>>,
    session_revision: u64,
) -> Result<gateway::Pairing, Error> {
    let login = service.login(session_revision)?;
    let invitation = service.endpoint(&login).await?.pair().await?;
    if !service.active(&login) {
        return Err(STALE);
    }
    Ok(invitation)
}

#[tauri::command]
pub async fn cr_code_revoke(
    service: State<'_, Arc<Service>>,
    session_revision: u64,
    device_id: String,
) -> Result<(), Error> {
    let login = service.login(session_revision)?;
    service.endpoint(&login).await?.revoke(&device_id).await
}

#[tauri::command]
pub async fn cr_code_download() -> Option<String> {
    update::android_download().await
}
