//! Read-only views of the effective Codex configuration. Requests never accept a filesystem path.
use super::{
    codex_config, status, AppState, AppType, HashMap, Instant, LazyLock, Mutex, Path, Value,
};
use crate::services::subscription::{self, CodexKeychainLogin, SubscriptionQuota};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fs, path::PathBuf, time::Duration};
use tauri::{AppHandle, Manager};
use toml_edit::DocumentMut;

fn config(home: &Path) -> Result<DocumentMut, String> {
    let path = home.join("config.toml");
    if !path.exists() {
        return Ok(DocumentMut::new());
    }
    codex_config::read_limited_string(&path, 4 * 1024 * 1024)
        .map_err(|e| e.to_string())?
        .parse::<DocumentMut>()
        .map_err(|_| "有效 config.toml 格式错误".into())
}

pub(super) fn effective_auth(home: &Path) -> Result<Option<Value>, ()> {
    use codex_config::CodexAuthStoreMode::*;
    let path = home.join("config.toml");
    let text = if path.exists() {
        codex_config::read_limited_string(&path, 4 * 1024 * 1024).map_err(|_| ())?
    } else {
        String::new()
    };
    let mode = codex_config::codex_config_auth_store_mode(&text);
    match mode {
        Ephemeral | Unknown => return Err(()),
        Keyring | Auto => match subscription::read_codex_keychain_login() {
            CodexKeychainLogin::Found(value) => return Ok(Some(value)),
            CodexKeychainLogin::Missing if mode == Keyring => return Ok(None),
            CodexKeychainLogin::Missing => {}
            CodexKeychainLogin::Unknown => return Err(()),
        },
        File => {}
    }
    let auth = home.join("auth.json");
    if !auth.exists() {
        return Ok(None);
    }
    let text = codex_config::read_limited_string(&auth, 1024 * 1024).map_err(|_| ())?;
    serde_json::from_str(&text).map(Some).map_err(|_| ())
}

fn contained(home: &Path, file: &Path) -> Option<PathBuf> {
    let root = fs::canonicalize(home).ok()?;
    let observed = fs::canonicalize(file).ok()?;
    (observed.starts_with(root) && observed.is_file()).then_some(observed)
}

fn catalog_path(home: &Path) -> Option<(PathBuf, bool)> {
    let doc = config(home).ok()?;
    match doc
        .get("model_catalog_json")
        .and_then(|i| i.as_str())
        .filter(|p| !p.trim().is_empty())
    {
        Some(raw) => contained(home, &home.join(raw)).map(|p| (p, false)),
        None => contained(home, &home.join("models_cache.json")).map(|p| (p, true)),
    }
}

pub(super) fn published_catalog(home: &Path) -> bool {
    catalog_path(home).is_some_and(|(_, cached)| !cached)
}

pub(super) fn catalog_rows(
    raw: &Value,
    default_group: &str,
    members: &HashMap<String, String>,
) -> Value {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in raw["models"]
        .as_array()
        .or_else(|| raw.as_array())
        .into_iter()
        .flatten()
        .take(2000)
    {
        if matches!(
            item["visibility"].as_str(),
            Some("hide" | "hidden" | "none")
        ) {
            continue;
        }
        let Some(id) = item["slug"]
            .as_str()
            .or_else(|| item["model"].as_str())
            .or_else(|| item["id"].as_str())
            .or_else(|| item.as_str())
            .filter(|s| !s.is_empty() && s.len() <= 256)
        else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        let name = item["display_name"]
            .as_str()
            .or_else(|| item["displayName"].as_str())
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .unwrap_or(id);
        out.push(json!({"model":id,"displayName":name,"group":members.get(id).map(String::as_str).unwrap_or(default_group)}));
    }
    json!(out)
}

pub(super) fn model_directory(state: &AppState, home: &Path) -> Result<Value, String> {
    let Some((path, cached)) = catalog_path(home) else {
        return Ok(json!({"catalog":{"models":[]},"source":"native"}));
    };
    let text = codex_config::read_codex_model_catalog_text(&path).map_err(|e| e.to_string())?;
    let raw = serde_json::from_str(&text).map_err(|_| "有效模型目录格式错误")?;
    let mode = crate::mode::controller::app_mode_view(state, &AppType::Codex)?;
    let provider_name = |id: &str| {
        state
            .db
            .get_provider_by_id(id, &AppType::Codex)
            .ok()
            .flatten()
            .map(|p| p.name)
    };
    let mut groups = HashMap::new();
    if !cached && mode.mode == "stack" {
        for member in crate::mode::controller::stack_views(state, &AppType::Codex)?.members {
            if !member.route {
                if let Some(name) = provider_name(&member.provider_id) {
                    for id in member.model_ids {
                        groups.insert(id, name.clone());
                    }
                }
            }
        }
    }
    let active = if mode.mode == "direct" {
        mode.direct_provider_id
    } else {
        mode.route_provider_id
    };
    let group = if cached {
        "Codex 本机缓存".to_owned()
    } else {
        active
            .as_deref()
            .and_then(provider_name)
            .unwrap_or_else(|| "Codex".into())
    };
    Ok(
        json!({"catalog":{"models":catalog_rows(&raw,&group,&groups)},"source":if cached{"cache"}else{"effective"}}),
    )
}

pub(super) fn settings_info(home: &Path, op: &str) -> Result<Value, String> {
    if op == "hooks" {
        let Some(path) = contained(home, &home.join("hooks.json")) else {
            return Ok(json!({"events":[]}));
        };
        let source =
            codex_config::read_limited_string(&path, 2 * 1024 * 1024).map_err(|e| e.to_string())?;
        let value: Value = serde_json::from_str(&source).map_err(|_| "原生 Hooks 配置格式错误")?;
        let events = value["hooks"]
            .as_object()
            .or_else(|| value.as_object())
            .into_iter()
            .flatten()
            .filter_map(|(name, items)| {
                items
                    .as_array()
                    .map(|v| json!({"name":name,"count":v.len()}))
            })
            .take(128)
            .collect::<Vec<_>>();
        return Ok(json!({"events":events}));
    }
    let doc = config(home)?;
    if op == "features" {
        let features = doc
            .get("features")
            .and_then(|i| i.as_table_like())
            .into_iter()
            .flat_map(|t| t.iter())
            .filter_map(|(name, v)| {
                v.as_bool()
                    .map(|enabled| json!({"name":name,"stage":"config.toml","enabled":enabled}))
            })
            .take(1000)
            .collect::<Vec<_>>();
        return Ok(json!({"features":features,"source":"config.toml"}));
    }
    let mut values = serde_json::Map::new();
    for key in [
        "model_context_window",
        "model_auto_compact_token_limit",
        "tool_output_token_limit",
    ] {
        if let Some(n) = doc.get(key).and_then(|v| v.as_integer()) {
            values.insert(key.into(), json!(n));
        }
    }
    if doc
        .get("compact_prompt")
        .and_then(|s| s.as_str())
        .is_some_and(|s| !s.is_empty())
    {
        values.insert("compact_prompt".into(), json!("已自定义"));
    }
    Ok(json!({"settings":values}))
}

type QuotaViews = HashMap<[u8; 32], (Instant, Value)>;
static OBSERVED_QUOTA: LazyLock<Mutex<QuotaViews>> = LazyLock::new(|| Mutex::new(HashMap::new()));
fn quota_identity(auth: &Value) -> Option<[u8; 32]> {
    let token = auth.pointer("/tokens/access_token")?.as_str()?.trim();
    if token.is_empty() {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(token.as_bytes());
    hash.update([0]);
    hash.update(
        auth.pointer("/tokens/account_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .as_bytes(),
    );
    Some(hash.finalize().into())
}
fn quota_view(quota: &SubscriptionQuota) -> Value {
    let tiers = quota
        .tiers
        .iter()
        .filter(|t| t.utilization.is_finite() && (0.0..=100.0).contains(&t.utilization))
        .collect::<Vec<_>>();
    let (state, reason) = if !quota.success {
        match quota.credential_status {
            subscription::CredentialStatus::Expired | subscription::CredentialStatus::NotFound => (
                "unavailable",
                "官方订阅凭据不可用，请在原生账号页确认登录。",
            ),
            _ => ("unknown", "官方额度服务未返回本次使用窗口。"),
        }
    } else if tiers.is_empty() {
        ("unknown", "官方额度服务没有返回可判定的使用窗口。")
    } else if tiers.iter().any(|t| t.utilization >= 100.0) {
        ("unavailable", "官方服务返回至少一个使用窗口已达上限。")
    } else {
        ("available", "官方服务返回的使用窗口仍有剩余额度。")
    };
    json!({"state":state,"reason":reason,"tiers":tiers,"queriedAt":quota.queried_at})
}

pub(super) async fn quota(
    app: &AppHandle,
    auth: Option<&Value>,
    refresh: bool,
) -> Result<Value, String> {
    let Some((auth, identity)) = auth.and_then(|a| quota_identity(a).map(|id| (a, id))) else {
        return Ok(status("unknown", "当前登录没有可核验的官方额度凭据。"));
    };
    let oauth = app.try_state::<crate::commands::CodexOAuthState>();
    let mut matched = None;
    if let Some(oauth) = oauth.as_ref() {
        for account in oauth.0.list_accounts().await {
            if codex_config::codex_live_auth_is_managed_chatgpt_login(auth, &account.id) {
                matched = Some(account.id);
                break;
            }
        }
    }
    if !refresh {
        let mut cache = OBSERVED_QUOTA.lock().unwrap_or_else(|p| p.into_inner());
        cache.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(300));
        if let Some((_, view)) = cache.get(&identity) {
            return Ok(view.clone());
        }
        if let Some(snapshot) = matched.as_deref().and_then(|id| {
            app.state::<AppState>()
                .usage_cache
                .with_codex_oauth(id, Clone::clone)
        }) {
            if snapshot
                .queried_at
                .is_some_and(|t| (0..300000).contains(&(chrono::Utc::now().timestamp_millis() - t)))
            {
                return Ok(quota_view(&snapshot));
            }
        }
        return Ok(status(
            "unknown",
            "点击查询读取当前官方账号的使用窗口。原生客户端在每次请求时核验权限。",
        ));
    }
    let snapshot = if let (Some(id), Some(oauth)) = (matched, oauth) {
        crate::commands::get_codex_oauth_quota(
            app.clone(),
            app.state::<AppState>(),
            Some(id),
            oauth,
        )
        .await?
    } else {
        subscription::query_codex_usage(
            auth["tokens"]["access_token"].as_str().unwrap(),
            auth.pointer("/tokens/account_id").and_then(Value::as_str),
            "codex",
            "官方订阅凭据已失效，需要重新登录。",
        )
        .await?
    };
    let view = quota_view(&snapshot);
    let mut cache = OBSERVED_QUOTA.lock().unwrap_or_else(|p| p.into_inner());
    cache.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(300));
    if cache.len() >= 64 {
        cache.clear();
    }
    cache.insert(identity, (Instant::now(), view.clone()));
    Ok(view)
}
