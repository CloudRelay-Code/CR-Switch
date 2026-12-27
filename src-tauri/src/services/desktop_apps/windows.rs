//! The registered MSIX family belongs to the current Windows user.
use super::{Artifact, DesktopAppId, Host, Installation, Release};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{cmp::Ordering, fs::File, io, path::Path, process::Command};

const CLAUDE_DIRECT: &str = "Claude_pzs8sxrjxfjjc";
const CLAUDE_STORE: &str = "AnthropicPBC.Claude_fnn82j28hfe8t";
const CODEX: &str = "OpenAI.Codex_2p2nqsd0c76g0";

#[cfg(windows)]
#[path = "windows/lifecycle.rs"]
mod lifecycle;
#[cfg(windows)]
#[path = "windows/open.rs"]
mod open;
#[cfg(windows)]
#[path = "windows/probe_command.rs"]
mod probe_command;
#[cfg(windows)]
pub(crate) use lifecycle::{codex_native_close, codex_native_open, codex_native_probe};
#[cfg(windows)]
pub(crate) use open::{activate_registered_desktop, open_managed, ACTIVATE_REGISTERED_DESKTOP};

#[cfg(target_os = "windows")]
mod native {
    use super::*;
    use std::os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, process::CommandExt};
    use std::path::PathBuf;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn IsWow64Process2(
            process: *mut std::ffi::c_void,
            process_machine: *mut u16,
            native_machine: *mut u16,
        ) -> i32;
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }

    pub(super) fn arch() -> Result<&'static str, String> {
        let (mut process, mut machine) = (0, 0);
        // Both outputs are valid u16 locations. The pseudo handle needs no CloseHandle.
        if unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, &mut machine) } == 0 {
            return Err(format!("IsWow64Process2: {}", io::Error::last_os_error()));
        }
        match machine {
            0x8664 => Ok("x64"),
            0xaa64 => Ok("arm64"),
            other => Err(format!(
                "Unsupported native Windows architecture (0x{other:04x})"
            )),
        }
    }

    pub(super) fn shell() -> Result<Command, String> {
        let mut buf = vec![0; 32768];
        // GetSystemDirectoryW writes at most buf.len() UTF-16 code units.
        let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 || n >= buf.len() {
            return Err(format!(
                "GetSystemDirectoryW: {}",
                io::Error::last_os_error()
            ));
        }
        let dir = PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]));
        let mut cmd = Command::new(dir.join("WindowsPowerShell/v1.0/powershell.exe"));
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW, the UAC consent prompt remains visible.
        Ok(cmd)
    }

    pub(super) fn lock_file(path: &Path) -> Result<File, String> {
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(path)
            .map_err(|e| format!("Cannot lock downloaded MSIX for verification: {e}"))
    }
}

#[cfg(not(target_os = "windows"))]
mod native {
    use super::*;
    pub(super) fn arch() -> Result<&'static str, String> {
        Err("Windows required".into())
    }
    pub(super) fn shell() -> Result<Command, String> {
        Err("Windows required".into())
    }
    pub(super) fn lock_file(path: &Path) -> Result<File, String> {
        File::open(path).map_err(|e| e.to_string())
    }
}

pub(super) fn host(_: DesktopAppId) -> Result<Host, String> {
    Ok(Host {
        platform: "windows",
        arch: native::arch()?,
    })
}

pub(super) fn host_for_install(
    id: DesktopAppId,
    installed: Option<&Installation>,
) -> Result<Host, String> {
    let mut result = host(id)?;
    if let Some(installed) = installed {
        let family = target_family(id, Some(installed))?;
        let script = r#"
$name = $r.family.Split('_')[0]
$package = Get-AppxPackage -Name $name -PackageTypeFilter Main | Where-Object { $_.PackageFamilyName -ceq $r.family }
if (!$package -or $package.InstallLocation -ine $r.location) { throw 'The selected MSIX registration changed. Check for updates again.' }
$package.Architecture.ToString()
"#;
        let registered = invoke(
            script,
            &json!({"family": family, "location": installed.location}),
        )?;
        result.arch = match registered.to_ascii_lowercase().as_str() {
            "x64" => "x64",
            "arm64" => "arm64",
            _ => {
                return Err(format!(
                    "Unsupported installed MSIX architecture: {registered}"
                ))
            }
        };
    }
    Ok(result)
}

const PRELUDE: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$env:PSModulePath = Join-Path $PSHOME 'Modules'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
"#;

fn encoded_command(script: &str) -> String {
    STANDARD.encode(
        script
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>(),
    )
}

fn deployment_error(stderr: &[u8]) -> String {
    let message = String::from_utf8_lossy(stderr);
    let lower = message.to_ascii_lowercase();
    if lower.contains("0x80073d02") {
        return "app_running".into();
    }
    if lower.contains("0x800704c7") || lower.contains("cancelled:") {
        return "cancelled: Windows authorization was cancelled".into();
    }
    message.trim().to_owned()
}

fn powershell_script(script: &str, data: &str) -> String {
    // Propagate deployment HRESULTs through the elevated process exit code.
    let on_error = r#"catch {
        $msg = $_.Exception.Message
        [Console]::Error.WriteLine($msg)
        if ($msg -match '0x(8[0-9a-fA-F]{7})') {
            $code = [Convert]::ToUInt32($Matches[1], 16)
            exit [BitConverter]::ToInt32([BitConverter]::GetBytes($code), 0)
        }
        exit 1
    }"#;
    format!("{PRELUDE}\n$r = ConvertFrom-Json ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{data}')))\ntry {{\n{script}\n}} {on_error}")
}

fn powershell_command(script: &str, request: &serde_json::Value) -> Result<Command, String> {
    // Both elevations use encoded *data*, never a pathname interpolated into shell syntax.
    let args = STANDARD.encode(serde_json::to_vec(request).map_err(|e| e.to_string())?);
    let source = powershell_script(script, &args);
    let mut command = native::shell()?;
    command.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-EncodedCommand",
        &encoded_command(&source),
    ]);
    Ok(command)
}

fn invoke(script: &str, request: &serde_json::Value) -> Result<String, String> {
    let output = powershell_command(script, request)?
        .output()
        .map_err(|e| format!("Cannot start Windows PowerShell: {e}"))?;
    powershell_result(output)
}

#[cfg(windows)]
const QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

#[cfg(windows)]
fn invoke_query_until(
    script: &str,
    request: &serde_json::Value,
    deadline: std::time::Instant,
) -> Result<String, String> {
    let mut command = powershell_command(script, request)?;
    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
    if remaining.is_zero() {
        return Err("Windows desktop query timed out. Refresh its status.".into());
    }
    let output = probe_command::output(&mut command, remaining.min(QUERY_TIMEOUT))?;
    powershell_result(output)
}

pub(crate) fn invoke_query(script: &str, request: &serde_json::Value) -> Result<String, String> {
    #[cfg(windows)]
    {
        invoke_query_until(script, request, std::time::Instant::now() + QUERY_TIMEOUT)
    }
    #[cfg(not(windows))]
    {
        invoke(script, request)
    }
}

fn powershell_result(output: std::process::Output) -> Result<String, String> {
    if !output.status.success() {
        return Err(deployment_error(&output.stderr));
    }
    String::from_utf8(output.stdout)
        .map(|s| s.trim().to_owned())
        .map_err(|e| format!("Invalid PowerShell output: {e}"))
}

fn channel(id: DesktopAppId, family: &str) -> Option<&'static str> {
    match (id, family) {
        (DesktopAppId::ClaudeDesktop, CLAUDE_DIRECT) => Some("claude-direct"),
        (DesktopAppId::ClaudeDesktop, CLAUDE_STORE) => Some("claude-store"),
        (DesktopAppId::ClaudeDesktop, "AnthropicClaude") => Some("legacy"),
        (DesktopAppId::ChatgptDesktop, CODEX) => Some("codex-stable"),
        _ => None,
    }
}

fn target_family(
    id: DesktopAppId,
    installed: Option<&Installation>,
) -> Result<&'static str, String> {
    let family = match id {
        DesktopAppId::ClaudeDesktop => CLAUDE_DIRECT,
        DesktopAppId::ChatgptDesktop => CODEX,
    };
    if let Some(installed) = installed {
        if installed.id != family || Some(installed.channel.as_str()) != channel(id, family) {
            return Err(format!(
                "No mirror MSIX for the selected package family ({})",
                installed.id
            ));
        }
    }
    Ok(family)
}

#[derive(Deserialize)]
struct Registration {
    #[serde(default)]
    provisioned: bool,
    family: String,
    version: Option<String>,
    location: String,
}

fn parse_registrations(id: DesktopAppId, result: &str) -> Result<Vec<Installation>, String> {
    let registrations: Vec<Registration> = serde_json::from_str(result)
        .map_err(|e| format!("Cannot read Windows package registration: {e}"))?;
    let mut found = Vec::new();
    let mut provisioned = Vec::new();
    for registration in registrations {
        if let Some(ch) = channel(id, &registration.family) {
            if ch != "legacy" {
                msix_version(registration.version.as_deref().unwrap_or(""))?;
            }
            if registration.provisioned {
                provisioned.push(format!(
                    "{} {}",
                    registration.family,
                    registration.version.unwrap_or_default()
                ));
                continue;
            }
            if found
                .iter()
                .any(|item: &Installation| item.id == registration.family)
            {
                return Err(format!(
                    "Ambiguous current-user package registration: {}",
                    registration.family
                ));
            }
            found.push(Installation {
                id: registration.family,
                build: None,
                version: registration.version,
                channel: ch.into(),
                location: registration.location,
            });
        }
    }
    if found.is_empty() && !provisioned.is_empty() {
        return Err(format!("Windows has provisioned {} for this device. Sign in to finish registration for the current user.", provisioned.join(", ")));
    }
    Ok(found)
}

pub(super) fn detect(id: DesktopAppId) -> Result<Vec<Installation>, String> {
    let families = match id {
        DesktopAppId::ClaudeDesktop => vec![CLAUDE_DIRECT, CLAUDE_STORE],
        DesktopAppId::ChatgptDesktop => vec![CODEX],
    };
    parse_registrations(
        id,
        &invoke(
            include_str!("windows/detect.ps1"),
            &json!({"families": families, "claude": id == DesktopAppId::ClaudeDesktop}),
        )?,
    )
}

const RUNNING: &str = include_str!("windows/running.ps1");

pub(super) fn running(id: DesktopAppId, installed: Option<&Installation>) -> Result<bool, String> {
    if let Some(installation) = installed {
        if channel(id, &installation.id).is_none() || installation.channel == "legacy" {
            return Err(format!(
                "Unknown desktop process identity: {}",
                installation.id
            ));
        }
    }
    let family = installed
        .map(|i| i.id.as_str())
        .unwrap_or(target_family(id, None)?);
    let result = invoke(
        &format!("{RUNNING}\nFind-DesktopProcess $r.family"),
        &json!({"family": family}),
    )?;
    match result.as_str() {
        "True" => Ok(true),
        "False" => Ok(false),
        _ => Err("Cannot determine Windows desktop process state".into()),
    }
}

fn msix_version(raw: &str) -> Result<[u16; 4], String> {
    let parts: Vec<_> = raw.split('.').collect();
    if !(3..=4).contains(&parts.len()) {
        return Err(format!("Invalid MSIX version: {raw}"));
    }
    let mut out = [0; 4];
    for (pos, part) in parts.iter().enumerate() {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("Invalid MSIX version: {raw}"));
        }
        out[pos] = part
            .parse()
            .map_err(|_| format!("Invalid MSIX version: {raw}"))?;
    }
    Ok(out)
}

pub(super) fn compare(
    _: DesktopAppId,
    installed: &Installation,
    release: &Release,
) -> Result<Ordering, String> {
    Ok(msix_version(installed.version.as_deref().unwrap_or(""))?
        .cmp(&msix_version(&release.version)?))
}

// MSIX PublisherId is the high 64 bits of SHA256 of the UTF-16LE publisher DN, Windows base32 encoded.
fn publisher_id(publisher: &str) -> String {
    const WINDOWS_BASE32: &[u8] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let digest = Sha256::digest(
        publisher
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    let bits = u128::from(u64::from_be_bytes(digest[..8].try_into().unwrap())) << 1;
    (0..13)
        .rev()
        .map(|i| WINDOWS_BASE32[((bits >> (i * 5)) & 31) as usize] as char)
        .collect()
}

#[derive(Deserialize)]
struct PackageManifest {
    name: String,
    publisher: String,
    arch: String,
    version: String,
    services: bool,
    sid: String,
}

fn verify_identity(
    package: &PackageManifest,
    family: &str,
    arch: &str,
    version: &str,
) -> Result<(), String> {
    let actual = format!("{}_{}", package.name, publisher_id(&package.publisher));
    if actual != family
        || !arch.eq_ignore_ascii_case(&package.arch)
        || msix_version(&package.version)? != msix_version(version)?
    {
        return Err(format!(
            "Unexpected signed MSIX identity: {actual}, {}, {}",
            package.arch, package.version
        ));
    }
    Ok(())
}

pub(super) fn install(
    id: DesktopAppId,
    installed: Option<&Installation>,
    release: &Release,
    artifact: &Artifact,
    path: &Path,
    is_delta: bool,
    _: &Path,
) -> Result<(), String> {
    if is_delta
        || path
            .extension()
            .is_none_or(|ext| !ext.eq_ignore_ascii_case("msix"))
    {
        return Err("Windows requires a complete MSIX file".into());
    }
    let family = target_family(id, installed)?;
    let arch = host_for_install(id, installed)?.arch;
    let mut guard = native::lock_file(path)?;
    if guard.metadata().map_err(|e| e.to_string())?.len() != artifact.size {
        return Err("Downloaded MSIX size mismatch".into());
    }
    let mut digest = Sha256::new();
    io::copy(&mut guard, &mut digest).map_err(|e| e.to_string())?;
    let digest = format!("{:x}", digest.finalize());
    let expected = artifact
        .sha256
        .as_deref()
        .ok_or("Missing mirror MSIX SHA256")?;
    if !expected.eq_ignore_ascii_case(&digest) {
        return Err("Downloaded MSIX SHA256 mismatch".into());
    }
    let path = path.to_str().ok_or("Invalid MSIX path")?;
    let raw = invoke(include_str!("windows/verify.ps1"), &json!({"path": path}))?;
    let package: PackageManifest =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid signed MSIX manifest: {e}"))?;
    verify_identity(&package, family, arch, &release.version)?;
    let deployment = format!("{RUNNING}\n{}", include_str!("windows/deploy.ps1"));
    let request = json!({"path": path, "sha256": digest, "sid": package.sid, "family": family, "arch": arch, "target": package.version, "previous": installed.and_then(|i| i.version.as_deref())});
    if package.services {
        let data = STANDARD.encode(serde_json::to_vec(&request).map_err(|e| e.to_string())?);
        // Send an encoded command line to ShellExecute. Paths, versions and SIDs stay inside JSON.
        let elevated = powershell_script(&deployment, &data);
        // Pass the already-encoded command as an environment variable of the unelevated launcher.
        // Encoding the entire launcher plus the deployment again can exceed CreateProcess limits.
        let launch = format!("{PRELUDE}\n{}", include_str!("windows/elevate.ps1"));
        let output = native::shell()?
            .env("CRSWITCH_MSIX_DEPLOY", encoded_command(&elevated))
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-EncodedCommand",
                &encoded_command(&launch),
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(deployment_error(&output.stderr));
        }
    } else {
        invoke(&deployment, &request)?;
    }
    let confirmed = detect(id)?.into_iter().find(|i| i.id == family).ok_or(
        "System installer finished but the current user has no matching package registration",
    )?;
    if compare(id, &confirmed, release)? != Ordering::Equal {
        return Err(format!(
            "The registered MSIX version {:?} differs from {}",
            confirmed.version, release.version
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "windows/tests.rs"]
mod tests;

pub(crate) fn codex_installation(
    installation_id: &str,
) -> Result<super::CodexInstallation, String> {
    if installation_id != CODEX {
        return Err("The selected Codex package family is not registered for this user".into());
    }
    let script = r#"
$p = @(Get-AppxPackage -Name ($r.family.Split('_')[0]) -PackageTypeFilter Main | Where-Object { $_.PackageFamilyName -ceq $r.family })
if ($p.Count -ne 1 -or $p[0].Status -ne 'Ok') { throw 'Cannot verify current-user Codex package registration' }
$package = $p[0]
# Sideloaded vendor releases and enterprise deployments have their own signature kinds.
# Loose development registrations can identify an unpackaged directory with the same family.
if ($package.IsDevelopmentMode -ne $false -or [string]$package.SignatureKind -notin @('Store','System','Enterprise','Developer') -or
    !(Test-Path -LiteralPath (Join-Path $package.InstallLocation 'AppxSignature.p7x') -PathType Leaf)) {
    throw 'The selected Codex registration must be a signed, installed MSIX package'
}
$manifest = Get-AppxPackageManifest -Package $package.PackageFullName
$rows = @(foreach ($entry in $manifest.Package.Applications.Application) {
    [ordered]@{
        root = [string]$package.InstallLocation
        relative = [string]$entry.Executable
        appId = [string]$entry.Id
        hidden = ([string]$entry.VisualElements.AppListEntry -ieq 'none')
    }
})
ConvertTo-Json -InputObject $rows -Compress
"#;
    let record = super::codex_entry::select(&invoke_query(script, &json!({"family": CODEX}))?)?;
    let parts: Vec<_> = record.relative.split(['/', '\\']).collect();
    if !Path::new(&record.root).is_absolute()
        || record.app_id.is_empty()
        || !record
            .app_id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_'))
        || parts.iter().any(|part| {
            part.is_empty()
                || *part == "."
                || *part == ".."
                || part.contains(':')
                || part.ends_with([' ', '.'])
                || part.chars().any(char::is_control)
                || part.eq_ignore_ascii_case("resources")
        })
        || !matches!(parts.last(), Some(&"ChatGPT.exe" | &"Codex.exe"))
    {
        return Err("Invalid application identity in the registered Codex package manifest".into());
    }
    let executable = parts
        .iter()
        .fold(std::path::PathBuf::from(&record.root), |path, p| {
            path.join(p)
        });
    if !executable.is_file() {
        return Err("The registered Codex desktop executable is missing".into());
    }
    Ok(super::CodexInstallation {
        app_dir: executable
            .parent()
            .ok_or("Invalid Codex application directory")?
            .into(),
        executable,
        app_user_model_id: format!("{CODEX}!{}", record.app_id),
    })
}

pub(crate) fn codex_is_running(installed: &super::CodexInstallation) -> Result<bool, String> {
    match codex_native_probe(installed)? {
        super::NativeDesktopProbe::Stopped => Ok(false),
        super::NativeDesktopProbe::Running(_) => Ok(true),
        super::NativeDesktopProbe::Ambiguous => {
            Err("Cannot identify a unique Codex main process".into())
        }
    }
}

pub(crate) fn codex_socket_owner(
    installed: &super::CodexInstallation,
    pid: u32,
    port: u16,
    peer: Option<u16>,
) -> Result<bool, String> {
    // The PID comes from the verified main window or our own saved record.
    // The socket query is keyed by PID, exact loopback address, and the launched port.
    let script = r#"
$proc = Get-CimInstance Win32_Process -Filter "ProcessId=$($r.processId)"
if (!$proc -or $proc.ExecutablePath -ine $r.path -or $proc.SessionId -ne [Diagnostics.Process]::GetCurrentProcess().SessionId) { 'no'; return }
if ((Invoke-CimMethod -InputObject $proc -MethodName GetOwnerSid).Sid -cne [Security.Principal.WindowsIdentity]::GetCurrent().User.Value) { 'no'; return }
$filter = @{LocalAddress='127.0.0.1'; LocalPort=$r.port; OwningProcess=$r.processId; ErrorAction='SilentlyContinue'}
if ($r.peer) { $filter.State='Established'; $filter.RemoteAddress='127.0.0.1'; $filter.RemotePort=$r.peer } else { $filter.State='Listen' }
if (Get-NetTCPConnection @filter) { 'yes' } else { 'no' }
"#;
    Ok(invoke_query(
        script,
        &json!({"path": installed.executable, "processId": pid, "port": port, "peer": peer}),
    )? == "yes")
}
