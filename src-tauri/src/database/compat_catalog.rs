//! Anonymous, signed catalog of database formats supported by compiled adapters.
use super::compatibility::SchemaAdapter;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};

const CATALOG_URL: &str = "https://cr-switch-download.cloudrelay.cn/database/compatibility-v1.json";
const MAX_ENVELOPE_BYTES: usize = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Default, Clone)]
pub(crate) struct CatalogRules {
    antigravity: BTreeMap<i32, BTreeSet<String>>,
}

impl CatalogRules {
    pub(crate) fn adapter_for(&self, user_version: i32, schema_id: &str) -> Option<SchemaAdapter> {
        self.antigravity
            .get(&user_version)?
            .contains(schema_id)
            .then_some(SchemaAdapter::AntigravityProxyV1)
    }
}

#[cfg(test)]
pub(crate) fn for_test(user_version: i32, schema_id: &str) -> CatalogRules {
    let mut rules = CatalogRules::default();
    rules
        .antigravity
        .entry(user_version)
        .or_default()
        .insert(schema_id.to_owned());
    rules
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rule {
    user_version: i32,
    schema_id: String,
    adapter: String,
    min_client: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    domain: String,
    format: u32,
    revision: u64,
    rules: Vec<Rule>,
}

struct Verified {
    revision: u64,
    payload: Vec<u8>,
    rules: CatalogRules,
}

fn verify(bytes: &[u8], key: &str) -> Result<Verified, &'static str> {
    if bytes.len() > MAX_ENVELOPE_BYTES {
        return Err("size");
    }
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(|_| "envelope")?;
    let decode_text = |text: &str| {
        String::from_utf8(STANDARD.decode(text.trim()).map_err(|_| "encoding")?)
            .map_err(|_| "encoding")
    };
    let key = PublicKey::decode(&decode_text(key)?).map_err(|_| "key")?;
    let signature =
        Signature::decode(&decode_text(&envelope.signature)?).map_err(|_| "signature")?;
    let payload = STANDARD.decode(&envelope.payload).map_err(|_| "encoding")?;
    key.verify(&payload, &signature, false)
        .map_err(|_| "signature")?;
    let catalog: Catalog = serde_json::from_slice(&payload).map_err(|_| "payload")?;
    if catalog.domain != "cr-switch.database-compatibility"
        || catalog.format != 1
        || catalog.revision == 0
    {
        return Err("domain");
    }
    let installed = Version::parse(env!("CARGO_PKG_VERSION")).map_err(|_| "client-version")?;
    let mut seen = BTreeSet::new();
    let mut rules = CatalogRules::default();
    for rule in &catalog.rules {
        let min_client = Version::parse(&rule.min_client).map_err(|_| "rule")?;
        if rule.user_version <= 29
            || rule.schema_id.len() != 64
            || rule.adapter.is_empty()
            || !rule
                .schema_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !seen.insert((rule.user_version, &rule.schema_id))
        {
            return Err("rule");
        }
        if rule.adapter == "AntigravityProxyV1" && !installed.cmp_precedence(&min_client).is_lt() {
            rules
                .antigravity
                .entry(rule.user_version)
                .or_default()
                .insert(rule.schema_id.clone());
        }
    }
    Ok(Verified {
        revision: catalog.revision,
        payload,
        rules,
    })
}

fn compiled_key() -> &'static str {
    static KEY: OnceLock<String> = OnceLock::new();
    KEY.get_or_init(|| {
        serde_json::from_str::<serde_json::Value>(include_str!("../../tauri.conf.json"))
            .ok()
            .and_then(|config| {
                config["plugins"]["updater"]["pubkey"]
                    .as_str()
                    .map(str::to_owned)
            })
            .unwrap_or_default()
    })
}

fn cache_path() -> PathBuf {
    crate::config::default_device_dir()
        .join("database-compatibility")
        .join("catalog-v1.json")
}

fn read_cache(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_ENVELOPE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn load_cached(path: &Path, key: &str) -> CatalogRules {
    read_cache(path)
        .ok()
        .and_then(|bytes| verify(&bytes, key).ok())
        .map(|verified| verified.rules)
        .unwrap_or_default()
}

pub(crate) fn cached_rules() -> CatalogRules {
    load_cached(&cache_path(), compiled_key())
}

// File locking is available in the project toolchain (rust-toolchain.toml).
#[allow(clippy::incompatible_msrv)]
fn install(path: &Path, key: &str, bytes: &[u8]) -> Result<u64, &'static str> {
    let candidate = verify(bytes, key)?;
    let parent = path.parent().ok_or("disk")?;
    fs::create_dir_all(parent).map_err(|_| "disk")?;
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(parent.join("catalog-v1.lock"))
        .map_err(|_| "disk")?;
    lock.try_lock().map_err(|_| "cache-lock")?;
    match read_cache(path) {
        Ok(existing) => {
            if let Ok(previous) = verify(&existing, key) {
                if candidate.revision < previous.revision {
                    return Err("older-revision");
                }
                if candidate.revision == previous.revision {
                    return if candidate.payload == previous.payload {
                        Ok(previous.revision)
                    } else {
                        Err("revision-conflict")
                    };
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err("disk"),
    }
    crate::config::atomic_write_private(path, bytes).map_err(|_| "disk")?;
    Ok(candidate.revision)
}

async fn refresh_from(url: &str, path: &Path, key: &str) -> Result<u64, &'static str> {
    let client = crate::proxy::http_client::no_redirect_for_url(url).map_err(|_| "client")?;
    let mut response = client
        .get(url)
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(|_| "transport")?;
    if response.status() != reqwest::StatusCode::OK || response.url().as_str() != url {
        return Err("http");
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_ENVELOPE_BYTES as u64)
    {
        return Err("size");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "transport")? {
        if chunk.len() > MAX_ENVELOPE_BYTES - bytes.len() {
            return Err("size");
        }
        bytes.extend_from_slice(&chunk);
    }
    install(path, key, &bytes)
}

/// The caller budgets at most one refresh after closing all SQLite handles.
pub(crate) async fn refresh_catalog() -> bool {
    let started = Instant::now();
    match refresh_from(CATALOG_URL, &cache_path(), compiled_key()).await {
        Ok(revision) => {
            log::info!(
                "Database compatibility catalog verified revision={revision} elapsed_ms={}",
                started.elapsed().as_millis()
            );
            true
        }
        Err(category) => {
            log::warn!(
                "Database compatibility catalog refresh result={category} elapsed_ms={}",
                started.elapsed().as_millis()
            );
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use std::fs;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    const KEY: &str = include_str!("../../tests/fixtures/schema_catalog/test-key.b64");
    const ONE: &[u8] = include_bytes!("../../tests/fixtures/schema_catalog/revision-1.json");
    const TWO: &[u8] = include_bytes!("../../tests/fixtures/schema_catalog/revision-2.json");
    const CONFLICT: &[u8] =
        include_bytes!("../../tests/fixtures/schema_catalog/revision-2-conflict.json");

    #[test]
    fn signed_catalog_accepts_matching_adapter_offline() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("catalog-v1.json");
        assert_eq!(install(&path, KEY, TWO), Ok(2));
        let rules = load_cached(&path, KEY);
        assert!(matches!(
            rules.adapter_for(31, &"a".repeat(64)),
            Some(SchemaAdapter::AntigravityProxyV1)
        ));
        assert!(rules.adapter_for(30, &"a".repeat(64)).is_none());
        assert!(rules.adapter_for(32, &"b".repeat(64)).is_none());
        assert!(rules.adapter_for(33, &"c".repeat(64)).is_none());
        fs::write(&path, b"invalid cache").unwrap();
        assert!(load_cached(&path, KEY)
            .adapter_for(31, &"a".repeat(64))
            .is_none());
    }

    #[test]
    fn signed_catalog_reopens_approved_schema_offline_with_compiled_guard() -> anyhow::Result<()> {
        use crate::database::compatibility::{
            classify_snapshot_with_rules, schema_id, SchemaDisposition,
        };
        const ENVELOPE: &[u8] =
            include_bytes!("../../tests/fixtures/schema_catalog/adapter-shapes.json");
        const KEY: &str = include_str!("../../tests/fixtures/schema_catalog/adapter-key.b64");
        let temporary = tempfile::tempdir()?;
        let cache = temporary.path().join("catalog-v1.json");
        assert_eq!(install(&cache, KEY, ENVELOPE), Ok(3));
        for (change, supported) in [
            (
                "CREATE INDEX test_catalog_settings_value ON settings(value DESC)",
                true,
            ),
            (
                "ALTER TABLE settings ADD COLUMN test_catalog_extra TEXT",
                false,
            ),
        ] {
            let path = temporary
                .path()
                .join(if supported { "index.db" } else { "column.db" });
            {
                let conn = rusqlite::Connection::open(&path)?;
                conn.execute_batch(include_str!("fixtures/upstream-4.0.46-v30.sql"))?;
                conn.execute_batch("PRAGMA user_version=31")?;
                conn.execute_batch(change)?;
            }
            let reopened = rusqlite::Connection::open_with_flags(
                &path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            assert_eq!(
                classify_snapshot_with_rules(&reopened, &CatalogRules::default())?,
                if supported {
                    SchemaDisposition::Compatible(SchemaAdapter::AntigravityProxyV1)
                } else {
                    SchemaDisposition::Unsupported
                }
            );
            let offline = load_cached(&cache, KEY);
            assert!(offline.adapter_for(31, &schema_id(&reopened)?).is_some());
            assert_eq!(
                matches!(
                    classify_snapshot_with_rules(&reopened, &offline)?,
                    SchemaDisposition::Compatible(_)
                ),
                supported
            );
        }
        Ok(())
    }

    #[test]
    fn catalog_rejects_invalid_signature_and_revision_reuse() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("catalog-v1.json");
        assert_eq!(install(&path, KEY, ONE), Ok(1));
        assert_eq!(install(&path, KEY, TWO), Ok(2));
        assert_eq!(install(&path, KEY, TWO), Ok(2));
        let mut changed: serde_json::Value = serde_json::from_slice(TWO).unwrap();
        let mut payload = STANDARD
            .decode(changed["payload"].as_str().unwrap())
            .unwrap();
        payload.push(b' ');
        changed["payload"] = STANDARD.encode(payload).into();
        for invalid in [ONE, CONFLICT, &serde_json::to_vec(&changed).unwrap()] {
            assert!(install(&path, KEY, invalid).is_err());
            assert_eq!(fs::read(&path).unwrap(), TWO);
        }
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        let wrong_key = config["plugins"]["updater"]["pubkey"].as_str().unwrap();
        assert!(install(&path, wrong_key, TWO).is_err());
    }

    async fn response(
        body: Vec<u8>,
        status: &'static str,
        tls: bool,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let scheme = if tls { "https" } else { "http" };
        let url = format!("{scheme}://{addr}/database/compatibility-v1.json");
        let task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 8192];
            let count = stream.read(&mut request).await.unwrap();
            let line = String::from_utf8_lossy(&request[..count])
                .lines()
                .next()
                .unwrap_or("")
                .to_string();
            // No Content-Length: the streaming bound must hold even when the server omits it.
            let _ = stream
                .write_all(format!("HTTP/1.1 {status}\r\nConnection: close\r\n\r\n").as_bytes())
                .await;
            let _ = stream.write_all(&body).await;
            line
        });
        (url, task)
    }

    #[tokio::test]
    async fn catalog_refresh_keeps_last_good_after_tls_or_size_error() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("catalog-v1.json");
        let (url, server) = response(ONE.to_vec(), "200 OK", false).await;
        assert_eq!(refresh_from(&url, &path, KEY).await, Ok(1));
        assert_eq!(
            server.await.unwrap(),
            "GET /database/compatibility-v1.json HTTP/1.1"
        );
        for (body, status, tls) in [
            (vec![b' '; MAX_ENVELOPE_BYTES + 1], "200 OK", false),
            (TWO.to_vec(), "302 Found", false),
            (TWO.to_vec(), "200 OK", true),
        ] {
            let (url, server) = response(body, status, tls).await;
            assert!(refresh_from(&url, &path, KEY).await.is_err());
            server.await.unwrap();
            assert_eq!(fs::read(&path).unwrap(), ONE);
        }
        assert_eq!(
            CATALOG_URL,
            "https://cr-switch-download.cloudrelay.cn/database/compatibility-v1.json"
        );
    }
}
