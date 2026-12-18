//! Only a local, validated installation can be launched. No paths or flags come from IPC.
use rustls::pki_types::{pem::PemObject, CertificateDer};
use serde::Serialize;
use std::{
    ffi::OsStr,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

const TRUST: &str = "cursorAgentTrust";
const CONFLICT: &str = "cursorAgentProxyConflict";
const PREFIX: &str = "cursor-agent-";
const CERT_NAME: &str = "public.pem";
const MAX_CERTS: u64 = 8 << 20;

#[derive(Clone, Serialize)]
pub(crate) struct Client {
    pub id: String,
    pub name: String,
    #[serde(skip)]
    pub(super) exe: PathBuf,
}

#[cfg(any(test, windows, target_os = "macos"))]
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Product {
    application_name: String,
    version: Option<String>,
}

#[cfg(any(test, windows, target_os = "macos"))]
pub(super) fn verify(root: &Path, exe: &Path, product: &Path) -> Option<(PathBuf, Option<String>)> {
    let root = root.canonicalize().ok()?;
    let exact_file = |file: &Path| {
        let path = root.join(file);
        let canonical = path.canonicalize().ok()?;
        // The per-user Windows installer may use a lowercase "cursor" directory.
        #[cfg(windows)]
        let exact = canonical.as_os_str().eq_ignore_ascii_case(path.as_os_str());
        #[cfg(not(windows))]
        let exact = canonical == path;
        (exact && canonical.is_file()).then_some(canonical)
    };
    let exe = exact_file(exe)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(&exe).ok()?.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    let product = fs::File::open(exact_file(product)?).ok()?;
    if product.metadata().ok()?.len() > 4 << 20 {
        return None;
    }
    let product: Product = serde_json::from_reader(std::io::BufReader::new(product)).ok()?;
    let version = product
        .version
        .filter(|v| semver::Version::parse(v).is_ok() && v.len() <= 40);
    (product.application_name == "cursor").then_some((exe, version))
}

#[cfg(any(windows, target_os = "macos"))]
pub(super) fn clients() -> Vec<Client> {
    #[cfg(target_os = "macos")]
    let (locations, binary, metadata) = (
        vec![
            ("system", PathBuf::from("/Applications")),
            ("user", crate::config::get_home_dir().join("Applications")),
        ],
        "Contents/MacOS/Cursor",
        "Contents/Resources/app/product.json",
    );
    #[cfg(windows)]
    let (locations, binary, metadata) = (
        [
            ("user", dirs::data_local_dir().map(|p| p.join("Programs"))),
            (
                "system",
                std::env::var_os("ProgramFiles").map(PathBuf::from),
            ),
            (
                "system-x86",
                std::env::var_os("ProgramFiles(x86)").map(PathBuf::from),
            ),
        ]
        .into_iter()
        .filter_map(|(id, p)| Some((id, p?)))
        .collect::<Vec<_>>(),
        "Cursor.exe",
        "resources/app/product.json",
    );
    let mut found = Vec::<Client>::new();
    for (location, root) in locations {
        for (id, brand) in [("cursor", "Cursor"), ("grok-build", "Grok Build")] {
            let folder = if cfg!(target_os = "macos") {
                format!("{brand}.app")
            } else {
                brand.to_owned()
            };
            let folder = Path::new(&folder);
            let Some((exe, version)) = verify(&root, &folder.join(binary), &folder.join(metadata))
            else {
                continue;
            };
            if found.iter().any(|client| client.exe == exe) {
                continue;
            }
            let name = match version {
                Some(v) => format!("{brand} {v}"),
                None => brand.to_owned(),
            };
            found.push(Client {
                id: format!("{location}-{id}"),
                name,
                exe,
            });
        }
    }
    found
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(super) fn clients() -> Vec<Client> {
    Vec::new()
}

pub(super) fn choose(id: Option<&str>) -> Result<Client, String> {
    let clients = clients();
    let one = clients.len() == 1;
    clients
        .into_iter()
        .find(|c| id.map_or(one, |id| c.id == id))
        .ok_or_else(|| "cursorAgentNoClient".into())
}

pub(super) fn bypass(original: &str) -> Result<String, String> {
    for item in original
        .split([',', ' ', '\t', ';'])
        .filter(|s| !s.is_empty())
    {
        let host = item
            .split(':')
            .next()
            .unwrap_or_default()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        let suffix = host.trim_start_matches(['*', '.']);
        if host == "*"
            || suffix == "api5.cursor.sh"
            || suffix.ends_with(".api5.cursor.sh")
            || (!suffix.is_empty()
                && ["api2.cursor.sh", "api2direct.cursor.sh"]
                    .iter()
                    .any(|h| *h == suffix || h.ends_with(&format!(".{suffix}"))))
        {
            return Err(CONFLICT.into());
        }
    }
    Ok(format!("localhost,127.0.0.1,::1,{original}"))
}

pub(super) fn preflight() -> Result<(), String> {
    for k in [
        "http_proxy",
        "HTTP_PROXY",
        "https_proxy",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "all_proxy",
    ] {
        if std::env::var_os(k).is_some_and(|v| !v.is_empty()) {
            return Err(CONFLICT.into());
        }
    }
    Ok(())
}

pub(super) fn command(
    exe: &Path,
    port: u16,
    cert: &Path,
    running: bool,
) -> Result<Command, String> {
    if running {
        return Err("cursorAlreadyRunning".into());
    }
    if port == 0 {
        return Err("cursorHelperPipe".into());
    }
    let addr = format!("http://127.0.0.1:{port}");
    #[cfg(windows)]
    let bypass_vars = ["NO_PROXY"];
    #[cfg(not(windows))]
    let bypass_vars = ["NO_PROXY", "no_proxy"];
    let previous = bypass_vars
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|v| v.into_string().map_err(|_| CONFLICT))
        .collect::<Result<Vec<_>, _>>()?
        .join(",");
    let mut cmd = Command::new(exe);
    // Windows environment names are case-insensitive. Set the canonical keys once.
    #[cfg(not(windows))]
    cmd.env_remove("http_proxy")
        .env_remove("https_proxy")
        .env_remove("no_proxy");
    cmd.arg(format!("--proxy-server={addr}"))
        .env("HTTP_PROXY", &addr)
        .env("HTTPS_PROXY", &addr)
        .env("NODE_USE_ENV_PROXY", "1")
        .env("NODE_EXTRA_CA_CERTS", cert)
        .env("NO_PROXY", bypass(&previous)?)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(cmd)
}

pub(super) struct Trust {
    _directory: TempDir,
    certificate: PathBuf,
}
impl Trust {
    pub(super) fn path(&self) -> &Path {
        &self.certificate
    }
}

// Never concatenate an unparsed bundle. Retain only public certificates and discard comments.
fn certificates(input: &str) -> Result<String, String> {
    let mut roots = rustls::RootCertStore::empty();
    let mut result = String::new();
    let mut block = String::new();
    for line in input.lines().map(str::trim) {
        if block.is_empty() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line != "-----BEGIN CERTIFICATE-----" {
                return Err(TRUST.into());
            }
        } else if line != "-----END CERTIFICATE-----"
            && !line
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        {
            return Err(TRUST.into());
        }
        block.push_str(line);
        block.push('\n');
        if line == "-----END CERTIFICATE-----" {
            let cert = CertificateDer::from_pem_slice(block.as_bytes()).map_err(|_| TRUST)?;
            roots.add(cert).map_err(|_| TRUST)?;
            result.push_str(&block);
            block.clear();
        }
    }
    if !block.is_empty() || result.is_empty() {
        return Err(TRUST.into());
    }
    Ok(result)
}

pub(super) fn trust(base: &Path, pem: &str, extra: Option<&Path>) -> Result<Trust, String> {
    let mut data = certificates(pem)?;
    if let Some(path) = extra {
        if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_CERTS) {
            return Err(TRUST.into());
        }
        let mut original = String::new();
        fs::File::open(path)
            .map_err(|_| TRUST)?
            .take(MAX_CERTS + 1)
            .read_to_string(&mut original)
            .map_err(|_| TRUST)?;
        if original.len() as u64 > MAX_CERTS {
            return Err(TRUST.into());
        }
        data.push_str(&certificates(&original)?);
    }
    fs::create_dir_all(base).map_err(|_| TRUST)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(PREFIX).rand_bytes(24);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let directory = builder.tempdir_in(base).map_err(|_| TRUST)?;
    let certificate = directory.path().join(CERT_NAME);
    let name = directory
        .path()
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or(TRUST)?;
    let content = format!("# CR-Switch {name}\n{data}");
    crate::config::atomic_write_private(&certificate, content.as_bytes()).map_err(|_| TRUST)?;
    Ok(Trust {
        _directory: directory,
        certificate,
    })
}

/// Recover a previous crashed session, without ever recursively deleting an existing directory.
pub(super) fn clean_stale(base: &Path) {
    let Ok(entries) = fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name
            .strip_prefix(PREFIX)
            .is_some_and(|s| s.len() == 24 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
            || !entry.file_type().is_ok_and(|t| t.is_dir())
        {
            continue;
        }
        let cert = entry.path().join(CERT_NAME);
        let marker = format!("# CR-Switch {name}\n");
        if !fs::symlink_metadata(&cert).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let mut buffer = vec![0; marker.len()];
        if fs::File::open(&cert)
            .and_then(|mut f| f.read_exact(&mut buffer))
            .is_ok()
            && buffer == marker.as_bytes()
        {
            let _ = fs::remove_file(cert);
            let _ = fs::remove_dir(entry.path());
        }
    }
}

#[cfg(all(test, any(target_os = "macos", windows)))]
pub(super) async fn probe_catalog(workspace: &Path) -> Result<bool, String> {
    let seen = probe(workspace, super::pipe::Mode::CheckCatalog).await?;
    Ok(seen.protocol == "catalog")
}

#[cfg(all(test, any(target_os = "macos", windows)))]
pub(super) async fn probe_rpc(workspace: &Path) -> Result<super::pipe::Seen, String> {
    probe(workspace, super::pipe::Mode::CheckAgent).await
}

#[cfg(all(test, any(target_os = "macos", windows)))]
async fn probe(workspace: &Path, mode: super::pipe::Mode) -> Result<super::pipe::Seen, String> {
    let exe = crate::services::cursor_tools::helper_binary(None)
        .map_err(|_| "cursorHelperUnavailable")?;
    let id = std::env::var("CRS_CURSOR_AGENT_PROBE_CLIENT").ok();
    let client = choose(id.as_deref())?;
    preflight()?;
    let temp = tempfile::tempdir().map_err(|_| TRUST)?;
    let mut helper = super::pipe::Helper::spawn(&exe)?;
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(120),
        super::run(
            &mut helper,
            client,
            temp.path(),
            Some((workspace, mode)),
            None,
            None,
        ),
    )
    .await;
    // Also drain the check pipe on timeout. Do not report success if the
    // helper requested authorization or failed to acknowledge shutdown.
    let closed = helper.close().await;
    let evidence = result.map_err(|_| "cursorAgentProbeTimeout")??;
    closed
        .then_some(evidence)
        .ok_or_else(|| "cursorHelperPipe".into())
}
