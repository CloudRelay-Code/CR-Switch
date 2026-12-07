pub(crate) mod enhancements;
pub(crate) mod launch;
mod providers;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

pub(super) fn configure_connect_host(desktop_dir: Option<PathBuf>) {
    crs_codex_connect::configure_host(crs_codex_connect::HostPaths {
        state_dir: crate::config::device_dir().join("codex-desktop"),
        codex_home: crate::codex_config::get_codex_config_dir(),
        desktop_dir,
        codex_cli: crate::codex_config::codex_desktop_cli(),
    });
}

pub(crate) fn restore(app: &AppHandle) {
    configure_connect_host(None);
    app.manage(providers::Editors::default());
    crs_codex_connect::restore();
    launch::restore(app);
}

pub(crate) async fn shutdown() {
    launch::shutdown();
    crs_codex_connect::shutdown().await;
}

pub(super) fn renderer() -> String {
    let css = serde_json::to_string(include_str!("renderer/panel.css")).expect("static CSS string");
    let icon = STANDARD.encode(include_bytes!("../../icons/32x32.png"));
    let bootstrap = format!(
        "window.__crsDesktopIcon='data:image/png;base64,{icon}';\n\
         (()=>{{const id='crs-management-style';let s=document.getElementById(id);\
         if(!s){{s=document.createElement('style');s.id=id;document.head.append(s);}}s.textContent={css};}})();"
    );
    [
        bootstrap,
        include_str!("renderer/panel.js").to_owned(),
        include_str!("renderer/providers.js").to_owned(),
        include_str!("renderer/weixin.js").to_owned(),
        include_str!("renderer/remote.js").to_owned(),
        enhancements::renderer(),
        include_str!("renderer/navigation.js").to_owned(),
    ]
    .join("\n")
}

pub(super) async fn dispatch(
    app: &AppHandle,
    route: &str,
    payload: Value,
) -> Result<Value, String> {
    handle_request(app, route, payload, false).await
}

#[tauri::command]
pub(crate) async fn codex_desktop_request(
    window: WebviewWindow,
    route: String,
    payload: Value,
) -> Result<Value, String> {
    if window.label() != "main" {
        return Err("此操作需要 CR-Switch 主管理窗口。".into());
    }
    handle_request(window.app_handle(), &route, payload, true).await
}

async fn handle_request(
    app: &AppHandle,
    route: &str,
    payload: Value,
    manager: bool,
) -> Result<Value, String> {
    match route {
        "/backend/status" => Ok(json!({
            "status": "ok",
            "version": env!("CARGO_PKG_VERSION"),
            "weixinDesktopSyncRevision": enhancements::weixin_sync_generation(&crate::settings::get_settings())
                .and_then(|generation| crs_codex_connect::desktop_sync_revision().map(|revision| format!("{generation:x}/{revision}"))),
        })),
        "/panel/visibility" if !manager => {
            let visible = payload["visible"].as_bool().ok_or("管理页状态无效。")?;
            crs_codex_connect::set_management_visible(visible);
            Ok(json!({"status": "ok"}))
        }
        "/weixin-desktop-sync" => {
            // A switch may have been turned off since the previous status reply.
            if enhancements::weixin_sync_generation(&crate::settings::get_settings()).is_some() {
                Ok(crs_codex_connect::desktop_sync())
            } else {
                Ok(json!({"weixinDesktopSync":null}))
            }
        }
        "/enhancements" => enhancements::request(app, payload).await,
        "/providers/list"
        | "/providers/edit"
        | "/providers/commit"
        | "/providers/switch"
        | "/providers/delete"
        | "/providers/test"
        | "/providers/models"
        | "/providers/endpoints" => providers::request(app, route, payload).await,
        "/mobile/page" if manager => {
            let route = payload["route"].as_str().ok_or("连接页面操作无效。")?;
            mobile_request(app, route, payload["args"].clone(), false).await
        }
        route => mobile_request(app, route, payload, manager).await,
    }
}

async fn mobile_request(
    app: &AppHandle,
    route: &str,
    payload: Value,
    manager: bool,
) -> Result<Value, String> {
    match route {
        "/weixin-connect" | "/remote-control" | "/remote-control/robots" => {
            let initial = matches!(
                (route, payload["action"].as_str()),
                ("/remote-control", Some("status")) | ("/weixin-connect", Some("state"))
            );
            let mut result = crs_codex_connect::request(route, payload, manager)
                .await
                .map_err(|err| err.to_string())?;
            if initial
                && app
                    .path()
                    .app_local_data_dir()
                    .is_ok_and(|dir| dir.join("mobile-control/cr-code/gateway.sqlite").is_file())
            {
                result["previousMobilePairing"] = true.into();
            }
            Ok(result)
        }
        "/manager/open" if payload["page"] == "weixin" => {
            crate::tray::show_main_window(app);
            app.emit_to("main", "crs-open-weixin-advanced", ())
                .map_err(|err| err.to_string())?;
            Ok(json!({"status": "ok"}))
        }
        "/mobile/open-link" => {
            let url = match payload["kind"].as_str() {
                Some("remote") => {
                    let status = crs_codex_connect::request(
                        "/remote-control",
                        json!({"action":"status"}),
                        false,
                    )
                    .await
                    .map_err(|err| err.to_string())?;
                    let url = url::Url::parse(status["url"].as_str().unwrap_or(""))
                        .map_err(|_| "远程控制服务尚未启动。")?;
                    if !matches!(url.scheme(), "http" | "https")
                        || url.host_str() != Some("127.0.0.1")
                        || url.port().is_none()
                        || !url.username().is_empty()
                        || url.password().is_some()
                    {
                        return Err("本机远控地址不可用。".into());
                    }
                    url
                }
                Some("weixin") => weixin_qr_url(payload["url"].as_str().unwrap_or(""))?,
                _ => return Err("不支持的连接地址。".into()),
            };
            crate::host_open::open_url(app, url.as_str())
                .map_err(|_| "无法启动系统浏览器。".to_owned())?;
            Ok(json!({"status":"ok"}))
        }
        _ => Err("当前管理页不支持此操作。".into()),
    }
}

fn weixin_qr_url(raw: &str) -> Result<url::Url, String> {
    let invalid = "请使用微信扫描页面中的二维码。";
    let url = url::Url::parse(raw).map_err(|_| invalid.to_owned())?;
    if raw.len() > 4096
        || url.scheme() != "https"
        || url.host_str() != Some("liteapp.weixin.qq.com")
        || !url.path().starts_with("/q/")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid.into());
    }
    Ok(url)
}
