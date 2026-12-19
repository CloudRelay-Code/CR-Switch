use super::{agy_direct, cloudrelay, lock_native_provider_operations};
use crate::app_config::AppType;
use crate::error::AppError;
use crate::live::engine::{digest, read_current, sha256_hex};
use crate::live::patch::{json as patch_json, Guarded, WholeFile};
use crate::live::project::agy::{direct_patch, AgyProjection, WIRE_GENAI};
use crate::mode::{
    controller,
    current::{local_direct_pointer, provider_for, Purpose},
    operation::{AppWrite, FileChange},
    state::{op, PendingTarget},
};
use crate::provider::Provider;
use crate::store::AppState;
use crate::sync_utils::MutexExt;
use serde::Serialize;
use serde_json::{Map, Value};
use std::{
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum AgyMode {
    Native,
    OfficialCard,
    Gateway,
    Check,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum RestoreOutcome {
    Applied,
    Unchanged,
    Confirm { token: String },
    Stale,
}

fn classify(doc: &Value, id: Option<&str>, row: Option<&Provider>) -> AgyMode {
    let active = doc.pointer("/gateway/enabled").and_then(Value::as_bool) == Some(true);
    let has_blocks = doc.get("gateway").is_some() || doc.get("models").is_some();
    match row {
        Some(p) if agy_direct::is_official(p) && !has_blocks => AgyMode::OfficialCard,
        Some(p) if !agy_direct::is_official(p) && active => AgyMode::Gateway,
        None if id.is_none() && !has_blocks => AgyMode::Native,
        _ => AgyMode::Check,
    }
}

fn parse_config(
    path: &Path,
    bytes: Option<&[u8]>,
) -> Result<(Value, patch_json::JsonStyle), AppError> {
    // 通用补丁器允许从空文件开始写入。这里只能将文件缺失视作空配置。
    if let Some(bytes) = bytes {
        let text = crate::live::patch::decode_utf8(path, bytes)?;
        if text.trim_start_matches('\u{feff}').trim().is_empty() {
            return Err(AppError::Config("Antigravity 配置文件为空".into()));
        }
    }
    Ok(patch_json::parse(path, bytes)?)
}

pub(crate) fn snapshot_mode(id: Option<&str>, row: Option<&Provider>) -> Result<AgyMode, AppError> {
    let path = agy_direct::config_file().path;
    let bytes = read_current(&path)?;
    let (doc, _) = parse_config(&path, bytes.as_deref())?;
    Ok(classify(&doc, id, row))
}

/// 本机选择失效时仍保留原指针，让查询和取消确认都不会切到数据库里的另一张卡。
pub(crate) fn selected_id(state: &AppState) -> Result<Option<String>, AppError> {
    if crate::settings::agy_follows_native() {
        return Ok(None);
    }
    if let Some(id) = local_direct_pointer(&AppType::Agy) {
        return Ok(Some(id));
    }
    provider_for(&state.db, &AppType::Agy, Purpose::Direct)
}

pub(crate) fn mode(state: &AppState) -> Result<AgyMode, AppError> {
    let app = AppType::Agy;
    let _guard = lock_native_provider_operations(state, &app);
    let id = selected_id(state)?;
    let rows = state.db.get_provider_rows(&app)?.readable;
    snapshot_mode(id.as_deref(), id.as_ref().and_then(|key| rows.get(key)))
}

fn projection_for(state: &AppState, row: Option<&Provider>) -> Option<AgyProjection> {
    let row = row?;
    let hydrated = cloudrelay::live_provider(state, &AppType::Agy, row).ok()?;
    agy_direct::projection(hydrated.as_ref().unwrap_or(row)).ok()
}

fn matches_gateway(doc: &Value, id: Option<&str>, previous: Option<&AgyProjection>) -> bool {
    let Some(mut actual) = doc.get("gateway").cloned() else {
        return true;
    };
    let Some(expected) = previous.and_then(|p| p.top.get("gateway")) else {
        return false;
    };
    if &actual == expected {
        return true;
    }
    if id != Some("default") {
        return false;
    }
    let Some(gateway) = actual.as_object_mut() else {
        return false;
    };
    gateway
        .entry("wireProtocol")
        .or_insert_with(|| Value::from(WIRE_GENAI));
    if gateway.get("wireProtocol").and_then(Value::as_str) == Some(WIRE_GENAI) {
        let Some(key) = gateway
            .get("apiKey")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return false;
        };
        let headers = gateway
            .entry("customHeaders")
            .or_insert_with(|| Value::Object(Map::new()));
        let Some(headers) = headers.as_object_mut() else {
            return false;
        };
        if !headers
            .keys()
            .any(|k| k.eq_ignore_ascii_case("x-goog-api-key"))
        {
            headers.insert("x-goog-api-key".into(), Value::String(key));
        }
    }
    &actual == expected
}

fn needs_confirmation(doc: &Value, id: Option<&str>, prev: Option<&AgyProjection>) -> bool {
    !matches_gateway(doc, id, prev)
        || doc
            .get("models")
            .is_some_and(|models| prev.and_then(|p| p.top.get("models")) != Some(models))
}

struct Ticket {
    token: String,
    fingerprint: String,
    issued: Instant,
}

static PENDING: Mutex<Option<Ticket>> = Mutex::new(None);

fn fingerprint(
    id: Option<&str>,
    doc: &Value,
    prev: Option<&AgyProjection>,
) -> Result<String, AppError> {
    let fields: Map<String, Value> = ["gateway", "models", "caCertPath"]
        .into_iter()
        .filter_map(|k| doc.get(k).map(|v| (k.to_string(), v.clone())))
        .collect();
    let expected = prev.map(|p| (&p.top, &p.exclusive));
    let bytes = serde_json::to_vec(&(agy_direct::config_file().path, id, fields, expected))
        .map_err(|source| AppError::JsonSerialize { source })?;
    Ok(sha256_hex(&bytes))
}

fn authorize(
    required: bool,
    ticket: Option<Ticket>,
    fingerprint: String,
) -> Option<RestoreOutcome> {
    if let Some(ticket) = ticket {
        let matches =
            ticket.fingerprint == fingerprint && ticket.issued.elapsed() < Duration::from_secs(300);
        return (!matches).then_some(RestoreOutcome::Stale);
    }
    if !required {
        return None;
    }
    let token = uuid::Uuid::new_v4().to_string();
    *PENDING.lock_recover() = Some(Ticket {
        token: token.clone(),
        fingerprint,
        issued: Instant::now(),
    });
    Some(RestoreOutcome::Confirm { token })
}

pub(crate) fn restore(state: &AppState, token: Option<&str>) -> Result<RestoreOutcome, AppError> {
    let app = AppType::Agy;
    let _switch = lock_native_provider_operations(state, &app);
    // 先取走匹配的票据，读取失败也不能重用。旧窗口的迟到确认不得清掉新票据。
    let ticket = {
        let mut pending = PENDING.lock_recover();
        if let Some(token) = token {
            if pending.as_ref().is_none_or(|ticket| ticket.token != token) {
                return Ok(RestoreOutcome::Stale);
            }
            pending.take()
        } else {
            *pending = None;
            None
        }
    };
    controller::settle_locked(state, &app)?;
    let _publication = cloudrelay::lock_publication(state);
    let write = AppWrite::begin(&state.db, app.as_str())?;
    let id = selected_id(state)?;
    let rows = state.db.get_provider_rows(&app)?.readable;
    let row = id.as_ref().and_then(|key| rows.get(key));
    let file = agy_direct::config_file();
    let pre = read_current(&file.path)?;
    let (mut doc, style) = parse_config(&file.path, pre.as_deref())?;
    let mode = classify(&doc, id.as_deref(), row);
    if matches!(mode, AgyMode::Native | AgyMode::OfficialCard) {
        return Ok(if ticket.is_some() {
            RestoreOutcome::Stale
        } else {
            RestoreOutcome::Unchanged
        });
    }
    let prev = projection_for(state, row);
    let required = needs_confirmation(&doc, id.as_deref(), prev.as_ref());
    let stamp = fingerprint(id.as_deref(), &doc, prev.as_ref())?;
    if let Some(reply) = authorize(required, ticket, stamp) {
        return Ok(reply);
    }
    let original = doc.clone();
    direct_patch(prev.as_ref(), &AgyProjection::default()).apply_to(&file.path, &mut doc)?;
    let then = match pre.as_deref() {
        None => WholeFile::Delete,
        Some(bytes) if original == doc => WholeFile::Write(bytes.to_vec()),
        Some(_) => WholeFile::Write(patch_json::serialize(&file.path, &doc, &style)?),
    };
    let patch = Guarded {
        expected_pre: digest(pre.as_deref()),
        then,
    };
    let managed = id.as_deref().is_some_and(cloudrelay::reserved_id)
        || row.and_then(cloudrelay::managed_meta).is_some()
        || cloudrelay::has_direct_placement(&app).unwrap_or(true);
    write.run(
        op::SWITCH,
        &[FileChange {
            file,
            patch: &patch,
        }],
        PendingTarget::agy_native(managed),
    )?;
    drop(write);
    if managed && cloudrelay::release_unused_agy_placements(state).is_err() {
        log::warn!("Antigravity switched, CloudRelay cleanup needs a retry");
    }
    Ok(RestoreOutcome::Applied)
}

pub(crate) fn resume_cleanup(state: &AppState) {
    let store = crate::live::engine::DeviceStore::for_device();
    if !crate::settings::agy_follows_native()
        || !matches!(crate::mode::state::pending(&store, "agy"), Ok(None))
        || !matches!(snapshot_mode(None, None), Ok(AgyMode::Native))
    {
        return;
    }
    let _publication = cloudrelay::lock_publication(state);
    if cloudrelay::release_unused_agy_placements(state).is_err() {
        log::warn!("Antigravity CloudRelay cleanup incomplete");
    }
}

#[cfg(test)]
#[path = "agy_native_tests.rs"]
mod tests;
