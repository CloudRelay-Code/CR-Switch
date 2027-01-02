use crate::{
    database::{lock_conn, Database},
    error::AppError,
    services::cursor,
    sync_utils::MutexExt,
    AppState, AppType,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tauri::Manager;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::watch,
};

const CATALOG_TTL: Duration = Duration::from_secs(300);
const AUTO_DISABLE: &str = "cursor_auto_disable_failed_models_v1";
const MAX_MODELS: usize = 4096;
const MAX_BATCH: usize = 128;
const HELPER_OUTPUT: usize = 8 << 20;

fn error(code: &'static str) -> AppError {
    AppError::Message(code.into())
}

pub(crate) fn helper_binary(resource_dir: Option<&Path>) -> Result<PathBuf, AppError> {
    let name = if cfg!(windows) {
        "crs-cursor.exe"
    } else {
        "crs-cursor"
    };
    // Check against the trusted resources root, including the subdirectory.
    #[cfg(debug_assertions)]
    let dev = Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("target"));
    #[cfg(not(debug_assertions))]
    let dev: Option<PathBuf> = None;
    for dir in resource_dir.into_iter().chain(dev.as_deref()) {
        let Ok(root) = dir.canonicalize() else {
            continue;
        };
        let directory = root.join("cursor-byok");
        let Ok(exe) = directory.join(name).canonicalize() else {
            continue;
        };
        if exe.parent() == Some(directory.as_path()) && exe.is_file() {
            return Ok(exe);
        }
        return Err(error("cursorHelperUnavailable"));
    }
    Err(error("cursorHelperUnavailable"))
}

pub(crate) async fn run_helper(
    app: &tauri::AppHandle,
    command: &str,
    payload: Value,
) -> Result<Value, AppError> {
    if !matches!(command, "probe" | "preview") {
        return Err(error("cursorHelperCommand"));
    }
    let exe = helper_binary(app.path().resource_dir().ok().as_deref())?;
    let input = match (command, payload) {
        ("preview", Value::String(raw)) => raw.into_bytes(),
        (_, value) => serde_json::to_vec(&value).map_err(|_| error("cursorHelperFailed"))?,
    };
    if input.len() > 4 << 20 {
        return Err(error("cursorHelperInputLimit"));
    }
    tokio::time::timeout(Duration::from_secs(900), run_binary(&exe, command, &input))
        .await
        .map_err(|_| error("cursorHelperTimeout"))?
}

async fn run_binary(exe: &Path, command: &str, input: &[u8]) -> Result<Value, AppError> {
    let mut process = Command::new(exe);
    process
        .arg(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    process.creation_flags(0x08000000);
    let mut child = process
        .spawn()
        .map_err(|_| error("cursorHelperUnavailable"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| error("cursorHelperFailed"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| error("cursorHelperFailed"))?;
    let send = async move {
        stdin
            .write_all(input)
            .await
            .map_err(|_| error("cursorHelperFailed"))?;
        drop(stdin);
        Ok::<_, AppError>(())
    };
    let read = async move {
        let mut data = Vec::new();
        stdout
            .take((HELPER_OUTPUT + 1) as u64)
            .read_to_end(&mut data)
            .await
            .map_err(|_| error("cursorHelperFailed"))?;
        if data.len() > HELPER_OUTPUT {
            return Err(error("cursorHelperOutputLimit"));
        }
        Ok::<_, AppError>(data)
    };
    let wait = async { child.wait().await.map_err(|_| error("cursorHelperFailed")) };
    let (_, data, status) = tokio::try_join!(send, read, wait)?;
    decode_helper_result(command, status.success(), &data)
}

fn decode_helper_result(command: &str, success: bool, data: &[u8]) -> Result<Value, AppError> {
    let value: Value = serde_json::from_slice(data).map_err(|_| error("cursorHelperFailed"))?;
    if success {
        return Ok(value);
    }
    if command == "preview" && value.as_object().is_some_and(|obj| obj.len() == 1) {
        if let Some(code) = value["errorCode"]
            .as_str()
            .and_then(|code| code.strip_prefix("profile_"))
        {
            if !code.is_empty()
                && code.len() < 72
                && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
            {
                return Ok(value);
            }
        }
    }
    Err(error("cursorHelperFailed"))
}

#[derive(Default, Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelContext {
    id: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    configured_window: u32,
    #[serde(default)]
    effective_window: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    known_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reported_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_input_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_output_tokens: Option<u32>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct ProbeMetrics {
    #[serde(rename = "firstResponseMS")]
    first_response_ms: u64,
    #[serde(rename = "firstTextTokenMS")]
    first_text_token_ms: u64,
    #[serde(rename = "totalDurationMS")]
    total_duration_ms: u64,
    #[serde(rename = "tokensPerSecond")]
    tokens_per_second: f64,
    #[serde(rename = "visibleTokensPerSecond")]
    visible_tokens_per_second: f64,
    #[serde(rename = "outputTokens")]
    output_tokens: u64,
    #[serde(rename = "visibleOutputTokens")]
    visible_output_tokens: u64,
    #[serde(rename = "reasoningTokens")]
    reasoning_tokens: u64,
    #[serde(rename = "tokensEstimated")]
    tokens_estimated: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProbeResult {
    id: String,
    ok: bool,
    status: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    tested_at: String,
    #[serde(rename = "totalDurationMS")]
    total_duration_ms: u64,
    #[serde(
        rename = "firstResponseMS",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    first_response_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    metrics: Option<ProbeMetrics>,
    #[serde(default)]
    version: String,
}

#[derive(Default, Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Availability {
    #[serde(default)]
    manual_disabled: bool,
    #[serde(default)]
    auto_disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<ProbeResult>,
}

#[derive(Default, Deserialize, Serialize)]
struct Saved {
    // Custom endpoints can advertise their entire group on /models. Keep that
    // discovery separate from explicit edits and scope it to this card version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group_catalog: Option<(String, Vec<String>)>,
    #[serde(default)]
    configured: BTreeMap<String, u32>,
    #[serde(default)]
    availability: BTreeMap<String, Availability>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelRow {
    #[serde(flatten)]
    context: ModelContext,
    #[serde(flatten)]
    availability: Availability,
    saved: bool,
    stale: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelState {
    #[serde(skip_serializing_if = "Option::is_none")]
    catalog_notice: Option<String>,
    version: String,
    auto_disable: bool,
    models: Vec<ModelRow>,
}

struct CardData {
    settings: Value,
    meta: Value,
    saved: Saved,
    auto_disable: bool,
}
fn settings_key(id: &str) -> String {
    format!("cursor_model_tools_v1:{id}")
}
fn setting(conn: &Connection, key: &str) -> Result<Option<String>, AppError> {
    Ok(conn
        .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
            r.get(0)
        })
        .optional()?)
}
fn save_setting(conn: &Connection, key: &str, value: &str) -> Result<(), AppError> {
    conn.execute("INSERT INTO settings (key,value) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key,value])?;
    Ok(())
}
impl CardData {
    fn read(conn: &Connection, id: &str) -> Result<Self, AppError> {
        let (settings,meta):(String,String)=conn.query_row(
            "SELECT settings_config, COALESCE(meta,'{}') FROM providers WHERE id=?1 AND app_type='cursor'",[id],|r|Ok((r.get(0)?,r.get(1)?))
        ).optional()?.ok_or_else(||error("cursorCardNotFound"))?;
        let saved = setting(conn, &settings_key(id))?
            .map(|text| serde_json::from_str(&text))
            .transpose()
            .map_err(|_| error("cursorModelStateInvalid"))?
            .unwrap_or_default();
        Ok(Self {
            settings: serde_json::from_str(&settings).map_err(|_| error("cursorInvalidCard"))?,
            meta: serde_json::from_str(&meta).map_err(|_| error("cursorInvalidCard"))?,
            saved,
            auto_disable: setting(conn, AUTO_DISABLE)?.as_deref() == Some("true"),
        })
    }
    fn version(&self, id: &str, cloud: &str) -> Result<String, AppError> {
        let data = serde_json::to_vec(&(
            id,
            &self.settings,
            &self.meta["cloudrelay"]["keyId"],
            &self.meta["cloudrelay"]["protocol"],
            &self.meta["cloudrelay"]["detached"],
            cloud,
            &self.saved.configured,
        ))
        .map_err(|_| error("cursorModelStateInvalid"))?;
        Ok(format!("{:x}", Sha256::digest(data)))
    }
    fn selections(&self) -> BTreeMap<String, u32> {
        let mut items = self.saved.configured.clone();
        if let Some(models) = self.meta["cloudrelay"]["cursorModels"].as_object() {
            for model in models.keys().filter(|id| valid_model(id)) {
                items.entry(model.clone()).or_default();
            }
        }
        if let Some(id) = self.settings["model"].as_str().filter(|id| valid_model(id)) {
            items.entry(id.to_owned()).or_default();
        }
        for id in self.saved.availability.keys() {
            items.entry(id.clone()).or_default();
        }
        items
    }
    fn protocol(&self) -> &str {
        if let Some(v) = self.settings["upstreamProtocol"].as_str() {
            return v;
        }
        match self.meta["cloudrelay"]["protocol"]
            .as_str()
            .or(self.settings["connectionMode"].as_str())
        {
            Some("messages" | "anthropic") => "messages",
            Some("gemini") => "gemini_native",
            Some("responses") => "responses",
            _ => "chat_completions",
        }
    }
    fn view(&self, version: String, info: &[ModelContext]) -> ModelState {
        let selected = self.selections();
        let mut contexts: BTreeMap<String, ModelContext> =
            info.iter().map(|m| (m.id.clone(), m.clone())).collect();
        for (id, window) in &selected {
            let item = contexts.entry(id.clone()).or_insert_with(|| ModelContext {
                id: id.clone(),
                source: "unknown".into(),
                ..Default::default()
            });
            item.configured_window = *window;
            item.effective_window = match item.known_window.filter(|w| *w > 0) {
                Some(known) if *window == 0 => known,
                Some(known) => known.min(*window),
                None => *window,
            };
        }
        let models = contexts
            .into_values()
            .map(|context| {
                let mut availability = self
                    .saved
                    .availability
                    .get(&context.id)
                    .cloned()
                    .unwrap_or_default();
                let stale = availability
                    .last
                    .as_ref()
                    .is_some_and(|p| p.version != version);
                if stale {
                    availability.auto_disabled = false
                }
                let saved = selected.contains_key(&context.id);
                ModelRow {
                    context,
                    availability,
                    stale,
                    saved,
                }
            })
            .collect();
        ModelState {
            catalog_notice: None,
            version,
            auto_disable: self.auto_disable,
            models,
        }
    }
    fn persist(&self, conn: &Connection, id: &str) -> Result<(), AppError> {
        save_setting(
            conn,
            &settings_key(id),
            &serde_json::to_string(&self.saved).map_err(|_| error("cursorModelStateInvalid"))?,
        )
    }
}

fn valid_model(id: &str) -> bool {
    !id.is_empty() && id.len() <= 512 && id.trim() == id && !id.chars().any(char::is_control)
}
fn transact<T>(
    db: &Database,
    provider: &str,
    op: impl FnOnce(&Transaction, &mut CardData) -> Result<T, AppError>,
) -> Result<T, AppError> {
    let mut conn = lock_conn!(db.conn);
    let tx = conn.transaction()?;
    let mut card = CardData::read(&tx, provider)?;
    let value = op(&tx, &mut card)?;
    tx.commit()?;
    Ok(value)
}

struct CachedCatalog {
    version: String,
    fetched: Instant,
    provider: bool,
    models: Vec<ModelContext>,
}
struct ActiveBatch {
    cancel: watch::Sender<bool>,
    models: Vec<String>,
}
#[derive(Default)]
struct Runtime {
    catalog: HashMap<String, CachedCatalog>,
    catalog_epochs: HashMap<String, u64>,
    batches: HashMap<(String, String), ActiveBatch>,
    tickets: HashMap<(String, String), String>,
    canceled: HashMap<(String, String), Instant>,
}
static RUNTIME: LazyLock<Mutex<Runtime>> = LazyLock::new(Default::default);
impl Runtime {
    fn cached(&self, id: &str, version: &str, provider: bool) -> Option<&[ModelContext]> {
        self.catalog
            .get(id)
            .filter(|c| {
                c.version == version
                    && c.fetched.elapsed() < CATALOG_TTL
                    && (!provider || c.provider)
            })
            .map(|c| c.models.as_slice())
    }
    fn view(&self, id: &str, card: &CardData, version: String) -> ModelState {
        let info = self.cached(id, &version, false).unwrap_or_default();
        card.view(version, info)
    }
    fn begin(
        &mut self,
        id: &str,
        batch: &str,
        models: &[String],
    ) -> Result<watch::Receiver<bool>, AppError> {
        self.canceled
            .retain(|_, at| at.elapsed() < Duration::from_secs(900));
        let key = (id.into(), batch.into());
        if self.canceled.contains_key(&key) || self.batches.contains_key(&key) {
            return Err(error("cursorProbeCanceled"));
        }
        let (cancel, receiver) = watch::channel(false);
        for m in models {
            self.tickets.insert((id.into(), m.clone()), batch.into());
        }
        self.batches.insert(
            key,
            ActiveBatch {
                cancel,
                models: models.to_vec(),
            },
        );
        Ok(receiver)
    }
    fn end(&mut self, id: &str, batch: &str) {
        if let Some(active) = self.batches.remove(&(id.into(), batch.into())) {
            for m in active.models {
                let key = (id.into(), m);
                if self.tickets.get(&key).is_some_and(|v| v == batch) {
                    self.tickets.remove(&key);
                }
            }
        }
    }
    fn cancel(&mut self, id: &str, batch: &str) {
        self.canceled
            .retain(|_, at| at.elapsed() < Duration::from_secs(900));
        self.canceled
            .insert((id.into(), batch.into()), Instant::now());
        if let Some(active) = self.batches.get(&(id.into(), batch.into())) {
            if active.models.is_empty() {
                let epoch = self.catalog_epochs.entry(id.into()).or_default();
                *epoch = epoch.wrapping_add(1);
            }
            active.cancel.send_replace(true);
        }
        self.end(id, batch);
    }
    fn finish(
        &self,
        id: &str,
        batch: &str,
        version: &str,
        results: Vec<ProbeResult>,
        card: &mut CardData,
    ) -> bool {
        let mut changed = false;
        for mut probe in results {
            if self
                .tickets
                .get(&(id.into(), probe.id.clone()))
                .is_none_or(|ticket| ticket != batch)
            {
                continue;
            }
            let entry = card.saved.availability.entry(probe.id.clone()).or_default();
            if probe.ok {
                entry.auto_disabled = false
            } else if card.auto_disable {
                entry.auto_disabled = true
            }
            probe.version = version.into();
            entry.last = Some(probe);
            changed = true;
        }
        changed
    }
}

// CloudRelay can rotate a key in place. Its snapshot timestamp and session generation
// invalidate cached work even when the public key ID and masked suffix are identical.
fn cloud_marker(state: &AppState, card: &CardData) -> String {
    if card.meta["cloudrelay"]["keyId"].is_string() {
        let status = state.cloudrelay.status();
        format!(
            "{}/{}",
            status.generation,
            status.synchronized_at.as_deref().unwrap_or("")
        )
    } else {
        String::new()
    }
}
fn version(state: &AppState, card: &CardData, id: &str) -> Result<String, AppError> {
    card.version(id, &cloud_marker(state, card))
}

fn check_version(actual: &str, expected: &str) -> Result<(), AppError> {
    if actual != expected {
        return Err(error("cursorProbeStale"));
    }
    Ok(())
}

fn authorized_connection(state: &AppState, id: &str) -> Result<String, AppError> {
    let card = state
        .db
        .get_provider_by_id(id, &AppType::Cursor)?
        .ok_or_else(|| error("cursorCardNotFound"))?;
    cursor::probe_key(state, &card, "primary")
}

fn selections_json(items: BTreeMap<String, u32>) -> Vec<Value> {
    items
        .into_iter()
        .map(|(id, window)| json!({"id":id,"configuredWindow":window}))
        .collect()
}

pub(crate) async fn catalog(
    app: &tauri::AppHandle,
    state: &AppState,
    id: &str,
    expected: Option<&str>,
    network: bool,
    force: bool,
) -> Result<ModelState, AppError> {
    let (requested, payload, epoch, cached) = {
        let mut runtime = RUNTIME.lock_recover();
        transact(&state.db, id, |_, card| {
            let v = version(state, card, id)?;
            if let Some(expected) = expected {
                check_version(&v, expected)?
            }
            if !force && runtime.cached(id, &v, network).is_some() {
                return Ok((v.clone(), Value::Null, 0, Some(runtime.view(id, card, v))));
            }
            let epoch = runtime.catalog_epochs.entry(id.into()).or_default();
            *epoch = epoch.wrapping_add(1);
            let payload = json!({"operation":if network {"catalog"}else{"match"},"baseUrl":card.settings["baseUrl"],"protocol":card.protocol(),"models":selections_json(card.selections()),"forceRefresh":force});
            Ok((v, payload, *epoch, None))
        })?
    };
    if let Some(cached) = cached {
        return Ok(cached);
    }
    let mut payload = payload;
    if network {
        payload["apiKey"] = Value::String(authorized_connection(state, id)?);
        transact(&state.db, id, |_, card| {
            check_version(&version(state, card, id)?, &requested)
        })?;
    } else {
        payload.as_object_mut().unwrap().remove("baseUrl");
    }
    let reply = run_helper(app, "probe", payload).await?;
    if let Some(code) = reply["error"].as_str() {
        if code == "catalog_limit" {
            return Err(error("cursorCatalogLimit"));
        }
        if let Some(status) = reply["status"].as_u64().filter(|s| (400..=599).contains(s)) {
            return Err(AppError::Message(format!(
                "cursorCatalogFailed HTTP {status}"
            )));
        }
        return Err(error("cursorCatalogFailed"));
    }
    let items: Vec<ModelContext> =
        serde_json::from_value(reply["models"].clone()).map_err(|_| error("cursorHelperFailed"))?;
    let mut runtime = RUNTIME.lock_recover();
    transact(&state.db, id, |_, card| {
        let current = version(state, card, id)?;
        check_version(&current, &requested)?;
        if runtime.catalog_epochs.get(id) != Some(&epoch) {
            return Err(error("cursorProbeStale"));
        }
        runtime.catalog.insert(
            id.into(),
            CachedCatalog {
                version: current.clone(),
                fetched: Instant::now(),
                provider: network,
                models: items,
            },
        );
        Ok(runtime.view(id, card, current))
    })
}

// A user-initiated refresh supersedes in-flight checks on this card. Previously
// committed checks keep their original timestamp and configuration revision.
pub(crate) async fn fetch_catalog(
    app: &tauri::AppHandle,
    state: &AppState,
    id: &str,
    version: &str,
    force: bool,
    batch: &str,
) -> Result<ModelState, AppError> {
    if !valid_batch(batch) {
        return Err(error("cursorProbeSelection"));
    }
    let mut receiver = {
        let mut runtime = RUNTIME.lock_recover();
        transact(&state.db, id, |_, card| {
            check_version(&self::version(state, card, id)?, version)
        })?;
        let receiver = runtime.begin(id, batch, &[])?;
        if force {
            let other: Vec<String> = runtime
                .batches
                .keys()
                .filter(|(provider, b)| provider == id && b != batch)
                .map(|(_, b)| b.clone())
                .collect();
            for b in other {
                runtime.cancel(id, &b)
            }
        }
        receiver
    };
    let reply = tokio::select! {
        biased;
        _=receiver.changed()=>Err(error("cursorProbeCanceled")),
        reply=catalog(app,state,id,Some(version),true,force)=>reply
    };
    RUNTIME.lock_recover().end(id, batch);
    reply
}

pub(crate) async fn probe(
    app: &tauri::AppHandle,
    state: &AppState,
    id: &str,
    expected: &str,
    batch: &str,
    models: Vec<String>,
) -> Result<ModelState, AppError> {
    if !valid_batch(batch)
        || models.is_empty()
        || models.len() > MAX_BATCH
        || models.iter().any(|id| !valid_model(id))
        || models.iter().collect::<HashSet<_>>().len() != models.len()
    {
        return Err(error("cursorProbeSelection"));
    }
    let key = authorized_connection(state, id)?;
    let (mut canceled, payload) = {
        let mut runtime = RUNTIME.lock_recover();
        transact(&state.db, id, |_, card| {
            check_version(&version(state, card, id)?, expected)?;
            let canceled = runtime.begin(id, batch, &models)?;
            let models = models.iter().map(|m| json!({"id":m})).collect::<Vec<_>>();
            Ok((
                canceled,
                json!({"operation":"test","apiKey":key,"baseUrl":card.settings["baseUrl"],"protocol":card.protocol(),"models":models}),
            ))
        })?
    };
    let done = tokio::select! {
        biased;
        _=canceled.changed()=>Err(error("cursorProbeCanceled")),
        reply=run_helper(app,"probe",payload)=>reply,
    };
    let mut runtime = RUNTIME.lock_recover();
    let result = (|| {
        let reply = done?;
        let probes: Vec<ProbeResult> = serde_json::from_value(reply["results"].clone())
            .map_err(|_| error("cursorHelperFailed"))?;
        if probes.len() != models.len() || probes.iter().zip(&models).any(|(p, m)| &p.id != m) {
            return Err(error("cursorHelperFailed"));
        }
        commit_results(&runtime, &state.db, id, batch, expected, probes, |card| {
            version(state, card, id)
        })
    })();
    runtime.end(id, batch);
    result
}

fn commit_results(
    runtime: &Runtime,
    db: &Database,
    id: &str,
    batch: &str,
    expected: &str,
    probes: Vec<ProbeResult>,
    current_version: impl FnOnce(&CardData) -> Result<String, AppError>,
) -> Result<ModelState, AppError> {
    transact(db, id, |conn, card| {
        let current = current_version(card)?;
        check_version(&current, expected)?;
        if !runtime.finish(id, batch, &current, probes, card) {
            return Err(error("cursorProbeCanceled"));
        }
        card.persist(conn, id)?;
        Ok(runtime.view(id, card, current))
    })
}

pub(crate) async fn saved_model_state(
    app: &tauri::AppHandle,
    state: &AppState,
    id: &str,
    model: &str,
) -> Result<ModelState, AppError> {
    let mut local = catalog(app, state, id, None, false, false).await?;
    if !local
        .models
        .iter()
        .any(|m| m.context.id == model && m.context.source == "unknown")
    {
        return Ok(local);
    }
    match catalog(app, state, id, Some(&local.version), true, false).await {
        Ok(enriched) => Ok(enriched),
        Err(err) => {
            if err.to_string() == "cursorProbeStale" {
                return Err(err);
            }
            local.catalog_notice = Some(match err {
                AppError::Message(code) => code,
                _ => "cursorCatalogFailed".into(),
            });
            Ok(local)
        }
    }
}

fn valid_batch(batch: &str) -> bool {
    !batch.is_empty()
        && batch.len() <= 128
        && batch
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
pub(crate) fn cancel(id: &str, batch: &str) -> Result<(), AppError> {
    if !valid_batch(batch) || id.len() > 256 {
        return Err(error("cursorProbeSelection"));
    }
    RUNTIME.lock_recover().cancel(id, batch);
    Ok(())
}

pub(crate) fn set_enabled(
    state: &AppState,
    id: &str,
    expected: &str,
    model: &str,
    enabled: bool,
) -> Result<ModelState, AppError> {
    if !valid_model(model) {
        return Err(error("cursorInvalidModel"));
    }
    let mut runtime = RUNTIME.lock_recover();
    transact(&state.db, id, |conn, card| {
        let v = version(state, card, id)?;
        check_version(&v, expected)?;
        let entry = card.saved.availability.entry(model.into()).or_default();
        entry.manual_disabled = !enabled;
        entry.auto_disabled = false;
        card.persist(conn, id)?;
        runtime.tickets.remove(&(id.into(), model.into()));
        Ok(runtime.view(id, card, v))
    })
}
pub(crate) fn set_auto_disable(
    state: &AppState,
    id: &str,
    enabled: bool,
) -> Result<ModelState, AppError> {
    let runtime = RUNTIME.lock_recover();
    transact(&state.db, id, |conn, card| {
        save_setting(conn, AUTO_DISABLE, if enabled { "true" } else { "false" })?;
        card.auto_disable = enabled;
        Ok(runtime.view(id, card, version(state, card, id)?))
    })
}
pub(crate) fn save_model(
    state: &AppState,
    id: &str,
    expected: &str,
    model: &str,
    window: u32,
) -> Result<(), AppError> {
    if !valid_model(model) || window > 1_000_000_000 {
        return Err(error("cursorInvalidModel"));
    }
    let mut runtime = RUNTIME.lock_recover();
    transact(&state.db, id, |conn, card| {
        let old = version(state, card, id)?;
        check_version(&old, expected)?;
        if card.saved.configured.len() >= MAX_MODELS && !card.saved.configured.contains_key(model) {
            return Err(error("cursorCatalogLimit"));
        }
        card.saved.configured.insert(model.into(), window);
        card.persist(conn, id)?;
        let new = version(state, card, id)?;
        // Saved windows do not alter provider catalog metadata. Keep its original deadline.
        if let Some(cache) = runtime
            .catalog
            .get_mut(id)
            .filter(|c| c.version == old && c.models.iter().any(|entry| entry.id == model))
        {
            cache.version = new;
        }
        Ok(())
    })
}

pub(crate) fn agent_saved(db: &Database, id: &str, model: &str) -> Result<bool, AppError> {
    transact(db, id, |_, card| {
        if card.selections().contains_key(model) {
            return Ok(true);
        }
        let version = card.version(id, "")?;
        Ok(card
            .saved
            .group_catalog
            .as_ref()
            .is_some_and(|(v, models)| {
                card.meta["cloudrelay"].is_null()
                    && v == &version
                    && models.iter().any(|m| m == model)
            }))
    })
}

// Only a connect action may query a custom endpoint. No model probes or
// generation. A provider without a list endpoint can still use saved models.
pub(crate) async fn discover_agent_group(app: &tauri::AppHandle, state: &AppState, id: &str) {
    let Ok(Some(card)) = state.db.get_provider_by_id(id, &AppType::Cursor) else {
        return;
    };
    if card
        .meta
        .as_ref()
        .is_some_and(|meta| meta.cloudrelay.is_some())
        || card.settings_config["credentialRef"].as_str().is_none()
    {
        return;
    }
    let Ok(base) = cursor::endpoint(
        card.settings_config["baseUrl"].as_str().unwrap_or(""),
        false,
    ) else {
        return;
    };
    if base.scheme() != "https" && !matches!(base.host_str(), Some("127.0.0.1" | "[::1]")) {
        return;
    }
    let Ok(view) = catalog(app, state, id, None, true, false).await else {
        return;
    };
    let models: Vec<_> = view
        .models
        .into_iter()
        .map(|row| row.context.id)
        .filter(|m| valid_model(m))
        .collect();
    if models.is_empty() || models.len() > MAX_MODELS {
        return;
    }
    let _ = transact(&state.db, id, |conn, card| {
        if !card.meta["cloudrelay"].is_null() || card.version(id, "")? != view.version {
            return Ok(());
        }
        card.saved.group_catalog = Some((view.version, models));
        card.persist(conn, id)
    });
}

pub(crate) fn agent_group_models(state: &AppState, id: &str) -> Result<Vec<String>, AppError> {
    transact(&state.db, id, |_, card| {
        let version = version(state, card, id)?;
        let mut models = if let Some(catalog) = card.meta["cloudrelay"]["cursorModels"].as_object()
        {
            // Do not let a locally edited model or a previous group expand a
            // CloudRelay key's advertised set.
            catalog.keys().cloned().collect::<Vec<_>>()
        } else {
            let mut local = card.selections();
            if let Some((v, items)) = &card.saved.group_catalog {
                if card.meta["cloudrelay"].is_null() && v == &version {
                    for model in items {
                        local.entry(model.clone()).or_default();
                    }
                }
            }
            local.into_keys().collect()
        };
        models.retain(|model| valid_model(model) && enabled(card, model, &version));
        let default = card.settings["model"].as_str();
        models.sort_by_key(|m| Some(m.as_str()) != default);
        Ok(models)
    })
}

fn enabled(card: &CardData, model: &str, version: &str) -> bool {
    card.saved.availability.get(model).is_none_or(|a| {
        !(a.manual_disabled
            || a.auto_disabled && a.last.as_ref().is_some_and(|p| p.version == version))
    })
}

/// Publication consults this model's effective flags at the explicitly selected card.
pub(crate) fn model_enabled(state: &AppState, id: &str, model: &str) -> Result<bool, AppError> {
    transact(&state.db, id, |_, card| {
        let v = version(state, card, id)?;
        Ok(enabled(card, model, &v))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const CARD: &str = "model-tools-fixture";

    fn db() -> Database {
        let db = Database::memory().unwrap();
        replace_card(&db, "fixture-ref-a");
        db
    }

    fn replace_card(db: &Database, reference: &str) {
        let provider = serde_json::from_value(json!({
            "id":CARD, "name":"Fixture", "settingsConfig":{
                "baseUrl":"https://provider.example.test/v1", "model":"a",
                "upstreamProtocol":"chat_completions", "credentialRef":reference,
            }
        }))
        .unwrap();
        db.save_provider(&AppType::Cursor, &provider).unwrap();
    }

    #[test]
    fn agent_requires_a_saved_model() {
        let db = db();
        assert!(agent_saved(&db, CARD, "a").unwrap());
        assert!(!agent_saved(&db, CARD, "unlisted").unwrap());
    }

    fn revision(db: &Database) -> String {
        transact(db, CARD, |_, c| c.version(CARD, "")).unwrap()
    }

    fn result(id: &str, ok: bool) -> ProbeResult {
        serde_json::from_value(json!({"id":id,"ok":ok,"status":if ok{200}else{403},
            "testedAt":"2026-12-07T00:00:00Z","totalDurationMS":100}))
        .unwrap()
    }

    fn batch(runtime: &mut Runtime, id: &str, model: &str) {
        runtime.begin(CARD, id, &[model.into()]).unwrap();
    }

    fn commit(
        runtime: &Runtime,
        db: &Database,
        batch: &str,
        version: &str,
        id: &str,
        ok: bool,
    ) -> Result<ModelState, AppError> {
        commit_results(
            runtime,
            db,
            CARD,
            batch,
            version,
            vec![result(id, ok)],
            |c| c.version(CARD, ""),
        )
    }

    #[test]
    fn late_failure_after_key_replacement_does_not_overwrite_history() {
        let db = db();
        let mut runtime = Runtime::default();
        let old = revision(&db);
        batch(&mut runtime, "old", "a");
        commit(&runtime, &db, "old", &old, "a", true).unwrap();
        runtime.end(CARD, "old");
        batch(&mut runtime, "late", "a");
        replace_card(&db, "fixture-ref-b");
        assert_ne!(old, revision(&db));
        assert_eq!(
            commit(&runtime, &db, "late", &old, "a", false)
                .err()
                .unwrap()
                .to_string(),
            "cursorProbeStale"
        );
        let view = transact(&db, CARD, |_, c| {
            Ok(runtime.view(CARD, c, c.version(CARD, "")?))
        })
        .unwrap();
        let row = &view.models[0];
        assert!(row.stale && row.availability.last.as_ref().unwrap().ok);
        assert!(!row.availability.auto_disabled);
        assert_eq!(row.availability.last.as_ref().unwrap().version, old);
    }

    #[test]
    fn different_models_merge_concurrently_and_superseded_batch_is_rejected() {
        let db = db();
        db.set_setting(AUTO_DISABLE, "true").unwrap();
        let version = revision(&db);
        let mut runtime = Runtime::default();
        batch(&mut runtime, "old-a", "a");
        batch(&mut runtime, "new-a", "a");
        batch(&mut runtime, "b", "b");
        std::thread::scope(|scope| {
            let one = scope.spawn(|| commit(&runtime, &db, "new-a", &version, "a", true).unwrap());
            let two = scope.spawn(|| commit(&runtime, &db, "b", &version, "b", false).unwrap());
            one.join().unwrap();
            two.join().unwrap();
        });
        assert_eq!(
            commit(&runtime, &db, "old-a", &version, "a", false)
                .err()
                .unwrap()
                .to_string(),
            "cursorProbeCanceled"
        );
        let view = transact(&db, CARD, |_, c| Ok(runtime.view(CARD, c, version.clone()))).unwrap();
        assert!(view.models.iter().any(|m| m.context.id == "a"
            && !m.availability.auto_disabled
            && m.availability.last.as_ref().unwrap().ok));
        assert!(view
            .models
            .iter()
            .any(|m| m.context.id == "b" && m.availability.auto_disabled));
    }

    #[test]
    fn policy_defaults_off_and_success_clears_only_automatic_disable() {
        let db = db();
        let v = revision(&db);
        let mut runtime = Runtime::default();
        batch(&mut runtime, "a-test", "a");
        let initial = commit(&runtime, &db, "a-test", &v, "a", false).unwrap();
        assert!(!initial.auto_disable && !initial.models[0].availability.auto_disabled);
        db.set_setting(AUTO_DISABLE, "true").unwrap();
        batch(&mut runtime, "a-retry", "a");
        assert!(
            commit(&runtime, &db, "a-retry", &v, "a", false)
                .unwrap()
                .models[0]
                .availability
                .auto_disabled
        );
        transact(&db, CARD, |tx, card| {
            card.saved
                .availability
                .get_mut("a")
                .unwrap()
                .manual_disabled = true;
            card.persist(tx, CARD)
        })
        .unwrap();
        batch(&mut runtime, "a-recover", "a");
        let recovered = commit(&runtime, &db, "a-recover", &v, "a", true).unwrap();
        assert!(recovered.models[0].availability.manual_disabled);
        assert!(!recovered.models[0].availability.auto_disabled);
    }

    #[test]
    fn cancel_before_registration_or_after_reply_never_persists_result() {
        let db = db();
        let mut runtime = Runtime::default();
        let v = revision(&db);
        runtime.cancel(CARD, "early");
        assert!(runtime.begin(CARD, "early", &["a".into()]).is_err());
        let signal = runtime.begin(CARD, "late", &["a".into()]).unwrap();
        runtime.cancel(CARD, "late");
        assert!(*signal.borrow());
        assert!(commit(&runtime, &db, "late", &v, "a", false).is_err());
        assert!(transact(&db, CARD, |_, c| Ok(c.saved.availability.is_empty())).unwrap());
    }

    #[test]
    fn provider_cache_has_its_own_five_minute_deadline_and_revision() {
        let mut runtime = Runtime::default();
        runtime.catalog.insert(
            CARD.into(),
            CachedCatalog {
                version: "v1".into(),
                fetched: Instant::now(),
                provider: true,
                models: vec![],
            },
        );
        assert!(runtime.cached(CARD, "v1", true).is_some());
        assert!(runtime.cached(CARD, "v2", true).is_none());
        runtime.catalog.get_mut(CARD).unwrap().fetched = Instant::now() - CATALOG_TTL;
        assert!(runtime.cached(CARD, "v1", true).is_none());
    }

    #[test]
    fn rejected_preview_only_returns_a_single_opaque_code() {
        assert_eq!(
            decode_helper_result(
                "preview",
                false,
                br#"{"errorCode":"profile_invalid_version"}"#
            )
            .unwrap()["errorCode"],
            "profile_invalid_version"
        );
        for (command, data) in [
            ("probe", r#"{"errorCode":"profile_invalid"}"#),
            (
                "preview",
                r#"{"errorCode":"profile_invalid","body":"private"}"#,
            ),
            ("preview", r#"{"errorCode":"profile_invalid private body"}"#),
        ] {
            assert_eq!(
                decode_helper_result(command, false, data.as_bytes())
                    .unwrap_err()
                    .to_string(),
                "cursorHelperFailed"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn resource_directory_symlink_cannot_choose_an_external_helper() {
        use std::os::unix::fs::symlink;
        let trusted = tempfile::tempdir().unwrap();
        let foreign = tempfile::tempdir().unwrap();
        std::fs::write(foreign.path().join("crs-cursor"), b"fixture").unwrap();
        symlink(foreign.path(), trusted.path().join("cursor-byok")).unwrap();
        assert_eq!(
            helper_binary(Some(trusted.path())).unwrap_err().to_string(),
            "cursorHelperUnavailable"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn canceling_wait_kills_and_reaps_the_running_helper() {
        let directory = tempfile::tempdir().unwrap();
        let script = directory.path().join("fixture.sh");
        std::fs::write(&script, b"echo $$ > \"$0.pid\"\nexec sleep 60\n").unwrap();
        let mut runtime = Runtime::default();
        let mut cancel = runtime.begin(CARD, "fixture-batch", &["a".into()]).unwrap();
        let pid_path = script.with_extension("sh.pid");
        let worker = tokio::spawn(async move {
            tokio::select! {
                biased;
                _=cancel.changed()=>Err(error("cursorProbeCanceled")),
                value=run_binary(Path::new("/bin/sh"),script.to_str().unwrap(),b"")=>value
            }
        });
        let pid = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(v) = tokio::fs::read_to_string(&pid_path).await {
                    if let Ok(n) = v.trim().parse::<u32>() {
                        break n;
                    }
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        runtime.cancel(CARD, "fixture-batch");
        assert_eq!(
            worker.await.unwrap().unwrap_err().to_string(),
            "cursorProbeCanceled"
        );
        let proc = PathBuf::from(format!("/proc/{pid}"));
        tokio::time::timeout(Duration::from_secs(5), async {
            while proc.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
}
