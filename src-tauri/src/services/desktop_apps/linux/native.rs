use super::super::{CodexInstallation, DesktopProcessKey, NativeDesktopProbe};
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::{fs, io};

fn parse_linux_proc_stat_starttime(stat_content: &str) -> Option<String> {
    let rparen_idx = stat_content.rfind(')')?;
    let rest = stat_content.get(rparen_idx + 1..)?.trim_start();
    // The first field after comm is state (field 3). Start time is field 22.
    let mut parts = rest.split_whitespace();
    parts.nth(19).map(|s| s.to_string())
}

fn start_time(dir: &Path) -> Option<String> {
    parse_linux_proc_stat_starttime(&fs::read_to_string(dir.join("stat")).ok()?)
        .filter(|birth| birth.parse::<u64>().is_ok())
}

fn login_session(dir: &Path) -> Option<u32> {
    // Login audit IDs span processes started through different launchers.
    fs::read_to_string(dir.join("sessionid"))
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|id| *id != u32::MAX)
}

#[derive(PartialEq, Eq)]
struct GraphicalSession {
    mount_namespace: PathBuf,
    login: Option<Vec<u8>>,
    display: Option<Vec<u8>>,
    wayland_socket: Option<Vec<u8>>,
    runtime_dir: Option<Vec<u8>>,
}

fn graphical_session(dir: &Path) -> Option<GraphicalSession> {
    // Only retain the graphical session identifiers. A very large or unreadable
    // environment is insufficient evidence to select a destructive target.
    const LIMIT: u64 = 256 * 1024;
    let mut bytes = Vec::new();
    fs::File::open(dir.join("environ"))
        .ok()?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    let get = |prefix: &[u8]| {
        bytes
            .split(|b| *b == 0)
            .find_map(|entry| entry.strip_prefix(prefix))
            .filter(|v| !v.is_empty())
            .map(<[u8]>::to_vec)
    };
    let display = get(b"DISPLAY=");
    let wayland_socket = get(b"WAYLAND_DISPLAY=");
    let runtime_dir = get(b"XDG_RUNTIME_DIR=");
    if wayland_socket.is_none() && display.is_none() {
        return None;
    }
    if wayland_socket
        .as_ref()
        .is_some_and(|socket| !socket.starts_with(b"/"))
        && runtime_dir
            .as_ref()
            .is_none_or(|runtime| !runtime.starts_with(b"/"))
    {
        return None;
    }
    Some(GraphicalSession {
        mount_namespace: fs::read_link(dir.join("ns/mnt")).ok()?,
        login: get(b"XDG_SESSION_ID="),
        display,
        wayland_socket,
        runtime_dir,
    })
}

// Electron can clear its initial environment after startup. Both launch
// paths retain the exact child generation until the corresponding wait ends.
static LAUNCHED: Mutex<Option<DesktopProcessKey>> = Mutex::new(None);

struct TrackedChild(DesktopProcessKey);

impl Drop for TrackedChild {
    fn drop(&mut self) {
        let mut latest = LAUNCHED.lock().unwrap_or_else(|err| err.into_inner());
        if latest.as_ref() == Some(&self.0) {
            *latest = None;
        }
    }
}

fn track_child_at(proc_dir: &Path, pid: u32) -> Option<TrackedChild> {
    let birth = start_time(&proc_dir.join(pid.to_string()))?;
    let key = DesktopProcessKey { pid, birth };
    *LAUNCHED.lock().unwrap_or_else(|err| err.into_inner()) = Some(key.clone());
    Some(TrackedChild(key))
}

pub(crate) fn track_codex_child(pid: u32) -> Option<impl Drop> {
    track_child_at(Path::new("/proc"), pid)
}

fn login_scope(dir: &Path) -> Option<String> {
    let cgroup = fs::read_to_string(dir.join("cgroup")).ok()?;
    let path = cgroup.lines().find_map(|line| line.strip_prefix("0::"))?;
    let session = Path::new(path).ancestors().find(|ancestor| {
        ancestor
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("session-") && name.ends_with(".scope"))
    })?;
    Some(session.to_str()?.to_owned())
}

fn same_login(current_dir: &Path, target_dir: &Path, pid: u32, birth: &str) -> bool {
    match (login_session(current_dir), login_session(target_dir)) {
        (Some(current), Some(target)) => return current == target,
        (None, None) => {}
        _ => return false,
    }
    let current = graphical_session(current_dir);
    let target = graphical_session(target_dir);
    if let (Some(current), Some(target)) = (&current, &target) {
        return current == target;
    }
    if let (Some(current), Some(target)) = (login_scope(current_dir), login_scope(target_dir)) {
        return current == target;
    }
    current.is_some()
        && LAUNCHED
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .as_ref()
            .is_some_and(|child| child.pid == pid && child.birth == birth)
}

fn is_rewritten_helper_title(program: &[u8], executable: &Path) -> bool {
    // Some official builds rewrite argv into a single process title. The
    // selected executable and its first switch survive even on truncated titles.
    let Some(suffix) = program.strip_prefix(executable.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    let Some(role) = suffix.strip_prefix(b" --type=") else {
        return false;
    };
    role.first().is_some_and(|ch| !ch.is_ascii_whitespace())
}

fn has_exited(dir: &Path) -> bool {
    // /proc/<pid> can remain briefly after exit while the parent reaps it.
    fs::read_link(dir.join("exe")).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

fn probe_at(executable: &Path, proc_dir: &Path, uid: u32) -> Result<NativeDesktopProbe, String> {
    let entries =
        fs::read_dir(proc_dir).map_err(|e| format!("Cannot inspect desktop processes: {e}"))?;
    let current_dir = proc_dir.join("self");
    let mut found = None;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let dir = entry.path();
        if !fs::metadata(&dir).is_ok_and(|meta| meta.uid() == uid) {
            continue;
        }
        let image = match fs::read_link(dir.join("exe")) {
            Ok(path) => path,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                // A protected process may be unrelated. If its kernel name matches
                // our selected desktop we cannot prove that opening is safe.
                if fs::read(dir.join("comm")).ok().is_some_and(|name| {
                    executable
                        .file_name()
                        .is_some_and(|exe| exe.as_encoded_bytes() == name.trim_ascii_end())
                }) {
                    return Err(format!("Cannot identify the desktop process {pid}: {e}"));
                }
                continue;
            }
        };
        let removed = image
            .as_os_str()
            .as_encoded_bytes()
            .strip_suffix(b" (deleted)")
            == Some(executable.as_os_str().as_encoded_bytes());
        if image != executable && !removed {
            continue;
        }
        let birth = start_time(&dir);
        let cmdline = fs::read(dir.join("cmdline")).unwrap_or_default();
        let mut args = cmdline.split(|byte| *byte == 0);
        let Some(program) = args.next().filter(|arg| !arg.is_empty()) else {
            if has_exited(&dir) {
                continue;
            }
            return Ok(NativeDesktopProbe::Ambiguous);
        };
        let name = program.rsplit(|byte| *byte == b'/').next();
        if is_rewritten_helper_title(program, executable)
            || matches!(
                name,
                Some(
                    b"crashpad_handler"
                        | b"chrome_crashpad_handler"
                        | b"browser_crashpad_handler"
                        | b"codex-cli"
                )
            )
            || program.ends_with(b"/resources/codex")
            || args
                .clone()
                .any(|arg| arg == b"--type" || arg.starts_with(b"--type="))
        {
            continue;
        }
        if removed
            || args.any(|arg| arg == b"--user-data-dir" || arg.starts_with(b"--user-data-dir="))
            || found.is_some()
        {
            if has_exited(&dir) {
                continue;
            }
            return Ok(NativeDesktopProbe::Ambiguous);
        }
        let verified = birth.filter(|birth| {
            same_login(&current_dir, &dir, pid, birth) && start_time(&dir).as_ref() == Some(birth)
        });
        match verified {
            Some(birth) => found = Some(DesktopProcessKey { pid, birth }),
            None if has_exited(&dir) => continue,
            None => return Ok(NativeDesktopProbe::Ambiguous),
        }
    }
    Ok(found.map_or(NativeDesktopProbe::Stopped, NativeDesktopProbe::Running))
}

pub(crate) fn codex_native_probe(app: &CodexInstallation) -> Result<NativeDesktopProbe, String> {
    probe_at(&app.executable, Path::new("/proc"), unsafe {
        libc::geteuid()
    })
}

pub(crate) fn codex_native_open(app: &CodexInstallation) -> Result<(), String> {
    let mut child = Command::new(&app.executable)
        .current_dir(&app.app_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Cannot open the selected desktop: {e}"))?;
    let tracked = track_codex_child(child.id());
    std::thread::spawn(move || {
        let _ = child.wait();
        drop(tracked);
    });
    Ok(())
}

pub(crate) fn codex_native_close(
    app: &CodexInstallation,
    target: &DesktopProcessKey,
    force: bool,
) -> Result<(), String> {
    // Pin the process before checking its generation. A numeric PID can be
    // recycled between a final /proc read and an ordinary kill(2) call.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, target.pid as libc::pid_t, 0u32) };
    if fd < 0 {
        let e = io::Error::last_os_error();
        if e.raw_os_error() == Some(libc::ESRCH) {
            return Ok(());
        }
        return Err(format!("Cannot identify the selected desktop process: {e}"));
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    match codex_native_probe(app)? {
        NativeDesktopProbe::Stopped => return Ok(()),
        NativeDesktopProbe::Running(key) if key == *target => (),
        _ => return Err("The selected desktop instance changed. Recheck its status.".into()),
    }
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    let result = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0u32,
        )
    };
    if result < 0 {
        let e = io::Error::last_os_error();
        if e.raw_os_error() != Some(libc::ESRCH) {
            return Err(format!("Cannot close the selected desktop: {e}"));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;
