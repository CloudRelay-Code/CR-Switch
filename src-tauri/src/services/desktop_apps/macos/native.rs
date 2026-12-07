use super::super::{CodexInstallation, DesktopProcessKey, NativeDesktopProbe};
use super::{checked, product, DesktopAppId};
use objc2::rc::{autoreleasepool, Retained};
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::NSString;
use std::ffi::{CStr, OsStr};
use std::mem::{size_of, MaybeUninit};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::Command;

#[path = "native_args.rs"]
mod args;
use args::{process_role, Role};

fn process_key(pid: libc::pid_t) -> Option<DesktopProcessKey> {
    if pid <= 0 {
        return None;
    }
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    // PROC_PIDTBSDINFO writes the whole proc_bsdinfo on success.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    let info = unsafe { info.assume_init() };
    if info.pbi_uid != unsafe { libc::geteuid() } || info.pbi_pid != pid as u32 {
        return None;
    }
    Some(DesktopProcessKey {
        pid: info.pbi_pid,
        birth: format!("{}.{:06}", info.pbi_start_tvsec, info.pbi_start_tvusec),
    })
}

fn process_image(pid: libc::pid_t) -> Option<PathBuf> {
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let count = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    if count <= 0 {
        return None;
    }
    let path = CStr::from_bytes_until_nul(&path).ok()?.to_bytes();
    PathBuf::from(OsStr::from_bytes(path)).canonicalize().ok()
}

fn launch_role(pid: libc::pid_t) -> Option<Role> {
    // KERN_PROCARGS2 starts with argc and the path. Only the argc argument
    // strings are examined, even on systems that also return the environment.
    let mut size = usize::try_from(unsafe { libc::sysconf(libc::_SC_ARG_MAX) }).ok()?;
    let mut bytes = vec![0u8; size];
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let status = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as _,
            bytes.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 {
        return None;
    }
    process_role(bytes.get(..size)?)
}

enum Selection {
    Stopped,
    Running(DesktopProcessKey, Retained<NSRunningApplication>),
    Ambiguous,
}

fn select(app: &CodexInstallation) -> Result<Selection, String> {
    let bundle = app.app_dir.canonicalize().map_err(|e| e.to_string())?;
    let id = NSString::from_str(product(DesktopAppId::ChatgptDesktop).bundle_id);
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
    let mut selected = Selection::Stopped;
    for running in apps.to_vec() {
        if running.isTerminated() {
            continue;
        }
        let canonical = |url: Retained<objc2_foundation::NSURL>| -> Option<PathBuf> {
            url.to_file_path()?.canonicalize().ok()
        };
        if running.bundleURL().and_then(canonical).as_ref() != Some(&bundle)
            || running.executableURL().and_then(canonical).as_ref() != Some(&app.executable)
        {
            // LaunchServices can reuse a process with the same bundle ID,
            // including translocated applications and a second installed copy.
            return Ok(Selection::Ambiguous);
        }
        let pid = running.processIdentifier();
        if process_image(pid).as_ref() != Some(&app.executable) {
            return Ok(Selection::Ambiguous);
        }
        let Some(key) = process_key(pid) else {
            return Ok(Selection::Ambiguous);
        };
        match launch_role(pid) {
            Some(Role::Helper) => continue,
            Some(Role::Main) if matches!(selected, Selection::Stopped) => (),
            _ => return Ok(Selection::Ambiguous),
        }
        if process_key(pid).as_ref() != Some(&key) || running.isTerminated() {
            return Ok(Selection::Ambiguous);
        }
        selected = Selection::Running(key, running);
    }
    Ok(selected)
}

pub(crate) fn codex_native_probe(app: &CodexInstallation) -> Result<NativeDesktopProbe, String> {
    autoreleasepool(|_| {
        Ok(match select(app)? {
            Selection::Stopped => NativeDesktopProbe::Stopped,
            Selection::Running(key, _) => NativeDesktopProbe::Running(key),
            Selection::Ambiguous => NativeDesktopProbe::Ambiguous,
        })
    })
}

pub(crate) fn codex_native_open(app: &CodexInstallation) -> Result<(), String> {
    checked(Command::new("/usr/bin/open").arg("-a").arg(&app.app_dir)).map(|_| ())
}

pub(crate) fn codex_native_close(
    app: &CodexInstallation,
    target: &DesktopProcessKey,
    force: bool,
) -> Result<(), String> {
    autoreleasepool(|_| {
        let running = match select(app)? {
            Selection::Stopped => return Ok(()),
            Selection::Running(key, running) if key == *target => running,
            _ => return Err("The selected desktop instance changed. Recheck its status.".into()),
        };
        if running.isTerminated() {
            return Ok(());
        }
        if process_key(running.processIdentifier()).as_ref() != Some(target) {
            return Err("Cannot verify the selected desktop process before closing it.".into());
        }
        // The retained AppKit object identifies one application instance even
        // after it exits. A quit request by bundle ID could reach a replacement.
        let sent = if force {
            running.forceTerminate()
        } else {
            running.terminate()
        };
        if sent || running.isTerminated() {
            Ok(())
        } else {
            Err("macOS declined to close the selected desktop.".into())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_identifies_this_specific_test_process() {
        let pid = unsafe { libc::getpid() };
        let key = process_key(pid).unwrap();
        assert_eq!(key.pid, std::process::id());
        assert_eq!(process_key(pid), Some(key));
        assert_eq!(
            process_image(pid),
            Some(std::env::current_exe().unwrap().canonicalize().unwrap())
        );
        assert_eq!(launch_role(pid), Some(Role::Main));
    }
}
