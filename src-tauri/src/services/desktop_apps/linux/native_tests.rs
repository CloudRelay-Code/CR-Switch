use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::process::Child;
use std::time::{Duration, Instant};
use tempfile::tempdir;

#[test]
fn linux_proc_stat_starttime_parsing_tests() {
    let stat = "66483 (cat) R 61311 66483 66483 34818 66483 4194304 215 0 0 0 0 0 0 0 22 0 1 0 8908263 9170944 428 18446744073709551615";
    assert_eq!(
        parse_linux_proc_stat_starttime(stat),
        Some("8908263".to_string())
    );
    let complex_stat = "12345 (ChatGPT (Dev)) S 1000 12345 12345 0 0 4194304 100 0 0 0 10 5 0 0 20 0 5 0 12345678 1000000 500";
    assert_eq!(
        parse_linux_proc_stat_starttime(complex_stat),
        Some("12345678".to_string())
    );
    assert_eq!(parse_linux_proc_stat_starttime(""), None);
    assert_eq!(parse_linux_proc_stat_starttime("12345 (cat)"), None);
    assert_eq!(parse_linux_proc_stat_starttime("12345 cat R 1 2 3"), None);
}

fn process(proc_dir: &Path, pid: u32, executable: &Path, cmdline: &[u8]) {
    let dir = proc_dir.join(pid.to_string());
    fs::create_dir_all(&dir).unwrap();
    let current = proc_dir.join("self");
    fs::create_dir_all(&current).unwrap();
    if !current.join("sessionid").exists() {
        fs::write(current.join("sessionid"), "7").unwrap();
    }
    fs::write(dir.join("sessionid"), "7").unwrap();
    symlink(executable, dir.join("exe")).unwrap();
    fs::write(dir.join("cmdline"), cmdline).unwrap();
    fs::write(
        dir.join("stat"),
        format!("{pid} (Desktop) S {} 321", "0 ".repeat(18)),
    )
    .unwrap();
}

#[test]
fn only_a_unique_main_process_of_the_selected_installation_is_running() {
    let root = tempdir().unwrap();
    let exe = Path::new("/opt/ChatGPT/chatgpt");
    let uid = unsafe { libc::geteuid() };
    process(root.path(), 11, exe, b"chatgpt\0--type=renderer\0");
    process(root.path(), 12, exe, b"chatgpt\0--type\0gpu-process\0");
    process(
        root.path(),
        17,
        exe,
        b"/opt/ChatGPT/chrome_crashpad_handler\0--monitor-self\0",
    );
    process(
        root.path(),
        18,
        Path::new("/opt/ChatGPT/chatgpt (deleted)"),
        b"chatgpt\0--type=renderer\0",
    );
    process(root.path(), 19, exe, b"/opt/ChatGPT/resources/codex\0");
    process(
        root.path(),
        13,
        Path::new("/opt/other/chatgpt"),
        b"chatgpt\0",
    );
    process(
        root.path(),
        14,
        Path::new("/opt/ChatGPT/resources/codex"),
        b"codex\0",
    );
    assert_eq!(
        probe_at(exe, root.path(), uid).unwrap(),
        NativeDesktopProbe::Stopped
    );
    process(
        root.path(),
        15,
        exe,
        b"chatgpt\0/path with --type=renderer inside\0",
    );
    assert_eq!(
        probe_at(exe, root.path(), uid).unwrap(),
        NativeDesktopProbe::Running(DesktopProcessKey {
            pid: 15,
            birth: "321".into()
        })
    );
    process(root.path(), 16, exe, b"chatgpt\0");
    assert_eq!(
        probe_at(exe, root.path(), uid).unwrap(),
        NativeDesktopProbe::Ambiguous
    );
}

#[test]
fn isolated_unknown_and_replaced_executables_cannot_be_restarted() {
    let exe = Path::new("/opt/ChatGPT/chatgpt");
    let uid = unsafe { libc::geteuid() };
    for (path, cmdline) in [
        (exe, &b"chatgpt\0--user-data-dir=/tmp/profile\0"[..]),
        (exe, &b"chatgpt\0--user-data-dir\0/tmp/profile\0"[..]),
        (exe, &b""[..]),
        (
            Path::new("/opt/ChatGPT/chatgpt (deleted)"),
            &b"chatgpt\0"[..],
        ),
    ] {
        let root = tempdir().unwrap();
        process(root.path(), 15, path, cmdline);
        assert_eq!(
            probe_at(exe, root.path(), uid).unwrap(),
            NativeDesktopProbe::Ambiguous
        );
    }
}

#[test]
fn another_login_session_is_not_a_restart_target() {
    let root = tempdir().unwrap();
    let exe = Path::new("/opt/ChatGPT/chatgpt");
    let uid = unsafe { libc::geteuid() };
    fs::create_dir(root.path().join("self")).unwrap();
    fs::write(root.path().join("self/sessionid"), "7").unwrap();
    process(root.path(), 15, exe, b"chatgpt\0");
    fs::write(root.path().join("15/sessionid"), "8").unwrap();
    assert_eq!(
        probe_at(exe, root.path(), uid).unwrap(),
        NativeDesktopProbe::Ambiguous
    );
}

#[test]
fn missing_audit_ids_require_a_shared_graphical_session() {
    let root = tempdir().unwrap();
    let exe = Path::new("/opt/ChatGPT/chatgpt");
    let uid = unsafe { libc::geteuid() };
    process(root.path(), 15, exe, b"chatgpt\0");
    let current = root.path().join("self");
    let target = root.path().join("15");
    for dir in [&current, &target] {
        fs::write(dir.join("sessionid"), u32::MAX.to_string()).unwrap();
        fs::create_dir(dir.join("ns")).unwrap();
        symlink("mnt:[42]", dir.join("ns/mnt")).unwrap();
    }
    let observe = || probe_at(exe, root.path(), uid).unwrap();
    assert_eq!(observe(), NativeDesktopProbe::Ambiguous);
    fs::write(current.join("environ"), b"DISPLAY=:13\0").unwrap();
    fs::write(target.join("environ"), b"DISPLAY=:14\0").unwrap();
    assert_eq!(observe(), NativeDesktopProbe::Ambiguous);
    fs::write(target.join("environ"), b"DISPLAY=:13\0").unwrap();
    assert!(matches!(observe(), NativeDesktopProbe::Running(_)));

    let wayland = b"XDG_SESSION_ID=c8\0WAYLAND_DISPLAY=wayland-0\0XDG_RUNTIME_DIR=/run/user/1000\0";
    fs::write(current.join("environ"), wayland).unwrap();
    fs::write(
        target.join("environ"),
        b"XDG_SESSION_ID=c5\0WAYLAND_DISPLAY=wayland-0\0XDG_RUNTIME_DIR=/run/user/1000\0",
    )
    .unwrap();
    assert_eq!(observe(), NativeDesktopProbe::Ambiguous);
    fs::write(
        target.join("environ"),
        b"XDG_SESSION_ID=c8\0WAYLAND_DISPLAY=wayland-0\0XDG_RUNTIME_DIR=/run/test\0",
    )
    .unwrap();
    assert_eq!(observe(), NativeDesktopProbe::Ambiguous);
    fs::write(target.join("environ"), wayland).unwrap();
    assert!(matches!(observe(), NativeDesktopProbe::Running(_)));
    fs::remove_file(target.join("ns/mnt")).unwrap();
    symlink("mnt:[200]", target.join("ns/mnt")).unwrap();
    assert_eq!(observe(), NativeDesktopProbe::Ambiguous);
}

// The ordinary-open fixture and the managed-child fixture share LAUNCHED.
static LAUNCH_TEST: Mutex<()> = Mutex::new(());

#[test]
fn a_managed_child_with_a_cleared_environment_needs_its_exact_live_generation() {
    let _guard = LAUNCH_TEST.lock().unwrap();
    let root = tempdir().unwrap();
    let exe = Path::new("/opt/ChatGPT/chatgpt");
    let uid = unsafe { libc::geteuid() };
    let pid = 9001;
    process(
        root.path(),
        pid,
        exe,
        b"chatgpt\0--remote-debugging-port=12345\0",
    );
    let current = root.path().join("self");
    let target = root.path().join(pid.to_string());
    for dir in [&current, &target] {
        fs::remove_file(dir.join("sessionid")).unwrap();
    }
    fs::create_dir(current.join("ns")).unwrap();
    symlink("mnt:[42]", current.join("ns/mnt")).unwrap();
    fs::write(current.join("environ"), b"DISPLAY=:13\0").unwrap();
    fs::write(target.join("environ"), b"").unwrap();
    let observe = || probe_at(exe, root.path(), uid).unwrap();
    assert_eq!(observe(), NativeDesktopProbe::Ambiguous);
    let first = track_child_at(root.path(), pid).unwrap();
    assert_eq!(
        observe(),
        NativeDesktopProbe::Running(DesktopProcessKey {
            pid,
            birth: "321".into()
        })
    );

    // A recycled PID does not inherit the old launch, and a delayed waiter
    // cannot remove the registration for the replacement.
    fs::write(
        target.join("stat"),
        format!("{pid} (Desktop) S {} 322", "0 ".repeat(18)),
    )
    .unwrap();
    assert_eq!(observe(), NativeDesktopProbe::Ambiguous);
    let next = track_child_at(root.path(), pid).unwrap();
    drop(first);
    assert_eq!(
        observe(),
        NativeDesktopProbe::Running(DesktopProcessKey {
            pid,
            birth: "322".into()
        })
    );
    drop(next);
    assert_eq!(observe(), NativeDesktopProbe::Ambiguous);
}

#[test]
fn a_systemd_session_scope_survives_the_application_clearing_its_environment() {
    let root = tempdir().unwrap();
    let exe = Path::new("/opt/ChatGPT/chatgpt");
    let uid = unsafe { libc::geteuid() };
    process(root.path(), 15, exe, b"chatgpt\0");
    let current = root.path().join("self");
    let target = root.path().join("15");
    for dir in [&current, &target] {
        fs::remove_file(dir.join("sessionid")).unwrap();
        fs::write(
            dir.join("cgroup"),
            "0::/user.slice/user-1000.slice/session-4.scope/app",
        )
        .unwrap();
    }
    assert!(matches!(
        probe_at(exe, root.path(), uid).unwrap(),
        NativeDesktopProbe::Running(_)
    ));
    fs::write(
        target.join("cgroup"),
        "0::/user.slice/user-1000.slice/session-5.scope/app",
    )
    .unwrap();
    assert_eq!(
        probe_at(exe, root.path(), uid).unwrap(),
        NativeDesktopProbe::Ambiguous
    );
    for dir in [&current, &target] {
        fs::write(
            dir.join("cgroup"),
            "0::/user.slice/user-1000.slice/user@1000.service",
        )
        .unwrap();
    }
    assert_eq!(
        probe_at(exe, root.path(), uid).unwrap(),
        NativeDesktopProbe::Ambiguous
    );
}

#[test]
fn official_electron_helpers_can_rewrite_their_arguments_into_one_process_title() {
    let root = tempdir().unwrap();
    let exe = Path::new("/usr/lib/chatgpt/ChatGPT");
    let uid = unsafe { libc::geteuid() };
    for (index, role) in ["zygote", "gpu-process", "utility", "renderer"]
        .iter()
        .enumerate()
    {
        let title = format!(
            "/usr/lib/chatgpt/ChatGPT --type={role} --user-data-dir=/home/test/.config/Codex\0\0"
        );
        process(root.path(), 11 + index as u32, exe, title.as_bytes());
    }
    assert_eq!(
        probe_at(exe, root.path(), uid).unwrap(),
        NativeDesktopProbe::Stopped
    );
    process(root.path(), 20, exe, b"/usr/lib/chatgpt/ChatGPT\0");
    assert_eq!(
        probe_at(exe, root.path(), uid).unwrap(),
        NativeDesktopProbe::Running(DesktopProcessKey {
            pid: 20,
            birth: "321".into()
        })
    );
}

struct FixtureChild(Child);

impl Drop for FixtureChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn the_kernel_signals_only_the_verified_generation() {
    // Headless runners may have neither audit nor graphical session metadata.
    // Give this test process and its child an isolated display identity.
    if login_session(Path::new("/proc/self")).is_none()
        && graphical_session(Path::new("/proc/self")).is_none()
    {
        assert!(
            std::env::var_os("CRS_LIFECYCLE_TEST_DISPLAY").is_none(),
            "fixture display unavailable"
        );
        let current = std::thread::current();
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", current.name().expect("libtest test name")])
            .env("CRS_LIFECYCLE_TEST_DISPLAY", "1")
            .env("DISPLAY", ":193")
            .env_remove("WAYLAND_DISPLAY")
            .status()
            .unwrap();
        assert!(result.success());
        return;
    }
    let dir = tempdir().unwrap();
    let app = CodexInstallation {
        app_dir: dir.path().into(),
        executable: dir.path().join("test-desktop"),
    };
    fs::copy("/bin/sleep", &app.executable).unwrap();
    for (force, signal) in [(false, libc::SIGTERM), (true, libc::SIGKILL)] {
        let mut child = FixtureChild(Command::new(&app.executable).arg("60").spawn().unwrap());
        let NativeDesktopProbe::Running(key) = codex_native_probe(&app).unwrap() else {
            panic!("fixture should be running");
        };
        assert_eq!(key.pid, child.0.id());
        let stale = DesktopProcessKey {
            pid: key.pid,
            birth: "previous".into(),
        };
        assert!(codex_native_close(&app, &stale, force).is_err());
        assert!(child.0.try_wait().unwrap().is_none());
        codex_native_close(&app, &key, force).unwrap();
        assert_eq!(child.0.wait().unwrap().signal(), Some(signal));
        assert_eq!(
            codex_native_probe(&app).unwrap(),
            NativeDesktopProbe::Stopped
        );
    }
}

#[test]
fn opening_invokes_the_selected_program_with_no_arguments() {
    let _guard = LAUNCH_TEST.lock().unwrap();
    let dir = tempdir().unwrap();
    let app = CodexInstallation {
        app_dir: dir.path().into(),
        executable: dir.path().join("desktop with spaces"),
    };
    fs::write(
        &app.executable,
        b"#!/bin/sh\nprintf '%s' \"$#\" > opened.tmp\nmv opened.tmp opened\n",
    )
    .unwrap();
    fs::set_permissions(&app.executable, fs::Permissions::from_mode(0o700)).unwrap();
    codex_native_open(&app).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while !dir.path().join("opened").exists() {
        assert!(Instant::now() < deadline, "fixture program did not open");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read(dir.path().join("opened")).unwrap(), b"0");
}
