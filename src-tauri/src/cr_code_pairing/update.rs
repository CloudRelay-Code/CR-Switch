//! Independently signed CR-Code releases. A new binary is only promoted after
//! the supervised process has passed the descriptor and health checks.
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

const ORIGINS: [&str; 2] = [
    "https://cr-switch-download.cloudrelay.cn",
    "https://downloads.vpsairobot.com",
];
const MANIFEST: &str = "/cr-code/latest/gateway-v1.json";
const MAX_MANIFEST: usize = 64 * 1024;
const MAX_ZIP: usize = 128 * 1024 * 1024;
const MAX_EXE: u64 = 256 * 1024 * 1024;
const EXE: &str = if cfg!(windows) {
    "cr-code.exe"
} else {
    "cr-code"
};

fn target() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64" | "x86_64") => Ok("macos-universal"),
        ("linux", "x86_64") => Ok("linux-amd64"),
        ("windows", "x86_64") => Ok("windows-amd64"),
        _ => anyhow::bail!("unsupported target"),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    domain: String,
    format: u32,
    version: String,
    targets: BTreeMap<String, Asset>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asset {
    size: usize,
    sha256: String,
    executable: String,
}

struct Release {
    version: Version,
    asset: Asset,
    envelope: Vec<u8>,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn verified(envelope: Vec<u8>, key: &str) -> Result<Release> {
    ensure!(envelope.len() <= MAX_MANIFEST);
    let signed: Envelope = serde_json::from_slice(&envelope)?;
    let payload = STANDARD.decode(signed.payload)?;
    let key = PublicKey::decode(&String::from_utf8(STANDARD.decode(key)?)?)?;
    let signature = Signature::decode(&String::from_utf8(STANDARD.decode(signed.signature)?)?)?;
    key.verify(&payload, &signature, false)?;
    let mut manifest: Manifest = serde_json::from_slice(&payload)?;
    ensure!(manifest.domain == "cr-switch.cr-code-gateway" && manifest.format == 1);
    let version = Version::parse(&manifest.version)?;
    ensure!(version.pre.is_empty() && version.build.is_empty());
    let asset = manifest
        .targets
        .remove(target()?)
        .context("unsupported target")?;
    ensure!((1..=MAX_ZIP).contains(&asset.size));
    for hash in [&asset.sha256, &asset.executable] {
        ensure!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
    }
    Ok(Release {
        version,
        asset,
        envelope,
    })
}

fn release_key() -> Result<String> {
    let config: serde_json::Value = serde_json::from_str(include_str!("../../tauri.conf.json"))?;
    Ok(config["plugins"]["updater"]["pubkey"]
        .as_str()
        .context("missing release key")?
        .to_owned())
}

fn validated_binary(path: &Path, asset: &Asset) -> bool {
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_EXE {
        return false;
    }
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).is_ok()
        && format!("{:x}", hasher.finalize()) == asset.executable
}

impl Release {
    fn path(&self, root: &Path) -> PathBuf {
        root.join(self.version.to_string()).join(EXE)
    }

    fn unpack(&self, root: &Path, bytes: Vec<u8>) -> Result<()> {
        ensure!(bytes.len() == self.asset.size && digest(&bytes) == self.asset.sha256);
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
        ensure!(zip.len() == 3);
        let path = self.path(root);
        let dir = path.parent().context("missing parent")?;
        fs::create_dir_all(dir)?;
        ensure!(dir.symlink_metadata()?.is_dir());
        // Fixed names only. Do not extract attacker-provided paths or link metadata.
        for name in ["LICENSE", "NOTICE.md", EXE] {
            let mut item = zip.by_name(name)?;
            let limit = if name == EXE {
                MAX_EXE
            } else {
                4 * 1024 * 1024
            };
            ensure!(item.is_file() && (1..=limit).contains(&item.size()));
            let mut staged = tempfile::NamedTempFile::new_in(dir)?;
            let length = std::io::copy(&mut (&mut item).take(limit + 1), &mut staged)?;
            ensure!(length == item.size());
            if name == EXE {
                ensure!(validated_binary(staged.path(), &self.asset));
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    staged
                        .as_file()
                        .set_permissions(fs::Permissions::from_mode(0o700))?;
                }
            }
            staged.persist(dir.join(name))?;
        }
        Ok(())
    }
}

pub(super) struct Candidate {
    pub path: PathBuf,
    release: Option<Release>,
}

#[derive(Clone)]
pub(super) struct Runtime {
    root: PathBuf,
    key: String,
}

impl Runtime {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            key: release_key().unwrap_or_default(),
        }
    }

    fn read(&self, slot: &str) -> Option<Release> {
        let mut bytes = Vec::new();
        fs::File::open(self.root.join(slot))
            .ok()?
            .take(MAX_MANIFEST as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        verified(bytes, &self.key).ok()
    }

    fn write(&self, slot: &str, release: &Release) -> Result<()> {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
        file.write_all(&release.envelope)?;
        file.persist(self.root.join(slot))?;
        Ok(())
    }

    fn releases(&self) -> Vec<Release> {
        let current = self.read("active.json");
        let next = self
            .read("pending.json")
            .filter(|n| current.as_ref().is_none_or(|c| n.version > c.version));
        next.into_iter().chain(current).collect()
    }

    async fn cached(&self) -> Vec<Candidate> {
        let runtime = self.clone();
        tokio::task::spawn_blocking(move || {
            runtime
                .releases()
                .into_iter()
                .filter_map(|release| {
                    let path = release.path(&runtime.root);
                    validated_binary(&path, &release.asset).then_some(Candidate {
                        path,
                        release: Some(release),
                    })
                })
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    pub async fn candidates(&self) -> Vec<Candidate> {
        #[cfg(debug_assertions)]
        if let Some(path) = std::env::var_os("CR_CODE_GATEWAY_BIN").map(PathBuf::from) {
            return if path.is_absolute() && path.is_file() {
                vec![Candidate {
                    path,
                    release: None,
                }]
            } else {
                Vec::new()
            };
        }
        let cached = self.cached().await;
        if !cached.is_empty() {
            return cached;
        }
        self.refresh().await;
        self.cached().await
    }

    pub fn accept(&self, candidate: &Candidate) {
        if let Some(release) = &candidate.release {
            if self
                .read("active.json")
                .is_none_or(|current| release.version > current.version)
                && self.write("active.json", release).is_err()
            {
                log::warn!("Unable to save the verified CR-Code version");
            }
        }
    }

    pub async fn background(&self) {
        #[cfg(debug_assertions)]
        if std::env::var_os("CR_CODE_GATEWAY_BIN").is_some() {
            std::future::pending::<()>().await;
        }
        loop {
            self.refresh().await;
            tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        }
    }

    async fn refresh(&self) {
        for origin in ORIGINS {
            if self.refresh_from(origin).await.is_ok() {
                return;
            }
        }
        log::warn!("No verified CR-Code update available from either origin");
    }

    async fn refresh_from(&self, origin: &str) -> Result<()> {
        let manifest = fetch(&format!("{origin}{MANIFEST}"), MAX_MANIFEST, 8).await?;
        let release = verified(manifest, &self.key)?;
        if let Some(previous) = self.releases().into_iter().next() {
            ensure!(release.version >= previous.version);
            if release.version == previous.version {
                ensure!(
                    previous.asset.sha256 == release.asset.sha256
                        && previous.asset.executable == release.asset.executable
                );
                let path = previous.path(&self.root);
                if tokio::task::spawn_blocking(move || validated_binary(&path, &previous.asset))
                    .await?
                {
                    return Ok(());
                }
            }
        }
        let url = format!(
            "{origin}/cr-code/releases/v{}/cr-code-{}.zip",
            release.version,
            target()?
        );
        let bytes = fetch(&url, release.asset.size, 180).await?;
        let runtime = self.clone();
        tokio::task::spawn_blocking(move || {
            release.unpack(&runtime.root, bytes)?;
            runtime.write("pending.json", &release)
        })
        .await?
    }
}

async fn fetch(url: &str, limit: usize, seconds: u64) -> Result<Vec<u8>> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(seconds))
        .build()?;
    let mut response = client.get(url).send().await?;
    ensure!(response.status() == reqwest::StatusCode::OK);
    ensure!(response.content_length().is_none_or(|n| n <= limit as u64));
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(chunk.len() <= limit - bytes.len());
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn android_url(bytes: &[u8], origin: &str) -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let version = Version::parse(manifest["version"].as_str()?).ok()?;
    if !version.pre.is_empty() || !version.build.is_empty() {
        return None;
    }
    let path = format!("/cr-code/releases/v{version}/CR-Code-Android.apk");
    let url = manifest["platforms"]["android-arm64"]["url"].as_str()?;
    ORIGINS
        .iter()
        .any(|base| url == format!("{base}{path}"))
        .then(|| format!("{origin}{path}"))
}

pub(super) async fn android_download() -> Option<String> {
    for origin in ORIGINS {
        if let Ok(bytes) = fetch(
            &format!("{origin}/cr-code/latest/update.json"),
            MAX_MANIFEST,
            4,
        )
        .await
        {
            if let Some(url) = android_url(&bytes, origin) {
                return Some(url);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    const KEY: &str = include_str!("../../tests/fixtures/mobile_gateway/public.b64");
    const V1: &[u8] = include_bytes!("../../tests/fixtures/mobile_gateway/v1.json");
    const V2: &[u8] = include_bytes!("../../tests/fixtures/mobile_gateway/v2.json");

    fn signed(bytes: &[u8]) -> Release {
        verified(bytes.to_vec(), KEY.trim()).unwrap()
    }

    #[test]
    fn rejects_changed_signatures_and_wrong_signer() {
        let mut tampered: serde_json::Value = serde_json::from_slice(V1).unwrap();
        tampered["payload"] =
            serde_json::from_slice::<serde_json::Value>(V2).unwrap()["payload"].clone();
        assert!(verified(serde_json::to_vec(&tampered).unwrap(), KEY.trim()).is_err());
        assert!(verified(V1.to_vec(), &release_key().unwrap()).is_err());
        assert_eq!(signed(V2).version, Version::new(0, 3, 2));
    }

    #[test]
    fn checks_both_digests_and_runtime_contents() {
        let dir = tempfile::tempdir().unwrap();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for file in ["LICENSE", "NOTICE.md", EXE] {
            zip.start_file(file, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"test-binary").unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let mut release = signed(V1);
        release.asset.size = bytes.len();
        assert!(release.unpack(dir.path(), bytes.clone()).is_err());
        release.asset.sha256 = digest(&bytes);
        release.asset.executable = digest(b"different");
        assert!(release.unpack(dir.path(), bytes.clone()).is_err());
        release.asset.executable = digest(b"test-binary");
        release.unpack(dir.path(), bytes).unwrap();
        let path = release.path(dir.path());
        assert!(validated_binary(&path, &release.asset));
        fs::write(&path, b"tampered").unwrap();
        assert!(!validated_binary(&path, &release.asset));
    }

    #[tokio::test]
    async fn pending_is_tried_first_and_not_promoted_until_healthy() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = Runtime {
            root: dir.path().to_owned(),
            key: KEY.trim().to_owned(),
        };
        let old = signed(V1);
        let new = signed(V2);
        for release in [&old, &new] {
            let path = release.path(dir.path());
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"test-binary").unwrap();
        }
        runtime.write("active.json", &old).unwrap();
        runtime.write("pending.json", &new).unwrap();
        let choices = runtime.cached().await;
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].path, new.path(dir.path()));
        assert_eq!(choices[1].path, old.path(dir.path()));
        runtime.accept(&choices[1]);
        assert_eq!(runtime.read("active.json").unwrap().version, old.version);
        fs::write(&choices[0].path, b"bad").unwrap();
        assert_eq!(runtime.cached().await[0].path, choices[1].path);
        fs::write(&choices[0].path, b"test-binary").unwrap();
        runtime.accept(&choices[0]);
        runtime.write("pending.json", &old).unwrap();
        assert_eq!(runtime.cached().await.len(), 1);
        assert_eq!(runtime.cached().await[0].path, choices[0].path);
    }

    #[test]
    fn only_official_android_releases_can_be_shown_as_qr_codes() {
        let android = |url: &str| {
            serde_json::to_vec(&serde_json::json!({
                "version":"0.3.1", "platforms":{"android-arm64":{"url":url}}
            }))
            .unwrap()
        };
        let url = "https://downloads.vpsairobot.com/cr-code/releases/v0.3.1/CR-Code-Android.apk";
        assert_eq!(
            android_url(&android(url), ORIGINS[0]).unwrap(),
            url.replace(ORIGINS[1], ORIGINS[0])
        );
        assert!(android_url(&android("https://example.org/file.apk"), ORIGINS[0]).is_none());
        assert!(android_url(&android(&url.replace("0.3.1", "0.2.0")), ORIGINS[0]).is_none());
        assert!(android_url(&android(&format!("{url}?token=secret")), ORIGINS[0]).is_none());
    }
}
