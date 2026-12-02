//! Mirror downloads use the project's device proxy and never accept a user URL.
use super::Artifact;
use futures::StreamExt;
use reqwest::{header, Client, Response, StatusCode};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use url::Url;

const METADATA_LIMIT: usize = 2 * 1024 * 1024;
const USER_AGENT: &str = concat!(
    "CR-Switch/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/CloudRelay-Code/CR-Switch)"
);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(35);
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

const MIRROR_DENIED: &str = "The mirror denied this request or asked the client to wait.";
const REDIRECT_DENIED: &str = "The mirror returned a redirect instead of the selected file.";

pub(super) fn permits_fallback(message: &str) -> bool {
    message != MIRROR_DENIED && message != REDIRECT_DENIED
}

pub(super) fn release_key_valid(key: &str) -> bool {
    let Some((version, revision)) = key.split_once('-') else {
        return false;
    };
    let mut parts = version.split('.');
    (0..3).all(|_| {
        parts.next().is_some_and(|n| {
            !n.is_empty() && n.len() <= 12 && n.bytes().all(|c| c.is_ascii_digit())
        })
    }) && parts.next().is_none()
        && revision.len() == 16
        && revision
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn snapshot_key(path: &str) -> Option<&str> {
    let (key, name) = path.strip_prefix("/files/")?.split_once('/')?;
    (release_key_valid(key)
        && name.len() <= 186
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._+~-".contains(&c)))
    .then_some(key)
}

fn validate_destination(url: &Url) -> Result<(), String> {
    if url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port_or_known_default() == Some(443)
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(
            url.host_str(),
            Some("claude-download.cloudrelay.cn" | "codex-download.cloudrelay.cn")
        )
        && (url.path() == "/api/releases.json" || snapshot_key(url.path()).is_some())
    {
        Ok(())
    } else {
        Err("Unexpected mirror entry point.".into())
    }
}

#[cfg(target_os = "linux")]
pub(super) fn snapshot_directory(address: &str) -> Result<Url, String> {
    let mut url = Url::parse(address).map_err(|_| "Invalid mirror URL.")?;
    validate_destination(&url)?;
    let key = snapshot_key(url.path()).ok_or("Missing mirror release key.")?;
    url.set_path(&format!("/files/{key}/"));
    Ok(url)
}

async fn response(client: &Client, url: &Url, offset: u64) -> Result<Response, String> {
    let host = url.host_str().unwrap_or("mirror");
    let mut request = client
        .get(url.clone())
        .header(header::USER_AGENT, USER_AGENT)
        .header(header::ACCEPT_ENCODING, "identity")
        // Bound the initial request and each stalled chunk independently.
        .timeout(Duration::from_secs(3600));
    if offset > 0 {
        request = request.header(header::RANGE, format!("bytes={offset}-"));
    }
    let reply = tokio::time::timeout(REQUEST_TIMEOUT, request.send())
        .await
        .map_err(|_| format!("Mirror connection timed out ({host})."))?
        .map_err(|_| format!("Could not connect to the mirror ({host})."))?;
    if matches!(reply.status().as_u16(), 401 | 403 | 429) {
        return Err(MIRROR_DENIED.into());
    }
    if reply.status().is_redirection() {
        return Err(REDIRECT_DENIED.into());
    }
    Ok(reply)
}

pub(super) async fn metadata(address: &str) -> Result<String, String> {
    let entry = Url::parse(address).map_err(|_| "Invalid mirror entry point.")?;
    validate_destination(&entry)?;
    let client = crate::proxy::http_client::no_redirect()?;
    let reply = response(&client, &entry, 0).await?;
    if reply.status() != StatusCode::OK {
        return Err(format!(
            "Mirror metadata returned HTTP {}.",
            reply.status().as_u16()
        ));
    }
    if reply
        .content_length()
        .is_some_and(|v| v > METADATA_LIMIT as u64)
    {
        return Err("Mirror metadata exceeds the size limit.".into());
    }
    let mut bytes = Vec::new();
    let mut stream = reply.bytes_stream();
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(12), stream.next())
        .await
        .map_err(|_| "Mirror metadata stalled.")?
    {
        let chunk = chunk.map_err(|_| "Could not finish reading mirror metadata.")?;
        if bytes.len() + chunk.len() > METADATA_LIMIT {
            return Err("Mirror metadata exceeds the size limit.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| "Mirror metadata has invalid encoding.".into())
}

fn validate_range(value: Option<&str>, offset: u64, total: u64) -> Result<u64, String> {
    let (range, declared) = value
        .and_then(|v| v.strip_prefix("bytes "))
        .and_then(|v| v.split_once('/'))
        .ok_or("Invalid download range.")?;
    let (start, end) = range.split_once('-').ok_or("Invalid download range.")?;
    let end = end.parse::<u64>().map_err(|_| "Invalid download range.")?;
    if declared.parse::<u64>().ok() != Some(total)
        || start.parse::<u64>().ok() != Some(offset)
        || end < offset
        || end >= total
    {
        return Err("The mirror returned a different package range.".into());
    }
    Ok(end - offset + 1)
}

async fn receive(
    client: &Client,
    url: &Url,
    artifact: &Artifact,
    file: &Path,
    progress: &impl Fn(u64),
) -> Result<(), String> {
    let count = tokio::fs::metadata(file)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    if count == artifact.size {
        return Ok(());
    }
    let reply = response(client, url, count).await?;
    write_response(reply, count, artifact.size, file, progress).await
}

async fn write_response(
    reply: Response,
    mut count: u64,
    total: u64,
    file: &Path,
    progress: &impl Fn(u64),
) -> Result<(), String> {
    let expected = match reply.status() {
        StatusCode::OK => {
            count = 0;
            total
        }
        StatusCode::PARTIAL_CONTENT => validate_range(
            reply
                .headers()
                .get(header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
            count,
            total,
        )?,
        status => {
            return Err(format!(
                "Mirror download returned HTTP {}.",
                status.as_u16()
            ))
        }
    };
    if reply.content_length().is_some_and(|size| size != expected) {
        return Err("The mirror file size has changed. Check for updates again.".into());
    }
    let mut output = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(count == 0)
        .append(count > 0)
        .open(file)
        .await
        .map_err(|e| format!("Cannot save installer: {e}"))?;
    let limit = count + expected;
    let mut stream = reply.bytes_stream();
    let mut last = Instant::now();
    while let Some(chunk) = tokio::time::timeout(IDLE_TIMEOUT, stream.next())
        .await
        .map_err(|_| "Mirror transfer stalled.")?
    {
        let chunk = chunk.map_err(|_| "Mirror transfer was interrupted.")?;
        if chunk.len() as u64 > limit - count {
            return Err("The mirror sent more bytes than announced.".into());
        }
        output
            .write_all(&chunk)
            .await
            .map_err(|e| format!("Cannot write installer: {e}"))?;
        count += chunk.len() as u64;
        if last.elapsed() >= Duration::from_millis(200) {
            progress(count);
            last = Instant::now();
        }
    }
    output
        .flush()
        .await
        .map_err(|e| format!("Cannot flush installer: {e}"))?;
    progress(count);
    if count != total {
        return Err("The mirror file transfer is incomplete.".into());
    }
    Ok(())
}

async fn matches_hash(path: &Path, expected: &str) -> Result<bool, String> {
    use tokio::io::AsyncReadExt;
    let mut input = tokio::fs::File::open(path)
        .await
        .map_err(|e| e.to_string())?;
    let mut sha = Sha256::new();
    let mut buf = vec![0; 128 * 1024];
    loop {
        let n = input.read(&mut buf).await.map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
    }
    Ok(format!("{:x}", sha.finalize()).eq_ignore_ascii_case(expected))
}

pub(super) async fn package(
    artifact: &Artifact,
    file: &Path,
    progress: impl Fn(u64),
) -> Result<(), String> {
    let entry = Url::parse(&artifact.url).map_err(|_| "Invalid mirror URL.")?;
    validate_destination(&entry)?;
    if snapshot_key(entry.path()).is_none() {
        return Err("Mirror packages require a fixed release URL.".into());
    }
    let client = crate::proxy::http_client::no_redirect()?;
    let hash = artifact
        .sha256
        .as_deref()
        .ok_or("Mirror did not publish this installer's SHA-256.")?;
    let mut last_error = String::new();
    for _ in 0..2 {
        match receive(&client, &entry, artifact, file, &progress).await {
            Ok(()) if matches_hash(file, hash).await? => return Ok(()),
            Ok(()) => {
                tokio::fs::remove_file(file)
                    .await
                    .map_err(|e| e.to_string())?;
                last_error =
                    "The package checksum differs from the selected mirror release.".into();
            }
            Err(error) if !permits_fallback(&error) => return Err(error),
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_owned_catalogs_and_fixed_release_files() {
        let path = "/files/26.1123.91003-0123456789abcdef/ChatGPT-mac-arm64.zip";
        for allowed in [
            format!("https://codex-download.cloudrelay.cn{path}"),
            "https://claude-download.cloudrelay.cn/api/releases.json".into(),
        ] {
            assert!(validate_destination(&Url::parse(&allowed).unwrap()).is_ok());
        }
        for url in [
            format!("https://codexapp.agentsmirror.com{path}"),
            format!("https://fgws3-ocloud.ihep.ac.cn{path}"),
            format!("https://codex-download.cloudrelay.cn.invalid{path}"),
            format!("http://codex-download.cloudrelay.cn{path}"),
            format!("https://user@codex-download.cloudrelay.cn{path}"),
            format!("https://codex-download.cloudrelay.cn:9090{path}"),
            format!("https://codex-download.cloudrelay.cn{path}?file=other"),
            "https://codex-download.cloudrelay.cn/latest/win".into(),
        ] {
            assert!(validate_destination(&Url::parse(&url).unwrap()).is_err());
        }
    }
    #[test]
    fn access_decisions_apply_to_the_full_package_fallback() {
        assert!(!permits_fallback(MIRROR_DENIED));
        assert!(!permits_fallback(REDIRECT_DENIED));
        assert!(permits_fallback("Mirror download returned HTTP 503."));
    }
    #[test]
    fn refuses_resuming_other_ranges_or_totals() {
        assert_eq!(validate_range(Some("bytes 5-19/20"), 5, 20).unwrap(), 15);
        for range in [
            "bytes 0-19/20",
            "bytes 5-20/21",
            "bytes 5-20/20",
            "bytes 5-4/20",
            "bytes 5-19/*",
        ] {
            assert!(validate_range(Some(range), 5, 20).is_err());
        }
    }

    #[tokio::test]
    async fn resumes_interrupted_bytes_and_verifies_the_complete_digest() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("installer");
        let partial = reqwest::Body::wrap_stream(futures::stream::iter([Ok::<_, std::io::Error>(
            bytes::Bytes::from_static(b"abc"),
        )]));
        let interrupted = http::Response::new(partial).into();
        assert!(write_response(interrupted, 0, 6, &file, &|_| {})
            .await
            .is_err());
        assert_eq!(tokio::fs::read(&file).await.unwrap(), b"abc");
        let remainder = http::Response::builder()
            .status(206)
            .header(header::CONTENT_RANGE, "bytes 3-5/6")
            .body("def")
            .unwrap()
            .into();
        write_response(remainder, 3, 6, &file, &|_| {})
            .await
            .unwrap();
        let digest = format!("{:x}", Sha256::digest(b"abcdef"));
        assert!(matches_hash(&file, &digest).await.unwrap());
        assert!(!matches_hash(&file, &"0".repeat(64)).await.unwrap());
    }

    #[tokio::test]
    async fn an_ignored_range_restarts_the_transfer_and_wrong_ranges_preserve_the_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("installer");
        tokio::fs::write(&file, b"old").await.unwrap();
        let wrong = http::Response::builder()
            .status(206)
            .header(header::CONTENT_RANGE, "bytes 2-4/6")
            .body("def")
            .unwrap()
            .into();
        assert!(write_response(wrong, 3, 6, &file, &|_| {}).await.is_err());
        assert_eq!(tokio::fs::read(&file).await.unwrap(), b"old");
        let full = http::Response::new("abcdef").into();
        write_response(full, 3, 6, &file, &|_| {}).await.unwrap();
        assert_eq!(tokio::fs::read(&file).await.unwrap(), b"abcdef");
    }
}
