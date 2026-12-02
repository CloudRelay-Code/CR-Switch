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

#[derive(Clone, Copy)]
struct Mirrors {
    router: &'static str,
    global: &'static str,
}

// The upstream mirror router sends short-lived signed downloads to the IHEP
// endpoint. Never log a full Location or include it in errors sent to the UI.
const IHEP: &str = "fgws3-ocloud.ihep.ac.cn";
const MIRROR_DENIED: &str = "The mirror denied this request or asked the client to wait.";
const REDIRECT_DENIED: &str = "The mirror redirected to an unrecognized download destination.";

pub(super) fn permits_fallback(message: &str) -> bool {
    message != MIRROR_DENIED && message != REDIRECT_DENIED
}

fn mirrors(url: &Url) -> Result<Mirrors, String> {
    match url.host_str() {
        Some("claudeapp.agentsmirror.com") => Ok(Mirrors {
            router: "claudeapp.agentsmirror.com",
            global: "claudeapp-r2.agentsmirror.com",
        }),
        Some("codexapp.agentsmirror.com") => Ok(Mirrors {
            router: "codexapp.agentsmirror.com",
            global: "codexapp-r2.agentsmirror.com",
        }),
        _ => Err("Unexpected mirror entry point.".into()),
    }
}

fn validate_destination(url: &Url, mirrors: Mirrors) -> Result<(), String> {
    if url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port_or_known_default() == Some(443)
        && url.fragment().is_none()
        && matches!(url.host_str(), Some(host) if host == mirrors.router || host == mirrors.global || host == IHEP)
    {
        Ok(())
    } else {
        Err(REDIRECT_DENIED.into())
    }
}

async fn response(
    client: &Client,
    mut url: Url,
    mirrors: Mirrors,
    offset: u64,
) -> Result<Response, String> {
    for _ in 0..5 {
        validate_destination(&url, mirrors)?;
        let host = url.host_str().unwrap_or("mirror").to_owned();
        let mut request = client
            .get(url.clone())
            .header(header::USER_AGENT, USER_AGENT)
            .header(header::ACCEPT_ENCODING, "identity")
            // The device client defaults to ten minutes. Allow large packages
            // longer but bound each handshake and each stalled chunk separately.
            .timeout(Duration::from_secs(3600));
        if offset > 0 {
            request = request.header(header::RANGE, format!("bytes={offset}-"));
        }
        let reply = tokio::time::timeout(REQUEST_TIMEOUT, request.send())
            .await
            .map_err(|_| format!("Mirror connection timed out ({host})."))?
            .map_err(|_| format!("Could not connect to the mirror ({host})."))?;
        // A denial at the routing service or a rate limit applies to all its nodes.
        // An expired IHEP signed URL can still be retried on the same release.
        if reply.status() == StatusCode::TOO_MANY_REQUESTS
            || (host != IHEP && matches!(reply.status().as_u16(), 401 | 403))
        {
            return Err(MIRROR_DENIED.into());
        }
        if matches!(reply.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            url = reply
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|location| url.join(location).ok())
                .ok_or("Invalid mirror redirect.")?;
            continue;
        }
        return Ok(reply);
    }
    Err("Too many mirror redirects.".into())
}

fn alternate(mut entry: Url, mirrors: Mirrors) -> Result<Url, String> {
    entry
        .set_host(Some(mirrors.global))
        .map_err(|_| "Invalid global mirror host.")?;
    Ok(entry)
}

async fn read_metadata(client: &Client, url: Url, mirrors: Mirrors) -> Result<String, String> {
    let reply = response(client, url, mirrors, 0).await?;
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

pub(super) async fn metadata(address: &str) -> Result<String, String> {
    let entry = Url::parse(address).map_err(|_| "Invalid mirror entry point.")?;
    let mirrors = mirrors(&entry)?;
    let client = crate::proxy::http_client::no_redirect()?;
    match read_metadata(&client, entry.clone(), mirrors).await {
        Ok(content) => Ok(content),
        Err(first) if !permits_fallback(&first) => Err(first),
        Err(first) => {
            let global = alternate(entry, mirrors)?;
            read_metadata(&client, global, mirrors)
                .await
                .map_err(|second| format!("{first} {second}"))
        }
    }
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
    url: Url,
    mirrors: Mirrors,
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
    let reply = response(client, url, mirrors, count).await?;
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
    let mirrors = mirrors(&entry)?;
    let client = crate::proxy::http_client::no_redirect()?;
    let hash = artifact
        .sha256
        .as_deref()
        .ok_or("Mirror did not publish this installer's SHA-256.")?;
    let mut last_error = String::new();
    for url in [entry.clone(), alternate(entry, mirrors)?] {
        match receive(&client, url, mirrors, artifact, file, &progress).await {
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
    fn rejects_cross_mirror_or_untrusted_redirects() {
        let entry = Url::parse("https://codexapp.agentsmirror.com/latest/win").unwrap();
        let m = mirrors(&entry).unwrap();
        for url in [
            "https://claudeapp-r2.agentsmirror.com/one",
            "https://fgws3-ocloud.ihep.ac.cn.fake.example/x",
            "http://codexapp.agentsmirror.com/x",
            "https://someone@codexapp.agentsmirror.com/x",
            "https://codexapp.agentsmirror.com:9090/x",
        ] {
            assert!(validate_destination(&Url::parse(url).unwrap(), m).is_err());
        }
        assert!(validate_destination(
            &Url::parse("https://fgws3-ocloud.ihep.ac.cn/test?fixture=1").unwrap(),
            m
        )
        .is_ok());
        assert_eq!(
            alternate(entry, m).unwrap().as_str(),
            "https://codexapp-r2.agentsmirror.com/latest/win"
        );
    }
    #[test]
    fn access_decisions_apply_to_the_global_fallback() {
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
