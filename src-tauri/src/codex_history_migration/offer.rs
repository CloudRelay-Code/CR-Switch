use super::*;
use std::io::BufRead;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Offer {
    pub directory_key: String,
    pub ticket: String,
    pub count: Option<usize>,
    pub automatic: bool,
}

struct Scope {
    dir: PathBuf,
    config: String,
    directory_key: String,
    stamp: String,
    automatic: bool,
}

fn scope() -> Result<Option<Scope>, String> {
    let settings = crate::settings::get_settings();
    if !settings.unify_codex_session_history {
        return Ok(None);
    }
    let dir = get_codex_config_dir();
    let config = match fs::read_to_string(dir.join("config.toml")) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("historyUnavailable".into()),
    };
    if !checked_custom_history_route(&config).ok_or("historyUnavailable")? {
        return Ok(None);
    }
    let dir = fs::canonicalize(dir).map_err(|_| "historyUnavailable")?;
    let directory_key = format!("{:x}", Sha256::digest(dir.as_os_str().as_encoded_bytes()));
    let mut hash = Sha256::new();
    hash.update(&directory_key);
    hash.update(config.as_bytes());
    hash.update([match settings.unify_codex_migrate_existing {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    }]);
    for db in codex_state_db_paths(&dir, &config) {
        hash.update([0]);
        hash.update(db.as_os_str().as_encoded_bytes());
    }
    Ok(Some(Scope {
        dir,
        config,
        directory_key,
        stamp: format!("{:x}", hash.finalize()),
        automatic: settings.unify_codex_migrate_existing.is_none(),
    }))
}

fn indexed_count(s: &Scope) -> Result<Option<usize>, String> {
    let mut found = false;
    let mut ids = HashSet::new();
    for db in codex_state_db_paths(&s.dir, &s.config) {
        if !db.try_exists().map_err(|_| "historyUnavailable")? {
            continue;
        }
        if !codex_state_db_is_lockable(&db) {
            return Err("historyUnavailable".into());
        }
        let conn = Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| "historyUnavailable")?;
        conn.busy_timeout(Duration::from_secs(2))
            .map_err(|_| "historyUnavailable")?;
        let mut stmt = conn
            .prepare("SELECT id FROM threads WHERE model_provider = ?1")
            .map_err(|_| "historyUnavailable")?;
        let rows = stmt
            .query_map([OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID], |row| {
                row.get::<_, String>(0)
            })
            .map_err(|_| "historyUnavailable")?;
        for id in rows {
            ids.insert(id.map_err(|_| "historyUnavailable")?);
        }
        found = true;
    }
    Ok(found.then_some(ids.len()))
}

fn archived_candidate(dir: &Path, depth: u8) -> std::io::Result<bool> {
    if !dir.try_exists()? || fs::symlink_metadata(dir)?.file_type().is_symlink() {
        return Ok(false);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() && depth > 0 && archived_candidate(&path, depth - 1)? {
            return Ok(true);
        }
        if !kind.is_file() || !codex_rollout_file::is_rollout_file(&path) {
            continue;
        }
        let mut reader = codex_rollout_file::open_reader(&path)?;
        let mut line = String::new();
        while reader.read_line(&mut line)? > 0 {
            if line.contains("\"session_meta\"") {
                let row: Value = serde_json::from_str(&line).map_err(std::io::Error::other)?;
                if row["type"] == "session_meta" {
                    // 还原账本依赖会话 ID，缺失时不能承诺可迁入。
                    let payload = &row["payload"];
                    if payload["model_provider"] == OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID
                        && restorable_session_id(payload).is_some()
                    {
                        return Ok(true);
                    }
                    break;
                }
            }
            line.clear();
        }
    }
    Ok(false)
}

/// 外层 None 表示没有候选。无可靠索引时，归档只能证明存在，数量保持未知。
fn candidate(s: &Scope) -> Result<Option<Option<usize>>, String> {
    let indexed = indexed_count(s);
    match indexed {
        Ok(Some(0)) => Ok(None),
        Ok(Some(count)) => Ok(Some(Some(count))),
        _ => {
            for (name, depth) in [("sessions", 8), ("archived_sessions", 4)] {
                if archived_candidate(&s.dir.join(name), depth).map_err(|_| "historyUnavailable")? {
                    return Ok(Some(None));
                }
            }
            indexed.map(|_| None)
        }
    }
}

struct Ticket {
    id: String,
    stamp: String,
    issued: Instant,
    count: Option<usize>,
}

static TICKETS: LazyLock<Mutex<Vec<Ticket>>> = LazyLock::new(|| Mutex::new(Vec::new()));

pub(crate) fn preview() -> Result<Option<Offer>, String> {
    let _op = lock_codex_official_history_op();
    let Some(s) = scope()? else { return Ok(None) };
    let Some(count) = candidate(&s)? else {
        return Ok(None);
    };
    if !scope()?.is_some_and(|now| now.stamp == s.stamp) {
        return Err("historyChanged".into());
    }
    let ticket = uuid::Uuid::new_v4().to_string();
    let mut tickets = TICKETS.lock_recover();
    tickets.retain(|t| t.issued.elapsed() < Duration::from_secs(900));
    if tickets.len() >= 32 {
        tickets.remove(0);
    }
    tickets.push(Ticket {
        id: ticket.clone(),
        stamp: s.stamp,
        issued: Instant::now(),
        count,
    });
    Ok(Some(Offer {
        directory_key: s.directory_key,
        ticket,
        count,
        automatic: s.automatic,
    }))
}

#[derive(serde::Serialize)]
pub(crate) struct Migrated {
    pub files: usize,
    pub rows: usize,
}

pub(crate) fn migrate_once(ticket: &str) -> Result<Migrated, String> {
    let _op = lock_codex_official_history_op();
    let saved = {
        let mut tickets = TICKETS.lock_recover();
        let position = tickets
            .iter()
            .position(|t| t.id == ticket)
            .ok_or("historyChanged")?;
        tickets.swap_remove(position)
    };
    let s = scope()?.ok_or("historyChanged")?;
    if saved.issued.elapsed() >= Duration::from_secs(900)
        || saved.stamp != s.stamp
        || candidate(&s)? != Some(saved.count)
    {
        return Err("historyChanged".into());
    }
    // Refuse a partial move when an existing DB cannot be updated safely.
    indexed_count(&s)?;
    if !scope()?.is_some_and(|now| now.stamp == s.stamp) {
        return Err("historyChanged".into());
    }
    let sources = BTreeSet::from([OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID.to_owned()]);
    let (files, rows) =
        migrate_official_at(&s.dir, &s.config, &sources).map_err(|_| "historyMigrationFailed")?;
    if files == 0 && rows == 0 {
        return Err("historyChanged".into());
    }
    Ok(Migrated { files, rows })
}
