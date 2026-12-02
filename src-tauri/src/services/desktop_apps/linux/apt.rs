//! Bind a mirrored DEB to the vendor's signed Debian repository.
use super::super::{catalog, download, Artifact};
use super::{package, run, success, DesktopAppId};
use chrono::{DateTime, Duration, Utc};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path, process::Command};

const MAX_METADATA: u64 = 12 * 1024 * 1024;

struct Repository {
    list_prefix: &'static str,
    key: &'static [u8],
    fingerprint: &'static str,
}

fn repository(id: DesktopAppId) -> Repository {
    match id {
        DesktopAppId::ClaudeDesktop => Repository {
            list_prefix: "downloads.claude.ai_claude-desktop_apt_stable_dists_stable",
            key: include_bytes!("vendor/claude.gpg"),
            fingerprint: "31DDDE24DDFAB679F42D7BD2BAA929FF1A7ECACE",
        },
        DesktopAppId::ChatgptDesktop => Repository {
            list_prefix: "persistent.oaistatic.com_codex-app-prod_linux_deb_dists_stable",
            key: include_bytes!("vendor/openai.gpg"),
            fingerprint: "3BFA0E4AE8B8CC16A2D9BA684A3B4A566C4660E4",
        },
    }
}

/// Read exactly one single-line Deb822 field.
pub(super) fn field<'a>(paragraph: &'a str, name: &str) -> Option<&'a str> {
    let mut values = paragraph
        .lines()
        .filter_map(|line| line.split_once(':'))
        .filter_map(|(k, v)| (k == name).then_some(v.trim()));
    let first = values.next()?;
    values.next().is_none().then_some(first)
}

fn repository_date(text: &str) -> Result<DateTime<Utc>, String> {
    let normalized = text.trim_end_matches(" UTC");
    let normalized = if normalized.len() != text.len() {
        format!("{normalized} +0000")
    } else {
        text.to_owned()
    };
    DateTime::parse_from_rfc2822(&normalized)
        .map(|v| v.with_timezone(&Utc))
        .map_err(|e| format!("Invalid signed repository date: {e}"))
}

fn verify_release(signed: &[u8], key: &[u8], fingerprint: &str) -> Result<String, String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let keyring = tmp.path().join("vendor.gpg");
    let input = tmp.path().join("InRelease");
    let clear = tmp.path().join("Release");
    fs::write(&keyring, key)
        .and_then(|_| fs::write(&input, signed))
        .map_err(|e| e.to_string())?;
    let out = run(Command::new("/usr/bin/gpgv")
        .arg("--homedir")
        .arg(tmp.path())
        .arg("--keyring")
        .arg(&keyring)
        .args(["--status-fd", "1", "--output"])
        .arg(&clear)
        .arg(&input))?;
    let status = success("gpgv (vendor InRelease)", out)?;
    let valid = status.lines().any(|line| {
        line.strip_prefix("[GNUPG:] VALIDSIG ")
            .is_some_and(|fields| {
                let words: Vec<_> = fields.split_ascii_whitespace().collect();
                words.first() == Some(&fingerprint) || words.get(9) == Some(&fingerprint)
            })
    });
    let revoked_or_expired = status.lines().any(|line| {
        ["REVKEYSIG", "EXPKEYSIG", "EXPSIG", "BADSIG"]
            .iter()
            .any(|s| line.starts_with(&format!("[GNUPG:] {s} ")))
    });
    if !valid || revoked_or_expired {
        return Err("APT InRelease signer is not the pinned vendor key".into());
    }
    let release = fs::read_to_string(clear).map_err(|e| e.to_string())?;
    let now = Utc::now();
    let date = repository_date(field(&release, "Date").ok_or("Missing signed APT release date")?)?;
    if date > now + Duration::minutes(10) {
        return Err("Signed APT repository date is in the future".into());
    }
    if release.lines().any(|line| line.starts_with("Valid-Until:")) {
        let expires = field(&release, "Valid-Until").ok_or("Ambiguous signed APT expiry")?;
        if repository_date(expires)? <= now {
            return Err("Signed APT repository metadata has expired".into());
        }
    }
    Ok(release)
}

fn check_index(release: &str, path: &str, bytes: &[u8]) -> Result<(), String> {
    let mut lines = release.lines().skip_while(|l| *l != "SHA256:");
    if lines.next().is_none() {
        return Err("Signed Release has no SHA256 section".into());
    }
    let mut entries = lines
        .take_while(|l| l.starts_with([' ', '\t']))
        .map(|l| l.split_ascii_whitespace().collect::<Vec<_>>())
        .filter(|e| e.get(2) == Some(&path));
    let item = entries
        .next()
        .ok_or_else(|| format!("Signed Release has no {path}"))?;
    if entries.next().is_some()
        || item.len() != 3
        || item[1].parse::<usize>().ok() != Some(bytes.len())
        || !format!("{:x}", Sha256::digest(bytes)).eq_ignore_ascii_case(item[0])
    {
        return Err(format!("Signed APT index size or SHA256 mismatch: {path}"));
    }
    Ok(())
}

pub(super) fn match_package(
    index: &str,
    name: &str,
    arch: &str,
    version: &str,
    size: u64,
    sha: &str,
) -> Result<(), String> {
    let normalized = index.replace("\r\n", "\n");
    let mut matches = normalized.split("\n\n").filter(|row| {
        field(row, "Package") == Some(name)
            && field(row, "Architecture") == Some(arch)
            && field(row, "Version") == Some(version)
    });
    let row = matches
        .next()
        .ok_or_else(|| format!("Vendor APT index does not cover {name}:{arch} {version}"))?;
    let filename = field(row, "Filename").ok_or("Missing Filename in signed APT Packages")?;
    if matches.next().is_some()
        || !filename.starts_with("pool/")
        || !filename.ends_with(".deb")
        || filename
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || field(row, "Size").and_then(|s| s.parse().ok()) != Some(size)
        || !field(row, "SHA256").is_some_and(|s| s.eq_ignore_ascii_case(sha))
    {
        return Err(format!(
            "Signed APT record does not match the mirror DEB: {name}:{arch} {version}"
        ));
    }
    Ok(())
}

struct IndexSnapshot {
    signed: Vec<u8>,
    packages: Vec<u8>,
    gzipped: bool,
}

fn use_index(
    snapshot: IndexSnapshot,
    id: DesktopAppId,
    arch: &str,
    version: &str,
    size: u64,
    sha: &str,
) -> Result<(), String> {
    let repo = repository(id);
    let release = verify_release(&snapshot.signed, repo.key, repo.fingerprint)?;
    let path = format!(
        "main/binary-{arch}/Packages{}",
        if snapshot.gzipped { ".gz" } else { "" }
    );
    check_index(&release, &path, &snapshot.packages)?;
    let mut text = String::new();
    if snapshot.gzipped {
        GzDecoder::new(snapshot.packages.as_slice())
            .take(MAX_METADATA + 1)
            .read_to_string(&mut text)
            .map_err(|e| format!("Invalid vendor Packages.gz: {e}"))?;
    } else {
        text = String::from_utf8(snapshot.packages).map_err(|e| e.to_string())?;
    }
    if text.len() as u64 > MAX_METADATA {
        return Err("Vendor APT index exceeds size limit".into());
    }
    match_package(&text, package(id), arch, version, size, sha)
}

fn read_small(path: &Path) -> Result<Vec<u8>, String> {
    let handle = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    handle
        .take(MAX_METADATA + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_METADATA {
        return Err("Vendor APT metadata exceeds size limit".into());
    }
    Ok(bytes)
}

fn cached(repo: &Repository, arch: &str) -> Result<IndexSnapshot, String> {
    let lists = Path::new("/var/lib/apt/lists");
    let signed = read_small(&lists.join(format!("{}_InRelease", repo.list_prefix)))?;
    let name = format!("{}_main_binary-{arch}_Packages", repo.list_prefix);
    for ext in ["", ".gz", ".lz4", ".xz", ".zst"] {
        let path = lists.join(format!("{name}{ext}"));
        if !path.is_file() {
            continue;
        }
        // APT stores a recompressed representation. Match decompressed bytes against
        // the signed Packages entry in that case, not the local compression's hash.
        if matches!(ext, "" | ".gz") {
            return Ok(IndexSnapshot {
                signed,
                packages: read_small(&path)?,
                gzipped: ext == ".gz",
            });
        }
        let job = run(Command::new("/usr/lib/apt/apt-helper")
            .arg("cat-file")
            .arg(&path))?;
        if !job.status.success() || job.stdout.len() as u64 > MAX_METADATA {
            return Err("Cannot unpack cached APT Packages".into());
        }
        return Ok(IndexSnapshot {
            signed,
            packages: job.stdout,
            gzipped: false,
        });
    }
    Err(format!("Missing host APT Packages for {arch}"))
}

fn fetch_metadata(url: &str, path: &Path) -> Result<Vec<u8>, String> {
    // These files are adjacent to the selected DEB on the same immutable mirror snapshot.
    let out = run(Command::new("/usr/bin/curl")
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--connect-timeout",
            "5",
            "--max-time",
            "18",
            "--max-filesize",
            &MAX_METADATA.to_string(),
            "--write-out",
            "%{response_code}",
            "--output",
        ])
        .arg(path)
        .arg(url))?;
    let status = success("curl (mirrored APT metadata)", out)?;
    if status != "200" {
        return Err(format!("Mirrored APT metadata returned HTTP {status}"));
    }
    read_small(path)
}

fn pinned_release(id: DesktopAppId, arch: &str, version: &str, size: u64, sha: &str) -> bool {
    // Release-time pins from the verified Anthropic InRelease and Packages for
    // 6.28899.6 provide a fallback if its signed index is unavailable or expired.
    if id != DesktopAppId::ClaudeDesktop || version != "6.28899.6" {
        return false;
    }
    let (bytes, digest) = match arch {
        "amd64" => (
            191_718_584,
            "7e381601d86570149643d52e9b89c26575ab12fa788aa41ffdd4cca5b0638cf8",
        ),
        "arm64" => (
            184_303_444,
            "239c20d218456cacc656d48382fd59116325ac679aa4e476377af1456ac85715",
        ),
        _ => return false,
    };
    size == bytes && sha.eq_ignore_ascii_case(digest)
}

pub(super) fn verify(
    id: DesktopAppId,
    arch: &str,
    version: &str,
    artifact: &Artifact,
    sha: &str,
) -> Result<(), String> {
    let repo = repository(id);
    let size = artifact.size;
    let host_result =
        cached(&repo, arch).and_then(|snapshot| use_index(snapshot, id, arch, version, size, sha));
    let host_error = match host_result {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    let vendor_result = (|| {
        let base = download::snapshot_directory(&artifact.url)?;
        let origin = match id {
            DesktopAppId::ClaudeDesktop => catalog::CLAUDE,
            DesktopAppId::ChatgptDesktop => catalog::CODEX,
        };
        if !base.as_str().starts_with(&format!("{origin}/files/"))
            || !matches!(arch, "amd64" | "arm64")
        {
            return Err("Unexpected mirror path for signed APT verification".into());
        }
        let stage = tempfile::tempdir().map_err(|e| e.to_string())?;
        let release = fetch_metadata(&format!("{base}InRelease"), &stage.path().join("InRelease"))?;
        let index = fetch_metadata(
            &format!("{base}Packages-{arch}.gz"),
            &stage.path().join("Packages.gz"),
        )?;
        use_index(
            IndexSnapshot {
                signed: release,
                packages: index,
                gzipped: true,
            },
            id,
            arch,
            version,
            size,
            sha,
        )
    })();
    if pinned_release(id, arch, version, size, sha) {
        return Ok(());
    }
    vendor_result.map_err(|e| format!("Cannot authenticate mirror DEB against signed APT metadata. Local cache: {host_error}. Mirror metadata: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_signed_fixture_and_rejects_any_substituted_key_or_bytes() {
        let signed = include_bytes!("fixtures/InRelease");
        let key = include_bytes!("fixtures/test-key.gpg");
        let fp = "D1C70FFECA41C86DB3462F497E2E42EF7696227E";
        let release = verify_release(signed, key, fp).unwrap();
        let index = include_bytes!("fixtures/Packages.gz");
        let index_path = "main/binary-amd64/Packages.gz";
        check_index(&release, index_path, index).unwrap();
        let mut packages = String::new();
        GzDecoder::new(index.as_slice())
            .read_to_string(&mut packages)
            .unwrap();
        check_index(&release, "main/binary-amd64/Packages", packages.as_bytes()).unwrap();
        match_package(
            &packages,
            "claude-desktop",
            "amd64",
            "1.0-fixture1",
            44,
            &"a".repeat(64),
        )
        .unwrap();

        assert!(verify_release(
            signed,
            key,
            repository(DesktopAppId::ClaudeDesktop).fingerprint
        )
        .is_err());
        assert!(verify_release(signed, repository(DesktopAppId::ChatgptDesktop).key, fp).is_err());
        let tampered =
            String::from_utf8_lossy(signed).replace("Origin: Fixture", "Origin: Replaced");
        assert!(verify_release(tampered.as_bytes(), key, fp).is_err());
        assert!(check_index(&release, index_path, &index[1..]).is_err());
        let mut replaced = *index;
        replaced[4] ^= 1;
        assert!(check_index(&release, index_path, &replaced).is_err());
        assert!(check_index(&release, "main/binary-arm64/Packages.gz", index).is_err());
    }

    #[test]
    fn pin_is_scoped_to_exact_authorized_file_version_arch_and_product() {
        let sha = "7e381601d86570149643d52e9b89c26575ab12fa788aa41ffdd4cca5b0638cf8";
        assert!(pinned_release(
            DesktopAppId::ClaudeDesktop,
            "amd64",
            "6.28899.6",
            191_718_584,
            sha
        ));
        for (id, arch, v, n) in [
            (
                DesktopAppId::ChatgptDesktop,
                "amd64",
                "6.28899.6",
                191_718_584,
            ),
            (
                DesktopAppId::ClaudeDesktop,
                "arm64",
                "6.28899.6",
                191_718_584,
            ),
            (
                DesktopAppId::ClaudeDesktop,
                "amd64",
                "6.28899.7",
                191_718_584,
            ),
            (DesktopAppId::ClaudeDesktop, "amd64", "6.28899.6", 1),
        ] {
            assert!(!pinned_release(id, arch, v, n, sha));
        }
    }
}
