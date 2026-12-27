//! Debian package registration and installation of the staged mirror artifact.
use super::{Artifact, DesktopAppId, Host, Installation, Release};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::HashSet,
    fs, io,
    os::unix::{fs::OpenOptionsExt, io::AsRawFd},
    path::{Path, PathBuf},
    process::{Command, Output},
};

#[path = "linux/apt.rs"]
mod apt;
#[path = "linux/native.rs"]
mod native;
pub(crate) use native::{
    codex_native_close, codex_native_open, codex_native_probe, track_codex_child,
};

fn package(id: DesktopAppId) -> &'static str {
    match id {
        DesktopAppId::ClaudeDesktop => "claude-desktop",
        DesktopAppId::ChatgptDesktop => "chatgpt",
    }
}

fn run(command: &mut Command) -> Result<Output, String> {
    command
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("Cannot run {:?}: {e}", command.get_program()))
}

fn success(program: &str, output: Output) -> Result<String, String> {
    if !output.status.success() {
        // apt sometimes reports the dependency details on stdout.
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "{program} failed ({}): {} {}",
            output.status,
            stderr.trim(),
            stdout.trim()
        )
        .chars()
        .take(3500)
        .collect());
    }
    String::from_utf8(output.stdout).map_err(|e| format!("Invalid {program} output: {e}"))
}

fn native_arch() -> Result<String, String> {
    let out = run(Command::new("/usr/bin/dpkg").arg("--print-architecture"))?;
    Ok(success("dpkg", out)?.trim().to_owned())
}

fn linux_host(id: DesktopAppId, release: &str, dpkg_arch: &str) -> Result<Host, String> {
    let field = |name: &str| {
        release
            .lines()
            .filter_map(|line| line.split_once('='))
            .find_map(|(k, v)| (k == name).then_some(v.trim_matches(['"', '\''])))
    };
    let distro = field("ID").unwrap_or("");
    let version = field("VERSION_ID").unwrap_or("");
    let numbers = version
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_default();
    let major = numbers.first().copied().unwrap_or(0);
    let minor = numbers.get(1).copied().unwrap_or(0);
    let supported = match (id, distro) {
        (DesktopAppId::ClaudeDesktop, "ubuntu") => (major, minor) >= (22, 4),
        (DesktopAppId::ClaudeDesktop, "debian") => major >= 12,
        (DesktopAppId::ChatgptDesktop, "ubuntu") => matches!((major, minor), (24, 4) | (26, 4)),
        (DesktopAppId::ChatgptDesktop, "debian") => major == 13,
        _ => false,
    };
    if !supported {
        return Err(format!(
            "Unsupported Linux distribution for {}: {distro} {version}",
            package(id)
        ));
    }
    let arch = match dpkg_arch {
        "amd64" => "x64",
        "arm64" => "arm64",
        other => return Err(format!("Unsupported dpkg architecture: {other}")),
    };
    Ok(Host {
        platform: "linux",
        arch,
    })
}

pub(super) fn host(id: DesktopAppId) -> Result<Host, String> {
    let release = fs::read_to_string("/etc/os-release")
        .or_else(|_| fs::read_to_string("/usr/lib/os-release"))
        .map_err(|e| format!("Cannot read os-release: {e}"))?;
    linux_host(id, &release, &native_arch()?)
}

fn parse_dpkg(id: DesktopAppId, arch: &str, raw: &str) -> Result<Vec<Installation>, String> {
    let fields: Vec<_> = raw.trim_end_matches(['\r', '\n']).split('\t').collect();
    if fields.len() != 4
        || fields[1] != package(id)
        || fields[2] != arch
        || fields[3].is_empty()
        || fields[3].contains('\n')
    {
        return Err(format!("Unexpected dpkg record for {}:{arch}", package(id)));
    }
    match fields[0] {
        "not-installed" | "config-files" => Ok(Vec::new()),
        "installed" => {
            let identity = format!("{}:{arch}", fields[1]);
            Ok(vec![Installation {
                id: identity.clone(),
                location: format!("dpkg · {identity}"),
                channel: match id {
                    DesktopAppId::ClaudeDesktop => "claude-direct",
                    DesktopAppId::ChatgptDesktop => "codex-stable",
                }
                .into(),
                version: Some(fields[3].into()),
                build: None,
            }])
        }
        state => Err(format!(
            "dpkg reports {}:{arch} as {state}. Finish the pending package operation first.",
            package(id)
        )),
    }
}

pub(super) fn detect(id: DesktopAppId) -> Result<Vec<Installation>, String> {
    let arch = native_arch()?;
    let identity = format!("{}:{arch}", package(id));
    let out = run(Command::new("/usr/bin/dpkg-query").args([
        "-W",
        "-f=${db:Status-Status}\\t${Package}\\t${Architecture}\\t${Version}\\n",
        &identity,
    ]))?;
    if out.status.code() == Some(1)
        && String::from_utf8_lossy(&out.stderr).trim()
            == format!("dpkg-query: no packages found matching {identity}")
    {
        return Ok(Vec::new());
    }
    parse_dpkg(id, &arch, &success("dpkg-query", out)?)
}

fn debian_cmp(left: &str, right: &str) -> Result<Ordering, String> {
    for version in [left, right] {
        let result = run(Command::new("/usr/bin/dpkg").args(["--validate-version", version]))?;
        success("dpkg --validate-version", result)?;
    }
    for (operator, ordering) in [("eq", Ordering::Equal), ("lt", Ordering::Less)] {
        match run(Command::new("/usr/bin/dpkg").args([
            "--compare-versions",
            left,
            operator,
            right,
        ]))?
        .status
        .code()
        {
            Some(0) => return Ok(ordering),
            Some(1) => (),
            _ => return Err("dpkg could not compare the package versions".into()),
        }
    }
    Ok(Ordering::Greater)
}

pub(super) fn compare(
    _: DesktopAppId,
    installed: &Installation,
    release: &Release,
) -> Result<Ordering, String> {
    debian_cmp(
        installed
            .version
            .as_deref()
            .ok_or("Missing installed dpkg version")?,
        &release.version,
    )
}

fn owned_executables(id: DesktopAppId, files: &str) -> Vec<PathBuf> {
    let names: &[&str] = match id {
        DesktopAppId::ClaudeDesktop => &["claude", "claude-desktop"],
        DesktopAppId::ChatgptDesktop => &["chatgpt", "codex"],
    };
    // Electron's main process and renderers run the same package-owned binary.
    // Deeper resources/ CLI and extension executables have independent lifetimes.
    files
        .lines()
        .map(Path::new)
        .filter(|p| {
            matches!(
                p.parent().and_then(Path::parent).and_then(Path::to_str),
                Some("/opt" | "/usr/lib")
            ) && p
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| names.iter().any(|n| s.eq_ignore_ascii_case(n)))
        })
        .map(Path::to_owned)
        .collect()
}

fn app_executables(
    id: DesktopAppId,
    installed: Option<&Installation>,
) -> Result<Vec<PathBuf>, String> {
    let Some(installed) = installed else {
        return Ok(Vec::new());
    };
    let identity = format!("{}:{}", package(id), native_arch()?);
    if installed.id != identity {
        return Err("Desktop package identity changed".into());
    }
    let out = run(Command::new("/usr/bin/dpkg-query").args(["-L", &identity]))?;
    let paths = owned_executables(id, &success("dpkg-query -L", out)?);
    if paths.is_empty() {
        return Err(format!(
            "Cannot identify the desktop executable owned by {identity}"
        ));
    }
    Ok(paths)
}

fn proc_running(executables: &[PathBuf], proc_dir: &Path) -> Result<bool, String> {
    if executables.is_empty() {
        return Ok(false);
    }
    let paths: HashSet<_> = executables
        .iter()
        .map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.clone()))
        .collect();
    let entries =
        fs::read_dir(proc_dir).map_err(|e| format!("Cannot inspect running processes: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let pid = entry.file_name();
        if !pid.as_encoded_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        match fs::read_link(entry.path().join("exe")) {
            Ok(path) => {
                let path = Path::new(path.to_str().unwrap_or("").trim_end_matches(" (deleted)"));
                if paths.contains(path) {
                    return Ok(true);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                let comm = fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
                if paths
                    .iter()
                    .any(|p| p.file_name().and_then(|s| s.to_str()) == Some(comm.trim()))
                {
                    return Err(format!(
                        "Cannot inspect desktop process {}. Close the application and retry.",
                        pid.to_string_lossy()
                    ));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => {
                return Err(format!(
                    "Cannot inspect process {}: {e}",
                    pid.to_string_lossy()
                ))
            }
        }
    }
    Ok(false)
}

pub(super) fn running(id: DesktopAppId, installed: Option<&Installation>) -> Result<bool, String> {
    proc_running(&app_executables(id, installed)?, Path::new("/proc"))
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
    if is_delta {
        return Err("Linux requires a complete DEB file".into());
    }
    let host = host(id)?;
    let arch = if host.arch == "x64" { "amd64" } else { "arm64" };
    let sha = artifact
        .sha256
        .as_deref()
        .ok_or("Missing mirror DEB SHA256")?;
    let mut guard = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| format!("Cannot open staged DEB: {e}"))?;
    let stat = guard.metadata().map_err(|e| e.to_string())?;
    if !stat.is_file() || stat.len() != artifact.size {
        return Err("Downloaded DEB size mismatch".into());
    }
    let mut digest = Sha256::new();
    io::copy(&mut guard, &mut digest).map_err(|e| e.to_string())?;
    let verified_sha = format!("{:x}", digest.finalize());
    if !verified_sha.eq_ignore_ascii_case(sha) {
        return Err("Downloaded DEB SHA256 mismatch".into());
    }
    apt::verify(id, arch, &release.version, artifact, sha)?;
    // Read the exact opened inode even if its original download directory is renamed.
    let fd = format!("/proc/{}/fd/{}", std::process::id(), guard.as_raw_fd());
    let fields = success(
        "dpkg-deb --field",
        run(Command::new("/usr/bin/dpkg-deb").args([
            "--field",
            &fd,
            "Package",
            "Architecture",
            "Version",
        ]))?,
    )?;
    for (key, expected) in [
        ("Package", package(id)),
        ("Architecture", arch),
        ("Version", release.version.as_str()),
    ] {
        if apt::field(&fields, key) != Some(expected) {
            return Err(format!(
                "Unexpected {key} in the signed DEB; expected {expected}"
            ));
        }
    }
    let actual = detect(id)?;
    if let Some(current) = actual.first() {
        match compare(id, current, release)? {
            Ordering::Equal => return Ok(()),
            Ordering::Greater => return Err("A newer desktop DEB is already installed".into()),
            Ordering::Less => (),
        }
    }
    if actual.first() != installed {
        return Err("The dpkg registration changed. Check for updates again.".into());
    }
    let executables = app_executables(id, installed)?;
    if proc_running(&executables, Path::new("/proc"))? {
        return Err("app_running".into());
    }
    let out = run(Command::new("/usr/bin/pkexec")
        .args([
            "--disable-internal-agent",
            "/bin/sh",
            "-c",
            include_str!("linux/install.sh"),
            "cr-switch-install",
            &fd,
            &verified_sha,
            package(id),
            arch,
            &release.version,
            installed.and_then(|i| i.version.as_deref()).unwrap_or(""),
        ])
        .args(executables))?;
    match out.status.code() {
        Some(75) => return Err("app_running".into()),
        Some(126) => {
            return Err("cancelled: Linux package installation authorization was cancelled".into())
        }
        Some(127) => {
            return Err(format!(
                "Linux authorization failed. Check the graphical polkit agent: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
        _ => {
            success("apt-get", out)?;
        }
    }
    let confirmed = detect(id)?;
    if confirmed.first().and_then(|i| i.version.as_deref()) != Some(release.version.as_str()) {
        return Err(format!(
            "apt-get finished but dpkg does not report {}:{arch} {}",
            package(id),
            release.version
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "linux/tests.rs"]
mod tests;

pub(crate) fn codex_installation(
    installation_id: &str,
) -> Result<super::CodexInstallation, String> {
    let product = DesktopAppId::ChatgptDesktop;
    let installed = detect(product)?
        .into_iter()
        .find(|item| item.id == installation_id)
        .ok_or("The selected Codex desktop package is no longer installed")?;
    let mut executables: Vec<_> = app_executables(product, Some(&installed))?
        .iter()
        .map(fs::canonicalize)
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    executables.sort();
    executables.dedup();
    let [executable] = executables.as_slice() else {
        return Err(
            "Cannot identify a unique main executable in the selected Codex package".into(),
        );
    };
    Ok(super::CodexInstallation {
        executable: executable.clone(),
        app_dir: executable
            .parent()
            .ok_or("Codex executable has no package directory")?
            .into(),
    })
}

pub(crate) fn codex_is_running(installed: &super::CodexInstallation) -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt;

    // Electron's normal launchers may set argv[0] to a package-owned symlink.
    let executable = &installed.executable;
    let mut names = vec![executable.to_string_lossy().into_owned()];
    for alias in ["/usr/bin/chatgpt", "/usr/bin/codex"] {
        if fs::canonicalize(alias).ok().as_ref() == Some(executable) {
            names.push(alias.into());
        }
    }
    let pattern = format!(
        "^({})([[:space:]]|$)",
        names
            .iter()
            .map(|n| regex::escape(n))
            .collect::<Vec<_>>()
            .join("|")
    );
    let uid = unsafe { libc::geteuid() };
    // Ask procps only for this user's exact installed executable or its registered launcher.
    let output =
        run(Command::new("/usr/bin/pgrep").args(["-u", &uid.to_string(), "-f", &pattern]))?;
    if output.status.code() == Some(1) {
        return Ok(false);
    }
    for pid in success("pgrep", output)?
        .lines()
        .filter_map(|line| line.parse::<u32>().ok())
    {
        let root = PathBuf::from(format!("/proc/{pid}"));
        if fs::metadata(&root).is_ok_and(|meta| meta.uid() == uid)
            && fs::read_link(root.join("exe")).ok().as_ref() == Some(executable)
        {
            return Ok(true);
        }
    }
    Ok(false)
}
