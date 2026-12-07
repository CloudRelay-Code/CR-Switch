//! Open the selected Store app through Windows without any desktop launch switches.
use super::super::{CodexInstallation, NativeDesktopProbe};
use super::{codex_native_probe, CODEX};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, HWND, LPARAM, RECT, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, CREATE_NO_WINDOW, PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowRect, GetWindowThreadProcessId,
    IsWindowVisible, GW_OWNER,
};

#[path = "activation_watch.rs"]
mod activation_watch;
use activation_watch::{AumidActivationVerdict, AumidActivationWatch};

enum ActivationProcess {
    Handle(OwnedHandle),
    Exited,
    Unknown,
}

impl ActivationProcess {
    fn track(pid: u32) -> Self {
        if pid == 0 {
            return Self::Unknown;
        }
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if !handle.is_null() {
            return Self::Handle(unsafe { OwnedHandle::from_raw_handle(handle) });
        }
        if std::io::Error::last_os_error().raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            Self::Exited
        } else {
            Self::Unknown
        }
    }

    fn alive(&self) -> Option<bool> {
        match self {
            Self::Exited => Some(false),
            Self::Unknown => None,
            Self::Handle(handle) => match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) }
            {
                WAIT_OBJECT_0 => Some(false),
                WAIT_TIMEOUT => Some(true),
                _ => None,
            },
        }
    }
}

pub(super) fn desktop_window(window: HWND, pid: u32) -> bool {
    let mut owner = 0;
    let mut class = [0u16; 96];
    unsafe {
        GetWindowThreadProcessId(window, &mut owner);
        if owner != pid || !GetWindow(window, GW_OWNER).is_null() {
            return false;
        }
        let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
        // The Store desktop uses Chromium's top-level widget for its main window.
        length > 0
            && class[..length as usize]
                .iter()
                .copied()
                .eq("Chrome_WidgetWin_1".encode_utf16())
    }
}

struct VisibleWindow {
    pid: u32,
    found: bool,
}

unsafe extern "system" fn find_visible_window(window: HWND, data: LPARAM) -> i32 {
    let check = unsafe { &mut *(data as *mut VisibleWindow) };
    if desktop_window(window, check.pid) && unsafe { IsWindowVisible(window) } != 0 {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(window, &mut rect) } != 0
            && rect.right > rect.left
            && rect.bottom > rect.top
        {
            check.found = true;
            return 0;
        }
    }
    1
}

fn wait_for_window(app: &CodexInstallation, deadline: Instant) -> Result<(), String> {
    let until = deadline.min(Instant::now() + Duration::from_secs(20));
    loop {
        match codex_native_probe(app)? {
            NativeDesktopProbe::Running(process) => {
                let mut window = VisibleWindow {
                    pid: process.pid,
                    found: false,
                };
                let ok = unsafe {
                    EnumWindows(
                        Some(find_visible_window),
                        (&mut window as *mut VisibleWindow) as LPARAM,
                    )
                };
                if window.found {
                    return Ok(());
                }
                if ok == 0 {
                    return Err(format!(
                        "Cannot check the selected desktop window: {}",
                        std::io::Error::last_os_error()
                    ));
                }
            }
            NativeDesktopProbe::Stopped => {}
            NativeDesktopProbe::Ambiguous => {
                return Err("Cannot identify a unique desktop window after launch.".into())
            }
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("Windows opened the selected desktop but no visible window appeared. Check its tray icon and try again.".into());
        }
        std::thread::sleep(left.min(Duration::from_millis(500)));
    }
}

pub(crate) const ACTIVATE_REGISTERED_DESKTOP: &str = "--crs-activate-registered-desktop";

pub(crate) fn activate_registered_desktop() -> Result<(), String> {
    use std::io::{self, Write};

    // This helper has no target or launch arguments. It only opens the signed
    // current-user package selected by CRS. Exiting the helper bounds a stuck COM call.
    let app = super::codex_installation(CODEX)?;
    let pid = crate::codex_desktop::launch::activate_packaged(&app.app_user_model_id, "")?;
    writeln!(io::stdout().lock(), "{pid}").map_err(|e| e.to_string())
}

fn activate_with_timeout(deadline: Instant) -> Result<u32, String> {
    let end = deadline.min(Instant::now() + Duration::from_secs(20));
    if Instant::now() >= end {
        return Err("The desktop activation request expired.".into());
    }
    let mut helper = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    helper
        .arg(ACTIVATE_REGISTERED_DESKTOP)
        .creation_flags(CREATE_NO_WINDOW);
    let remaining = end.saturating_duration_since(Instant::now());
    let output = super::probe_command::output(&mut helper, remaining)
        .map_err(|e| format!("Windows desktop activation failed: {e}"))?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Windows could not activate the desktop: {}",
            message.trim()
        ));
    }
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .map_err(|_| "Windows returned an invalid desktop activation result.".into())
}

pub(super) fn open_registered(app: &CodexInstallation, deadline: Instant) -> Result<(), String> {
    let activated = activate_with_timeout(deadline)?;
    let activation = ActivationProcess::track(activated);
    let mut watch = AumidActivationWatch::new(Instant::now());
    loop {
        if Instant::now() >= deadline {
            return Err("Timed out waiting for Windows desktop activation.".into());
        }
        let ready = match codex_native_probe(app)? {
            NativeDesktopProbe::Running(_) => true,
            NativeDesktopProbe::Stopped => false,
            NativeDesktopProbe::Ambiguous => {
                return Err("Cannot identify a unique desktop after Windows activation.".into());
            }
        };
        match watch.observe(Instant::now(), ready, activation.alive()) {
            AumidActivationVerdict::Pending => std::thread::sleep(Duration::from_millis(500)),
            AumidActivationVerdict::Ready | AumidActivationVerdict::Inconclusive => {
                return wait_for_window(app, deadline)
            }
            AumidActivationVerdict::RetryShellActivation => break,
        }
    }

    // The app may update while the activation broker exits. Resolve its selected
    // manifest entry again before asking Explorer to open that same registration.
    let current = super::codex_installation(CODEX)?;
    if current.app_user_model_id != app.app_user_model_id || current.executable != app.executable {
        return Err(
            "The selected Store installation changed during launch. Refresh its status.".into(),
        );
    }
    match codex_native_probe(&current)? {
        NativeDesktopProbe::Running(_) => return wait_for_window(app, deadline),
        NativeDesktopProbe::Stopped => {}
        NativeDesktopProbe::Ambiguous => {
            return Err("Cannot identify the selected desktop before retrying activation.".into())
        }
    }
    if Instant::now() >= deadline {
        return Err("The desktop launch timed out before the shell retry.".into());
    }
    log::info!("Desktop launch: the Windows activation process exited before the desktop appeared. Opening the registered shell entry once.");
    let windows_dir =
        std::env::var_os("SystemRoot").ok_or("Windows system directory is unavailable")?;
    let explorer = std::path::PathBuf::from(windows_dir).join("explorer.exe");
    let mut child = Command::new(explorer)
        .arg(format!(r"shell:AppsFolder\{}", app.app_user_model_id))
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Windows could not open the registered desktop: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    wait_for_window(app, deadline)
}
