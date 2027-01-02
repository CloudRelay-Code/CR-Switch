use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        LazyLock, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};

use crate::{
    app_config::AppType,
    codex_config,
    settings::{self, AppSettings},
    store::AppState,
};

mod capabilities;
mod custom_prompts;
mod projects;
pub(crate) mod proxy;
mod rollout_file;
mod session_index_repair;
mod session_index_scan;
mod side_chat;
mod thread_models;
mod work_view;

const EVENT: &str = "codex-desktop-enhancements-changed";
static CATALOG: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("catalog.json")).expect("checked desktop enhancement catalog")
});
static SAVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static WEIXIN_SYNC_GENERATION: AtomicU64 = AtomicU64::new(0);
type HostReports = HashMap<String, (Instant, Map<String, Value>)>;
static REPORTS: LazyLock<Mutex<HostReports>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static INDEX_CHECK: LazyLock<Mutex<Option<(std::path::PathBuf, Instant)>>> =
    LazyLock::new(|| Mutex::new(None));

fn rows() -> impl Iterator<Item = &'static Value> {
    CATALOG["items"]
        .as_array()
        .unwrap()
        .iter()
        .chain(CATALOG["builtins"].as_array().unwrap())
}
fn key(row: &Value) -> &str {
    row["key"].as_str().or_else(|| row["id"].as_str()).unwrap()
}
fn row(key_name: &str) -> Option<&'static Value> {
    rows().find(|r| key(r) == key_name)
}
const CHINESE_LOCALE: &str = "codexAppForceChineseLocale";

fn field<'a>(settings: &'a AppSettings, name: &str) -> Option<&'a Value> {
    // A missing choice follows the same language as the manager. Keep an explicit
    // false (including a choice made before this upgrade) distinct from absence.
    if name == CHINESE_LOCALE && !settings.codex_desktop_enhancements.contains_key(name) {
        let language = settings
            .language
            .as_deref()
            .unwrap_or_else(|| crate::tray::detect_system_tray_language());
        return Some(if language == "zh" {
            &Value::Bool(true)
        } else {
            &Value::Bool(false)
        });
    }
    settings
        .codex_desktop_enhancements
        .get(name)
        .or_else(|| row(name).and_then(|r| r.get("default")))
}
pub(crate) fn enabled(settings: &AppSettings, name: &str) -> bool {
    let value = field(settings, name)
        .and_then(Value::as_bool)
        .unwrap_or(false);
    value
        && (name == "enhancementsEnabled"
            || row(name).is_some_and(|r| r["masterGated"] == false)
            || field(settings, "enhancementsEnabled") != Some(&Value::Bool(false)))
}

pub(super) fn weixin_sync_generation(settings: &AppSettings) -> Option<u64> {
    enabled(settings, "weixin-desktop-sync").then(|| WEIXIN_SYNC_GENERATION.load(Ordering::Relaxed))
}

fn refresh_sync_generation(key: &str) {
    if matches!(key, "weixin-desktop-sync" | "enhancementsEnabled") {
        // Re-enabling must offer the last snapshot again, even between two desktop heartbeats.
        WEIXIN_SYNC_GENERATION.fetch_add(1, Ordering::Relaxed);
    }
}
fn allowed_on_platform(row: &Value) -> bool {
    row["platforms"]
        .as_array()
        .is_none_or(|items| items.iter().any(|v| v == std::env::consts::OS))
}
fn input_spec(name: &str) -> Option<&'static Value> {
    rows()
        .flat_map(|r| r["codexInputs"].as_array().into_iter().flatten())
        .find(|i| i["id"] == name)
}
fn validate(name: &str, value: &Value) -> Result<(), String> {
    if let Some(i) = input_spec(name) {
        let n = value.as_i64().ok_or("请输入整数")?;
        return (i["min"].as_i64().unwrap()..=i["max"].as_i64().unwrap())
            .contains(&n)
            .then_some(())
            .ok_or_else(|| "数值超出范围".into());
    }
    let r = row(name).ok_or("未知增强设置")?;
    if matches!(r["binding"].as_str(), Some("native" | "unsupported")) {
        return Err("该项目由 Codex 原生权限或宿主能力决定".into());
    }
    if !allowed_on_platform(r) {
        return Err("当前系统不支持此增强".into());
    }
    value
        .as_bool()
        .map(|_| ())
        .ok_or_else(|| "请输入开关值".into())
}
fn values(settings: &AppSettings) -> Map<String, Value> {
    let mut out = Map::new();
    for r in rows() {
        let k = key(r);
        out.insert(k.into(), field(settings, k).cloned().unwrap_or(Value::Null));
        for i in r["codexInputs"].as_array().into_iter().flatten() {
            let id = i["id"].as_str().unwrap();
            out.insert(
                id.into(),
                settings
                    .codex_desktop_enhancements
                    .get(id)
                    .unwrap_or(&i["default"])
                    .clone(),
            );
        }
    }
    out.insert(
        "providerSyncEnabled".into(),
        json!(settings.unify_codex_session_history),
    );
    out.insert(
        "preserveCodexOfficialAuthOnSwitch".into(),
        json!(settings.preserve_codex_official_auth_on_switch),
    );
    out.insert(
        "codexProxyWithoutOfficialLogin".into(),
        json!(settings.codex_proxy_without_official_login),
    );
    out.insert(
        "unifyCodexMigrateExisting".into(),
        json!(settings.unify_codex_migrate_existing.unwrap_or(false)),
    );
    out.insert(
        "codexQuotaProtection".into(),
        json!(&settings.codex_quota_protection),
    );
    out
}
fn atomic_write(path: &Path, data: &[u8]) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(crate::config::atomic_write_private(path, data)?)
}
fn lifecycle_lock(home: Option<&Path>) -> std::io::Result<fs::File> {
    let home = home
        .map(Path::to_path_buf)
        .unwrap_or_else(codex_config::get_codex_config_dir);
    let path = home.join("tmp");
    fs::create_dir_all(&path)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.join("provider-sync.lifecycle.lock"))?;
    file.try_lock().map_err(std::io::Error::from)?;
    Ok(file)
}
fn auth_state(home: &Path) -> &'static str {
    let auth = capabilities::effective_auth(home);
    classify_auth(auth.as_ref().map(Option::as_ref))
}
fn classify_auth(auth: Result<Option<&Value>, &()>) -> &'static str {
    let Ok(auth) = auth else {
        return "unknown";
    };
    if let Some(value) = auth.as_ref() {
        let mode = value["auth_mode"].as_str();
        let chatgpt = matches!(mode, Some("chatgpt" | "chatgptAuthTokens"))
            || (mode.is_none()
                && ![
                    "personal_access_token",
                    "bedrock_api_key",
                    "bedrock_access_keys",
                    "OPENAI_API_KEY",
                ]
                .iter()
                .any(|key| !value[*key].is_null()));
        if chatgpt && codex_config::codex_auth_has_openai_account_material(value) {
            return "account";
        }
        if matches!(mode, None | Some("apikey"))
            && codex_config::extract_codex_auth_api_key(value).is_some()
        {
            return "apiKey";
        }
        if codex_config::codex_auth_has_credential_login_material(value) {
            return "unknown";
        }
    }
    "signedOut"
}
fn check_index(home: &Path, settings: &AppSettings) -> anyhow::Result<()> {
    if enabled(settings, "sessionIndexRepairEnabled")
        && home.join("thread_history_1.sqlite").is_file()
    {
        let _history = crate::codex_history_migration::lock_codex_official_history_op();
        session_index_repair::repair_session_index(Some(home))?;
    }
    Ok(())
}
fn periodic_index_check() {
    let home = codex_config::get_codex_config_dir();
    let mut prior = INDEX_CHECK.lock().unwrap_or_else(|p| p.into_inner());
    if prior
        .as_ref()
        .is_some_and(|(dir, when)| dir == &home && when.elapsed() < Duration::from_secs(1800))
    {
        return;
    }
    *prior = Some((home.clone(), Instant::now()));
    drop(prior);
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(e) = check_index(&home, &settings::get_settings()) {
            log::warn!("Codex 会话索引修复: {e}");
        }
    });
}

fn follow_thread_models(home: &Path, follow: bool) -> anyhow::Result<()> {
    let marker = home.join("crs-thread-model-default.json");
    if !follow {
        thread_models::apply_pending_thread_model_migration(home, false)?;
        if marker.is_file() {
            fs::remove_file(marker)?;
        }
        return Ok(());
    }
    let config = match fs::read_to_string(home.join("config.toml")) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let doc: toml::Table = toml::from_str(&config)?;
    let profile = doc
        .get("profile")
        .and_then(toml::Value::as_str)
        .and_then(|name| doc.get("profiles")?.get(name));
    let model = profile
        .and_then(|item| item.get("model"))
        .or_else(|| doc.get("model"))
        .and_then(toml::Value::as_str);
    if let Some(model) = model {
        if let Ok(prev) = fs::read_to_string(&marker) {
            thread_models::record_pending_thread_model_migration(home, &prev, model)?;
        }
        thread_models::apply_pending_thread_model_migration(home, true)?;
        atomic_write(&marker, model.as_bytes())?;
    }
    Ok(())
}

pub async fn before_launch() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| -> anyhow::Result<()> {
        let home = codex_config::get_codex_config_dir();
        let settings = settings::get_settings();
        let auth = auth_state(&home);
        if auth == "apiKey" && enabled(&settings, "codexAppDisableWorkView") {
            if let Err(e) = work_view::force_codex_detail_mode(&home) {
                log::warn!("恢复 Codex 详情视图: {e}");
            }
        }
        if matches!(auth, "account" | "apiKey" | "signedOut") {
            if let Err(e) = projects::reconcile_account_scope(
                &home,
                auth != "account" && enabled(&settings, "keepProjectsWithoutAccount"),
            ) {
                log::warn!("保留 Codex 本机项目: {e}");
            }
        }
        if let Err(e) =
            follow_thread_models(&home, enabled(&settings, "threadModelFollowSwitchEnabled"))
        {
            log::warn!("跟随 Codex 默认模型: {e}");
        }
        // Unsupported or busy native history databases do not prevent starting the desktop.
        if let Err(err) = check_index(&home, &settings) {
            log::warn!("Codex 会话索引修复: {err}");
        }
        *INDEX_CHECK.lock().unwrap_or_else(|p| p.into_inner()) = Some((home, Instant::now()));
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

fn host_observations(id: Option<&str>) -> Map<String, Value> {
    let mut cache = REPORTS.lock().unwrap_or_else(|p| p.into_inner());
    cache.retain(|_, (time, _)| time.elapsed() < Duration::from_secs(25));
    let entry = match id {
        Some(id) => cache.get(id),
        None => cache.values().max_by_key(|(t, _)| *t),
    };
    entry
        .map(|(_, observations)| observations.clone())
        .unwrap_or_default()
}
fn report(payload: &Value) -> Result<Value, String> {
    let id = payload["instance"]
        .as_str()
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .ok_or("无效窗口标识")?;
    let mut out = Map::new();
    for (name, v) in payload["capabilities"].as_object().ok_or("缺少窗口能力")? {
        if row(name).is_some()
            && matches!(v.as_str(), Some("available" | "unavailable" | "unknown"))
        {
            out.insert(name.clone(), v.clone());
        }
    }
    let mut cache = REPORTS.lock().unwrap_or_else(|p| p.into_inner());
    cache.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(25));
    if cache.len() < 128 || cache.contains_key(id) {
        cache.insert(id.into(), (Instant::now(), out));
    }
    Ok(json!({"ok":true}))
}
fn status(state: &str, reason: &str) -> Value {
    json!({"state":state,"reason":reason})
}

async fn snapshot(app: &AppHandle, instance: Option<&str>, full: bool) -> Result<Value, String> {
    let settings = settings::get_settings();
    let mut response = json!({"values":values(&settings),"platform":std::env::consts::OS});
    if !full {
        response["automaticChineseLocale"] = json!(!settings
            .codex_desktop_enhancements
            .contains_key(CHINESE_LOCALE));
        let home = codex_config::get_codex_config_dir();
        response["auth"] = json!(auth_state(&home));
        response["indexCheckedAt"] =
            session_index_repair::load_session_index_repair_report(Some(&home))
                .ok()
                .flatten()
                .map(|r| json!(r.checked_at_ms))
                .unwrap_or(Value::Null);
        return Ok(response);
    }
    let state = app.state::<AppState>();
    let mode = crate::mode::controller::app_mode_view(&state, &AppType::Codex)?;
    let home = codex_config::get_codex_config_dir();
    let auth = auth_state(&home);
    let compression = crate::commands::get_codex_session_compression(state).await;
    response["values"]["codexSessionCompression"] =
        compression.ok().map(Value::Bool).unwrap_or(Value::Null);
    response["catalog"] = CATALOG.clone();
    response["mode"] = json!(mode.mode);
    response["auth"] = json!(auth);
    response["hasHistoryBackup"] =
        json!(crate::codex_history_migration::has_codex_official_history_unify_backup());
    let published_catalog = capabilities::published_catalog(&home);
    let host = host_observations(instance);
    let quota = if auth == "account" {
        let current = capabilities::effective_auth(&home).ok().flatten();
        capabilities::quota(app, current.as_ref(), false).await?
    } else if auth == "apiKey" || auth == "signedOut" {
        status(
            "unavailable",
            "当前没有官方 ChatGPT 登录，无法取得官方订阅额度。",
        )
    } else {
        status("unknown", "当前凭据存储中的官方账号状态待确认。")
    };
    let mut states = Map::new();
    for r in rows() {
        let k = key(r);
        let condition = r["condition"].as_str().unwrap_or("");
        let observation = host.get(k).and_then(Value::as_str);
        let info = match (k, r["binding"].as_str().unwrap_or("")) {
            ("codexAppStandaloneQuotaUnlock", _) if observation == Some("unavailable") => {
                status("unavailable", "当前 Codex 窗口报告官方使用额度已达上限。")
            }
            ("codexAppStandaloneQuotaUnlock", _) => quota.clone(),
            ("codexAppModelWhitelistUnlock", _) if published_catalog => status(
                "available",
                "当前生效的 Codex 供应商已发布本机模型目录，最终权限由模型服务决定。",
            ),
            ("sessionIndexRepairEnabled", _) if !home.join("thread_history_1.sqlite").is_file() => {
                status("waiting", "当前配置目录尚未生成 thread_history_1.sqlite。")
            }
            ("hooks-editor", _) if home.join("hooks.json").is_file() => {
                status("available", "有效 Codex 配置目录中存在原生 hooks.json。")
            }
            ("context-tuning", _) if home.join("config.toml").is_file() => {
                status("available", condition)
            }
            (_, "proxy") if mode.mode == "direct" || !mode.attached => status(
                "waiting",
                "当前 Codex 未接入 CRS 代理，此项在经 CRS 路由或聚合的请求上生效。",
            ),
            (_, "unsupported") => status("unavailable", condition),
            (_, "host" | "native") => match observation {
                Some("available") => status("available", condition),
                Some("unavailable") => {
                    status("unavailable", "当前 Codex 窗口的原生入口显示为不可用。")
                }
                _ => status("unknown", condition),
            },
            (_, "renderer") if observation != Some("available") => status("waiting", condition),
            _ => status("available", condition),
        };
        states.insert(k.into(), info);
    }
    response["statuses"] = Value::Object(states);
    Ok(response)
}

fn update_quota_field(
    current: &settings::CodexQuotaProtection,
    field: &str,
    value: &Value,
) -> Result<settings::CodexQuotaProtection, String> {
    let mut next = current.clone();
    if field == "enabled" {
        next.enabled = value.as_bool().ok_or("额度保护需要开关值")?;
    } else {
        let number = value
            .as_u64()
            .and_then(|n| u8::try_from(n).ok())
            .ok_or("请输入整数阈值")?;
        match field {
            "fiveHourThreshold" => next.five_hour_threshold = number,
            "weeklyThreshold" => next.weekly_threshold = number,
            _ => return Err("未知额度设置".into()),
        }
    }
    next.validate().map_err(|e| e.to_string())?;
    Ok(next)
}

async fn save(app: &AppHandle, payload: &Value) -> Result<(), String> {
    let _guard = SAVE.lock().await;
    let name = payload["key"].as_str().ok_or("缺少设置键")?;
    let value = &payload["value"];
    let state = app.state::<AppState>();
    match name {
        "providerSyncEnabled"
        | "preserveCodexOfficialAuthOnSwitch"
        | "codexProxyWithoutOfficialLogin"
        | "codexQuotaProtection" => {
            crate::commands::save_settings_from(app.clone(), state, |latest| {
                let mut current = latest.clone();
                if name == "codexQuotaProtection" {
                    current.codex_quota_protection = update_quota_field(
                        &current.codex_quota_protection,
                        payload["field"].as_str().ok_or("缺少额度设置字段")?,
                        value,
                    )?;
                } else {
                    let checked = value.as_bool().ok_or("请输入开关值")?;
                    match name {
                        "providerSyncEnabled" => current.unify_codex_session_history = checked,
                        "preserveCodexOfficialAuthOnSwitch" => {
                            current.preserve_codex_official_auth_on_switch = checked
                        }
                        _ => current.codex_proxy_without_official_login = checked,
                    }
                }
                Ok(current)
            })
            .await?;
            if name == "providerSyncEnabled" && *value == false && payload["restore"] == true {
                crate::commands::restore_codex_unified_history().await?;
            }
        }
        "codexSessionCompression" => {
            crate::commands::set_codex_session_compression(
                state,
                value.as_bool().ok_or("请输入开关值")?,
            )
            .await?;
        }
        _ => {
            validate(name, value)?;
            settings::set_desktop_enhancement(name, value.clone()).map_err(|e| e.to_string())?;
        }
    }
    refresh_sync_generation(name);
    let _ = app.emit(EVENT, name);
    Ok(())
}

pub async fn request(app: &AppHandle, payload: Value) -> Result<Value, String> {
    match payload["op"].as_str().unwrap_or("get") {
        "get" => snapshot(app, payload["instance"].as_str(), true).await,
        "runtime" => {
            periodic_index_check();
            snapshot(app, None, false).await
        }
        "report" => report(&payload),
        "set" => {
            save(app, &payload).await?;
            snapshot(app, payload["instance"].as_str(), true).await
        }
        "prompts" if enabled(&settings::get_settings(), "codexAppPromptArgs") => Ok(
            json!({"prompts":custom_prompts::list_custom_prompts(&codex_config::get_codex_config_dir())}),
        ),
        "sideChatSource" | "sideChatSave"
            if enabled(&settings::get_settings(), "codexAppSideChatSave") =>
        {
            let home = codex_config::get_codex_config_dir();
            let data = payload["data"].clone();
            let save = payload["op"] == "sideChatSave";
            if save && data.get("source_ref").is_none() {
                return Err("旁支保存需要本机主历史校验记录".into());
            }
            tauri::async_runtime::spawn_blocking(move || {
                if save {
                    side_chat::save(&home, &data)
                } else {
                    side_chat::source_snapshot(&home, &data)
                }
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
        }
        "models" => capabilities::model_directory(
            &app.state::<AppState>(),
            &codex_config::get_codex_config_dir(),
        ),
        op @ ("context" | "features" | "hooks") => {
            capabilities::settings_info(&codex_config::get_codex_config_dir(), op)
        }
        "quota" => {
            let auth = capabilities::effective_auth(&codex_config::get_codex_config_dir());
            if classify_auth(auth.as_ref().map(Option::as_ref)) != "account" {
                return Ok(status("unavailable", "当前未确认官方账号登录。"));
            }
            capabilities::quota(app, auth.ok().flatten().as_ref(), true).await
        }
        "plugins" => {
            let list = tauri::async_runtime::spawn_blocking(|| {
                crate::services::plugin_manager::list_catalog(
                    crate::services::plugin_manager::PluginApp::Codex,
                )
            })
            .await
            .map_err(|e| e.to_string())??;
            Ok(json!({"entries":list.into_iter().map(|p|p.name).collect::<Vec<_>>()}))
        }
        "usage" if enabled(&settings::get_settings(), "usageHistoryEnabled") => {
            let summary = crate::commands::get_usage_summary(
                app.state::<AppState>(),
                None,
                None,
                Some("codex".into()),
                None,
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(json!(summary))
        }
        "export" if enabled(&settings::get_settings(), "codexAppMarkdownExport") => {
            let id = payload["threadId"]
                .as_str()
                .filter(|v| uuid::Uuid::parse_str(v).is_ok())
                .ok_or("会话 ID 无效")?
                .to_owned();
            let (title, content) = tauri::async_runtime::spawn_blocking(move || export_thread(&id))
                .await
                .map_err(|e| e.to_string())??;
            let saved = crate::commands::export_session_markdown(
                app.clone(),
                format!("Codex-{title}.md"),
                content,
            )
            .await?;
            Ok(json!({"saved":saved.is_some()}))
        }
        _ => Err("此操作当前不可用".into()),
    }
}

fn export_thread(id: &str) -> Result<(String, String), String> {
    use crate::session_manager::providers::codex;
    let meta = codex::scan_sessions()
        .into_iter()
        .find(|s| s.session_id == id)
        .ok_or("未找到本机会话")?;
    let path = Path::new(meta.source_path.as_deref().ok_or("会话缺少本地记录")?);
    let canonical = fs::canonicalize(path).map_err(|e| e.to_string())?;
    if !codex::session_roots()
        .iter()
        .filter_map(|r| fs::canonicalize(r).ok())
        .any(|r| canonical.starts_with(r))
    {
        return Err("记录位于当前会话目录之外".into());
    }
    let mut text = format!("# {}\n\n", meta.title.as_deref().unwrap_or(id));
    for msg in codex::load_messages(&canonical)? {
        let when = msg
            .ts
            .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
            .map(|t| t.to_rfc3339())
            .unwrap_or_default();
        text.push_str(&format!("## {} {}\n\n{}\n\n", msg.role, when, msg.content));
    }
    Ok((id.to_owned(), text))
}

pub fn renderer() -> String {
    let parts = [
        include_str!("../renderer/enhancements/host.js"),
        include_str!("../renderer/enhancements/00-prelude.js"),
        include_str!("../renderer/enhancements/10-style.js"),
        include_str!("../renderer/enhancements/60-plugin-marketplace.js"),
        include_str!("../renderer/enhancements/71-model-picker-groups.js"),
        include_str!("../renderer/enhancements/81-capacity-auto-retry.js"),
        include_str!("../renderer/enhancements/90-action-groups.js"),
        include_str!("../renderer/enhancements/92-extension-host.js"),
        include_str!("../renderer/enhancements/93-dictation.js"),
        include_str!("../renderer/enhancements/95-conversation-view.js"),
        include_str!("../renderer/enhancements/96-paste-fix.js"),
        include_str!("../renderer/enhancements/96-prompt-args.js"),
        include_str!("../renderer/enhancements/state.js"),
        include_str!("../renderer/enhancements/dom.js"),
        include_str!("../renderer/enhancements/parser.js"),
        include_str!("../renderer/enhancements/suggestions.js"),
        include_str!("../renderer/enhancements/predictions.js"),
        include_str!("../renderer/enhancements/activity.js"),
        include_str!("../renderer/enhancements/page.js"),
        include_str!("../renderer/enhancements/runtime.js"),
    ];
    let skin = serde_json::to_string(
        &[
            include_str!("../renderer/enhancements/dream-skin.css"),
            include_str!("../renderer/enhancements/dream-skin-native.css"),
        ]
        .join("\n"),
    )
    .expect("CSS string");
    format!(
        "(function(){{\nconst crsDreamSkinCss={skin};\n{}\n}})();",
        parts.join("\n").replacen(
            "export function renderEnhancements",
            "function renderEnhancements",
            1
        )
    )
}

/// This immutable program runs in the verified native main frame. The privileged CRS transport exists only in the isolated world.
pub(crate) fn native_renderer() -> String {
    let parts = [
        include_str!("../renderer/enhancements/native-host.js"),
        include_str!("../renderer/enhancements/native-settings.js"),
        include_str!("../renderer/enhancements/features.js"),
        include_str!("../renderer/enhancements/locale-i18n.js"),
        include_str!("../renderer/enhancements/locale-menu.js"),
        include_str!("../renderer/enhancements/locale.js"),
        include_str!("../renderer/enhancements/side-chat.js"),
        include_str!("../renderer/enhancements/history.js"),
        include_str!("../renderer/enhancements/pet.js"),
        include_str!("../renderer/enhancements/predictions.js"),
        include_str!("../renderer/enhancements/suggestion-prompt.js"),
        include_str!("../renderer/enhancements/native-runtime.js"),
    ];
    format!("(function(){{\n{}\n}})();", parts.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weixin_sync_stops_with_either_switch_and_reoffers_the_same_snapshot_on_resume() {
        let mut s = AppSettings::default();
        for key in ["weixin-desktop-sync", "enhancementsEnabled"] {
            let first = weixin_sync_generation(&s).unwrap();
            s.codex_desktop_enhancements
                .insert(key.into(), json!(false));
            refresh_sync_generation(key);
            assert_eq!(weixin_sync_generation(&s), None);
            s.codex_desktop_enhancements.insert(key.into(), json!(true));
            refresh_sync_generation(key);
            assert_ne!(weixin_sync_generation(&s), Some(first));
        }
    }
    #[test]
    fn thread_model_tracking_records_the_selected_profile() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        fs::write(
            home.join("config.toml"),
            "model='base'\nprofile='work'\n[profiles.work]\nmodel='effective'",
        )
        .unwrap();
        follow_thread_models(home, true).unwrap();
        assert_eq!(
            fs::read_to_string(home.join("crs-thread-model-default.json")).unwrap(),
            "effective"
        );
        follow_thread_models(home, false).unwrap();
        assert!(!home.join("crs-thread-model-default.json").exists());
    }

    #[test]
    fn chinese_locale_tracks_the_manager_until_the_user_chooses() {
        let mut s = AppSettings::default();
        for (lang, expected) in [("zh", true), ("zh-TW", false), ("en", false), ("ja", false)] {
            s.language = Some(lang.into());
            assert_eq!(values(&s)[CHINESE_LOCALE], expected);
            assert_eq!(enabled(&s, CHINESE_LOCALE), expected);
        }
        s.codex_desktop_enhancements
            .insert(CHINESE_LOCALE.into(), json!(true));
        assert!(enabled(&s, CHINESE_LOCALE));
        s.codex_desktop_enhancements
            .insert("enhancementsEnabled".into(), json!(false));
        assert!(!enabled(&s, CHINESE_LOCALE));
        s.language = Some("zh".into());
        s.codex_desktop_enhancements
            .insert(CHINESE_LOCALE.into(), json!(false));
        s.codex_desktop_enhancements.remove("enhancementsEnabled");
        assert!(!enabled(&s, CHINESE_LOCALE));
    }

    #[test]
    fn legacy_settings_get_upstream_defaults_and_validated_children() {
        let s: AppSettings =
            serde_json::from_value(serde_json::to_value(AppSettings::default()).unwrap()).unwrap();
        let values = values(&s);
        assert_eq!(values["codexAppPromptArgs"], true);
        assert_eq!(values["codexAppPasteFix"], false);
        assert_eq!(values["capacityAutoRetryMaxAttempts"], 15);
        assert!(validate("capacityAutoRetryMaxAttempts", &json!(201)).is_err());
        assert!(validate("codexAppStandaloneQuotaUnlock", &json!(true)).is_err());
    }
    #[test]
    fn credential_store_precedence_discards_stale_disk_login() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path();
        fs::write(
            home.join("auth.json"),
            r#"{"auth_mode":"apikey","OPENAI_API_KEY":"test-value"}"#,
        )
        .unwrap();
        fs::write(
            home.join("config.toml"),
            "cli_auth_credentials_store = 'file'",
        )
        .unwrap();
        assert_eq!(auth_state(home), "apiKey");
        fs::write(
            home.join("config.toml"),
            "cli_auth_credentials_store = 'ephemeral'",
        )
        .unwrap();
        assert_eq!(auth_state(home), "unknown");
    }

    #[test]
    fn model_groups_only_expose_public_effective_catalog_rows() {
        let raw = json!({"models":[{"slug":"native","display_name":"Main","base_instructions":"hidden"},
            {"slug":"ccs-one/other","display_name":"Other"}, {"slug":"ccs-one/other"},
            {"slug":"secret","visibility":"hide"}]});
        let members = HashMap::from([("ccs-one/other".to_owned(), "另一家".to_owned())]);
        let rows = capabilities::catalog_rows(&raw, "路由", &members);
        assert_eq!(
            rows,
            json!([{"model":"native","displayName":"Main","group":"路由"},
            {"model":"ccs-one/other","displayName":"Other","group":"另一家"}])
        );
    }

    #[test]
    fn quota_control_merges_only_the_edited_field_and_validates() {
        let current = settings::CodexQuotaProtection {
            enabled: false,
            five_hour_threshold: 44,
            weekly_threshold: 67,
        };
        let patch = update_quota_field(&current, "weeklyThreshold", &json!(82)).unwrap();
        assert_eq!(
            (
                patch.enabled,
                patch.five_hour_threshold,
                patch.weekly_threshold
            ),
            (false, 44, 82)
        );
        assert!(update_quota_field(&current, "weeklyThreshold", &json!(100)).is_err());
        assert!(update_quota_field(&current, "enabled", &json!(42)).is_err());
    }

    #[test]
    fn messages_and_compaction_keep_separate_controls() {
        let mut s = AppSettings::default();
        s.codex_desktop_enhancements
            .insert("codexAppThirdPartyReasoningCollapse".into(), json!(true));
        assert!(enabled(&s, "codexAppThirdPartyReasoningCollapse"));
        assert!(!enabled(&s, "codexAppReportedUsageCompaction"));
        s.codex_desktop_enhancements
            .insert("enhancementsEnabled".into(), json!(false));
        assert!(!enabled(&s, "codexAppThirdPartyReasoningCollapse"));
        assert!(enabled(&s, "sessionIndexRepairEnabled"));
    }
}
