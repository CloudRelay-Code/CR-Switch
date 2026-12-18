//! Device-local attempt metadata. Never deserialize display labels from a pipe frame.
use crate::{config, sync_utils::lock_file_operation};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

const ERROR: &str = "cursorAgentJournal";
const MAX_BYTES: u64 = 8 << 20;
const KEEP: usize = 500;
static WRITES: Mutex<()> = Mutex::new(());

pub(super) fn uuid(value: &str) -> bool {
    value.len() == 36
        && uuid::Uuid::parse_str(value).is_ok_and(|id| !id.is_nil() && id.to_string() == value)
}

pub(super) fn label(raw: &str, fallback: &str) -> String {
    static SENSITIVE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)(\b(sk-|gh[pousr]_|AIza|Bearer\s|Basic\s)|api[-_ ]?key|authorization|access[-_ ]?token|secret|private key|://|@|[A-Za-z0-9+/=_]{32,})"
    ).expect("fixed expression")
    });
    let text = raw
        .chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>();
    if text.trim().is_empty() || SENSITIVE.is_match(&text) {
        fallback.to_owned()
    } else {
        text.trim().chars().take(96).collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ResultKind {
    Succeeded,
    Failed,
    Interrupted,
    Canceled,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Diagnostic {
    UpstreamAuth,
    UpstreamQuota,
    UpstreamRateLimit,
    UpstreamUnavailable,
    UpstreamRejected,
    InvalidStream,
    NoEligibleSlot,
    GrantDenied,
    StreamInterrupted,
    Canceled,
    UpstreamTimeout,
    InvalidUpstream,
    InvalidRequest,
    InvalidUpstreamResponse,
    ClientWriteFailed,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Attempt {
    channel_id: String,
    slot_id: String,
    result: ResultKind,
    duration_ms: u64,
    error_code: Option<Diagnostic>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DisplayAttempt {
    channel_id: String,
    slot_id: String,
    result: ResultKind,
    duration_ms: u64,
    error_code: Option<Diagnostic>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    channel_label: String,
    model: String,
    slot_label: String,
}

pub(super) struct Labels {
    pub channel: String,
    pub model: String,
    pub slot: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Entry<T> {
    pub(super) turn: String,
    pub(super) request_id: String,
    pub(super) at_ms: u64,
    result: ResultKind,
    error_code: Option<Diagnostic>,
    attempts: Vec<T>,
}
pub(super) type Observation = Entry<Attempt>;
pub(crate) type Record = Entry<DisplayAttempt>;

impl Observation {
    /// A success is authoritative only for the last attempted, pre-approved slot.
    pub(super) fn project(
        self,
        labels: &BTreeMap<String, Labels>,
        limit: usize,
    ) -> Result<(Record, Option<String>), String> {
        if self.attempts.len() > limit.min(6) || !uuid(&self.turn) || !uuid(&self.request_id) {
            return Err(ERROR.into());
        }
        let mut attempts = Vec::new();
        let mut seen = HashSet::new();
        let mut winner = None;
        let mut terminal = false;
        for a in self.attempts {
            let id = format!("{}/{}", a.channel_id, a.slot_id);
            let label = labels.get(&id).ok_or(ERROR)?;
            if terminal || !seen.insert(id.clone()) {
                return Err(ERROR.into());
            }
            terminal = a.result != ResultKind::Failed;
            if a.result == ResultKind::Succeeded {
                winner = Some(id);
            }
            attempts.push(DisplayAttempt {
                channel_id: a.channel_id,
                slot_id: a.slot_id,
                result: a.result,
                duration_ms: a.duration_ms,
                error_code: a.error_code,
                input_tokens: a.input_tokens,
                output_tokens: a.output_tokens,
                channel_label: label.channel.clone(),
                model: label.model.clone(),
                slot_label: label.slot.clone(),
            });
        }
        if self.result != ResultKind::Succeeded {
            winner = None;
        } else if winner.is_none() {
            return Err(ERROR.into());
        }
        Ok((
            Entry {
                turn: self.turn,
                request_id: self.request_id,
                at_ms: self.at_ms,
                result: self.result,
                error_code: self.error_code,
                attempts,
            },
            winner,
        ))
    }
}

impl Record {
    fn valid(&self) -> bool {
        uuid(&self.turn)
            && uuid(&self.request_id)
            && self.attempts.len() <= 6
            && self.attempts.iter().all(|a| {
                uuid(&a.channel_id)
                    && (a.slot_id == "primary" || uuid(&a.slot_id))
                    && [&a.channel_label, &a.model, &a.slot_label]
                        .into_iter()
                        .all(|s| !s.is_empty() && label(s, "") == *s)
            })
    }
}

pub(super) fn path() -> PathBuf {
    config::device_dir().join("cursor-agent-usage.json")
}

fn regular(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && m.len() <= MAX_BYTES => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => Err(ERROR.into()),
    }
}

pub(super) fn read(path: &Path) -> Result<Vec<Record>, String> {
    if !regular(path)? {
        return Ok(Vec::new());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| ERROR)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ERROR)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(ERROR.into());
    }
    let entries: Vec<Record> = serde_json::from_slice(&bytes).map_err(|_| ERROR)?;
    let mut ids = HashSet::new();
    if entries.len() > KEEP
        || !entries
            .iter()
            .all(|row| row.valid() && ids.insert(&row.request_id))
    {
        return Err(ERROR.into());
    }
    Ok(entries)
}

pub(super) fn append(path: &Path, row: Record) -> Result<(), String> {
    let _guard = lock_file_operation(&WRITES);
    let mut data = read(path)?;
    if !row.valid() || data.iter().any(|entry| entry.request_id == row.request_id) {
        return Err(ERROR.into());
    }
    data.push(row);
    data.drain(..data.len().saturating_sub(KEEP));
    let bytes = serde_json::to_vec(&data).map_err(|_| ERROR)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(ERROR.into());
    }
    config::atomic_write_private(path, &bytes).map_err(|_| ERROR.into())
}

pub(crate) fn recent() -> Result<Vec<Record>, String> {
    let _guard = lock_file_operation(&WRITES);
    read(&path())
}

pub(super) fn clear_at(path: &Path) -> Result<(), String> {
    let _guard = lock_file_operation(&WRITES);
    regular(path)?;
    config::atomic_write_private(path, b"[]").map_err(|_| ERROR.into())
}

pub(crate) fn clear() -> Result<(), String> {
    clear_at(&path())
}
