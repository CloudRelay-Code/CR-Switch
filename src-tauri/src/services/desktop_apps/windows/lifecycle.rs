#[derive(Debug, Eq, PartialEq)]
enum ProcessRole {
    Main,
    Child,
    Isolated,
}

fn command_role(command_line: &str) -> ProcessRole {
    // Keep quoted paths as one argument, including paths containing "--type=".
    let mut role = ProcessRole::Main;
    let mut quoted = false;
    let mut backslashes = 0;
    let mut argument = String::new();
    for character in command_line.chars().chain(std::iter::once(' ')) {
        if character == '"' && backslashes % 2 == 0 {
            quoted = !quoted;
        } else if !quoted && matches!(character, ' ' | '\t') {
            if argument == "--type" || argument.starts_with("--type=") {
                return ProcessRole::Child;
            }
            if argument == "--user-data-dir" || argument.starts_with("--user-data-dir=") {
                role = ProcessRole::Isolated;
            }
            argument.clear();
        } else {
            argument.push(character);
        }
        backslashes = if character == '\\' {
            backslashes + 1
        } else {
            0
        };
    }
    role
}

fn same_desktop_path(candidate: &str, selected: &str) -> bool {
    let normalize = |path: &str| path.replace('/', "\\").to_ascii_lowercase();
    let candidate = normalize(candidate);
    let selected = normalize(selected);
    if candidate == selected {
        return true;
    }
    // A Store update can leave the previous version running. Only the versioned
    // package directory may change. The install volume and entry inside it still match.
    fn package_entry(path: &str) -> Option<(&str, &str, &str, &str)> {
        let (volume, entry) = path.split_once("\\windowsapps\\")?;
        let (directory, suffix) = entry.split_once('\\')?;
        let (name_version, publisher) = directory.rsplit_once("__")?;
        let (name, _) = name_version.split_once('_')?;
        Some((volume, name, publisher, suffix))
    }
    package_entry(&candidate).is_some_and(|entry| Some(entry) == package_entry(&selected))
}

#[cfg(windows)]
mod native {
    use super::super::{invoke_query_until, CODEX, QUERY_TIMEOUT};
    use super::{command_role, same_desktop_path, ProcessRole};
    use crate::services::desktop_apps::{CodexInstallation, DesktopProcessKey, NativeDesktopProbe};
    use serde::Deserialize;
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{
        APPMODEL_ERROR_NO_PACKAGE, ERROR_INVALID_PARAMETER, ERROR_SUCCESS, FILETIME, HWND, LPARAM,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Storage::Packaging::Appx::GetPackageFamilyName;
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
        WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        PROCESS_TERMINATE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, IsWindowVisible, PostMessageW, WM_CLOSE,
    };

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Candidate {
        pid: u32,
        birth: Option<String>,
        path: Option<String>,
        args: Option<String>,
        owner_verified: bool,
    }

    pub(crate) fn codex_native_probe(
        app: &CodexInstallation,
    ) -> Result<NativeDesktopProbe, String> {
        codex_native_probe_until(app, Instant::now() + QUERY_TIMEOUT)
    }

    pub(in super::super) fn codex_native_probe_until(
        app: &CodexInstallation,
        deadline: Instant,
    ) -> Result<NativeDesktopProbe, String> {
        let raw = invoke_query_until(
            include_str!("native-processes.ps1"),
            &serde_json::Value::Null,
            deadline,
        )?;
        let candidates: Vec<Candidate> = serde_json::from_str(&raw)
            .map_err(|e| format!("Cannot read Windows desktop process identities: {e}"))?;
        let mut main = None;
        for candidate in candidates {
            let Some(path) = &candidate.path else {
                return Ok(NativeDesktopProbe::Ambiguous);
            };
            if !same_desktop_path(path, &app.executable.to_string_lossy()) {
                continue;
            }
            let (Some(args), Some(birth)) = (candidate.args, candidate.birth) else {
                return Ok(NativeDesktopProbe::Ambiguous);
            };
            if !candidate.owner_verified || args.trim().is_empty() {
                return Ok(NativeDesktopProbe::Ambiguous);
            }
            match command_role(&args) {
                ProcessRole::Child => continue,
                ProcessRole::Isolated => return Ok(NativeDesktopProbe::Ambiguous),
                ProcessRole::Main => {}
            }
            let Some(handle) = open_process(candidate.pid, false)? else {
                continue; // The process exited during enumeration.
            };
            let Some(key) = verify_process(&handle, app, candidate.pid, &birth)? else {
                return Ok(NativeDesktopProbe::Ambiguous);
            };
            if main.replace(key).is_some() {
                return Ok(NativeDesktopProbe::Ambiguous);
            }
        }
        Ok(main.map_or(NativeDesktopProbe::Stopped, NativeDesktopProbe::Running))
    }

    pub(crate) fn codex_native_open(
        app: &CodexInstallation,
        deadline: std::time::Instant,
    ) -> Result<(), String> {
        super::super::open::open_registered(app, deadline)
    }

    pub(crate) fn codex_native_close(
        app: &CodexInstallation,
        target: &DesktopProcessKey,
        force: bool,
        deadline: Instant,
    ) -> Result<(), String> {
        if Instant::now() >= deadline {
            return Err("The desktop operation timed out before the exit request.".into());
        }
        let Some(handle) = open_process(target.pid, force)? else {
            return Ok(());
        };
        let still_selected = verify_process(&handle, app, target.pid, &target.birth)?
            .is_some_and(|current| current == *target);
        if !still_selected {
            return Err("The selected Windows desktop process has changed".into());
        }
        // Holding this handle keeps its process identity stable through the final
        // owner/session/role check and the close request, including PID recycling.
        match codex_native_probe(app)? {
            NativeDesktopProbe::Stopped => return Ok(()),
            NativeDesktopProbe::Running(current) if current == *target => {}
            _ => {
                return Err("Cannot uniquely identify the selected Windows desktop process".into())
            }
        }
        match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => return Ok(()),
            WAIT_TIMEOUT => {}
            _ => {
                return Err(format!(
                    "Cannot verify that the selected desktop is still running: {}",
                    io::Error::last_os_error()
                ))
            }
        }
        if force {
            if Instant::now() >= deadline {
                return Err("The desktop operation timed out before forced exit.".into());
            }
            // The handle only refers to the selected generation, even if its PID changes.
            if unsafe { TerminateProcess(handle.as_raw_handle(), 1) } == 0 {
                return Err(format!(
                    "Cannot end the selected desktop: {}",
                    io::Error::last_os_error()
                ));
            }
        } else {
            let mut request = WindowClose {
                pid: target.pid,
                deadline,
                visible: false,
                hidden: None,
                multiple_hidden: false,
                error: None,
            };
            let listed = unsafe {
                EnumWindows(
                    Some(close_window),
                    (&mut request as *mut WindowClose) as LPARAM,
                )
            };
            if listed == 0 && !request.visible {
                return Err(format!(
                    "Cannot enumerate the desktop windows: {}",
                    io::Error::last_os_error()
                ));
            }
            if let Some(error) = request.error {
                return Err(format!("Cannot ask the selected desktop to close: {error}"));
            }
            if !request.visible {
                let window = request.hidden.filter(|_| !request.multiple_hidden)
                    .ok_or("No unique desktop window could receive the exit request. Open the selected desktop from its tray and try again.")?;
                if Instant::now() >= deadline
                    || !super::super::open::desktop_window(window, target.pid)
                {
                    return Err(
                        "The selected desktop window changed before the exit request.".into(),
                    );
                }
                if unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } == 0 {
                    return Err(format!(
                        "Cannot ask the selected tray window to close: {}",
                        io::Error::last_os_error()
                    ));
                }
            }
        }
        Ok(())
    }

    fn open_process(pid: u32, terminate: bool) -> Result<Option<OwnedHandle>, String> {
        let mut access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        if terminate {
            access |= PROCESS_TERMINATE;
        }
        let handle = unsafe { OpenProcess(access, 0, pid) };
        if handle.is_null() {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                return Ok(None);
            }
            return Err(format!(
                "Cannot verify the selected desktop process: {error}"
            ));
        }
        // OpenProcess transfers one owned handle on success.
        Ok(Some(unsafe { OwnedHandle::from_raw_handle(handle) }))
    }

    fn creation_ticks(process: &OwnedHandle) -> Result<u64, String> {
        let handle = process.as_raw_handle();
        let mut created = FILETIME::default();
        let (mut exit, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        if unsafe { GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user) } == 0
        {
            return Err(format!(
                "Cannot read desktop creation time: {}",
                io::Error::last_os_error()
            ));
        }
        Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }

    fn verify_process(
        process: &OwnedHandle,
        app: &CodexInstallation,
        pid: u32,
        birth: &str,
    ) -> Result<Option<DesktopProcessKey>, String> {
        let ticks = creation_ticks(process)?;
        // CIM's DMTF timestamp has microsecond precision. Return the full native
        // FILETIME for subsequent operations so they still require an exact generation.
        if !birth
            .parse::<u64>()
            .is_ok_and(|expected| expected / 10 == ticks / 10)
        {
            return Ok(None);
        }
        let handle = process.as_raw_handle();
        let mut name = vec![0u16; 32768];
        let mut size = name.len() as u32;
        if unsafe { QueryFullProcessImageNameW(handle, 0, name.as_mut_ptr(), &mut size) } == 0 {
            return Err(format!(
                "Cannot read the desktop executable: {}",
                io::Error::last_os_error()
            ));
        }
        let image = String::from_utf16_lossy(&name[..size as usize]);
        if !same_desktop_path(&image, &app.executable.to_string_lossy()) {
            return Ok(None);
        }
        let mut family = [0u16; 128];
        let mut length = family.len() as u32;
        let result = unsafe { GetPackageFamilyName(handle, &mut length, family.as_mut_ptr()) };
        if result == APPMODEL_ERROR_NO_PACKAGE {
            return Ok(None);
        }
        if result != ERROR_SUCCESS {
            return Err(format!(
                "Cannot verify the desktop package identity: {}",
                io::Error::from_raw_os_error(result as i32)
            ));
        }
        if String::from_utf16_lossy(&family[..length.saturating_sub(1) as usize]) != CODEX {
            return Ok(None);
        }
        Ok(Some(DesktopProcessKey {
            pid,
            birth: ticks.to_string(),
        }))
    }

    struct WindowClose {
        pid: u32,
        deadline: Instant,
        visible: bool,
        hidden: Option<HWND>,
        multiple_hidden: bool,
        error: Option<io::Error>,
    }

    unsafe extern "system" fn close_window(window: HWND, data: LPARAM) -> i32 {
        let request = unsafe { &mut *(data as *mut WindowClose) };
        if !super::super::open::desktop_window(window, request.pid) {
            return 1;
        }
        if unsafe { IsWindowVisible(window) } == 0 {
            if request.hidden.replace(window).is_some() {
                request.multiple_hidden = true;
            }
        } else {
            request.visible = true;
            if Instant::now() >= request.deadline {
                request.error = Some(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "The desktop operation timed out before the exit request.",
                ));
            } else if unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } == 0 {
                request.error = Some(io::Error::last_os_error());
            }
            return 0;
        }
        1
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn unpackaged_test_process_cannot_be_closed_even_when_path_and_birth_match() {
            let executable = std::env::current_exe().unwrap();
            let app = CodexInstallation {
                app_dir: executable.parent().unwrap().into(),
                executable,
                app_user_model_id: format!("{CODEX}!App"),
            };
            let pid = std::process::id();
            let process = open_process(pid, false).unwrap().unwrap();
            let target = DesktopProcessKey {
                pid,
                birth: creation_ticks(&process).unwrap().to_string(),
            };
            assert!(verify_process(&process, &app, pid, &target.birth)
                .unwrap()
                .is_none());
            for force in [false, true] {
                let deadline = Instant::now() + std::time::Duration::from_secs(10);
                assert!(codex_native_close(&app, &target, force, deadline).is_err());
                assert!(codex_native_close(&app, &target, force, Instant::now())
                    .unwrap_err()
                    .contains("timed out"));
            }
        }
    }
}

#[cfg(windows)]
pub(super) use native::codex_native_probe_until;
#[cfg(windows)]
pub(crate) use native::{codex_native_close, codex_native_open, codex_native_probe};

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGE: &str = r#"C:\Program Files\WindowsApps\OpenAI.Codex_26.1201.5006.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe"#;

    #[test]
    fn quoted_paths_do_not_turn_into_electron_switches() {
        let beta_main = r#""C:\path with --type=gpu\ChatGPT (Beta).exe" --enable-logging"#;
        assert_eq!(command_role(beta_main), ProcessRole::Main);
        assert_eq!(
            command_role(&format!(r#""{IMAGE}" --type=crashpad-handler"#)),
            ProcessRole::Child
        );
        assert_eq!(
            command_role(&format!(r#""{IMAGE}" --type renderer"#)),
            ProcessRole::Child
        );
        assert_eq!(
            command_role(&format!(
                r#""{IMAGE}" "--user-data-dir=C:\another profile""#
            )),
            ProcessRole::Isolated
        );
        assert_eq!(
            command_role(&format!(
                r#""{IMAGE}" --user-data-dir="C:\profile active" --type=renderer"#
            )),
            ProcessRole::Child
        );
    }

    #[test]
    fn current_and_previous_package_versions_keep_the_registered_entry_path() {
        assert!(same_desktop_path(IMAGE, IMAGE));
        assert!(same_desktop_path(
            &IMAGE.replace("26.1201.5006.0", "26.1201.4200.0"),
            IMAGE
        ));
        assert!(!same_desktop_path(
            &IMAGE.replace("2p2nqsd0c76g0", "other"),
            IMAGE
        ));
        assert!(!same_desktop_path(
            &IMAGE.replace(r#"\app\"#, r#"\app\resources\"#),
            IMAGE
        ));
        assert!(!same_desktop_path(
            &IMAGE.replace(r#"C:\Program Files"#, r#"D:\Clone"#),
            IMAGE
        ));
    }
}
