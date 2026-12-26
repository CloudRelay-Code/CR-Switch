mod bridge;
mod envelope;
mod gateway;
#[cfg(test)]
mod tests;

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

const ENABLED: &str = "cr_code_account_pairing_enabled";
const BASE: &str = "https://vpsairobot.com/cr-code/rendezvous/v1/account";
type Login = (u64, String, bool);

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingStatus {
    enabled: bool,
    phase: &'static str,
}

#[derive(Deserialize)]
struct Poll {
    requests: Vec<envelope::Request>,
}

pub struct Service {
    control: MobileControl,
    enabled: watch::Sender<bool>,
    phase: watch::Sender<&'static str>,
    quitting: watch::Sender<bool>,
}

impl Service {
    fn status(&self) -> PairingStatus {
        let enabled = *self.enabled.borrow();
        PairingStatus {
            enabled,
            phase: if enabled {
                *self.phase.borrow()
            } else {
                "disabled"
            },
        }
    }

    async fn run(&self, app: AppHandle, cloud: Arc<CloudRelayService>) {
        let mut enabled = self.enabled.subscribe();
        let mut quitting = self.quitting.subscribe();
        let Ok(http) = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(12))
            .build()
        else {
            self.phase.send_replace("unavailable");
            return;
        };
        cloud.restore().await;
        loop {
            if *quitting.borrow() {
                return;
            }
            let login = cloud.pairing_session();
            let on = *enabled.borrow_and_update();
            let Some(login) = login.filter(|l| on && l.2) else {
                self.phase
                    .send_replace(if cloud.pairing_session().is_some() {
                        "consent"
                    } else {
                        "signedOut"
                    });
                tokio::select! {
                    _ = quitting.changed() => return,
                    _ = enabled.changed() => {},
                    _ = tokio::time::sleep(Duration::from_millis(750)) => {},
                }
                continue;
            };
            self.phase.send_replace("connecting");
            let host_key = Uuid::new_v4().simple().to_string();
            let mut last_access = String::new();
            // Cancel an outstanding request or launch on logout, account switch or disable.
            let ended = async {
                while cloud.pairing_session().as_ref() == Some(&login) {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            };
            tokio::select! {
                biased;
                _ = quitting.changed() => {},
                _ = enabled.changed() => {},
                _ = ended => {},
                _ = self.serve(&app, &cloud, &http, &login, &host_key, &mut last_access) => {},
            }
            self.control.stop().await;
            if !last_access.is_empty() && !*quitting.borrow() {
                let _ = http
                    .post(format!("{BASE}/leave"))
                    .bearer_auth(&last_access)
                    .timeout(Duration::from_secs(2))
                    .json(&serde_json::json!({"host_key":host_key}))
                    .send()
                    .await;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    async fn serve(
        &self,
        app: &AppHandle,
        cloud: &CloudRelayService,
        http: &Client,
        login: &Login,
        host_key: &str,
        access: &mut String,
    ) {
        let Ok((bin, root)) = gateway::paths(app) else {
            self.phase.send_replace("missing");
            std::future::pending::<()>().await;
            return;
        };
        if login.1.is_empty() || !login.1.bytes().all(|c| c.is_ascii_digit()) {
            self.phase.send_replace("unavailable");
            tokio::time::sleep(Duration::from_secs(10)).await;
            return;
        }
        // Keep previous installations, standalone Gateways and each account isolated.
        let home = root.join(format!("account-{}", login.1));
        let name = computer_name();
        let payload = serde_json::json!({"host_key":host_key, "name":name});
        let mut failures = 0;
        loop {
            let ready = async {
                *access = cloud.current_access_token().await.map_err(|_| ())?;
                if cloud.pairing_session().as_ref() != Some(login) {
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
                    let _ = cloud.force_refresh_access_token().await;
                    return Err(());
                }
                if reply.status() != StatusCode::OK {
                    return Err(());
                }
                let poll: Poll = reply.json().await.map_err(|_| ())?;
                // A fresh machine stays idle until a same-account phone asks for it.
                // Start again on subsequent sign-ins to reconnect existing signed devices.
                if !poll.requests.is_empty() || home.join("gateway.sqlite").is_file() {
                    self.control
                        .start(bin.clone(), home.clone(), Desktop::from_app(app.clone()))
                        .await
                        .map_err(|_| ())?;
                }
                for req in poll.requests.into_iter().take(4) {
                    if cloud.pairing_session().as_ref() != Some(login) || !*self.enabled.borrow() {
                        return Err(());
                    }
                    let invitation = self
                        .control
                        .session
                        .lock()
                        .await
                        .as_ref()
                        .ok_or(())?
                        .pairing(false);
                    let token = invitation.await.map_err(|_| ())?;
                    let encrypted = req.seal(host_key, &token.pairing_token).map_err(|_| ())?;
                    if cloud.pairing_session().as_ref() != Some(login) || !*self.enabled.borrow() {
                        return Err(());
                    }
                    let answer = http
                        .post(format!("{BASE}/answer"))
                        .bearer_auth(&*access)
                        .json(&encrypted)
                        .send()
                        .await
                        .map_err(|_| ())?;
                    if !answer.status().is_success()
                        && !matches!(
                            answer.status(),
                            StatusCode::NOT_FOUND | StatusCode::CONFLICT
                        )
                    {
                        return Err(());
                    }
                }
                Ok::<(), ()>(())
            }
            .await;
            if ready.is_ok() {
                failures = 0;
                self.phase.send_replace("online");
            } else {
                self.phase.send_replace("unavailable");
                failures += 1;
                if failures >= 3 {
                    self.control.stop().await;
                }
            }
            tokio::time::sleep(Duration::from_secs(if failures >= 3 { 20 } else { 8 })).await;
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
    let state = app.state::<AppState>();
    let enabled = state
        .db
        .get_setting(ENABLED)
        .is_ok_and(|v| v.as_deref() != Some("false"));
    let service = Arc::new(Service {
        control: MobileControl::default(),
        enabled: watch::channel(enabled).0,
        phase: watch::channel("signedOut").0,
        quitting: watch::channel(false).0,
    });
    app.manage(service.clone());
    let app = app.clone();
    let cloud = state.cloudrelay.clone();
    tauri::async_runtime::spawn(async move {
        service.run(app, cloud).await;
    });
}

pub async fn shutdown(app: &AppHandle) {
    if let Some(service) = app.try_state::<Arc<Service>>() {
        service.quitting.send_replace(true);
        service.control.closing.send_replace(true);
        service.control.stop().await;
    }
}

#[tauri::command]
pub fn cr_code_status(service: State<'_, Arc<Service>>) -> PairingStatus {
    service.status()
}

#[tauri::command]
pub async fn cr_code_set_enabled(
    service: State<'_, Arc<Service>>,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<PairingStatus, String> {
    state
        .db
        .set_setting(ENABLED, if enabled { "true" } else { "false" })
        .map_err(|_| "无法保存自动配对设置".to_owned())?;
    service.enabled.send_replace(enabled);
    if !enabled {
        service.control.stop().await;
    }
    Ok(service.status())
}
