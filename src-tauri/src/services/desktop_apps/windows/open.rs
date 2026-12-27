//! Activate the selected Store app with either no arguments or one CRS-owned port.
use super::super::{CodexInstallation, NativeDesktopProbe};
use super::{lifecycle::codex_native_probe_until, CODEX};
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

fn visible_pid(app: &CodexInstallation, deadline: Instant) -> Result<Option<u32>, String> {
    let process = match codex_native_probe_until(app, deadline)? {
        NativeDesktopProbe::Running(process) => process,
        NativeDesktopProbe::Stopped => return Ok(None),
        NativeDesktopProbe::Ambiguous => {
            return Err("Cannot identify a unique desktop window after launch.".into())
        }
    };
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
        return Ok(Some(process.pid));
    }
    if ok == 0 {
        return Err(format!(
            "Cannot check the selected desktop window: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(None)
}

fn wait_for_window(app: &CodexInstallation, deadline: Instant) -> Result<u32, String> {
    activation_watch::wait_for_visible_pid(
        deadline,
        |until| visible_pid(app, until),
        Instant::now,
        std::thread::sleep,
    )
}

pub(crate) const ACTIVATE_REGISTERED_DESKTOP: &str = "--crs-activate-registered-desktop";

const EXPECTED_AUMID: &str = "CRS_CODEX_EXPECTED_AUMID";
const EXPECTED_EXECUTABLE: &str = "CRS_CODEX_EXPECTED_EXECUTABLE";

pub(crate) fn activate_registered_desktop() -> Result<(), String> {
    use std::io::{self, Write};

    // Expected values constrain the freshly resolved registration, never supply the launch target.
    let selected_id = std::env::var(EXPECTED_AUMID).map_err(|_| "Missing selected Store entry.")?;
    let selected_executable =
        std::env::var_os(EXPECTED_EXECUTABLE).ok_or("Missing selected Store executable.")?;
    let app = super::codex_installation(CODEX)?;
    activation_watch::verify_registration(
        &selected_id,
        std::path::Path::new(&selected_executable),
        &app.app_user_model_id,
        &app.executable,
    )?;
    let port = std::env::var("CRS_CODEX_LOCAL_PORT").ok();
    let args = activation_watch::activation_arguments(port.as_deref())?;
    let pid = crate::codex_desktop::launch::activate_packaged(&app.app_user_model_id, &args)?;
    writeln!(io::stdout().lock(), "{pid}").map_err(|e| e.to_string())
}

fn activate_with_timeout(
    app: &CodexInstallation,
    deadline: Instant,
    port: Option<u16>,
) -> Result<u32, String> {
    let end = deadline.min(Instant::now() + Duration::from_secs(20));
    if Instant::now() >= end {
        return Err("The desktop activation request expired.".into());
    }
    let mut helper = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    helper
        .arg(ACTIVATE_REGISTERED_DESKTOP)
        .env(EXPECTED_AUMID, &app.app_user_model_id)
        .env(EXPECTED_EXECUTABLE, &app.executable)
        .creation_flags(CREATE_NO_WINDOW);
    helper.env_remove("CRS_CODEX_LOCAL_PORT");
    if let Some(port) = port {
        helper.env("CRS_CODEX_LOCAL_PORT", port.to_string());
    }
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
    open_selected(app, deadline, None).map(|_| ())
}

pub(crate) fn open_managed(app: &CodexInstallation, port: u16) -> Result<u32, String> {
    open_selected(app, Instant::now() + Duration::from_secs(90), Some(port))
}

fn open_selected(
    app: &CodexInstallation,
    deadline: Instant,
    port: Option<u16>,
) -> Result<u32, String> {
    let activated = activate_with_timeout(app, deadline, port)?;
    let activation = ActivationProcess::track(activated);
    let mut watch = AumidActivationWatch::new(Instant::now());
    loop {
        if Instant::now() >= deadline {
            return Err("Timed out waiting for Windows desktop activation.".into());
        }
        let ready = match codex_native_probe_until(app, deadline)? {
            NativeDesktopProbe::Running(_) => true,
            NativeDesktopProbe::Stopped => false,
            NativeDesktopProbe::Ambiguous => {
                return Err("Cannot identify a unique desktop after Windows activation.".into());
            }
        };
        match watch.observe(Instant::now(), ready, activation.alive()) {
            AumidActivationVerdict::Pending => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                std::thread::sleep(remaining.min(Duration::from_millis(500)));
            }
            AumidActivationVerdict::Ready | AumidActivationVerdict::Inconclusive => {
                return wait_for_window(app, deadline)
            }
            AumidActivationVerdict::RetryShellActivation => break,
        }
    }

    // The app may update while the activation broker exits. Resolve its selected
    // manifest entry again before retrying the same registration.
    let current = super::codex_installation(CODEX)?;
    activation_watch::verify_registration(
        &app.app_user_model_id,
        &app.executable,
        &current.app_user_model_id,
        &current.executable,
    )?;
    match codex_native_probe_until(&current, deadline)? {
        NativeDesktopProbe::Running(_) => return wait_for_window(app, deadline),
        NativeDesktopProbe::Stopped => {}
        NativeDesktopProbe::Ambiguous => {
            return Err("Cannot identify the selected desktop before retrying activation.".into())
        }
    }
    if Instant::now() >= deadline {
        return Err("The desktop launch timed out before the activation retry.".into());
    }
    if port.is_some() {
        // Explorer would discard the requested local management port.
        activate_with_timeout(app, deadline, port)?;
        return wait_for_window(app, deadline);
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
