//! Installation of desktop clients from the CloudRelay download sites.
mod catalog;
#[cfg(any(windows, test))]
mod codex_entry;
mod download;
mod lifecycle;
mod operations;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DesktopAppId {
    ClaudeDesktop,
    ChatgptDesktop,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct Host {
    platform: &'static str,
    arch: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Installation {
    id: String,
    version: Option<String>,
    build: Option<String>,
    channel: String,
    location: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Artifact {
    url: String,
    filename: String,
    size: u64,
    sha256: Option<String>,
    signature: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Release {
    version: String,
    build: Option<String>,
    minimum_os: Option<String>,
    artifact: Artifact,
    deltas: Vec<(String, Artifact)>,
}

pub(crate) use lifecycle::{
    native_action, native_status, prepare_selected, validate_installation_id, DesktopProcessKey,
    NativeDesktopAction, NativeDesktopProbe, NativeDesktopStatus,
};
pub(crate) use operations::{
    acquire_codex_action, continue_action, get_status, start_action, CodexActionGuard,
    DesktopAction, DesktopStatus, Operation,
};
#[cfg(all(target_os = "macos", feature = "macos-bundle-helper"))]
pub(crate) use platform::macos_bundle_commit_helper;
#[cfg(target_os = "linux")]
pub(crate) use platform::track_codex_child;

/// Re-resolved from the current user's installed applications on every desktop attachment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CodexInstallation {
    pub app_dir: std::path::PathBuf,
    pub executable: std::path::PathBuf,
    #[cfg(target_os = "windows")]
    pub app_user_model_id: String,
}

#[cfg(target_os = "windows")]
pub(crate) use platform::{
    activate_registered_desktop, codex_socket_owner, invoke_query as windows_process_query,
    open_managed, ACTIVATE_REGISTERED_DESKTOP,
};
pub(crate) use platform::{codex_installation, codex_is_running, codex_native_probe};
