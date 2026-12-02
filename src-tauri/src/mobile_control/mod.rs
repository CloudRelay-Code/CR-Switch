mod bridge;
mod gateway;
#[cfg(test)]
mod tests;

use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Manager, State};
use tokio::sync::{watch, Mutex};

use self::bridge::{Bridge, Desktop};
use self::gateway::{Pairing, Session};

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

pub async fn shutdown(app: &AppHandle) {
    if let Some(control) = app.try_state::<MobileControl>() {
        control.closing.send_replace(true);
        control.stop().await;
    }
}

#[tauri::command]
pub async fn mobile_control_status(control: State<'_, MobileControl>) -> Result<Status, String> {
    let slot = control.session.lock().await;
    let running = match slot.as_ref() {
        Some(s) => s.running().await,
        None => false,
    };
    Ok(Status { running })
}

#[tauri::command]
pub async fn mobile_control_start(
    app: AppHandle,
    control: State<'_, MobileControl>,
) -> Result<Status, String> {
    let (path, home) = gateway::paths(&app)?;
    control.start(path, home, Desktop::from_app(app)).await
}

#[tauri::command]
pub async fn mobile_control_stop(control: State<'_, MobileControl>) -> Result<Status, String> {
    control.stop().await;
    Ok(Status { running: false })
}

#[tauri::command]
pub async fn mobile_control_pair(control: State<'_, MobileControl>) -> Result<Pairing, String> {
    let request = control
        .session
        .lock()
        .await
        .as_ref()
        .ok_or("请先启动手机控制")?
        .pairing(true);
    Ok(request.await?)
}
