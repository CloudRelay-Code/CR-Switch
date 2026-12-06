mod app_paths;
mod bridge;
mod codex_sqlite;
pub mod commands;
pub mod connect;
mod diagnostic_log;
mod host;
mod model_catalog;
pub mod remote_control;
pub mod settings;
pub mod weixin_connect_bridge;
pub use host::{
    HostPaths, bind_desktop_target, configure_host, set_desktop_port, set_management_visible,
};

use serde_json::Value;

pub async fn request(route: &str, payload: Value, manager: bool) -> anyhow::Result<Value> {
    anyhow::ensure!(host::configured(), "微信和远控服务尚未初始化");
    match route {
        "/weixin-connect" => weixin_connect_bridge::request(payload, manager).await,
        "/remote-control" => {
            tokio::task::spawn_blocking(move || remote_control::bridge_route(&payload)).await?
        }
        "/remote-control/robots" => remote_control::robots_bridge_route(&payload).await,
        _ => anyhow::bail!("未知管理接口：{route}"),
    }
}

pub fn restore() {
    if !host::configured() {
        return;
    }
    remote_control::mark_hosted_by_this_process();
    commands::restore_connections();
}

pub async fn shutdown() {
    commands::shutdown_connections().await;
}

pub fn desktop_sync_revision() -> Option<String> {
    connect::desktop_sync::revision(&host::codex_home())
        .ok()
        .flatten()
}
pub fn desktop_sync() -> Value {
    serde_json::json!({"weixinDesktopSyncRevision":desktop_sync_revision(),
        "weixinDesktopSync":connect::desktop_sync::pending()})
}

#[cfg(test)]
#[path = "../tests/common/host.rs"]
mod test_host;
