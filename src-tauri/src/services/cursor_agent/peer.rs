//! Verify both ends of a connection against the actual launched process, never an HTTP header.
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
#[path = "peer/macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "peer/windows.rs"]
mod platform;

#[derive(Clone, PartialEq, Eq, serde::Deserialize)]
pub(super) struct Root {
    pub pid: u32,
    pub birth: String,
    pub exe: PathBuf,
}

#[cfg(any(windows, target_os = "macos"))]
pub(super) fn running() -> Result<bool, String> {
    platform::running().ok_or_else(|| "cursorAgentLaunch".into())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(super) fn running() -> Result<bool, String> {
    Err("cursorAgentNoClient".into())
}

#[cfg(any(test, windows, target_os = "macos"))]
pub(super) fn match_chain(root: &Root, chain: &[Root], install: &Path) -> bool {
    if chain.is_empty()
        || chain.len() > 32
        || chain.last() != Some(root)
        || !root.exe.starts_with(install)
    {
        return false;
    }
    let mut pids = std::collections::HashSet::new();
    chain.iter().all(|p| {
        if p.pid <= 1 || p.birth.is_empty() || !pids.insert(p.pid) || !p.exe.starts_with(install) {
            return false;
        }
        if p.exe == root.exe {
            return true;
        }
        #[cfg(target_os = "macos")]
        {
            ["Cursor Helper", "Cursor Helper (Plugin)"]
                .iter()
                .any(|name| {
                    p.exe == install.join(format!("Frameworks/{name}.app/Contents/MacOS/{name}"))
                })
        }
        #[cfg(not(target_os = "macos"))]
        false
    })
}

pub(super) fn identify(pid: u32, expected: &Path) -> Option<Root> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let root = platform::identity(pid)?;
        (root.exe == expected.canonicalize().ok()?).then_some(root)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (pid, expected);
        None
    }
}

pub(super) fn owns(root: &Root, client_port: u16, proxy_port: u16) -> bool {
    if client_port == 0 || proxy_port == 0 || client_port == proxy_port {
        return false;
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let Some(install) = root.exe.parent() else {
            return false;
        };
        #[cfg(target_os = "macos")]
        let install = install.parent().unwrap_or(install);
        platform::chain(root, client_port, proxy_port)
            .is_some_and(|chain| match_chain(root, &chain, install))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = root;
        false
    }
}
