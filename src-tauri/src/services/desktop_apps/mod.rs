//! Installation of desktop clients from the approved Wangnov mirror endpoints.
mod catalog;
mod download;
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

pub(crate) use operations::{
    continue_action, get_status, start_action, DesktopAction, DesktopStatus, Operation,
};
#[cfg(all(target_os = "macos", feature = "macos-bundle-helper"))]
pub(crate) use platform::macos_bundle_commit_helper;
