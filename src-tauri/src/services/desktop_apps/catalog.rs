//! Convert upstream manifests and Sparkle enclosures into a frozen install target.
use super::{download, Artifact, DesktopAppId, Host, Release};
use base64::{engine::general_purpose::STANDARD, Engine};
use roxmltree::Node;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Mutex as AsyncMutex;
use url::Url;

pub(super) const CLAUDE: &str = "https://claudeapp.agentsmirror.com";
pub(super) const CODEX: &str = "https://codexapp.agentsmirror.com";
const SPARKLE: &str = "http://www.andymatuschak.org/xml-namespaces/sparkle";
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const INVALID: &str = "The mirror has no valid release for this package and architecture.";
pub(super) const LINUX_PREVIEW: &str =
    "The regional mirror does not currently offer a Linux DEB for ChatGPT Desktop.";

type Cached = Arc<AsyncMutex<Option<(Instant, Result<Release, String>)>>>;
static CACHE: LazyLock<Mutex<HashMap<(DesktopAppId, Host), Cached>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) async fn check(id: DesktopAppId, host: Host, force: bool) -> Result<Release, String> {
    let entry = CACHE
        .lock()
        .map_err(|_| "Mirror cache unavailable")?
        .entry((id, host))
        .or_default()
        .clone();
    let mut entry = entry.lock().await;
    if let Some((when, result)) = entry.as_ref() {
        // Concurrent clicks and page mounts share one upstream request. Automatic
        // reads respect the mirror's 30-minute interval; explicit checks can refresh it.
        let ttl = if force { 10 } else { 1800 };
        if when.elapsed() < Duration::from_secs(ttl) {
            return result.clone();
        }
    }
    let result = fetch(id, host).await;
    *entry = Some((Instant::now(), result.clone()));
    result
}

async fn fetch(id: DesktopAppId, host: Host) -> Result<Release, String> {
    match (id, host.platform) {
        (DesktopAppId::ClaudeDesktop, _) => {
            let text = download::metadata(&format!("{CLAUDE}/latest/manifest")).await?;
            claude_release(&serde_json::from_str(&text).map_err(|_| INVALID)?, host)
        }
        (DesktopAppId::ChatgptDesktop, "windows") => {
            let text = download::metadata(&format!("{CODEX}/latest/manifest")).await?;
            codex_windows_release(
                &serde_json::from_str(&text).map_err(|_| INVALID)?,
                host.arch,
            )
        }
        (DesktopAppId::ChatgptDesktop, "macos") => {
            let path = match host.arch {
                "x64" => "appcast-x64.xml",
                "arm64" => "appcast.xml",
                _ => return Err(INVALID.into()),
            };
            let feed_url = format!("{CODEX}/latest/{path}");
            let sums_url = format!("{CODEX}/latest/checksums");
            let (feed, sums) =
                tokio::try_join!(download::metadata(&feed_url), download::metadata(&sums_url))?;
            sparkle_release(&feed, &sums, host.arch)
        }
        (DesktopAppId::ChatgptDesktop, "linux") => Err(LINUX_PREVIEW.into()),
        _ => Err(INVALID.into()),
    }
}

fn digest(value: &str) -> Result<String, String> {
    if value.len() != 64 || !value.bytes().all(|x| x.is_ascii_hexdigit()) {
        return Err(INVALID.into());
    }
    Ok(value.to_ascii_lowercase())
}

fn size(value: Option<u64>) -> Result<u64, String> {
    value
        .filter(|n| (1..=MAX_FILE_BYTES).contains(n))
        .ok_or_else(|| INVALID.into())
}

fn numeric_version(value: Option<&str>) -> Result<String, String> {
    let version = value.ok_or(INVALID)?;
    if version.len() > 64
        || version.split('.').any(|p| {
            p.is_empty() || !p.bytes().all(|x| x.is_ascii_digit()) || p.parse::<u64>().is_err()
        })
    {
        return Err(INVALID.into());
    }
    Ok(version.to_owned())
}

fn claude_release(data: &Value, host: Host) -> Result<Release, String> {
    if data["schemaVersion"] != 2 || !matches!(host.arch, "arm64" | "x64") {
        return Err(INVALID.into());
    }
    let (key, alias, filename) = match host.platform {
        "macos" => (
            "universal",
            "mac".to_owned(),
            "Claude-mac-universal.dmg".to_owned(),
        ),
        "windows" => (
            host.arch,
            format!("win-{}", host.arch),
            format!("Claude-win-{}.msix", host.arch),
        ),
        "linux" => (
            host.arch,
            format!("linux-{}", host.arch),
            format!("Claude-linux-{}.deb", host.arch),
        ),
        _ => return Err(INVALID.into()),
    };
    let source = &data["sources"][host.platform][key];
    if source["assetName"].as_str() != Some(filename.as_str()) {
        return Err(INVALID.into());
    }
    Ok(Release {
        version: numeric_version(source["version"].as_str())?,
        build: None,
        // Anthropic lists Ventura as the minimum for Claude Desktop. The mirror's
        // manifest has no system version field; the signed bundle is checked again at install.
        minimum_os: (host.platform == "macos").then(|| "13.0".to_owned()),
        artifact: Artifact {
            url: format!("{CLAUDE}/latest/{alias}"),
            filename,
            size: size(source["contentLength"].as_u64())?,
            sha256: Some(digest(source["sha256"].as_str().ok_or(INVALID)?)?),
            signature: None,
        },
        deltas: Vec::new(),
    })
}

fn codex_windows_release(data: &Value, arch: &str) -> Result<Release, String> {
    let packages = &data["sources"]["windows"];
    let source = &packages["architectures"][arch];
    let store = &source["catalog"];
    let version = numeric_version(source["version"].as_str())?;
    if !matches!(arch, "arm64" | "x64")
        || packages["productId"] != "9PLM9XGG6VKS"
        || source["downloadable"] != true
        || source["architecture"] != arch
        || version.split('.').count() != 4
        || source["packageMoniker"] != format!("OpenAI.Codex_{version}_{arch}__2p2nqsd0c76g0")
        || store["packageFamilyName"] != "OpenAI.Codex_2p2nqsd0c76g0"
        || store["hashAlgorithm"] != "SHA256"
        || store["contentLength"] != source["contentLength"]
    {
        return Err(INVALID.into());
    }
    let hash = STANDARD
        .decode(store["hash"].as_str().ok_or(INVALID)?)
        .map_err(|_| INVALID)?;
    let hash: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    Ok(Release {
        version: version.clone(),
        build: Some(version),
        minimum_os: None,
        artifact: Artifact {
            url: format!("{CODEX}/latest/win-{arch}"),
            filename: format!("Codex-Windows-{arch}.msix"),
            size: size(source["contentLength"].as_u64())?,
            sha256: Some(digest(&hash)?),
            signature: None,
        },
        deltas: Vec::new(),
    })
}

fn sparkle_field<'a>(item: Node<'a, '_>, name: &str) -> Option<&'a str> {
    item.children()
        .find(|n| {
            n.is_element()
                && n.tag_name().name() == name
                && n.tag_name().namespace() == Some(SPARKLE)
        })
        .and_then(|n| n.text())
}

fn sparkle_release(feed: &str, sums: &str, arch: &str) -> Result<Release, String> {
    let dir = match arch {
        "arm64" => "arm64",
        "x64" => "intel",
        _ => return Err(INVALID.into()),
    };
    let document = roxmltree::Document::parse(feed).map_err(|_| INVALID)?;
    let (build, item) = document
        .descendants()
        .filter(|n| n.has_tag_name("item"))
        .filter_map(|item| Some((sparkle_field(item, "version")?.parse::<u64>().ok()?, item)))
        .max_by_key(|(build, _)| *build)
        .ok_or(INVALID)?;
    let hardware = sparkle_field(item, "hardwareRequirements").unwrap_or("");
    if !hardware.is_empty() && hardware != arch && !(arch == "x64" && hardware == "x86_64") {
        return Err(INVALID.into());
    }
    let mut hashes = HashMap::new();
    for line in sums.lines() {
        let mut fields = line.split_ascii_whitespace();
        if let (Some(hash), Some(filename), None) = (fields.next(), fields.next(), fields.next()) {
            let filename = filename.trim_start_matches('*');
            if let Some(old) = hashes.insert(filename, hash) {
                if old != hash {
                    return Err(INVALID.into());
                }
            }
        }
    }
    let enclosure = |node: Node<'_, '_>, extension: &str| -> Result<Artifact, String> {
        let address = node.attribute("url").ok_or(INVALID)?;
        let prefix = format!("{CODEX}/latest/mac/{dir}/");
        let filename = address.strip_prefix(&prefix).ok_or(INVALID)?;
        if filename.is_empty()
            || !filename.ends_with(extension)
            || !filename
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return Err(INVALID.into());
        }
        let url = Url::parse(address).map_err(|_| INVALID)?;
        let signature = node.attribute((SPARKLE, "edSignature")).ok_or(INVALID)?;
        if STANDARD.decode(signature).map_err(|_| INVALID)?.len() != 64 {
            return Err(INVALID.into());
        }
        Ok(Artifact {
            url: url.into(),
            filename: filename.to_owned(),
            size: size(node.attribute("length").and_then(|v| v.parse().ok()))?,
            sha256: Some(digest(hashes.get(filename).ok_or(INVALID)?)?),
            signature: Some(signature.to_owned()),
        })
    };
    let full = item
        .children()
        .find(|n| n.has_tag_name("enclosure"))
        .ok_or(INVALID)?;
    let mut deltas = Vec::new();
    if let Some(group) = item
        .children()
        .find(|n| n.has_tag_name((SPARKLE, "deltas")))
    {
        for node in group.children().filter(|n| n.has_tag_name("enclosure")) {
            // Each delta is optional. A stale checksum list or malformed optional
            // enclosure cannot take the independently verified full package away.
            if let (Some(from), Ok(delta)) = (
                node.attribute((SPARKLE, "deltaFrom"))
                    .and_then(|v| v.parse::<u64>().ok()),
                enclosure(node, ".delta"),
            ) {
                deltas.push((from.to_string(), delta));
            }
        }
    }
    Ok(Release {
        version: numeric_version(sparkle_field(item, "shortVersionString"))?,
        build: Some(build.to_string()),
        minimum_os: sparkle_field(item, "minimumSystemVersion").map(str::to_owned),
        artifact: enclosure(full, ".zip")?,
        deltas,
    })
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
