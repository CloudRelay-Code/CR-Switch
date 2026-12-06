use crate::services::desktop_apps::CodexInstallation;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Instance {
    pub installation_id: String,
    pub pid: u32,
    pub port: u16,
    pub browser_id: String,
}

impl Instance {
    pub fn read() -> Option<Self> {
        let path = crate::config::device_dir().join("codex-desktop-session.json");
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > 8192 {
            return None;
        }
        let record: Self = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        if record.pid <= 1
            || record.port == 0
            || uuid::Uuid::parse_str(&record.browser_id).is_err()
            || record.installation_id.is_empty()
        {
            return None;
        }
        Some(record)
    }

    pub fn remember(&self) -> Result<(), String> {
        let path = crate::config::device_dir().join("codex-desktop-session.json");
        crate::config::atomic_write_private(
            &path,
            &serde_json::to_vec(self).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())
    }
}

#[cfg(any(test, target_os = "linux"))]
fn socket_matches(record: &str, owned: &[u64], port: u16, peer: Option<u16>) -> bool {
    let fields: Vec<_> = record.split_ascii_whitespace().collect();
    if fields.len() < 10 || fields[1] != format!("0100007F:{port:04X}") {
        return false;
    }
    let connection = match peer {
        None => fields[3] == "0A" && fields[2] == "00000000:0000",
        Some(remote) => fields[3] == "01" && fields[2] == format!("0100007F:{remote:04X}"),
    };
    connection
        && fields[9]
            .parse::<u64>()
            .is_ok_and(|inode| owned.contains(&inode))
}

#[cfg(target_os = "linux")]
fn owns_socket(
    app: &CodexInstallation,
    pid: u32,
    port: u16,
    peer: Option<u16>,
) -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt;
    let root = std::path::PathBuf::from(format!("/proc/{pid}"));
    if !std::fs::metadata(&root).is_ok_and(|m| m.uid() == unsafe { libc::geteuid() })
        || std::fs::read_link(root.join("exe")).ok().as_ref() != Some(&app.executable)
    {
        return Ok(false);
    }
    let mut sockets = Vec::new();
    for entry in std::fs::read_dir(root.join("fd"))
        .map_err(|e| e.to_string())?
        .flatten()
    {
        if let Ok(target) = std::fs::read_link(entry.path()) {
            if let Some(inode) = target
                .to_str()
                .and_then(|s| s.strip_prefix("socket:["))
                .and_then(|s| s.strip_suffix(']'))
                .and_then(|s| s.parse().ok())
            {
                sockets.push(inode);
            }
        }
    }
    let table = std::fs::read_to_string(root.join("net/tcp")).map_err(|e| e.to_string())?;
    Ok(table
        .lines()
        .any(|line| socket_matches(line, &sockets, port, peer)))
}

#[cfg(target_os = "macos")]
fn owns_socket(
    app: &CodexInstallation,
    pid: u32,
    port: u16,
    peer: Option<u16>,
) -> Result<bool, String> {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    #[link(name = "proc")]
    extern "C" {
        fn proc_pidpath(pid: i32, buffer: *mut libc::c_void, len: u32) -> i32;
    }

    let mut buffer = [0_u8; 4096];
    let count =
        unsafe { proc_pidpath(pid as i32, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if count <= 0 {
        return Ok(false);
    }
    let end = buffer
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(count as usize);
    if std::path::Path::new(OsStr::from_bytes(&buffer[..end]))
        .canonicalize()
        .ok()
        .as_ref()
        != Some(&app.executable)
    {
        return Ok(false);
    }
    let state = if peer.is_some() {
        "-sTCP:ESTABLISHED"
    } else {
        "-sTCP:LISTEN"
    };
    let out = std::process::Command::new("/usr/sbin/lsof")
        .args([
            "-nP",
            "-a",
            "-p",
            &pid.to_string(),
            "-u",
            &unsafe { libc::geteuid() }.to_string(),
            &format!("-iTCP@127.0.0.1:{port}"),
            state,
            "-Fn",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    let name = match peer {
        None => format!("n127.0.0.1:{port}"),
        Some(remote) => format!("n127.0.0.1:{port}->127.0.0.1:{remote}"),
    };
    Ok(out.status.success()
        && String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|line| line == name))
}

#[cfg(target_os = "windows")]
fn owns_socket(
    app: &CodexInstallation,
    pid: u32,
    port: u16,
    peer: Option<u16>,
) -> Result<bool, String> {
    crate::services::desktop_apps::codex_socket_owner(app, pid, port, peer)
}

pub(super) async fn verified_socket(
    app: &CodexInstallation,
    instance: &Instance,
    peer: Option<u16>,
) -> Result<bool, String> {
    let (app, pid, port) = (app.clone(), instance.pid, instance.port);
    tokio::task::spawn_blocking(move || owns_socket(&app, pid, port, peer))
        .await
        .map_err(|e| e.to_string())?
}

pub(super) fn owns_mirror_peer(
    app: &CodexInstallation,
    instance: &Instance,
    peer: std::net::SocketAddr,
) -> bool {
    peer.ip() == std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        && owns_socket(app, instance.pid, instance.port, Some(peer.port())).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_socket_must_be_loopback_and_owned_by_the_selected_process() {
        let socket = "  0: 0100007F:240B 00000000:0000 0A 0:0 00:0 0 1000 0 431 1 0";
        assert!(socket_matches(socket, &[431], 9227, None));
        assert!(!socket_matches(socket, &[981], 9227, None));
        assert!(!socket_matches(
            &socket.replace("0100007F", "00000000"),
            &[431],
            9227,
            None
        ));
        let connected = socket.replace("00000000:0000 0A", "0100007F:ABCD 01");
        assert!(socket_matches(&connected, &[431], 9227, Some(0xABCD)));
        assert!(!socket_matches(&connected, &[431], 9227, Some(0xABCE)));
    }
}
