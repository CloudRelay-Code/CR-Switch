use super::Instance;
use crate::services::desktop_apps::CodexInstallation;

pub(super) async fn start(
    app: &CodexInstallation,
    installation_id: &str,
) -> Result<Instance, String> {
    // Chromium chooses IPv4 loopback for this switch. Ownership is checked after activation,
    // including the actual accepted TCP connection, so a port allocation race fails closed.
    let reserved = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .map_err(|e| e.to_string())?;
    let port = reserved.local_addr().map_err(|e| e.to_string())?.port();
    #[cfg(not(target_os = "windows"))]
    let argument = format!("--remote-debugging-port={port}");
    drop(reserved);

    #[cfg(not(target_os = "windows"))]
    let pid = {
        use std::process::Stdio;
        let mut child = tokio::process::Command::new(&app.executable)
            .arg(&argument)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(false)
            .spawn()
            .map_err(|e| format!("Cannot launch the selected Codex desktop: {e}"))?;
        let pid = child
            .id()
            .ok_or("Codex did not return a process identity")?;
        #[cfg(target_os = "linux")]
        let tracked = crate::services::desktop_apps::track_codex_child(pid);
        // Reap this child on normal exit. CRS shutdown always leaves the native process alone.
        tokio::spawn(async move {
            let _ = child.wait().await;
            #[cfg(target_os = "linux")]
            drop(tracked);
        });
        pid
    };
    #[cfg(target_os = "windows")]
    let pid = {
        let selected = app.clone();
        tokio::task::spawn_blocking(move || {
            crate::services::desktop_apps::open_managed(&selected, port)
        })
        .await
        .map_err(|e| e.to_string())??
    };
    Ok(Instance {
        installation_id: installation_id.into(),
        pid,
        port,
        browser_id: String::new(),
    })
}

#[cfg(target_os = "windows")]
pub(crate) fn activate_packaged(app_user_model_id: &str, arguments: &str) -> Result<u32, String> {
    use windows::core::HSTRING;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        ApplicationActivationManager, IApplicationActivationManager, ACTIVATEOPTIONS,
    };

    unsafe {
        let coinit = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninitialize = coinit.is_ok();
        coinit
            .ok()
            .or_else(|error| {
                const RPC_E_CHANGED_MODE: i32 = -2147417850;
                if error.code().0 == RPC_E_CHANGED_MODE {
                    Ok(())
                } else {
                    Err(error)
                }
            })
            .map_err(|e| e.to_string())?;
        let result: windows::core::Result<u32> = (|| {
            let manager: IApplicationActivationManager =
                CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_ALL)?;
            manager.ActivateApplication(
                &HSTRING::from(app_user_model_id),
                &HSTRING::from(arguments),
                ACTIVATEOPTIONS(0),
            )
        })();
        if should_uninitialize {
            CoUninitialize();
        }
        result.map_err(|e| e.to_string())
    }
}
