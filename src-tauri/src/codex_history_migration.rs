//! Codex 第三方历史会话归桶迁移。
//!
//! 只迁移本机 `~/.codex` 历史数据；完成标记写入设备级 `settings.json`，
//! 失败时不写标记，下一次启动自动重试。

pub(crate) mod offer;

use crate::app_config::AppType;
use crate::codex_config::{
    get_codex_config_dir, read_codex_config_text, CC_SWITCH_CODEX_MODEL_PROVIDER_ID,
    CC_SWITCH_CODEX_OFFICIAL_PROXY_PROVIDER_ID,
};
use crate::codex_rollout_file;
use crate::codex_state_db::{codex_state_db_is_lockable, codex_state_db_paths};
use crate::config::{atomic_write, copy_file, get_app_config_dir};
use crate::database::{is_official_seed_id, Database};
use crate::error::AppError;
use crate::services::codex_session_compression::{HistoryPublication, HistorySource};
use crate::settings::{
    CodexLegacyOfficialHistoryBucketMigration, CodexOfficialHistoryUnifyMigration,
    CodexProviderTemplateMigration, CodexThirdPartyHistoryProviderBucketMigration,
};
use crate::sync_utils::MutexExt;
use chrono::{Local, Utc};
use rusqlite::{backup::Backup, params_from_iter, Connection};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Duration;
use toml_edit::DocumentMut;

pub(crate) const MIGRATION_NAME: &str = "codex-history-provider-migration-v1";
pub(crate) const OFFICIAL_UNIFY_MIGRATION_NAME: &str = "codex-official-history-unify-v1";
/// 还原操作自身的备份目录（与迁移备份分开，保持迁移账本目录纯净）。
pub(crate) const OFFICIAL_UNIFY_RESTORE_BACKUP_NAME: &str =
    "codex-official-history-unify-restore-v1";
/// SQLite 变量上限保守值，IN 列表按此分块。
const STATE_DB_ID_CHUNK: usize = 500;

/// 串行化官方历史的迁移与还原：开启迁移（启动重试 + 设置保存后台任务）和
/// 关闭还原可能在毫秒级先后被触发，对同一批 jsonl / state DB 双向改写。
static CODEX_OFFICIAL_HISTORY_OP_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn lock_codex_official_history_op() -> std::sync::MutexGuard<'static, ()> {
    #[cfg(test)]
    if let Some(before_lock) = tests::BEFORE_HISTORY_LOCK.take() {
        before_lock();
    }
    CODEX_OFFICIAL_HISTORY_OP_LOCK.lock_recover()
}

/// 用户在「备份与恢复」里删除迁移备份目录时拿同一把锁，避免抽掉正在写的备份。
pub(crate) fn lock_history_op_for_backup_cleanup() -> std::sync::MutexGuard<'static, ()> {
    lock_codex_official_history_op()
}
/// Codex 内建默认 provider id：config.toml 没有 `model_provider` 键时会话归入此桶。
/// 官方订阅（ChatGPT OAuth / OpenAI API key）的历史会话都记录这个 id。
const OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID: &str = "openai";
const LEGACY_CC_SWITCH_CODEX_MODEL_PROVIDER_ID: &str = "ccswitch";
// If a Codex preset ever used a temporary routing key, keep that old key here
// so local history can be bucketed under the current custom provider id.
const CC_SWITCH_LEGACY_CODEX_MODEL_PROVIDER_IDS: &[&str] = &[
    LEGACY_CC_SWITCH_CODEX_MODEL_PROVIDER_ID,
    "aicodemirror",
    "aicoding",
    "aigocode",
    "aihubmix",
    "ark_agentplan",
    "bailian",
    "bailing",
    "byteplus",
    "claudecn",
    "compshare",
    "compshare_coding",
    "crazyrouter",
    "ctok",
    "cubence",
    "deepseek",
    "dmxapi",
    "doubaoseed",
    "eflowcode",
    "etok",
    "kimi",
    "lemondata",
    "longcat",
    "micu",
    "minimax",
    "minimax_en",
    "modelscope",
    "novita",
    "nvidia",
    "openrouter",
    "packycode",
    "patewayai",
    "pipellm",
    "qianfan_coding",
    "relaxycode",
    "rightcode",
    "runapi",
    "shengsuanyun",
    "siliconflow",
    "siliconflow_en",
    "sssaicode",
    "stepfun",
    "stepfun_en",
    "therouter",
    "xiaomi_mimo",
    "xiaomi_mimo_token_plan",
    "zhipu_glm",
    "zhipu_glm_en",
];

#[derive(Debug, Clone, Default)]
pub struct CodexHistoryProviderBucketMigrationOutcome {
    pub source_provider_ids: Vec<String>,
    pub migrated_jsonl_files: usize,
    pub migrated_state_rows: usize,
    pub skipped_reason: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CodexProviderTemplateBucketMigrationOutcome {
    pub migrated_provider_ids: Vec<String>,
    pub skipped_reason: Option<String>,
}

pub fn maybe_migrate_codex_third_party_history_provider_bucket(
    db: &Database,
) -> Result<CodexHistoryProviderBucketMigrationOutcome, AppError> {
    if crate::settings::is_codex_third_party_history_provider_bucket_migrated() {
        return Ok(CodexHistoryProviderBucketMigrationOutcome {
            skipped_reason: Some("already_migrated".to_string()),
            ..Default::default()
        });
    }

    let source_provider_ids = collect_source_model_provider_ids(db)?;
    if source_provider_ids.is_empty() {
        crate::settings::mark_codex_third_party_history_provider_bucket_migrated(
            CodexThirdPartyHistoryProviderBucketMigration {
                completed_at: Utc::now().to_rfc3339(),
                target_provider_id: CC_SWITCH_CODEX_MODEL_PROVIDER_ID.to_string(),
                source_provider_ids: Vec::new(),
                migrated_jsonl_files: 0,
                migrated_state_rows: 0,
                scanned_history_files: true,
            },
        )?;
        return Ok(CodexHistoryProviderBucketMigrationOutcome {
            skipped_reason: Some("no_third_party_provider_ids".to_string()),
            ..Default::default()
        });
    }

    let backup_root = migration_backup_root(MIGRATION_NAME);
    let codex_dir = get_codex_config_dir();
    let migrated_jsonl_files =
        migrate_codex_jsonl_files(&codex_dir, &source_provider_ids, &backup_root)?;
    let migrated_state_rows =
        migrate_codex_state_dbs(&codex_dir, &source_provider_ids, &backup_root)?;

    let source_provider_ids_vec: Vec<String> = source_provider_ids.iter().cloned().collect();
    crate::settings::mark_codex_third_party_history_provider_bucket_migrated(
        CodexThirdPartyHistoryProviderBucketMigration {
            completed_at: Utc::now().to_rfc3339(),
            target_provider_id: CC_SWITCH_CODEX_MODEL_PROVIDER_ID.to_string(),
            source_provider_ids: source_provider_ids_vec.clone(),
            migrated_jsonl_files,
            migrated_state_rows,
            scanned_history_files: true,
        },
    )?;

    Ok(CodexHistoryProviderBucketMigrationOutcome {
        source_provider_ids: source_provider_ids_vec,
        migrated_jsonl_files,
        migrated_state_rows,
        skipped_reason: None,
    })
}

pub fn maybe_migrate_codex_provider_template_bucket(
    db: &Database,
) -> Result<CodexProviderTemplateBucketMigrationOutcome, AppError> {
    if crate::settings::is_codex_provider_template_migrated() {
        return Ok(CodexProviderTemplateBucketMigrationOutcome {
            skipped_reason: Some("already_migrated".to_string()),
            ..Default::default()
        });
    }

    let backup_root = migration_backup_root(MIGRATION_NAME);
    let outcome = migrate_codex_provider_templates_to_custom(db, &backup_root)?;
    crate::settings::mark_codex_provider_template_migrated(CodexProviderTemplateMigration {
        completed_at: Utc::now().to_rfc3339(),
        migrated_provider_ids: outcome.migrated_provider_ids.clone(),
    })?;

    Ok(outcome)
}

/// 统一会话开关的迁移：把留在内建 "openai" 桶的官方会话迁入共享 "custom" 桶。
///
/// 仅在启动时为持续开启统一会话且保留旧版长期授权的用户补迁。
/// 关闭开关会撤销授权，再次开启和单次迁入都不会授予长期权限。
/// Codex 桌面版 26.1103（CLI 0.167）起，当前选中的 provider id 与线程记录
/// 不一致时会话可能只能查看，故需补迁绕过 CR-Switch 时写入 openai 桶的会话。
/// 为免每次启动都扫一遍会话目录（几千个文件、还要解压 .zst），先查 state DB：
/// 没有 openai 线程就跳过；读不到 state DB 时退回「每个 Codex 目录只全扫一次」。
/// custom 桶里官方与第三方会话无法区分，自动逻辑绝不反向搬回；
/// 用户可在关闭开关时选择按备份账本精确还原（见 `restore_codex_official_history_from_backups`）。
/// 迁移前 jsonl / state DB 均备份到 `~/.cr-switch/backups/codex-official-history-unify-v1/`。
pub fn maybe_migrate_codex_official_history_to_unified_bucket(
) -> Result<CodexHistoryProviderBucketMigrationOutcome, AppError> {
    fn skip(reason: &str) -> CodexHistoryProviderBucketMigrationOutcome {
        CodexHistoryProviderBucketMigrationOutcome {
            skipped_reason: Some(reason.into()),
            ..Default::default()
        }
    }
    fn missing_consent() -> Option<CodexHistoryProviderBucketMigrationOutcome> {
        if !crate::settings::unify_codex_session_history() {
            Some(skip("unify_toggle_off"))
        } else if !crate::settings::unify_codex_migrate_existing_requested() {
            Some(skip("stock_migration_not_requested"))
        } else {
            None
        }
    }
    if let Some(outcome) = missing_consent() {
        return Ok(outcome);
    }
    let codex_dir = get_codex_config_dir();
    // marker 绑定迁移时的 Codex 目录：切换 codex_config_dir 后旧 marker 不再
    // 挡住新目录的迁移（迁移幂等，重跑无害）。
    let codex_dir_key = canonical_dir_string(&codex_dir);
    let config_path = codex_dir.join("config.toml");
    let config_text = fs::read_to_string(&config_path).unwrap_or_default();
    let _saving = crate::commands::lock_settings_save_blocking();
    let _op_guard = lock_codex_official_history_op();
    if let Some(outcome) = missing_consent() {
        return Ok(outcome);
    }
    // live 必须已实际路由到共享 custom 桶才允许迁移：官方配置的注入可能被拒
    // （已有显式 model_provider / 形态冲突的 custom 表，见
    // `inject_codex_unified_session_bucket`），live 也可能还没按开关重写。
    // 这些状态下新会话仍落 "openai" 桶，迁移只会把历史搬进当前 live 看不见的
    // 桶里。待 live 真正统一后（下次切换 / 启动重试）再迁。
    if !codex_config_text_routes_custom(&config_text) {
        return Ok(CodexHistoryProviderBucketMigrationOutcome {
            skipped_reason: Some("live_not_unified".to_string()),
            ..Default::default()
        });
    }
    match crate::codex_state_db::count_threads_with_model_provider(
        &codex_dir,
        &config_text,
        OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID,
    ) {
        Some(0) => {
            return Ok(CodexHistoryProviderBucketMigrationOutcome {
                skipped_reason: Some("nothing_to_migrate".to_string()),
                ..Default::default()
            });
        }
        Some(_) => {}
        None if crate::settings::is_codex_official_history_unify_migrated_for_dir(
            &codex_dir_key,
        ) =>
        {
            return Ok(CodexHistoryProviderBucketMigrationOutcome {
                skipped_reason: Some("already_migrated".to_string()),
                ..Default::default()
            });
        }
        None => {}
    }

    // While waiting for either lock or reading the index, the saved home or live
    // route may have changed. A new custom route also needs a fresh assessment.
    if get_codex_config_dir() != codex_dir
        || canonical_dir_string(&codex_dir) != codex_dir_key
        || fs::read_to_string(&config_path).as_ref().ok() != Some(&config_text)
    {
        return Ok(skip("history_scope_changed"));
    }
    let source_provider_ids: BTreeSet<String> =
        std::iter::once(OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID.to_string()).collect();
    let (migrated_jsonl_files, migrated_state_rows) =
        migrate_official_at(&codex_dir, &config_text, &source_provider_ids)?;

    let outcome = CodexHistoryProviderBucketMigrationOutcome {
        source_provider_ids: source_provider_ids.into_iter().collect(),
        migrated_jsonl_files,
        migrated_state_rows,
        skipped_reason: None,
    };

    // 条件写入在 settings 写锁内原子完成："迁移期间开关被关掉"时不写完成标记，
    // 避免下一次开启被标记挡住而漏迁"关闭期间"新产生的 openai 桶会话。
    // 与关闭路径（update_settings + 清标记）共用同一把锁，无检查-写入窗口。
    let marker_written = crate::settings::mark_codex_official_history_unify_migrated_if_enabled(
        CodexOfficialHistoryUnifyMigration {
            completed_at: Utc::now().to_rfc3339(),
            target_provider_id: CC_SWITCH_CODEX_MODEL_PROVIDER_ID.to_string(),
            migrated_jsonl_files,
            migrated_state_rows,
            codex_config_dir: Some(codex_dir_key),
        },
    )?;
    if !marker_written {
        return Ok(CodexHistoryProviderBucketMigrationOutcome {
            skipped_reason: Some("toggle_disabled_during_migration".to_string()),
            ..outcome
        });
    }

    Ok(outcome)
}

fn migrate_official_at(
    dir: &Path,
    config: &str,
    sources: &BTreeSet<String>,
) -> Result<(usize, usize), AppError> {
    let backup = official_history_unify_backup_parent().join(format!(
        "{}_{}",
        Local::now().format("%Y%m%d_%H%M%S"),
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&backup).map_err(|e| AppError::io(&backup, e))?;
    write_backup_generation_meta(&backup, &canonical_dir_string(dir))?;
    let files = migrate_codex_jsonl_files(dir, sources, &backup)?;
    let rows = migrate_state_at(
        dir,
        config,
        sources,
        CC_SWITCH_CODEX_MODEL_PROVIDER_ID,
        &backup,
    )?;
    Ok((files, rows))
}

/// 一次 Codex 切换让新会话换了组（openai ↔ custom），而统一会话开关关着。
/// Codex 桌面版 26.1103（CLI 0.167）起只允许续聊 provider id 与当前相同的线程，
/// 原来那组的会话从此只读，前端据此提示开启统一会话历史。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexHistorySplitHint {
    /// 切换前新会话记的 provider id
    pub previous_bucket: String,
    /// 切换后新会话记的 provider id
    pub current_bucket: String,
    /// state DB 里记在切换前那组的线程数（现在会被锁成只读）
    pub locked_threads: usize,
}

/// live config.toml 下新会话会记的 provider id：顶层 `model_provider`，缺省是内建 "openai"。
/// 配置读不到或解析失败时为 None。
pub fn codex_live_history_bucket() -> Option<String> {
    let text = read_codex_config_text().ok()?;
    codex_config_text_history_bucket(&text)
}

fn codex_config_text_history_bucket(config_text: &str) -> Option<String> {
    let doc = config_text.parse::<DocumentMut>().ok()?;
    let id = doc
        .get("model_provider")
        .and_then(|item| item.as_str())
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .unwrap_or(OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID);
    Some(id.to_string())
}

/// 切换完成后判断要不要提示：开关关着、新会话从 openai 换到 custom（或反过来），并且
/// 原来那组确实有线程。只看 CC Switch 自己会写的这两组。
pub fn codex_history_split_hint(previous_bucket: Option<&str>) -> Option<CodexHistorySplitHint> {
    if crate::settings::unify_codex_session_history() {
        return None;
    }
    let config_text = read_codex_config_text().ok()?;
    codex_history_split_hint_for(previous_bucket?, &config_text, |bucket| {
        crate::codex_state_db::count_threads_with_model_provider(
            &get_codex_config_dir(),
            &config_text,
            bucket,
        )
    })
}

fn codex_history_split_hint_for(
    previous_bucket: &str,
    config_text: &str,
    count_threads: impl FnOnce(&str) -> Option<usize>,
) -> Option<CodexHistorySplitHint> {
    let is_managed = |bucket: &str| {
        bucket == OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID
            || bucket == CC_SWITCH_CODEX_MODEL_PROVIDER_ID
    };
    let current_bucket = codex_config_text_history_bucket(config_text)?;
    if previous_bucket == current_bucket
        || !is_managed(previous_bucket)
        || !is_managed(&current_bucket)
    {
        return None;
    }
    let locked_threads = count_threads(previous_bucket)?;
    (locked_threads > 0).then(|| CodexHistorySplitHint {
        previous_bucket: previous_bucket.to_string(),
        current_bucket,
        locked_threads,
    })
}

/// live config.toml 是否路由到共享 custom 桶（会话分桶只看这个实态：
/// base_url / 接管与否都不影响 session_meta 记录的 model_provider）。
fn codex_config_text_routes_custom(config_text: &str) -> bool {
    checked_custom_history_route(config_text).unwrap_or(false)
}

/// 预览要区分「没有统一」和「无法判定」。旧自动迁入同样需要顶层选择 custom，
/// 且活动 profile 不能将它覆盖到另一组。配置有误时两条路径都不应迁入。
fn checked_custom_history_route(config_text: &str) -> Option<bool> {
    fn nonempty(item: &toml_edit::Item) -> Option<&str> {
        item.as_str().filter(|value| !value.trim().is_empty())
    }

    let doc = config_text.parse::<DocumentMut>().ok()?;
    if let Some(home) = doc.get("sqlite_home") {
        nonempty(home)?;
    }
    if let Some(providers) = doc.get("model_providers") {
        if let Some(custom) = providers
            .as_table_like()?
            .get(CC_SWITCH_CODEX_MODEL_PROVIDER_ID)
        {
            custom.as_table_like()?;
        }
    }

    let root_custom = match doc.get("model_provider") {
        Some(provider) => nonempty(provider)? == CC_SWITCH_CODEX_MODEL_PROVIDER_ID,
        None => false,
    };
    if let Some(profile) = doc.get("profile") {
        let name = nonempty(profile)?;
        let selected = doc.get("profiles")?.get(name)?.as_table_like()?;
        if let Some(provider) = selected.get("model_provider") {
            return Some(nonempty(provider)? == CC_SWITCH_CODEX_MODEL_PROVIDER_ID && root_custom);
        }
    }
    Some(root_custom)
}

/// v3.17–v3.20 官方账号走本地路由时，会话记在 `cc-switch-official` 桶下；v4 起这张表
/// 不再写、旧表被清理，这些会话恢复时报「Model provider `cc-switch-official` not found」
/// （#7948）。它们用的是官方登录、表名本就是 "OpenAI"，迁回内置 "openai" 桶后能力不变，
/// 且这个 id 永远能解析。统一会话开关开着时，随后的统一迁移会再把它们按正常流程搬进
/// custom 桶（备份里记为 openai，关开关时可精确还原），所以这里不看开关。
///
/// config.toml 一个字节都不动。当前选路或某个 profile 仍选着这个 id（用户手动修过）时
/// 不迁；state DB 打不开（WSL 路径）时不迁也不写标记，只改 jsonl 恢复时仍会报错。
pub fn maybe_migrate_codex_legacy_official_history_to_openai_bucket(
) -> Result<CodexHistoryProviderBucketMigrationOutcome, AppError> {
    let _op_guard = lock_codex_official_history_op();
    let codex_dir = get_codex_config_dir();
    let codex_dir_key = canonical_dir_string(&codex_dir);
    if crate::settings::is_codex_legacy_official_history_bucket_migrated_for_dir(&codex_dir_key) {
        return Ok(CodexHistoryProviderBucketMigrationOutcome {
            skipped_reason: Some("already_migrated".to_string()),
            ..Default::default()
        });
    }

    let config_text = read_codex_config_text().unwrap_or_default();
    if codex_config_selects_provider(&config_text, CC_SWITCH_CODEX_OFFICIAL_PROXY_PROVIDER_ID) {
        return Ok(CodexHistoryProviderBucketMigrationOutcome {
            skipped_reason: Some("legacy_route_in_use".to_string()),
            ..Default::default()
        });
    }
    if codex_state_db_paths(&codex_dir, &config_text)
        .iter()
        .any(|path| path.exists() && !codex_state_db_is_lockable(path))
    {
        return Ok(CodexHistoryProviderBucketMigrationOutcome {
            skipped_reason: Some("state_db_unlockable".to_string()),
            ..Default::default()
        });
    }

    let source_provider_ids: BTreeSet<String> =
        std::iter::once(CC_SWITCH_CODEX_OFFICIAL_PROXY_PROVIDER_ID.to_string()).collect();
    let backup_root = migration_backup_root(MIGRATION_NAME);
    let migrated_jsonl_files = migrate_codex_jsonl_files_to(
        &codex_dir,
        &source_provider_ids,
        OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID,
        &backup_root,
    )?;
    let migrated_state_rows = migrate_codex_state_dbs_to(
        &codex_dir,
        &source_provider_ids,
        OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID,
        &backup_root,
    )?;

    crate::settings::mark_codex_legacy_official_history_bucket_migrated(
        CodexLegacyOfficialHistoryBucketMigration {
            completed_at: Utc::now().to_rfc3339(),
            target_provider_id: OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID.to_string(),
            migrated_jsonl_files,
            migrated_state_rows,
            codex_config_dir: Some(codex_dir_key),
        },
    )?;

    Ok(CodexHistoryProviderBucketMigrationOutcome {
        source_provider_ids: source_provider_ids.into_iter().collect(),
        migrated_jsonl_files,
        migrated_state_rows,
        skipped_reason: None,
    })
}

/// 顶层 `model_provider` 或任一 `[profiles.*]` 的 `model_provider` 是否选着 `provider_id`。
fn codex_config_selects_provider(config_text: &str, provider_id: &str) -> bool {
    let Ok(doc) = config_text.parse::<DocumentMut>() else {
        return false;
    };
    let selects = |item: Option<&toml_edit::Item>| {
        item.and_then(|item| item.as_str())
            .is_some_and(|id| id.trim() == provider_id)
    };
    selects(doc.get("model_provider"))
        || doc
            .get("profiles")
            .and_then(|item| item.as_table_like())
            .is_some_and(|profiles| {
                profiles.iter().any(|(_, profile)| {
                    profile
                        .as_table_like()
                        .is_some_and(|profile| selects(profile.get("model_provider")))
                })
            })
}

/// 目录的规范化字符串形式，用作 marker / 备份代际的目录身份。
/// canonicalize 失败（目录尚不存在等）时退回原始路径字符串。
fn canonical_dir_string(dir: &Path) -> String {
    fs::canonicalize(dir)
        .unwrap_or_else(|_| dir.to_path_buf())
        .to_string_lossy()
        .to_string()
}

/// 在备份代际根目录写入 meta.json，记录这批备份来自哪个 Codex 目录。
/// 代际目录不存在（本轮没有任何文件被迁移）时跳过。
fn write_backup_generation_meta(backup_root: &Path, codex_dir_key: &str) -> Result<(), AppError> {
    if !backup_root.exists() {
        return Ok(());
    }
    let payload = serde_json::json!({ "codexConfigDir": codex_dir_key });
    let bytes =
        serde_json::to_vec_pretty(&payload).map_err(|e| AppError::JsonSerialize { source: e })?;
    atomic_write(&backup_root.join("meta.json"), &bytes)
}

#[derive(Debug, Clone, Default)]
pub struct CodexOfficialHistoryRestoreOutcome {
    pub restored_jsonl_files: usize,
    pub restored_state_rows: usize,
    pub skipped_reason: Option<String>,
}

/// 统一会话开关迁移备份的父目录（其下每次迁移一个时间戳代际目录）。
fn official_history_unify_backup_parent() -> PathBuf {
    get_app_config_dir()
        .join("backups")
        .join(OFFICIAL_UNIFY_MIGRATION_NAME)
}

/// 是否存在可用于还原的迁移备份（给前端决定要不要显示"恢复备份"勾选）。
/// 与 restore 的账本收集共用同一目录匹配口径：只认属于当前 Codex 目录的
/// 代际，避免切换 codex_config_dir 后弹出注定空跑的勾选。
/// 精确账本内容仍在真正还原时才解析。
pub fn has_codex_official_history_unify_backup() -> bool {
    has_official_history_unify_backup_for_dir(
        &official_history_unify_backup_parent(),
        &canonical_dir_string(&get_codex_config_dir()),
    )
}

fn has_official_history_unify_backup_for_dir(ledger_parent: &Path, codex_dir_key: &str) -> bool {
    let Ok(entries) = fs::read_dir(ledger_parent) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let generation = entry.path();
        generation.is_dir()
            && backup_generation_matches_dir(&generation, codex_dir_key)
            && (is_legacy_backup_generation(&generation)
                || has_backup_file(&generation.join("state"), |path| {
                    path.extension().is_some_and(|ext| ext == "sqlite")
                })
                || has_backup_file(
                    &generation.join("jsonl"),
                    codex_rollout_file::is_rollout_file,
                ))
    })
}

/// 新代际先写 meta，首次备份前就可能失败。只探测非空数据文件，不读取会话内容。
fn has_backup_file(root: &Path, matches: fn(&Path) -> bool) -> bool {
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        if dir.is_symlink() {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                pending.push(entry.path());
            } else if meta.is_file() && meta.len() > 0 && matches(&entry.path()) {
                return true;
            }
        }
    }
    false
}

/// 关闭统一会话开关时的可选还原：按迁移备份账本，把当时迁入共享 custom 桶的
/// 官方会话精确翻回 "openai" 桶。
///
/// 备份是唯一可信的归属证据：备份里 model_provider=="openai" 的会话必定源自
/// 官方桶。开启期间新产生的会话不在任何备份里，**永不触碰**——它们可能来自
/// 第三方，方向无法判定（产品决策：宁可留在第三方历史）。
/// 扫描全部备份代际取并集，多次开关循环后仍能还原早期迁入的会话；
/// 还原前改动目标先备份到独立的 restore 目录（保持迁移账本目录纯净），
/// 且只改写当前仍为 custom 的目标，重复执行无害。
pub fn restore_codex_official_history_from_backups(
) -> Result<CodexOfficialHistoryRestoreOutcome, AppError> {
    let _op_guard = lock_codex_official_history_op();
    // 开关已（重新）开启时拒绝还原：live 正路由 custom，把账本会话翻回
    // openai 桶等于亲手制造分裂。覆盖"关闭保存成功后用户立刻重新开启，
    // 还原排在重开迁移之后才拿到 op lock"的时序。
    if crate::settings::unify_codex_session_history() {
        return Ok(CodexOfficialHistoryRestoreOutcome {
            skipped_reason: Some("unify_toggle_on".to_string()),
            ..Default::default()
        });
    }
    let config_text = read_codex_config_text().unwrap_or_default();
    restore_codex_official_history_inner(
        &get_codex_config_dir(),
        &official_history_unify_backup_parent(),
        &migration_backup_root(OFFICIAL_UNIFY_RESTORE_BACKUP_NAME),
        &config_text,
    )
}

fn restore_codex_official_history_inner(
    codex_dir: &Path,
    ledger_parent: &Path,
    restore_backup_root: &Path,
    config_text: &str,
) -> Result<CodexOfficialHistoryRestoreOutcome, AppError> {
    let ledger = collect_official_ledger(ledger_parent, codex_dir, config_text)?;
    if ledger.session_ids.is_empty() && ledger.thread_ids.is_empty() {
        return Ok(CodexOfficialHistoryRestoreOutcome {
            skipped_reason: Some("no_backup_ledger".to_string()),
            ..Default::default()
        });
    }

    let files = collect_session_files(codex_dir)?;
    let mut restored_jsonl_files = 0;
    for file_path in files {
        if rewrite_codex_session_file_lines(&file_path, codex_dir, restore_backup_root, |line| {
            rewrite_codex_session_meta_line_for_restore(line, &ledger.session_ids)
        })? {
            restored_jsonl_files += 1;
        }
    }

    let mut restored_state_rows = 0;
    for (db_path, official_thread_ids) in ledger.thread_ids {
        if !codex_state_db_is_lockable(&db_path) {
            continue;
        }
        restored_state_rows += restore_codex_state_db_official_threads(
            &db_path,
            codex_dir,
            &official_thread_ids,
            restore_backup_root,
        )?;
    }

    if restored_jsonl_files == 0 && restored_state_rows == 0 {
        // 账本非空但没有任何"当前仍为 custom"的目标（如重复还原）：
        // 以 reason 告知前端，避免误报"已还原 0 项"为成功。
        return Ok(CodexOfficialHistoryRestoreOutcome {
            skipped_reason: Some("nothing_to_restore".to_string()),
            ..Default::default()
        });
    }

    Ok(CodexOfficialHistoryRestoreOutcome {
        restored_jsonl_files,
        restored_state_rows,
        skipped_reason: None,
    })
}

#[derive(Default)]
struct OfficialLedger {
    session_ids: HashSet<String>,
    thread_ids: BTreeMap<PathBuf, BTreeSet<String>>,
}

/// 从备份代际收集官方会话账本：jsonl 备份里 session_meta 为 "openai" 的
/// 会话 id + state DB 备份里 model_provider 为 "openai" 的 thread id。
/// 只采纳 meta.json 目录与当前 Codex 目录一致的代际，避免切换
/// codex_config_dir 后拿旧目录的账本作用到新目录。
/// 还原操作自身的备份（restore 目录）天然不会混入：那些副本里的 id 都是
/// custom，解析后贡献为空。
fn collect_official_ledger(
    ledger_parent: &Path,
    codex_dir: &Path,
    config_text: &str,
) -> Result<OfficialLedger, AppError> {
    let mut ledger = OfficialLedger::default();
    let entries = match fs::read_dir(ledger_parent) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ledger),
        Err(e) => return Err(AppError::io(ledger_parent, e)),
    };
    // 自动迁移和早期备份使用配置原路径，单次授权使用规范路径。sqlite_home
    // 在两种路径下可能分别存为相对路径和 external/<hash>，只认对应库的备份。
    let codex_dir_key = canonical_dir_string(codex_dir);
    let mut db_keys = BTreeSet::new();
    let mut legacy_db_keys = BTreeSet::new();
    for db in codex_state_db_paths(codex_dir, config_text) {
        for base in [codex_dir, Path::new(&codex_dir_key)] {
            db_keys.insert((db.clone(), relative_backup_path(&db, base)));
            if let Some(key) = legacy_normalized_state_key(&db, base) {
                legacy_db_keys.insert((db.clone(), key));
            }
        }
    }
    for entry in entries {
        let entry = entry.map_err(|e| AppError::io(ledger_parent, e))?;
        let generation = entry.path();
        if !entry
            .file_type()
            .map_err(|e| AppError::io(&generation, e))?
            .is_dir()
            || !backup_generation_matches_dir(&generation, &codex_dir_key)
        {
            continue;
        }
        let mut backup_files = Vec::new();
        collect_jsonl_files(&generation.join("jsonl"), &mut backup_files, 0, 10)?;
        for backup_file in backup_files {
            collect_official_session_ids_from_backup(&backup_file, &mut ledger.session_ids);
        }
        let legacy_keys = legacy_db_keys.iter().filter(|(_, key)| {
            if !is_legacy_backup_generation(&generation) {
                return false;
            }
            // 旧相对路径不能经软链接或目录联接指向主库或备份目录之外。
            let Ok(root) = fs::canonicalize(&generation) else {
                return false;
            };
            let expected = root.join("state").join(key);
            fs::canonicalize(&expected).is_ok_and(|actual| actual == expected)
        });
        for (db, key) in db_keys.iter().chain(legacy_keys) {
            let backup = generation.join("state").join(key);
            if !backup.is_file() {
                continue;
            }
            if let Ok(ids) = official_thread_ids_from_backup(&backup) {
                if !ids.is_empty() {
                    ledger.thread_ids.entry(db.clone()).or_default().extend(ids);
                }
            }
        }
    }
    Ok(ledger)
}

/// 仅早期纯时间戳目录兼容缺失或不可读的 meta，带 UUID 的代际必须能确认来源。
fn is_legacy_backup_generation(generation: &Path) -> bool {
    generation
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.len() == 15 && chrono::NaiveDateTime::parse_from_str(name, "%Y%m%d_%H%M%S").is_ok()
        })
}

fn backup_generation_matches_dir(generation: &Path, codex_dir_key: &str) -> bool {
    let meta = fs::read(generation.join("meta.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    match meta
        .as_ref()
        .and_then(|value| value["codexConfigDir"].as_str())
    {
        Some(dir) => dir == codex_dir_key,
        None => is_legacy_backup_generation(generation),
    }
}

fn collect_official_session_ids_from_backup(path: &Path, session_ids: &mut HashSet<String>) {
    let Ok(content) = codex_rollout_file::read_to_string(path) else {
        log::debug!("Failed to read unify backup file {}", path.display());
        return;
    };
    for line in content.lines() {
        if !line.contains("\"session_meta\"") || !line.contains("\"model_provider\"") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value.get("type").and_then(Value::as_str) != Some("session_meta") {
            continue;
        }
        let Some(payload) = value.get("payload") else {
            continue;
        };
        if payload.get("model_provider").and_then(Value::as_str)
            != Some(OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID)
        {
            continue;
        }
        if let Some(session_id) = restorable_session_id(payload) {
            session_ids.insert(session_id.to_string());
        }
    }
}

fn official_thread_ids_from_backup(db_path: &Path) -> rusqlite::Result<Vec<String>> {
    let conn = Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut stmt =
        conn.prepare("SELECT id FROM threads WHERE model_provider = ?1 AND typeof(id) = 'text'")?;
    let rows = stmt.query_map([OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID], |row| row.get(0))?;
    rows.collect()
}

fn rewrite_codex_session_meta_line_for_restore(
    line: &str,
    official_session_ids: &HashSet<String>,
) -> Option<String> {
    if !line.contains("\"session_meta\"") || !line.contains("\"model_provider\"") {
        return None;
    }
    let mut value: Value = serde_json::from_str(line).ok()?;
    if value.get("type").and_then(Value::as_str) != Some("session_meta") {
        return None;
    }
    let payload = value.get_mut("payload")?.as_object_mut()?;
    if payload.get("model_provider")?.as_str()? != CC_SWITCH_CODEX_MODEL_PROVIDER_ID {
        return None;
    }
    let session_id = payload.get("id")?.as_str()?;
    if !official_session_ids.contains(session_id) {
        return None;
    }
    payload.insert(
        "model_provider".to_string(),
        Value::String(OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID.to_string()),
    );
    serde_json::to_string(&value).ok()
}

fn restore_codex_state_db_official_threads(
    db_path: &Path,
    codex_dir: &Path,
    official_thread_ids: &BTreeSet<String>,
    backup_root: &Path,
) -> Result<usize, AppError> {
    if !db_path.exists() || official_thread_ids.is_empty() {
        return Ok(0);
    }

    let mut conn = Connection::open(db_path)
        .map_err(|e| AppError::Database(format!("打开 Codex state DB 失败: {e}")))?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| AppError::Database(format!("设置 Codex state DB busy_timeout 失败: {e}")))?;

    if !Database::table_exists(&conn, "threads")?
        || !Database::has_column(&conn, "threads", "model_provider")?
    {
        return Ok(0);
    }

    let ids: Vec<&String> = official_thread_ids.iter().collect();
    let mut matching_rows: i64 = 0;
    for chunk in ids.chunks(STATE_DB_ID_CHUNK) {
        let placeholders = placeholders(chunk.len());
        let count_sql = format!(
            "SELECT COUNT(*) FROM threads WHERE model_provider = ? AND id IN ({placeholders})"
        );
        let mut values = Vec::with_capacity(chunk.len() + 1);
        values.push(CC_SWITCH_CODEX_MODEL_PROVIDER_ID.to_string());
        values.extend(chunk.iter().map(|id| (*id).clone()));
        let count: i64 = conn
            .query_row(&count_sql, params_from_iter(values.iter()), |row| {
                row.get(0)
            })
            .map_err(|e| AppError::Database(format!("统计 Codex state DB 待还原行失败: {e}")))?;
        matching_rows += count;
    }
    if matching_rows == 0 {
        return Ok(0);
    }

    backup_codex_state_db(db_path, codex_dir, backup_root, &conn)?;

    update_backed_up_threads(
        &mut conn,
        &ids,
        CC_SWITCH_CODEX_MODEL_PROVIDER_ID,
        OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID,
    )
}

fn update_backed_up_threads(
    conn: &mut Connection,
    ids: &[&String],
    source: &str,
    target: &str,
) -> Result<usize, AppError> {
    let tx = conn
        .transaction()
        .map_err(|e| AppError::Database(format!("开启 Codex state DB 事务失败: {e}")))?;
    let mut changed = 0;
    for chunk in ids.chunks(STATE_DB_ID_CHUNK) {
        let placeholders = placeholders(chunk.len());
        let update_sql = format!(
            "UPDATE threads SET model_provider = ? WHERE model_provider = ? AND id IN ({placeholders})"
        );
        let values = [target, source]
            .into_iter()
            .chain(chunk.iter().map(|id| id.as_str()));
        changed += tx
            .execute(&update_sql, params_from_iter(values))
            .map_err(|e| AppError::Database(format!("更新 Codex state DB provider 失败: {e}")))?;
    }
    tx.commit()
        .map_err(|e| AppError::Database(format!("提交 Codex state DB 事务失败: {e}")))?;
    Ok(changed)
}

fn migrate_codex_provider_templates_to_custom(
    db: &Database,
    backup_root: &Path,
) -> Result<CodexProviderTemplateBucketMigrationOutcome, AppError> {
    let providers = db.get_all_providers(&AppType::Codex)?;
    let mut migrated_provider_ids = Vec::new();

    for (_, provider) in providers {
        if provider.has_official_category()
            || is_official_seed_id(&provider.id)
            || provider.is_codex_oauth()
        {
            continue;
        }

        let Some(config_text) = provider
            .settings_config
            .get("config")
            .and_then(|value| value.as_str())
        else {
            continue;
        };

        let Some(migrated_config_text) = migrate_provider_config_template_to_custom(config_text)?
        else {
            continue;
        };

        let mut settings = provider.settings_config.clone();
        let Some(obj) = settings.as_object_mut() else {
            log::warn!(
                "Skipping Codex provider template migration for {}: settings_config is not an object",
                provider.id
            );
            continue;
        };
        backup_provider_settings_config(&provider.id, &provider.settings_config, backup_root)?;
        obj.insert("config".to_string(), Value::String(migrated_config_text));
        db.update_provider_settings_config(&AppType::Codex, &provider.id, &settings)?;
        migrated_provider_ids.push(provider.id);
    }

    Ok(CodexProviderTemplateBucketMigrationOutcome {
        migrated_provider_ids,
        skipped_reason: None,
    })
}

fn collect_source_model_provider_ids(db: &Database) -> Result<BTreeSet<String>, AppError> {
    let providers = db.get_all_providers(&AppType::Codex)?;
    let mut ids = BTreeSet::new();

    for provider in providers.values() {
        if provider.has_official_category()
            || is_official_seed_id(&provider.id)
            || provider.is_codex_oauth()
        {
            continue;
        }

        insert_known_cc_switch_legacy_source_id(&mut ids, &provider.id);

        let Some(config_text) = provider
            .settings_config
            .get("config")
            .and_then(|value| value.as_str())
        else {
            continue;
        };

        for provider_id in trusted_legacy_codex_model_provider_ids_from_config(config_text) {
            insert_known_cc_switch_legacy_source_id(&mut ids, &provider_id);
        }
        if let Some(provider_id) =
            legacy_codex_model_provider_id_from_normalized_config(config_text)
        {
            insert_known_cc_switch_legacy_source_id(&mut ids, &provider_id);
        }
    }

    Ok(ids)
}

fn insert_known_cc_switch_legacy_source_id(ids: &mut BTreeSet<String>, provider_id: &str) {
    let trimmed = provider_id.trim();
    if is_known_cc_switch_legacy_codex_model_provider_id(trimmed) {
        ids.insert(trimmed.to_string());
    }
}

fn migration_backup_root(migration_name: &str) -> PathBuf {
    get_app_config_dir()
        .join("backups")
        .join(migration_name)
        .join(Local::now().format("%Y%m%d_%H%M%S").to_string())
}

fn is_known_cc_switch_legacy_codex_model_provider_id(provider_id: &str) -> bool {
    CC_SWITCH_LEGACY_CODEX_MODEL_PROVIDER_IDS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(provider_id))
}

fn legacy_codex_model_provider_id_from_normalized_config(config_text: &str) -> Option<String> {
    let doc = config_text.parse::<DocumentMut>().ok()?;
    let provider_id = doc
        .get("model_provider")
        .and_then(|item| item.as_str())
        .map(str::trim)?;
    if provider_id != CC_SWITCH_CODEX_MODEL_PROVIDER_ID
        && provider_id != LEGACY_CC_SWITCH_CODEX_MODEL_PROVIDER_ID
    {
        return None;
    }

    let name = doc
        .get("model_providers")
        .and_then(|item| item.as_table())
        .and_then(|table| table.get(provider_id))
        .and_then(|item| item.as_table())
        .and_then(|table| table.get("name"))
        .and_then(|item| item.as_str())?
        .trim();

    normalized_legacy_codex_provider_name(name).map(str::to_string)
}

fn normalized_legacy_codex_provider_name(name: &str) -> Option<&'static str> {
    if is_known_cc_switch_legacy_codex_model_provider_id(name) {
        return CC_SWITCH_LEGACY_CODEX_MODEL_PROVIDER_IDS
            .iter()
            .copied()
            .find(|known| known.eq_ignore_ascii_case(name));
    }

    match name {
        "E-FlowCode" => Some("eflowcode"),
        "PIPELLM" => Some("pipellm"),
        _ => None,
    }
}

fn trusted_legacy_codex_model_provider_ids_from_config(config_text: &str) -> BTreeSet<String> {
    let Ok(doc) = config_text.parse::<DocumentMut>() else {
        return BTreeSet::new();
    };

    trusted_legacy_codex_model_provider_ids_from_doc(&doc)
}

fn trusted_legacy_codex_model_provider_ids_from_doc(doc: &DocumentMut) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    insert_trusted_legacy_config_model_provider_id(&mut ids, doc, doc.get("model_provider"));

    if let Some(profiles) = doc.get("profiles").and_then(|item| item.as_table_like()) {
        for (_, profile_item) in profiles.iter() {
            if let Some(profile_table) = profile_item.as_table_like() {
                insert_trusted_legacy_config_model_provider_id(
                    &mut ids,
                    doc,
                    profile_table.get("model_provider"),
                );
            }
        }
    }

    ids
}

fn insert_trusted_legacy_config_model_provider_id(
    ids: &mut BTreeSet<String>,
    doc: &DocumentMut,
    item: Option<&toml_edit::Item>,
) {
    let Some(provider_id) = item.and_then(|item| item.as_str()).map(str::trim) else {
        return;
    };
    if provider_id.is_empty()
        || !is_known_cc_switch_legacy_codex_model_provider_id(provider_id)
        || !config_defines_model_provider(doc, provider_id)
    {
        return;
    }
    ids.insert(provider_id.to_string());
}

fn config_defines_model_provider(doc: &DocumentMut, provider_id: &str) -> bool {
    doc.get("model_providers")
        .and_then(|item| item.as_table())
        .and_then(|table| table.get(provider_id))
        .and_then(|item| item.as_table())
        .is_some()
}

fn migrate_provider_config_template_to_custom(
    config_text: &str,
) -> Result<Option<String>, AppError> {
    if config_text.trim().is_empty() {
        return Ok(None);
    }

    let mut doc = config_text
        .parse::<DocumentMut>()
        .map_err(|e| AppError::Message(format!("Invalid Codex config.toml: {e}")))?;

    let source_provider_ids = trusted_legacy_codex_model_provider_ids_from_doc(&doc);
    if source_provider_ids.is_empty() {
        return Ok(None);
    }

    let active_provider_id = doc
        .get("model_provider")
        .and_then(|item| item.as_str())
        .map(str::trim)
        .filter(|provider_id| !provider_id.is_empty())
        .map(str::to_string);

    let custom_table_exists =
        config_defines_model_provider(&doc, CC_SWITCH_CODEX_MODEL_PROVIDER_ID);
    let source_provider_id_to_move = active_provider_id
        .as_deref()
        .filter(|provider_id| source_provider_ids.contains(*provider_id))
        .map(str::to_string)
        .or_else(|| {
            if custom_table_exists {
                None
            } else {
                source_provider_ids.iter().next().cloned()
            }
        });

    let mut changed = false;

    if let Some(source_provider_id) = source_provider_id_to_move {
        let Some(model_providers) = doc
            .get_mut("model_providers")
            .and_then(|item| item.as_table_mut())
        else {
            return Ok(None);
        };

        let Some(provider_table) = model_providers.remove(source_provider_id.as_str()) else {
            return Ok(None);
        };
        model_providers[CC_SWITCH_CODEX_MODEL_PROVIDER_ID] = provider_table;
        changed = true;
    }

    if active_provider_id
        .as_deref()
        .is_some_and(|provider_id| source_provider_ids.contains(provider_id))
    {
        doc["model_provider"] = toml_edit::value(CC_SWITCH_CODEX_MODEL_PROVIDER_ID);
        changed = true;
    }

    for source_provider_id in source_provider_ids {
        if rewrite_legacy_provider_profile_refs(&mut doc, source_provider_id.as_str()) {
            changed = true;
        }
    }

    if changed {
        Ok(Some(doc.to_string()))
    } else {
        Ok(None)
    }
}

fn rewrite_legacy_provider_profile_refs(doc: &mut DocumentMut, source_provider_id: &str) -> bool {
    let Some(profiles) = doc
        .get_mut("profiles")
        .and_then(|item| item.as_table_like_mut())
    else {
        return false;
    };

    let mut changed = false;
    let profile_keys: Vec<String> = profiles.iter().map(|(key, _)| key.to_string()).collect();
    for profile_key in profile_keys {
        let Some(profile_table) = profiles
            .get_mut(&profile_key)
            .and_then(|item| item.as_table_like_mut())
        else {
            continue;
        };

        let references_legacy = profile_table
            .get("model_provider")
            .and_then(|item| item.as_str())
            == Some(source_provider_id);
        if references_legacy {
            profile_table.insert(
                "model_provider",
                toml_edit::value(CC_SWITCH_CODEX_MODEL_PROVIDER_ID),
            );
            changed = true;
        }
    }
    changed
}

fn migrate_codex_jsonl_files(
    codex_dir: &Path,
    source_provider_ids: &BTreeSet<String>,
    backup_root: &Path,
) -> Result<usize, AppError> {
    migrate_codex_jsonl_files_to(
        codex_dir,
        source_provider_ids,
        CC_SWITCH_CODEX_MODEL_PROVIDER_ID,
        backup_root,
    )
}

fn migrate_codex_jsonl_files_to(
    codex_dir: &Path,
    source_provider_ids: &BTreeSet<String>,
    target_provider_id: &str,
    backup_root: &Path,
) -> Result<usize, AppError> {
    let files = collect_session_files(codex_dir)?;

    let source_provider_ids: HashSet<String> = source_provider_ids.iter().cloned().collect();
    let mut migrated = 0;
    for file_path in files {
        if rewrite_codex_session_file_lines(&file_path, codex_dir, backup_root, |line| {
            rewrite_codex_session_meta_line(line, &source_provider_ids, target_provider_id)
        })? {
            migrated += 1;
        }
    }
    Ok(migrated)
}

// Finish both walks before rewriting anything. A missing optional root is normal,
// but an incomplete walk must leave the index available for a later retry.
fn collect_session_files(dir: &Path) -> Result<Vec<PathBuf>, AppError> {
    let mut files = Vec::new();
    collect_jsonl_files(&dir.join("sessions"), &mut files, 0, 8)?;
    collect_jsonl_files(&dir.join("archived_sessions"), &mut files, 0, 4)?;
    Ok(files)
}

fn collect_jsonl_files(
    dir: &Path,
    files: &mut Vec<PathBuf>,
    depth: u8,
    max_depth: u8,
) -> Result<(), AppError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_symlink() => return Ok(()),
        Ok(_) => {}
        Err(e) if depth == 0 && e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(AppError::io(dir, e)),
    }
    for entry in fs::read_dir(dir).map_err(|e| AppError::io(dir, e))? {
        let entry = entry.map_err(|e| AppError::io(dir, e))?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| AppError::io(&path, e))?;
        if kind.is_dir() && depth < max_depth {
            collect_jsonl_files(&path, files, depth + 1, max_depth)?;
        } else if kind.is_file() && codex_rollout_file::is_rollout_file(&path) {
            files.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
fn rewrite_codex_session_file_for_provider_bucket(
    path: &Path,
    codex_dir: &Path,
    source_provider_ids: &HashSet<String>,
    backup_root: &Path,
) -> Result<bool, AppError> {
    rewrite_codex_session_file_lines(path, codex_dir, backup_root, |line| {
        rewrite_codex_session_meta_line(
            line,
            source_provider_ids,
            CC_SWITCH_CODEX_MODEL_PROVIDER_ID,
        )
    })
}

fn rewrite_codex_session_file_lines(
    path: &Path,
    codex_dir: &Path,
    backup_root: &Path,
    rewrite_line: impl Fn(&str) -> Option<String>,
) -> Result<bool, AppError> {
    let (source, content) = HistorySource::read(path).map_err(|e| AppError::io(path, e))?;
    let mut rewritten = String::with_capacity(content.len());
    let mut changed = false;
    for segment in content.split_inclusive('\n') {
        let (line, newline) = segment
            .strip_suffix('\n')
            .map(|line| (line, "\n"))
            .unwrap_or((segment, ""));
        if let Some(next_line) = rewrite_line(line) {
            rewritten.push_str(&next_line);
            changed = true;
        } else {
            rewritten.push_str(line);
        }
        rewritten.push_str(newline);
    }

    if !changed {
        return Ok(false);
    }

    // Reverted rollouts can have a different ID in the filename. Only native thread UUIDs
    // from session_meta are valid lock names, never raw IDs from imported files.
    let threads = content
        .lines()
        .filter(|line| line.contains("\"session_meta\""))
        .filter_map(|line| {
            let row: Value = serde_json::from_str(line).ok()?;
            if row["type"] != "session_meta" {
                return None;
            }
            uuid::Uuid::try_parse(row["payload"]["id"].as_str()?).ok()
        })
        .collect();
    let publication =
        HistoryPublication::acquire(codex_dir, &threads).map_err(|e| AppError::io(path, e))?;
    source.verify(path).map_err(|e| AppError::io(path, e))?;
    backup_codex_jsonl_file(path, codex_dir, backup_root)?;
    #[cfg(test)]
    if let Some(after_backup) = tests::AFTER_HISTORY_BACKUP.take() {
        after_backup(codex_dir);
    }
    publication.verify().map_err(|e| AppError::io(path, e))?;
    source.verify(path).map_err(|e| AppError::io(path, e))?;
    codex_rollout_file::write_rollout(path, rewritten.as_bytes())?;
    Ok(true)
}

fn restorable_session_id(payload: &Value) -> Option<&str> {
    payload
        .get("id")?
        .as_str()
        .filter(|id| !id.trim().is_empty())
}

fn rewrite_codex_session_meta_line(
    line: &str,
    source_provider_ids: &HashSet<String>,
    target_provider_id: &str,
) -> Option<String> {
    if !line.contains("\"session_meta\"") || !line.contains("\"model_provider\"") {
        return None;
    }

    let mut value: Value = serde_json::from_str(line).ok()?;
    if value.get("type").and_then(Value::as_str) != Some("session_meta") {
        return None;
    }

    let payload = value.get_mut("payload")?;
    let current_provider = payload.get("model_provider")?.as_str()?;
    if !source_provider_ids.contains(current_provider) {
        return None;
    }
    if current_provider == OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID
        && target_provider_id == CC_SWITCH_CODEX_MODEL_PROVIDER_ID
    {
        restorable_session_id(payload)?;
    }

    payload.as_object_mut()?.insert(
        "model_provider".to_string(),
        Value::String(target_provider_id.to_string()),
    );
    serde_json::to_string(&value).ok()
}

fn migrate_codex_state_dbs(
    codex_dir: &Path,
    source_provider_ids: &BTreeSet<String>,
    backup_root: &Path,
) -> Result<usize, AppError> {
    migrate_codex_state_dbs_to(
        codex_dir,
        source_provider_ids,
        CC_SWITCH_CODEX_MODEL_PROVIDER_ID,
        backup_root,
    )
}

fn migrate_codex_state_dbs_to(
    codex_dir: &Path,
    source_provider_ids: &BTreeSet<String>,
    target_provider_id: &str,
    backup_root: &Path,
) -> Result<usize, AppError> {
    let config_text = read_codex_config_text().unwrap_or_default();
    migrate_state_at(
        codex_dir,
        &config_text,
        source_provider_ids,
        target_provider_id,
        backup_root,
    )
}

fn migrate_state_at(
    codex_dir: &Path,
    config_text: &str,
    source_provider_ids: &BTreeSet<String>,
    target_provider_id: &str,
    backup_root: &Path,
) -> Result<usize, AppError> {
    let mut migrated = 0;
    for db_path in codex_state_db_paths(codex_dir, config_text) {
        if !codex_state_db_is_lockable(&db_path) {
            continue;
        }
        migrated += migrate_codex_state_db_provider_bucket_to(
            &db_path,
            codex_dir,
            source_provider_ids,
            target_provider_id,
            backup_root,
        )?;
    }
    Ok(migrated)
}

#[cfg(test)]
fn migrate_codex_state_db_provider_bucket(
    db_path: &Path,
    codex_dir: &Path,
    source_provider_ids: &BTreeSet<String>,
    backup_root: &Path,
) -> Result<usize, AppError> {
    migrate_codex_state_db_provider_bucket_to(
        db_path,
        codex_dir,
        source_provider_ids,
        CC_SWITCH_CODEX_MODEL_PROVIDER_ID,
        backup_root,
    )
}

fn migrate_codex_state_db_provider_bucket_to(
    db_path: &Path,
    codex_dir: &Path,
    source_provider_ids: &BTreeSet<String>,
    target_provider_id: &str,
    backup_root: &Path,
) -> Result<usize, AppError> {
    if !db_path.exists() || source_provider_ids.is_empty() {
        return Ok(0);
    }

    let mut conn = Connection::open(db_path)
        .map_err(|e| AppError::Database(format!("打开 Codex state DB 失败: {e}")))?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| AppError::Database(format!("设置 Codex state DB busy_timeout 失败: {e}")))?;

    if !Database::table_exists(&conn, "threads")?
        || !Database::has_column(&conn, "threads", "model_provider")?
    {
        return Ok(0);
    }

    let placeholders = placeholders(source_provider_ids.len());
    let count_sql =
        format!("SELECT COUNT(*) FROM threads WHERE model_provider IN ({placeholders})");
    let matching_rows: i64 = conn
        .query_row(
            &count_sql,
            params_from_iter(source_provider_ids.iter()),
            |row| row.get(0),
        )
        .map_err(|e| AppError::Database(format!("统计 Codex state DB 待迁移行失败: {e}")))?;
    if matching_rows == 0 {
        return Ok(0);
    }

    let backup = backup_codex_state_db(db_path, codex_dir, backup_root, &conn)?;
    if target_provider_id == CC_SWITCH_CODEX_MODEL_PROVIDER_ID
        && source_provider_ids.len() == 1
        && source_provider_ids.contains(OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID)
    {
        // Codex 可能在备份和写入之间提交新会话。只改备份快照中的官方线程，
        // 并在事务中再次核对当前 provider，避免让新写入的行失去还原依据。
        let backed_up = official_thread_ids_from_backup(&backup)
            .map_err(|e| AppError::Database(format!("读取 Codex state DB 备份失败: {e}")))?;
        let ids: Vec<_> = backed_up.iter().collect();
        return update_backed_up_threads(
            &mut conn,
            &ids,
            OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID,
            target_provider_id,
        );
    }

    let update_sql =
        format!("UPDATE threads SET model_provider = ? WHERE model_provider IN ({placeholders})");
    let mut values = Vec::with_capacity(source_provider_ids.len() + 1);
    values.push(target_provider_id.to_string());
    values.extend(source_provider_ids.iter().cloned());
    let tx = conn
        .transaction()
        .map_err(|e| AppError::Database(format!("开启 Codex state DB 迁移事务失败: {e}")))?;
    let changed = tx
        .execute(&update_sql, params_from_iter(values.iter()))
        .map_err(|e| AppError::Database(format!("迁移 Codex state DB provider 失败: {e}")))?;
    tx.commit()
        .map_err(|e| AppError::Database(format!("提交 Codex state DB 迁移事务失败: {e}")))?;
    Ok(changed)
}

fn placeholders(count: usize) -> String {
    std::iter::repeat_n("?", count)
        .collect::<Vec<_>>()
        .join(", ")
}

fn backup_codex_jsonl_file(
    path: &Path,
    codex_dir: &Path,
    backup_root: &Path,
) -> Result<(), AppError> {
    let backup_path = backup_root
        .join("jsonl")
        .join(relative_backup_path(path, codex_dir));
    copy_existing_file(path, &backup_path)
}

fn backup_codex_state_db(
    db_path: &Path,
    codex_dir: &Path,
    backup_root: &Path,
    source_conn: &Connection,
) -> Result<PathBuf, AppError> {
    let backup_path = backup_root
        .join("state")
        .join(relative_backup_path(db_path, codex_dir));
    if let Some(parent) = backup_path.parent() {
        fs::create_dir_all(parent).map_err(|e| AppError::io(parent, e))?;
    }

    let mut backup_conn = Connection::open(&backup_path)
        .map_err(|e| AppError::Database(format!("创建 Codex state DB 备份失败: {e}")))?;
    let backup = Backup::new(source_conn, &mut backup_conn)
        .map_err(|e| AppError::Database(format!("初始化 Codex state DB 备份失败: {e}")))?;
    // 一步拷完（rusqlite 不收 -1，用 c_int::MAX 等价）：Codex 的 state DB 是 WAL 库，
    // 备份只占一个读快照，不挡 Codex 写；原先每步 5 页、歇 25ms，42MB 的库要拷一分半，
    // 迁入 / 还原都得干等。碰上锁（Busy/Locked）时 run_to_completion 会歇一下再试。
    backup
        .run_to_completion(std::ffi::c_int::MAX, Duration::from_millis(50), None)
        .map_err(|e| AppError::Database(format!("写入 Codex state DB 备份失败: {e}")))?;
    Ok(backup_path)
}

fn backup_provider_settings_config(
    provider_id: &str,
    settings_config: &Value,
    backup_root: &Path,
) -> Result<(), AppError> {
    let backup_path = backup_root
        .join("providers")
        .join(provider_settings_backup_filename(provider_id));
    if let Some(parent) = backup_path.parent() {
        fs::create_dir_all(parent).map_err(|e| AppError::io(parent, e))?;
    }

    let payload = serde_json::json!({
        "providerId": provider_id,
        "settingsConfig": settings_config,
    });
    let bytes =
        serde_json::to_vec_pretty(&payload).map_err(|e| AppError::JsonSerialize { source: e })?;
    atomic_write(&backup_path, &bytes)
}

fn provider_settings_backup_filename(provider_id: &str) -> String {
    let safe_id: String = provider_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let safe_id = if safe_id.is_empty() {
        "provider".to_string()
    } else {
        safe_id
    };
    // Keep the hash stable across processes while avoiding collisions after sanitization.
    let digest = Sha256::digest(provider_id.as_bytes());
    let hash = digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("{hash}-{safe_id}.settings_config.json")
}

fn copy_existing_file(source: &Path, target: &Path) -> Result<(), AppError> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| AppError::io(parent, e))?;
    }
    copy_file(source, target)
}

/// 旧版写入时由文件系统折叠 cache/../db 之类的路径。仅在读取时重建安全的
/// 子目录键，遇到越出 state 的 ".." 或最终落在主库位置时放弃。
fn legacy_normalized_state_key(db: &Path, root: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut key = PathBuf::new();
    let mut folded = false;
    for part in db.strip_prefix(root).ok()?.components() {
        match part {
            Component::Normal(name) => key.push(name),
            Component::CurDir => continue,
            Component::ParentDir if key.pop() => folded = true,
            _ => return None,
        }
    }
    (folded && key.components().count() > 1).then_some(key)
}

fn relative_backup_path(path: &Path, root: &Path) -> PathBuf {
    if let Ok(relative) = path.strip_prefix(root) {
        // sqlite_home 可含 ".."。保留父目录分量会让外部库覆盖同代际的主库备份。
        if !relative
            .components()
            .any(|part| part == std::path::Component::ParentDir)
        {
            return relative.to_path_buf();
        }
    }

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    let hash = hasher.finish();
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    PathBuf::from("external").join(format!("{hash:016x}-{file_name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex_state_db::CODEX_STATE_DB_FILENAME;
    use crate::provider::Provider;
    use crate::test_support::TestHome;
    use serial_test::serial;
    use std::ffi::OsString;
    use tempfile::tempdir;

    struct EnvVarGuard {
        key: &'static str,
        previous: Option<OsString>,
    }

    impl EnvVarGuard {
        fn set(key: &'static str, value: &Path) -> Self {
            let previous = std::env::var_os(key);
            std::env::set_var(key, value);
            Self { key, previous }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            if let Some(previous) = &self.previous {
                std::env::set_var(self.key, previous);
            } else {
                std::env::remove_var(self.key);
            }
        }
    }

    fn source_ids(values: &[&str]) -> BTreeSet<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn detects_custom_routed_codex_config_for_unify_gate() {
        // 注入产物（官方 + 统一开关）
        assert!(codex_config_text_routes_custom(
            r#"model_provider = "custom"

[model_providers.custom]
name = "OpenAI"
requires_openai_auth = true
supports_websockets = true
wire_api = "responses"
"#
        ));
        // 第三方供应商的常规 custom 路由（带 base_url）同样算已统一
        assert!(codex_config_text_routes_custom(
            r#"model_provider = "custom"

[model_providers.custom]
name = "AIHubMix"
base_url = "https://aihubmix.example/v1"
"#
        ));
        // 注入被拒的形态：显式 openai 路由 / 无 model_provider（接管期间、空配置）
        assert!(!codex_config_text_routes_custom(
            "model_provider = \"openai\"\n"
        ));
        assert!(!codex_config_text_routes_custom(
            "base_url = \"http://127.0.0.1:15721/codex\"\n"
        ));
        assert!(!codex_config_text_routes_custom(""));
        assert!(!codex_config_text_routes_custom("not toml ["));
    }

    fn migrate_provider_templates_for_test(
        db: &Database,
    ) -> (
        CodexProviderTemplateBucketMigrationOutcome,
        tempfile::TempDir,
    ) {
        let backup_dir = tempdir().expect("backup dir");
        let outcome = migrate_codex_provider_templates_to_custom(db, backup_dir.path())
            .expect("migrate template");
        (outcome, backup_dir)
    }

    #[test]
    fn simulates_local_codex_provider_bucket_migration_end_to_end() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let dir = tempdir().expect("tempdir");
        let codex_dir = dir.path().join(".codex");
        let backup_root = dir.path().join("backup");
        fs::create_dir_all(&codex_dir).expect("create codex dir");

        let db = Database::memory().expect("memory db");
        let providers = [
            Provider::with_id(
                "rightcode".to_string(),
                "RightCode".to_string(),
                serde_json::json!({
                    "auth": {},
                    "config": r#"model_provider = "aihubmix"

[model_providers.aihubmix]
name = "AIHubMix"
base_url = "https://aihubmix.example/v1"
"#
                }),
                None,
            ),
            Provider::with_id(
                "legacy-ccswitch".to_string(),
                "Legacy CC Switch".to_string(),
                serde_json::json!({
                    "auth": {},
                    "config": r#"model_provider = "ccswitch"

[model_providers.ccswitch]
name = "AIHubMix"
base_url = "https://aihubmix.example/v1"
"#
                }),
                None,
            ),
            Provider::with_id(
                "normalized-aihubmix".to_string(),
                "Already Normalized".to_string(),
                serde_json::json!({
                    "auth": {},
                    "config": r#"model_provider = "custom"

[model_providers.custom]
name = "AIHubMix"
base_url = "https://aihubmix.example/v1"
"#
                }),
                None,
            ),
            Provider::with_id(
                "manual-relay".to_string(),
                "Manual Relay".to_string(),
                serde_json::json!({
                    "auth": {},
                    "config": r#"model_provider = "my-private-relay"

[model_providers.my-private-relay]
name = "Manual Relay"
base_url = "http://localhost:8080/v1"
"#
                }),
                None,
            ),
            Provider::with_id(
                "custom-openai".to_string(),
                "Custom OpenAI".to_string(),
                serde_json::json!({
                    "auth": {},
                    "config": r#"model_provider = "openai"

[model_providers.openai]
name = "Custom OpenAI"
base_url = "https://proxy.example/v1"
"#
                }),
                None,
            ),
        ];
        for provider in providers {
            db.save_provider(&AppType::Codex, &provider)
                .expect("save provider");
        }

        let mut official = Provider::with_id(
            "codex-official".to_string(),
            "OpenAI Official".to_string(),
            serde_json::json!({"auth": {}, "config": "model_provider = \"openai\""}),
            None,
        );
        official.category = Some("official".to_string());
        db.save_provider(&AppType::Codex, &official)
            .expect("save official");

        let source_provider_ids = collect_source_model_provider_ids(&db).expect("collect ids");
        assert_eq!(
            source_provider_ids,
            source_ids(&["aihubmix", "ccswitch", "rightcode"])
        );

        let session_dir = codex_dir.join("sessions/2026/05/28");
        fs::create_dir_all(&session_dir).expect("create session dir");
        let session_path = session_dir.join("local-sim.jsonl");
        fs::write(
            &session_path,
            concat!(
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\",\"model_provider\":\"rightcode\"}}\n",
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s2\",\"model_provider\":\"aihubmix\"}}\n",
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s3\",\"model_provider\":\"ccswitch\"}}\n",
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s4\",\"model_provider\":\"my-private-relay\"}}\n",
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s5\",\"model_provider\":\"openai\"}}\n",
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s6\",\"model_provider\":\"custom\"}}\n",
            ),
        )
        .expect("write session");

        let migrated_jsonl =
            migrate_codex_jsonl_files(&codex_dir, &source_provider_ids, &backup_root)
                .expect("migrate jsonl");
        assert_eq!(migrated_jsonl, 1);
        let session_text = fs::read_to_string(&session_path).expect("read session");
        assert_eq!(
            session_text
                .matches("\"model_provider\":\"custom\"")
                .count(),
            4
        );
        assert!(session_text.contains("\"model_provider\":\"my-private-relay\""));
        assert!(session_text.contains("\"model_provider\":\"openai\""));
        assert!(backup_root
            .join("jsonl/sessions/2026/05/28/local-sim.jsonl")
            .exists());

        let state_db_path = codex_dir.join(CODEX_STATE_DB_FILENAME);
        let conn = Connection::open(&state_db_path).expect("open state db");
        conn.execute_batch(
            "CREATE TABLE threads (
                id TEXT PRIMARY KEY,
                model_provider TEXT NOT NULL
            );
            INSERT INTO threads (id, model_provider) VALUES
                ('rightcode-thread', 'rightcode'),
                ('aihubmix-thread', 'aihubmix'),
                ('ccswitch-thread', 'ccswitch'),
                ('manual-thread', 'my-private-relay'),
                ('openai-thread', 'openai'),
                ('custom-thread', 'custom');",
        )
        .expect("seed state db");
        drop(conn);

        let migrated_state_rows = migrate_codex_state_db_provider_bucket(
            &state_db_path,
            &codex_dir,
            &source_provider_ids,
            &backup_root,
        )
        .expect("migrate state db");
        assert_eq!(migrated_state_rows, 3);

        let conn = Connection::open(&state_db_path).expect("reopen state db");
        let count_provider = |provider_id: &str| -> i64 {
            conn.query_row(
                "SELECT COUNT(*) FROM threads WHERE model_provider = ?1",
                [provider_id],
                |row| row.get(0),
            )
            .expect("count provider")
        };
        assert_eq!(count_provider("custom"), 4);
        assert_eq!(count_provider("my-private-relay"), 1);
        assert_eq!(count_provider("openai"), 1);
        assert!(backup_root
            .join("state")
            .join(CODEX_STATE_DB_FILENAME)
            .exists());
        drop(conn);

        let template_outcome = migrate_codex_provider_templates_to_custom(&db, &backup_root)
            .expect("migrate provider templates");
        assert!(!template_outcome
            .migrated_provider_ids
            .iter()
            .any(|id| id == "normalized-aihubmix"));
        assert_eq!(
            source_ids(
                &template_outcome
                    .migrated_provider_ids
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
            ),
            source_ids(&["legacy-ccswitch", "rightcode"])
        );

        let config_provider_id = |provider_id: &str| -> String {
            db.get_provider_by_id(provider_id, &AppType::Codex)
                .expect("get provider")
                .expect("provider exists")
                .settings_config
                .get("config")
                .and_then(Value::as_str)
                .expect("config text")
                .to_string()
        };

        let rightcode_config: toml::Value =
            toml::from_str(&config_provider_id("rightcode")).expect("parse rightcode config");
        assert_eq!(
            rightcode_config
                .get("model_provider")
                .and_then(|value| value.as_str()),
            Some("custom")
        );
        assert!(rightcode_config
            .get("model_providers")
            .and_then(|value| value.get("aihubmix"))
            .is_none());

        let ccswitch_config: toml::Value =
            toml::from_str(&config_provider_id("legacy-ccswitch")).expect("parse ccswitch config");
        assert_eq!(
            ccswitch_config
                .get("model_provider")
                .and_then(|value| value.as_str()),
            Some("custom")
        );
        assert!(ccswitch_config
            .get("model_providers")
            .and_then(|value| value.get("ccswitch"))
            .is_none());

        let manual_config: toml::Value =
            toml::from_str(&config_provider_id("manual-relay")).expect("parse manual config");
        assert_eq!(
            manual_config
                .get("model_provider")
                .and_then(|value| value.as_str()),
            Some("my-private-relay")
        );

        let openai_config: toml::Value =
            toml::from_str(&config_provider_id("custom-openai")).expect("parse openai config");
        assert_eq!(
            openai_config
                .get("model_provider")
                .and_then(|value| value.as_str()),
            Some("openai")
        );

        let normalized_config: toml::Value =
            toml::from_str(&config_provider_id("normalized-aihubmix"))
                .expect("parse normalized config");
        assert_eq!(
            normalized_config
                .get("model_provider")
                .and_then(|value| value.as_str()),
            Some("custom")
        );
    }

    #[test]
    fn simulates_official_history_unify_migration_end_to_end() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let dir = tempdir().expect("tempdir");
        let codex_dir = dir.path().join(".codex");
        let backup_root = dir.path().join("backup");
        fs::create_dir_all(&codex_dir).expect("create codex dir");

        let source_provider_ids = source_ids(&[OFFICIAL_OPENAI_CODEX_MODEL_PROVIDER_ID]);

        let session_dir = codex_dir.join("sessions/2026/06/12");
        fs::create_dir_all(&session_dir).expect("create session dir");
        let session_path = session_dir.join("official-sim.jsonl");
        fs::write(
            &session_path,
            concat!(
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\",\"model_provider\":\"openai\"}}\n",
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s2\",\"model_provider\":\"custom\"}}\n",
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s3\",\"model_provider\":\"my-private-relay\"}}\n",
                "{\"type\":\"response_item\",\"payload\":{\"text\":\"openai\"}}\n",
            ),
        )
        .expect("write session");

        let migrated_jsonl =
            migrate_codex_jsonl_files(&codex_dir, &source_provider_ids, &backup_root)
                .expect("migrate jsonl");
        assert_eq!(migrated_jsonl, 1);
        let session_text = fs::read_to_string(&session_path).expect("read session");
        assert_eq!(
            session_text
                .matches("\"model_provider\":\"custom\"")
                .count(),
            2
        );
        assert!(!session_text.contains("\"model_provider\":\"openai\""));
        assert!(session_text.contains("\"model_provider\":\"my-private-relay\""));
        assert!(
            session_text.contains("{\"type\":\"response_item\",\"payload\":{\"text\":\"openai\"}}")
        );
        assert!(backup_root
            .join("jsonl/sessions/2026/06/12/official-sim.jsonl")
            .exists());

        // 第二次执行应当无事可做（幂等）
        let rerun = migrate_codex_jsonl_files(&codex_dir, &source_provider_ids, &backup_root)
            .expect("rerun migrate jsonl");
        assert_eq!(rerun, 0);

        let state_db_path = codex_dir.join(CODEX_STATE_DB_FILENAME);
        let conn = Connection::open(&state_db_path).expect("open state db");
        conn.execute_batch(
            "CREATE TABLE threads (
                id TEXT PRIMARY KEY,
                model_provider TEXT NOT NULL
            );
            INSERT INTO threads (id, model_provider) VALUES
                ('openai-thread', 'openai'),
                ('custom-thread', 'custom'),
                ('manual-thread', 'my-private-relay');",
        )
        .expect("seed state db");
        drop(conn);

        let migrated_state_rows = migrate_codex_state_db_provider_bucket(
            &state_db_path,
            &codex_dir,
            &source_provider_ids,
            &backup_root,
        )
        .expect("migrate state db");
        assert_eq!(migrated_state_rows, 1);

        let conn = Connection::open(&state_db_path).expect("reopen state db");
        let count_provider = |provider_id: &str| -> i64 {
            conn.query_row(
                "SELECT COUNT(*) FROM threads WHERE model_provider = ?1",
                [provider_id],
                |row| row.get(0),
            )
            .expect("count provider")
        };
        assert_eq!(count_provider("custom"), 2);
        assert_eq!(count_provider("openai"), 0);
        assert_eq!(count_provider("my-private-relay"), 1);
    }

    #[test]
    fn restores_only_ledgered_official_sessions_from_backups() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let dir = tempdir().expect("tempdir");
        let codex_dir = dir.path().join(".codex");
        let ledger_parent = dir.path().join("ledger");
        let restore_backup_root = dir.path().join("restore-backup");

        // 备份账本：一个代际，jsonl 备份里 s1 是 openai；state 备份里 t1 是 openai
        let generation = ledger_parent.join("20260612_010101");
        let backup_session_dir = generation.join("jsonl/sessions/2026/06/01");
        fs::create_dir_all(&backup_session_dir).expect("create backup session dir");
        fs::write(
            backup_session_dir.join("official.jsonl"),
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\",\"model_provider\":\"openai\"}}\n",
        )
        .expect("write backup session");
        let backup_state_dir = generation.join("state");
        fs::create_dir_all(&backup_state_dir).expect("create backup state dir");
        let backup_db = Connection::open(backup_state_dir.join(CODEX_STATE_DB_FILENAME))
            .expect("open backup db");
        backup_db
            .execute_batch(
                "CREATE TABLE threads (id TEXT PRIMARY KEY, model_provider TEXT NOT NULL);
                INSERT INTO threads (id, model_provider) VALUES ('t1', 'openai');",
            )
            .expect("seed backup db");
        drop(backup_db);

        // 当前数据：s1（账本内，custom）应还原；s2（开启期间新会话，不在账本）
        // 与 s3（手工 relay）必须原样保留
        let session_dir = codex_dir.join("sessions/2026/06/01");
        fs::create_dir_all(&session_dir).expect("create session dir");
        let official_path = session_dir.join("official.jsonl");
        fs::write(
            &official_path,
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\",\"model_provider\":\"custom\"}}\n",
        )
        .expect("write official session");
        let on_period_dir = codex_dir.join("sessions/2026/06/12");
        fs::create_dir_all(&on_period_dir).expect("create on-period dir");
        let on_period_path = on_period_dir.join("on-period.jsonl");
        fs::write(
            &on_period_path,
            concat!(
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s2\",\"model_provider\":\"custom\"}}\n",
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s3\",\"model_provider\":\"my-private-relay\"}}\n",
            ),
        )
        .expect("write on-period session");

        let state_db_path = codex_dir.join(CODEX_STATE_DB_FILENAME);
        let conn = Connection::open(&state_db_path).expect("open state db");
        conn.execute_batch(
            "CREATE TABLE threads (id TEXT PRIMARY KEY, model_provider TEXT NOT NULL);
            INSERT INTO threads (id, model_provider) VALUES
                ('t1', 'custom'),
                ('t2', 'custom'),
                ('t3', 'openai');",
        )
        .expect("seed state db");
        drop(conn);

        // 代际 meta 指向当前 Codex 目录：精确匹配分支生效（而非无 meta 的宽容分支）
        fs::write(
            generation.join("meta.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "codexConfigDir": canonical_dir_string(&codex_dir)
            }))
            .expect("serialize meta"),
        )
        .expect("write meta");

        let outcome = restore_codex_official_history_inner(
            &codex_dir,
            &ledger_parent,
            &restore_backup_root,
            "",
        )
        .expect("restore");
        assert_eq!(outcome.restored_jsonl_files, 1);
        assert_eq!(outcome.restored_state_rows, 1);
        assert!(outcome.skipped_reason.is_none());

        let official_text = fs::read_to_string(&official_path).expect("read official");
        assert!(official_text.contains("\"model_provider\":\"openai\""));
        let on_period_text = fs::read_to_string(&on_period_path).expect("read on-period");
        assert!(on_period_text.contains("\"id\":\"s2\",\"model_provider\":\"custom\""));
        assert!(on_period_text.contains("\"model_provider\":\"my-private-relay\""));

        let conn = Connection::open(&state_db_path).expect("reopen state db");
        let provider_of = |thread_id: &str| -> String {
            conn.query_row(
                "SELECT model_provider FROM threads WHERE id = ?1",
                [thread_id],
                |row| row.get(0),
            )
            .expect("thread provider")
        };
        assert_eq!(provider_of("t1"), "openai");
        assert_eq!(provider_of("t2"), "custom");
        assert_eq!(provider_of("t3"), "openai");
        drop(conn);

        // 还原前的现场已备份到独立目录
        assert!(restore_backup_root
            .join("jsonl/sessions/2026/06/01/official.jsonl")
            .exists());
        assert!(restore_backup_root
            .join("state")
            .join(CODEX_STATE_DB_FILENAME)
            .exists());

        // 幂等：第二次还原无事可做
        let rerun = restore_codex_official_history_inner(
            &codex_dir,
            &ledger_parent,
            &dir.path().join("restore-backup-2"),
            "",
        )
        .expect("rerun restore");
        assert_eq!(rerun.restored_jsonl_files, 0);
        assert_eq!(rerun.restored_state_rows, 0);
        assert_eq!(rerun.skipped_reason.as_deref(), Some("nothing_to_restore"));
    }

    #[test]
    fn restore_ignores_backup_generations_from_other_codex_dirs() {
        let dir = tempdir().expect("tempdir");
        let codex_dir = dir.path().join(".codex");
        let ledger_parent = dir.path().join("ledger");

        // 账本代际属于另一个 Codex 目录
        let generation = ledger_parent.join("20260612_010101");
        let backup_session_dir = generation.join("jsonl/sessions/2026/06/01");
        fs::create_dir_all(&backup_session_dir).expect("create backup session dir");
        fs::write(
            backup_session_dir.join("official.jsonl"),
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\",\"model_provider\":\"openai\"}}\n",
        )
        .expect("write backup session");
        fs::write(
            generation.join("meta.json"),
            "{\n  \"codexConfigDir\": \"/some/other/codex-dir\"\n}",
        )
        .expect("write meta");

        let session_dir = codex_dir.join("sessions/2026/06/01");
        fs::create_dir_all(&session_dir).expect("create session dir");
        let session_path = session_dir.join("official.jsonl");
        fs::write(
            &session_path,
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\",\"model_provider\":\"custom\"}}\n",
        )
        .expect("write session");

        let outcome = restore_codex_official_history_inner(
            &codex_dir,
            &ledger_parent,
            &dir.path().join("restore-backup"),
            "",
        )
        .expect("restore");
        assert_eq!(outcome.skipped_reason.as_deref(), Some("no_backup_ledger"));
        let text = fs::read_to_string(&session_path).expect("read session");
        assert!(text.contains("\"model_provider\":\"custom\""));
    }

    #[test]
    fn only_legacy_backups_accept_safe_normalized_sqlite_home_paths() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = tempdir().unwrap();
        let dir = home.path().join(".codex");
        fs::create_dir_all(dir.join("cache")).unwrap();
        fs::create_dir_all(dir.join("db")).unwrap();
        let sqlite_home = dir.join("cache/../db");
        let config = format!("sqlite_home = '{}'", sqlite_home.display());
        let first = dir.join(CODEX_STATE_DB_FILENAME);
        let second = sqlite_home.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&first, &[("main", "custom"), ("old", "custom")]);
        seed_threads(
            &second,
            &[("main", "custom"), ("old", "custom"), ("new", "custom")],
        );

        let ledger = home.path().join("ledger");
        let old = ledger.join("20260612_010101");
        let new = ledger.join(format!("20261228_010101_{}", uuid::Uuid::new_v4()));
        for (generation, id) in [(&old, "old"), (&new, "new")] {
            let db = generation.join("state/db");
            fs::create_dir_all(&db).unwrap();
            write_backup_generation_meta(generation, &canonical_dir_string(&dir)).unwrap();
            seed_threads(&db.join(CODEX_STATE_DB_FILENAME), &[(id, "openai")]);
        }
        seed_threads(
            &old.join("state").join(CODEX_STATE_DB_FILENAME),
            &[("main", "openai")],
        );
        let restored = restore_codex_official_history_inner(
            &dir,
            &ledger,
            &home.path().join("restore"),
            &config,
        )
        .unwrap();
        assert_eq!(restored.restored_state_rows, 2);
        assert_eq!(thread_provider(&first, "main"), "openai");
        assert_eq!(thread_provider(&first, "old"), "custom");
        assert_eq!(thread_provider(&second, "main"), "custom");
        assert_eq!(thread_provider(&second, "old"), "openai");
        assert_eq!(thread_provider(&second, "new"), "custom");

        // 旧路径折叠到主库、越过 state 或借软链接指向其他目录时，同样不得回退。
        fs::create_dir_all(old.join("outside")).unwrap();
        seed_threads(
            &old.join("outside").join(CODEX_STATE_DB_FILENAME),
            &[("wrong", "openai")],
        );
        #[cfg(unix)]
        std::os::unix::fs::symlink(old.join("outside"), old.join("state/link")).unwrap();
        for suffix in ["cache/..", "../state", "../outside", "cache/../link"] {
            let path = dir.join(suffix);
            let config = format!("sqlite_home = '{}'", path.display());
            let ids = collect_official_ledger(&ledger, &dir, &config)
                .unwrap()
                .thread_ids;
            assert_eq!(ids.len(), 1, "{suffix}");
            assert!(ids.contains_key(&first));
        }
    }

    #[test]
    fn official_history_parent_sqlite_home_keeps_separate_backups() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = tempdir().unwrap();
        let dir = home.path().join(".codex");
        let secondary = dir.join("..").join("state");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&secondary).unwrap();
        let config = format!("sqlite_home = '{}'\n{UNIFIED_CONFIG}", secondary.display());
        let first = dir.join(CODEX_STATE_DB_FILENAME);
        let second = secondary.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&first, &[("same", "openai"), ("other", "custom")]);
        seed_threads(&second, &[("same", "custom"), ("other", "openai")]);
        let ledger = home.path().join("ledger");
        let generation = ledger.join(format!("20261228_010101_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&generation).unwrap();
        write_backup_generation_meta(&generation, &canonical_dir_string(&dir)).unwrap();
        let moved = migrate_state_at(
            &dir,
            &config,
            &source_ids(&["openai"]),
            "custom",
            &generation,
        )
        .unwrap();
        assert_eq!(moved, 2);
        let state = generation.join("state");
        let secondary_key = relative_backup_path(&second, &dir);
        assert!(secondary_key.starts_with("external"));
        assert_eq!(
            thread_provider(&state.join(CODEX_STATE_DB_FILENAME), "same"),
            "openai"
        );
        assert_eq!(
            thread_provider(&state.join(secondary_key), "other"),
            "openai"
        );
        let restored = restore_codex_official_history_inner(
            &dir,
            &ledger,
            &home.path().join("restore"),
            &config,
        )
        .unwrap();
        assert_eq!(restored.restored_state_rows, 2);
        assert_eq!(thread_provider(&first, "same"), "openai");
        assert_eq!(thread_provider(&first, "other"), "custom");
        assert_eq!(thread_provider(&second, "same"), "custom");
        assert_eq!(thread_provider(&second, "other"), "openai");
    }

    #[test]
    fn uuid_generation_requires_matching_metadata_for_both_probe_and_restore() {
        let home = tempdir().unwrap();
        let dir = home.path().join(".codex");
        fs::create_dir_all(dir.join("sessions")).unwrap();
        let file = dir.join("sessions/rollout-a.jsonl");
        fs::write(&file, session_meta_line("a", "custom")).unwrap();
        let key = canonical_dir_string(&dir);
        let ledger = home.path().join("ledger");
        let generation = ledger.join(format!("20261228_010101_{}", uuid::Uuid::new_v4()));
        let archive = generation.join("jsonl/sessions");
        fs::create_dir_all(&archive).unwrap();
        fs::write(
            archive.join("rollout-a.jsonl"),
            session_meta_line("a", "openai"),
        )
        .unwrap();
        let restore = || {
            restore_codex_official_history_inner(&dir, &ledger, &home.path().join("restore"), "")
                .unwrap()
        };
        for invalid in [
            None,
            Some(b"{".as_slice()),
            Some(b"{}"),
            Some(br#"{"codexConfigDir":false}"#),
            Some(br#"{"codexConfigDir":"other"}"#),
            Some(b"\xff"),
        ] {
            if let Some(bytes) = invalid {
                fs::write(generation.join("meta.json"), bytes).unwrap();
            }
            assert!(!has_official_history_unify_backup_for_dir(&ledger, &key));
            assert_eq!(
                restore().skipped_reason.as_deref(),
                Some("no_backup_ledger")
            );
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                session_meta_line("a", "custom")
            );
        }
        write_backup_generation_meta(&generation, &key).unwrap();
        assert!(has_official_history_unify_backup_for_dir(&ledger, &key));
        assert_eq!(restore().restored_jsonl_files, 1);
    }

    #[test]
    fn uuid_generation_requires_data_before_offering_restore() {
        let home = tempdir().unwrap();
        let key = canonical_dir_string(home.path());
        let ledger = home.path().join("ledger");
        let generation = ledger.join(format!("20261228_010101_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&generation).unwrap();
        write_backup_generation_meta(&generation, &key).unwrap();
        assert!(!has_official_history_unify_backup_for_dir(&ledger, &key));
        let state = generation.join("state/external");
        fs::create_dir_all(&state).unwrap();
        let db = state.join("abc-state_5.sqlite");
        fs::write(&db, []).unwrap();
        assert!(!has_official_history_unify_backup_for_dir(&ledger, &key));
        if !crate::config::sqlite_unsupported_in_temp_dir() {
            seed_threads(&db, &[("a", "openai")]);
            assert!(has_official_history_unify_backup_for_dir(&ledger, &key));
        }
    }

    #[test]
    fn backup_probe_only_counts_generations_for_current_dir() {
        let dir = tempdir().expect("tempdir");
        let ledger_parent = dir.path().join("ledger");
        let codex_dir_key = "/current/codex-dir";

        // 空父目录 / 父目录不存在：无备份
        assert!(!has_official_history_unify_backup_for_dir(
            &ledger_parent,
            codex_dir_key
        ));

        // 只有其他目录的代际：不算有备份
        let other = ledger_parent.join("20260612_010101");
        fs::create_dir_all(&other).expect("create generation");
        fs::write(
            other.join("meta.json"),
            "{\n  \"codexConfigDir\": \"/some/other/codex-dir\"\n}",
        )
        .expect("write meta");
        assert!(!has_official_history_unify_backup_for_dir(
            &ledger_parent,
            codex_dir_key
        ));

        // 无 meta 的早期代际：宽容接受（与 restore 的账本口径一致）
        fs::create_dir_all(ledger_parent.join("20260612_020202")).expect("create legacy gen");
        assert!(has_official_history_unify_backup_for_dir(
            &ledger_parent,
            codex_dir_key
        ));

        // 精确匹配当前目录的代际
        fs::remove_dir_all(ledger_parent.join("20260612_020202")).expect("remove legacy gen");
        let matched = ledger_parent.join("20260612_030303");
        fs::create_dir_all(&matched).expect("create matched gen");
        fs::write(
            matched.join("meta.json"),
            format!("{{\n  \"codexConfigDir\": \"{codex_dir_key}\"\n}}"),
        )
        .expect("write matched meta");
        assert!(has_official_history_unify_backup_for_dir(
            &ledger_parent,
            codex_dir_key
        ));
    }

    #[test]
    fn restore_skips_when_no_backup_ledger_exists() {
        let dir = tempdir().expect("tempdir");
        let codex_dir = dir.path().join(".codex");
        let session_dir = codex_dir.join("sessions/2026/06/01");
        fs::create_dir_all(&session_dir).expect("create session dir");
        fs::write(
            session_dir.join("session.jsonl"),
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\",\"model_provider\":\"custom\"}}\n",
        )
        .expect("write session");

        let outcome = restore_codex_official_history_inner(
            &codex_dir,
            &dir.path().join("missing-ledger"),
            &dir.path().join("restore-backup"),
            "",
        )
        .expect("restore");
        assert_eq!(outcome.skipped_reason.as_deref(), Some("no_backup_ledger"));
        assert_eq!(outcome.restored_jsonl_files, 0);
        assert_eq!(outcome.restored_state_rows, 0);

        let text = fs::read_to_string(session_dir.join("session.jsonl")).expect("read session");
        assert!(text.contains("\"model_provider\":\"custom\""));
    }

    #[test]
    fn rewrites_compressed_rollout_in_place_and_keeps_it_compressed() {
        let dir = tempdir().expect("tempdir");
        let codex_dir = dir.path().join(".codex");
        let backup_root = dir.path().join("backup");
        let session_dir = codex_dir.join("sessions/2026/05/20");
        fs::create_dir_all(&session_dir).expect("create session dir");
        let path = session_dir.join("rollout-test.jsonl.zst");
        let original = concat!(
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\",\"model_provider\":\"rightcode\"}}\n",
            "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":\"hi\"}}\n"
        );
        fs::write(
            &path,
            zstd::stream::encode_all(original.as_bytes(), 3).expect("encode"),
        )
        .expect("write session");

        let old_mtime = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        fs::File::options()
            .write(true)
            .open(&path)
            .expect("open")
            .set_times(fs::FileTimes::new().set_modified(old_mtime))
            .expect("set mtime");

        let mut files = Vec::new();
        collect_jsonl_files(&codex_dir.join("sessions"), &mut files, 0, 8).unwrap();
        assert_eq!(files, vec![path.clone()]);

        let changed = rewrite_codex_session_file_for_provider_bucket(
            &path,
            &codex_dir,
            &HashSet::from(["rightcode".to_string()]),
            &backup_root,
        )
        .expect("rewrite");

        assert!(changed);
        // 压缩会话的最后活跃时间取 mtime，改写不能让它变成「刚刚」
        assert_eq!(
            fs::metadata(&path)
                .expect("meta")
                .modified()
                .expect("mtime"),
            old_mtime
        );
        let raw = fs::read(&path).expect("read raw");
        assert_eq!(&raw[..4], &[0x28, 0xB5, 0x2F, 0xFD], "still zstd");
        let next = codex_rollout_file::read_to_string(&path).expect("read rewritten");
        assert!(next.contains("\"model_provider\":\"custom\""));
        assert!(next.ends_with("\"content\":\"hi\"}}\n"));
        let backup = fs::read(backup_root.join("jsonl/sessions/2026/05/20/rollout-test.jsonl.zst"))
            .expect("backup kept as zst");
        assert_eq!(
            zstd::stream::decode_all(backup.as_slice()).expect("decode backup"),
            original.as_bytes()
        );
    }

    #[test]
    fn rewrites_only_codex_session_meta_provider_ids() {
        let dir = tempdir().expect("tempdir");
        let codex_dir = dir.path().join(".codex");
        let backup_root = dir.path().join("backup");
        let session_dir = codex_dir.join("sessions/2026/05/20");
        fs::create_dir_all(&session_dir).expect("create session dir");
        let path = session_dir.join("rollout-test.jsonl");
        fs::write(
            &path,
            concat!(
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\",\"model_provider\":\"rightcode\"}}\n",
                "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":\"hi\"}}\n"
            ),
        )
        .expect("write session");

        let changed = rewrite_codex_session_file_for_provider_bucket(
            &path,
            &codex_dir,
            &HashSet::from(["rightcode".to_string()]),
            &backup_root,
        )
        .expect("rewrite");

        assert!(changed);
        let next = fs::read_to_string(&path).expect("read rewritten");
        assert!(next.contains("\"model_provider\":\"custom\""));
        assert!(backup_root
            .join("jsonl/sessions/2026/05/20/rollout-test.jsonl")
            .exists());
    }

    #[test]
    fn does_not_rewrite_unknown_jsonl_history_without_trusted_source_id() {
        let dir = tempdir().expect("tempdir");
        let codex_dir = dir.path().join(".codex");
        let session_dir = codex_dir.join("sessions/2026/05/20");
        fs::create_dir_all(&session_dir).expect("create session dir");
        let path = session_dir.join("rollout-rightcode.jsonl");
        fs::write(
            &path,
            concat!(
                "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\",\"model_provider\":\"rightcode\"}}\n",
                "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":\"hi\"}}\n"
            ),
        )
        .expect("write session");

        let backup_root = dir.path().join("backup");
        let changed = migrate_codex_jsonl_files(
            &codex_dir,
            &source_ids(&["some-trusted-provider"]),
            &backup_root,
        )
        .expect("migrate jsonl");

        assert_eq!(changed, 0);
        let next = fs::read_to_string(&path).expect("read session");
        assert!(next.contains("\"model_provider\":\"rightcode\""));
        assert!(!backup_root.exists());
    }

    #[test]
    fn does_not_update_unknown_state_db_history_without_trusted_source_id() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let dir = tempdir().expect("tempdir");
        let codex_dir = dir.path().join(".codex");
        fs::create_dir_all(&codex_dir).expect("create codex dir");
        let db_path = codex_dir.join(CODEX_STATE_DB_FILENAME);
        let conn = Connection::open(&db_path).expect("open db");
        conn.execute_batch(
            "CREATE TABLE threads (
                id TEXT PRIMARY KEY,
                model_provider TEXT NOT NULL
            );
            INSERT INTO threads (id, model_provider) VALUES
                ('a', 'aihubmix'),
                ('b', 'openai'),
                ('c', 'custom');",
        )
        .expect("seed db");
        drop(conn);

        let backup_root = dir.path().join("backup");
        let changed = migrate_codex_state_db_provider_bucket(
            &db_path,
            &codex_dir,
            &source_ids(&["rightcode"]),
            &backup_root,
        )
        .expect("migrate state db");

        assert_eq!(changed, 0);
        let conn = Connection::open(&db_path).expect("reopen db");
        let aihubmix_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM threads WHERE model_provider = 'aihubmix'",
                [],
                |row| row.get(0),
            )
            .expect("count aihubmix");
        assert_eq!(aihubmix_count, 1);
        assert!(!backup_root.exists());
    }

    #[test]
    fn updates_codex_state_db_thread_provider_ids() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let dir = tempdir().expect("tempdir");
        let codex_dir = dir.path().join(".codex");
        fs::create_dir_all(&codex_dir).expect("create codex dir");
        let db_path = codex_dir.join(CODEX_STATE_DB_FILENAME);
        let conn = Connection::open(&db_path).expect("open db");
        conn.execute_batch(
            "CREATE TABLE threads (
                id TEXT PRIMARY KEY,
                model_provider TEXT NOT NULL
            );
            INSERT INTO threads (id, model_provider) VALUES
                ('a', 'rightcode'),
                ('b', 'openai'),
                ('c', 'aihubmix');",
        )
        .expect("seed db");
        drop(conn);

        let backup_root = dir.path().join("backup");
        let changed = migrate_codex_state_db_provider_bucket(
            &db_path,
            &codex_dir,
            &source_ids(&["rightcode", "aihubmix"]),
            &backup_root,
        )
        .expect("migrate state db");

        assert_eq!(changed, 2);
        let conn = Connection::open(&db_path).expect("reopen db");
        let custom_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM threads WHERE model_provider = 'custom'",
                [],
                |row| row.get(0),
            )
            .expect("count custom");
        let openai_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM threads WHERE model_provider = 'openai'",
                [],
                |row| row.get(0),
            )
            .expect("count openai");
        assert_eq!(custom_count, 2);
        assert_eq!(openai_count, 1);

        let backup_path = backup_root.join("state").join(CODEX_STATE_DB_FILENAME);
        let backup_conn = Connection::open(&backup_path).expect("open backup db");
        let backed_up_source_count: i64 = backup_conn
            .query_row(
                "SELECT COUNT(*) FROM threads WHERE model_provider IN ('rightcode', 'aihubmix')",
                [],
                |row| row.get(0),
            )
            .expect("count backed up source providers");
        assert_eq!(backed_up_source_count, 2);
    }

    #[test]
    #[serial]
    fn state_db_paths_include_codex_sqlite_home_env() {
        let dir = tempdir().expect("tempdir");
        let codex_dir = dir.path().join(".codex");
        let sqlite_home = dir.path().join("sqlite-home");
        let _guard = EnvVarGuard::set("CODEX_SQLITE_HOME", &sqlite_home);

        let paths = codex_state_db_paths(&codex_dir, "");

        assert_eq!(
            paths,
            vec![
                codex_dir.join(CODEX_STATE_DB_FILENAME),
                sqlite_home.join(CODEX_STATE_DB_FILENAME),
            ]
        );
    }

    #[test]
    #[serial]
    fn config_sqlite_home_takes_precedence_over_codex_sqlite_home_env() {
        let dir = tempdir().expect("tempdir");
        let codex_dir = dir.path().join(".codex");
        let env_sqlite_home = dir.path().join("env-sqlite-home");
        let config_sqlite_home = dir.path().join("config-sqlite-home");
        let _guard = EnvVarGuard::set("CODEX_SQLITE_HOME", &env_sqlite_home);
        // TOML 字面量字符串(单引号)：Windows 路径含反斜杠，basic string 会解析失败。
        let config_text = format!("sqlite_home = '{}'\n", config_sqlite_home.display());

        let paths = codex_state_db_paths(&codex_dir, &config_text);

        assert_eq!(
            paths,
            vec![
                codex_dir.join(CODEX_STATE_DB_FILENAME),
                config_sqlite_home.join(CODEX_STATE_DB_FILENAME),
            ]
        );
    }

    #[test]
    fn collects_third_party_provider_ids_from_codex_providers() {
        let db = Database::memory().expect("memory db");
        let third_party = Provider::with_id(
            "rightcode".to_string(),
            "RightCode".to_string(),
            serde_json::json!({
                "auth": {},
                "config": "model_provider = \"aihubmix\"\n\n[model_providers.aihubmix]\nname = \"AIHubMix\"\nbase_url = \"https://example.com/v1\""
            }),
            None,
        );
        let mut official = Provider::with_id(
            "codex-official".to_string(),
            "OpenAI Official".to_string(),
            serde_json::json!({"auth": {}, "config": "model_provider = \"openai\""}),
            None,
        );
        official.category = Some("official".to_string());

        db.save_provider(&AppType::Codex, &third_party)
            .expect("save third-party");
        db.save_provider(&AppType::Codex, &official)
            .expect("save official");

        let ids = collect_source_model_provider_ids(&db).expect("collect ids");
        assert!(ids.contains("rightcode"));
        assert!(ids.contains("aihubmix"));
        assert!(!ids.contains("openai"));
        assert!(!ids.contains("codex-official"));
    }

    #[test]
    fn skips_unknown_provider_model_provider_id_from_existing_config() {
        let db = Database::memory().expect("memory db");
        let mut provider = Provider::with_id(
            "manual-aggregator".to_string(),
            "Manual Aggregator".to_string(),
            serde_json::json!({
                "auth": {},
                "config": "model_provider = \"my-private-relay\"\n\n[model_providers.my-private-relay]\nname = \"Manual Relay\"\nbase_url = \"http://localhost:8080/v1\""
            }),
            None,
        );
        provider.category = Some("aggregator".to_string());

        db.save_provider(&AppType::Codex, &provider)
            .expect("save provider");

        let ids = collect_source_model_provider_ids(&db).expect("collect ids");
        assert!(!ids.contains("my-private-relay"));
    }

    #[test]
    fn skips_undefined_provider_model_provider_id_from_existing_config() {
        let db = Database::memory().expect("memory db");
        let mut provider = Provider::with_id(
            "manual-aggregator".to_string(),
            "Manual Aggregator".to_string(),
            serde_json::json!({
                "auth": {},
                "config": "model_provider = \"my-private-relay\"\n"
            }),
            None,
        );
        provider.category = Some("aggregator".to_string());

        db.save_provider(&AppType::Codex, &provider)
            .expect("save provider");

        let ids = collect_source_model_provider_ids(&db).expect("collect ids");
        assert!(!ids.contains("my-private-relay"));
    }

    #[test]
    fn skips_unknown_profile_model_provider_id_from_existing_config() {
        let db = Database::memory().expect("memory db");
        let mut provider = Provider::with_id(
            "manual-aggregator".to_string(),
            "Manual Aggregator".to_string(),
            serde_json::json!({
                "auth": {},
                "config": r#"profile = "work"

[model_providers.my-private-relay]
name = "Manual Relay"
base_url = "http://localhost:8080/v1"

[profiles.work]
model_provider = "my-private-relay"
"#
            }),
            None,
        );
        provider.category = Some("aggregator".to_string());

        db.save_provider(&AppType::Codex, &provider)
            .expect("save provider");

        let ids = collect_source_model_provider_ids(&db).expect("collect ids");
        assert!(!ids.contains("my-private-relay"));
    }

    #[test]
    fn collects_known_legacy_provider_id_from_normalized_preset_config() {
        let db = Database::memory().expect("memory db");
        let mut provider = Provider::with_id(
            "generated-uuid".to_string(),
            "AIHubMix".to_string(),
            serde_json::json!({
                "auth": {},
                "config": "model_provider = \"custom\"\n\n[model_providers.custom]\nname = \"AIHubMix\"\nbase_url = \"https://aihubmix.example/v1\""
            }),
            None,
        );
        provider.category = Some("aggregator".to_string());

        db.save_provider(&AppType::Codex, &provider)
            .expect("save provider");

        let ids = collect_source_model_provider_ids(&db).expect("collect ids");
        assert!(ids.contains("aihubmix"));
        assert!(!ids.contains("generated-uuid"));
    }

    #[test]
    fn collects_legacy_ccswitch_provider_id_from_stored_config() {
        let db = Database::memory().expect("memory db");
        let mut provider = Provider::with_id(
            "generated-uuid".to_string(),
            "Legacy Stable".to_string(),
            serde_json::json!({
                "auth": {},
                "config": "model_provider = \"ccswitch\"\n\n[model_providers.ccswitch]\nname = \"AIHubMix\"\nbase_url = \"https://aihubmix.example/v1\""
            }),
            None,
        );
        provider.category = Some("aggregator".to_string());

        db.save_provider(&AppType::Codex, &provider)
            .expect("save provider");

        let ids = collect_source_model_provider_ids(&db).expect("collect ids");
        assert!(ids.contains("ccswitch"));
        assert!(ids.contains("aihubmix"));
        assert!(!ids.contains("generated-uuid"));
    }

    #[test]
    fn migrates_stored_provider_template_to_custom() {
        let db = Database::memory().expect("memory db");
        let provider = Provider::with_id(
            "legacy".to_string(),
            "Legacy Stable".to_string(),
            serde_json::json!({
                "auth": {},
                "config": r#"model_provider = "aihubmix"
model = "gpt-5.4"
profile = "work"

[model_providers.aihubmix]
name = "AIHubMix"
base_url = "https://aihubmix.example/v1"
wire_api = "responses"

[profiles.work]
model_provider = "aihubmix"
model = "gpt-5.4"
"#
            }),
            None,
        );
        db.save_provider(&AppType::Codex, &provider)
            .expect("save provider");

        let (outcome, backup_dir) = migrate_provider_templates_for_test(&db);
        assert_eq!(outcome.migrated_provider_ids, vec!["legacy".to_string()]);

        let saved = db
            .get_provider_by_id("legacy", &AppType::Codex)
            .expect("get provider")
            .expect("provider exists");
        let config_text = saved
            .settings_config
            .get("config")
            .and_then(Value::as_str)
            .expect("config text");
        let parsed: toml::Value = toml::from_str(config_text).expect("parse config");

        assert_eq!(
            parsed
                .get("model_provider")
                .and_then(|value| value.as_str()),
            Some("custom")
        );
        assert!(parsed
            .get("model_providers")
            .and_then(|value| value.get("aihubmix"))
            .is_none());
        assert_eq!(
            parsed
                .get("model_providers")
                .and_then(|value| value.get("custom"))
                .and_then(|value| value.get("base_url"))
                .and_then(|value| value.as_str()),
            Some("https://aihubmix.example/v1")
        );
        assert_eq!(
            parsed
                .get("profiles")
                .and_then(|value| value.get("work"))
                .and_then(|value| value.get("model_provider"))
                .and_then(|value| value.as_str()),
            Some("custom")
        );

        let backups: Vec<_> = fs::read_dir(backup_dir.path().join("providers"))
            .expect("provider backups")
            .flatten()
            .collect();
        assert_eq!(backups.len(), 1);
        let backup_text = fs::read_to_string(backups[0].path()).expect("read provider backup");
        assert!(backup_text.contains(r#""providerId": "legacy""#));
        assert!(backup_text.contains(r#"model_provider = \"aihubmix\""#));

        let (second, _second_backup_dir) = migrate_provider_templates_for_test(&db);
        assert!(second.migrated_provider_ids.is_empty());
    }

    #[test]
    fn migrates_legacy_ccswitch_provider_template_to_custom() {
        let db = Database::memory().expect("memory db");
        let provider = Provider::with_id(
            "legacy-ccswitch".to_string(),
            "Legacy CC Switch".to_string(),
            serde_json::json!({
                "auth": {},
                "config": r#"model_provider = "ccswitch"

[model_providers.ccswitch]
name = "AIHubMix"
base_url = "https://aihubmix.example/v1"
"#
            }),
            None,
        );
        db.save_provider(&AppType::Codex, &provider)
            .expect("save provider");

        let (outcome, _backup_dir) = migrate_provider_templates_for_test(&db);
        assert_eq!(
            outcome.migrated_provider_ids,
            vec!["legacy-ccswitch".to_string()]
        );

        let saved = db
            .get_provider_by_id("legacy-ccswitch", &AppType::Codex)
            .expect("get provider")
            .expect("provider exists");
        let config_text = saved
            .settings_config
            .get("config")
            .and_then(Value::as_str)
            .expect("config text");
        let parsed: toml::Value = toml::from_str(config_text).expect("parse config");

        assert_eq!(
            parsed
                .get("model_provider")
                .and_then(|value| value.as_str()),
            Some("custom")
        );
        assert!(parsed
            .get("model_providers")
            .and_then(|value| value.get("ccswitch"))
            .is_none());
        assert_eq!(
            parsed
                .get("model_providers")
                .and_then(|value| value.get("custom"))
                .and_then(|value| value.get("base_url"))
                .and_then(|value| value.as_str()),
            Some("https://aihubmix.example/v1")
        );
    }

    #[test]
    fn skips_unknown_stored_provider_template() {
        let db = Database::memory().expect("memory db");
        let provider = Provider::with_id(
            "manual".to_string(),
            "Manual Relay".to_string(),
            serde_json::json!({
                "auth": {},
                "config": r#"model_provider = "my-private-relay"

[model_providers.my-private-relay]
name = "Manual Relay"
base_url = "http://localhost:8080/v1"
"#
            }),
            None,
        );
        db.save_provider(&AppType::Codex, &provider)
            .expect("save provider");

        let (outcome, _backup_dir) = migrate_provider_templates_for_test(&db);
        assert!(outcome.migrated_provider_ids.is_empty());

        let saved = db
            .get_provider_by_id("manual", &AppType::Codex)
            .expect("get provider")
            .expect("provider exists");
        let config_text = saved
            .settings_config
            .get("config")
            .and_then(Value::as_str)
            .expect("config text");
        let parsed: toml::Value = toml::from_str(config_text).expect("parse config");

        assert_eq!(
            parsed
                .get("model_provider")
                .and_then(|value| value.as_str()),
            Some("my-private-relay")
        );
        assert_eq!(
            parsed
                .get("model_providers")
                .and_then(|value| value.get("my-private-relay"))
                .and_then(|value| value.get("base_url"))
                .and_then(|value| value.as_str()),
            Some("http://localhost:8080/v1")
        );
    }

    #[test]
    fn skips_reserved_key_in_non_official_stored_provider_template() {
        let db = Database::memory().expect("memory db");
        let provider = Provider::with_id(
            "custom-openai".to_string(),
            "Custom OpenAI".to_string(),
            serde_json::json!({
                "auth": {},
                "config": r#"model_provider = "openai"

[model_providers.openai]
name = "Custom OpenAI"
base_url = "https://proxy.example/v1"
"#
            }),
            None,
        );
        db.save_provider(&AppType::Codex, &provider)
            .expect("save provider");

        let (outcome, _backup_dir) = migrate_provider_templates_for_test(&db);
        assert!(outcome.migrated_provider_ids.is_empty());

        let saved = db
            .get_provider_by_id("custom-openai", &AppType::Codex)
            .expect("get provider")
            .expect("provider exists");
        let config_text = saved
            .settings_config
            .get("config")
            .and_then(Value::as_str)
            .expect("config text");
        let parsed: toml::Value = toml::from_str(config_text).expect("parse config");

        assert_eq!(
            parsed
                .get("model_provider")
                .and_then(|value| value.as_str()),
            Some("openai")
        );
        assert_eq!(
            parsed
                .get("model_providers")
                .and_then(|value| value.get("openai"))
                .and_then(|value| value.get("base_url"))
                .and_then(|value| value.as_str()),
            Some("https://proxy.example/v1")
        );
    }

    #[test]
    fn migrates_profile_model_provider_refs_to_custom_when_top_level_is_already_custom() {
        let db = Database::memory().expect("memory db");
        let provider = Provider::with_id(
            "profiled".to_string(),
            "Profiled Relay".to_string(),
            serde_json::json!({
                "auth": {},
                "config": r#"model_provider = "custom"
profile = "work"

[model_providers.custom]
name = "Current"
base_url = "https://current.example/v1"

[model_providers.aihubmix]
name = "AIHubMix"
base_url = "https://aihubmix.example/v1"

[profiles.work]
model_provider = "aihubmix"
"#
            }),
            None,
        );
        db.save_provider(&AppType::Codex, &provider)
            .expect("save provider");

        let (outcome, _backup_dir) = migrate_provider_templates_for_test(&db);
        assert_eq!(outcome.migrated_provider_ids, vec!["profiled".to_string()]);

        let saved = db
            .get_provider_by_id("profiled", &AppType::Codex)
            .expect("get provider")
            .expect("provider exists");
        let config_text = saved
            .settings_config
            .get("config")
            .and_then(Value::as_str)
            .expect("config text");
        let parsed: toml::Value = toml::from_str(config_text).expect("parse config");

        assert_eq!(
            parsed
                .get("profiles")
                .and_then(|value| value.get("work"))
                .and_then(|value| value.get("model_provider"))
                .and_then(|value| value.as_str()),
            Some("custom")
        );
        assert_eq!(
            parsed
                .get("model_providers")
                .and_then(|value| value.get("custom"))
                .and_then(|value| value.get("base_url"))
                .and_then(|value| value.as_str()),
            Some("https://current.example/v1")
        );
    }

    #[test]
    fn skips_custom_category_unknown_provider_when_created_by_cc_switch() {
        let db = Database::memory().expect("memory db");
        let mut provider = Provider::with_id(
            "generated-uuid".to_string(),
            "Manual Relay".to_string(),
            serde_json::json!({
                "auth": {},
                "config": "model_provider = \"my-private-relay\"\n\n[model_providers.my-private-relay]\nname = \"Manual Relay\"\nbase_url = \"http://localhost:8080/v1\""
            }),
            None,
        );
        provider.category = Some("custom".to_string());
        provider.created_at = Some(1);

        db.save_provider(&AppType::Codex, &provider)
            .expect("save provider");

        let ids = collect_source_model_provider_ids(&db).expect("collect ids");
        assert!(!ids.contains("my-private-relay"));
        assert!(!ids.contains("generated-uuid"));
    }

    #[test]
    fn skips_custom_category_unknown_provider_model_provider_id() {
        let db = Database::memory().expect("memory db");
        let mut provider = Provider::with_id(
            "manual".to_string(),
            "Manual Relay".to_string(),
            serde_json::json!({
                "auth": {},
                "config": "model_provider = \"my-local-relay\"\n\n[model_providers.my-local-relay]\nname = \"Manual Relay\"\nbase_url = \"http://localhost:8080/v1\""
            }),
            None,
        );
        provider.category = Some("custom".to_string());

        db.save_provider(&AppType::Codex, &provider)
            .expect("save provider");

        let ids = collect_source_model_provider_ids(&db).expect("collect ids");
        assert!(!ids.contains("my-local-relay"));
    }

    fn session_meta_line(id: &str, provider: &str) -> String {
        format!(
            "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"model_provider\":\"{provider}\"}}}}\n"
        )
    }

    fn seed_threads(db_path: &Path, rows: &[(&str, &str)]) {
        let conn = Connection::open(db_path).expect("open state db");
        conn.execute_batch(
            "CREATE TABLE threads (id TEXT PRIMARY KEY, model_provider TEXT NOT NULL);",
        )
        .expect("create threads");
        for (id, provider) in rows {
            conn.execute(
                "INSERT INTO threads (id, model_provider) VALUES (?1, ?2)",
                [id, provider],
            )
            .expect("insert thread");
        }
    }

    fn thread_provider(db_path: &Path, id: &str) -> String {
        Connection::open(db_path)
            .expect("open state db")
            .query_row(
                "SELECT model_provider FROM threads WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .expect("thread provider")
    }

    #[test]
    #[serial]
    fn migrates_legacy_official_route_sessions_to_openai_bucket() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        let codex_dir = home.path().join(".codex");
        let session_dir = codex_dir.join("sessions/2026/09/01");
        fs::create_dir_all(&session_dir).expect("create session dir");
        // 休眠 custom 表保持原样：迁移不碰 config.toml。
        let config = "model = \"gpt-5.5\"\n\n[model_providers.custom]\nname = \"custom\"\nbase_url = \"http://127.0.0.1:15721/v1\"\nexperimental_bearer_token = \"PROXY_MANAGED\"\n";
        fs::write(codex_dir.join("config.toml"), config).expect("write config");

        let plain = session_dir.join("rollout-legacy.jsonl");
        fs::write(
            &plain,
            session_meta_line("s1", "cc-switch-official")
                + "{\"type\":\"response_item\",\"payload\":{\"text\":\"cc-switch-official\"}}\n",
        )
        .expect("write plain session");
        let compressed = session_dir.join("rollout-legacy-zst.jsonl.zst");
        fs::write(
            &compressed,
            zstd::stream::encode_all(session_meta_line("s2", "cc-switch-official").as_bytes(), 3)
                .expect("encode"),
        )
        .expect("write zst session");
        let third_party = session_dir.join("rollout-custom.jsonl");
        fs::write(&third_party, session_meta_line("s3", "custom")).expect("write custom session");

        let state_db = codex_dir.join(CODEX_STATE_DB_FILENAME);
        seed_threads(
            &state_db,
            &[
                ("s1", "cc-switch-official"),
                ("s2", "cc-switch-official"),
                ("s3", "custom"),
                ("s4", "openai"),
            ],
        );

        let outcome = maybe_migrate_codex_legacy_official_history_to_openai_bucket()
            .expect("migrate legacy official bucket");
        assert_eq!(outcome.skipped_reason, None);
        assert_eq!(outcome.migrated_jsonl_files, 2);
        assert_eq!(outcome.migrated_state_rows, 2);

        let plain_text = fs::read_to_string(&plain).expect("read plain");
        assert!(plain_text.contains("\"model_provider\":\"openai\""));
        // 只改 session_meta，正文里出现的同名字符串不动。
        assert!(plain_text.contains(
            "{\"type\":\"response_item\",\"payload\":{\"text\":\"cc-switch-official\"}}"
        ));
        let raw = fs::read(&compressed).expect("read zst");
        assert_eq!(&raw[..4], &[0x28, 0xB5, 0x2F, 0xFD], "still zstd");
        let decoded = String::from_utf8(zstd::stream::decode_all(raw.as_slice()).expect("decode"))
            .expect("utf8");
        assert!(decoded.contains("\"model_provider\":\"openai\""));
        assert_eq!(
            fs::read_to_string(&third_party).expect("read custom"),
            session_meta_line("s3", "custom")
        );

        assert_eq!(thread_provider(&state_db, "s1"), "openai");
        assert_eq!(thread_provider(&state_db, "s2"), "openai");
        assert_eq!(thread_provider(&state_db, "s3"), "custom");
        assert_eq!(thread_provider(&state_db, "s4"), "openai");

        assert_eq!(
            fs::read_to_string(codex_dir.join("config.toml")).expect("read config"),
            config
        );
        let backups = get_app_config_dir().join("backups").join(MIGRATION_NAME);
        assert!(
            backups.is_dir(),
            "backup written under {}",
            backups.display()
        );

        let rerun = maybe_migrate_codex_legacy_official_history_to_openai_bucket().expect("rerun");
        assert_eq!(rerun.skipped_reason.as_deref(), Some("already_migrated"));
    }

    #[test]
    #[serial]
    fn skips_legacy_official_migration_while_a_profile_still_selects_it() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        let codex_dir = home.path().join(".codex");
        fs::create_dir_all(&codex_dir).expect("create codex dir");
        fs::write(
            codex_dir.join("config.toml"),
            "[profiles.legacy]\nmodel_provider = \"cc-switch-official\"\n\n[model_providers.cc-switch-official]\nname = \"OpenAI\"\nrequires_openai_auth = true\n",
        )
        .expect("write config");
        let state_db = codex_dir.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&state_db, &[("s1", "cc-switch-official")]);

        let outcome = maybe_migrate_codex_legacy_official_history_to_openai_bucket()
            .expect("check legacy official bucket");
        assert_eq!(
            outcome.skipped_reason.as_deref(),
            Some("legacy_route_in_use")
        );
        assert_eq!(thread_provider(&state_db, "s1"), "cc-switch-official");
        // 没写完成标记：用户把 profile 改掉后下次启动照常迁移。
        assert!(
            !crate::settings::is_codex_legacy_official_history_bucket_migrated_for_dir(
                &canonical_dir_string(&codex_dir)
            )
        );
    }

    #[test]
    fn detects_provider_selected_at_top_level_or_by_a_profile() {
        let id = "cc-switch-official";
        assert!(codex_config_selects_provider(
            "model_provider = \"cc-switch-official\"\n",
            id
        ));
        assert!(codex_config_selects_provider(
            "[profiles.a]\nmodel = \"x\"\n\n[profiles.b]\nmodel_provider = \"cc-switch-official\"\n",
            id
        ));
        assert!(!codex_config_selects_provider(
            "model_provider = \"custom\"\n\n[model_providers.cc-switch-official]\nname = \"OpenAI\"\n",
            id
        ));
        assert!(!codex_config_selects_provider("not = [valid", id));
    }

    fn enable_unify_toggle(migrate_existing: bool) {
        let mut settings = crate::settings::get_settings();
        settings.unify_codex_session_history = true;
        settings.unify_codex_migrate_existing = migrate_existing.then_some(true);
        crate::settings::update_settings(settings).expect("enable unify toggle");
    }

    const UNIFIED_CONFIG: &str = "model_provider = \"custom\"\n\n[model_providers.custom]\nname = \"OpenAI\"\nrequires_openai_auth = true\nwire_api = \"responses\"\n";

    #[test]
    #[serial]
    fn history_offer_rejects_malformed_live_routes() {
        let home = TestHome::new();
        let dir = home.path().join(".codex");
        let _sqlite = EnvVarGuard::set("CODEX_SQLITE_HOME", &dir);
        fs::create_dir_all(dir.join("sessions")).unwrap();
        fs::write(
            dir.join("sessions/rollout-old.jsonl"),
            session_meta_line("old", "openai"),
        )
        .unwrap();
        let config = dir.join("config.toml");
        for malformed in [
            "model_provider = 'custom'\n[",
            "model_provider = true",
            "model_provider = 'custom'\nprofile = 1",
            "model_provider = 'custom'\nprofile = 'missing'",
            "model_provider = 'custom'\nprofile = 'work'\nprofiles.work = 1",
            "model_provider = 'custom'\nprofile = 'work'\nprofiles.work.model_provider = 1",
            "model_provider = 'custom'\nprofile = 'work'\nprofiles.work.model_provider = ''",
            "model_provider = 'custom'\nmodel_providers.custom = false",
            "model_provider = 'custom'\nsqlite_home = 1",
        ] {
            fs::write(&config, malformed).unwrap();
            assert_eq!(
                offer::preview().err().as_deref(),
                Some("historyUnavailable")
            );
            assert!(!codex_config_text_routes_custom(malformed));
        }
        let conflict =
            format!("profile = 'work'\n{UNIFIED_CONFIG}\n[profiles.work]\nmodel_provider='openai'");
        assert!(!codex_config_text_routes_custom(&conflict));
        let inherited = format!("profile = 'work'\n{UNIFIED_CONFIG}\n[profiles.work]\n");
        fs::write(&config, &inherited).unwrap();
        assert!(offer::preview().unwrap().is_some());
        assert!(codex_config_text_routes_custom(&inherited));
        let mut settings = crate::settings::get_settings();
        settings.unify_codex_session_history = false;
        crate::settings::update_settings(settings).unwrap();
        assert!(offer::preview().unwrap().is_none());
    }

    #[test]
    #[serial]
    fn history_offer_skips_session_meta_without_a_restorable_id() {
        let home = TestHome::new();
        let dir = home.path().join(".codex");
        let _sqlite = EnvVarGuard::set("CODEX_SQLITE_HOME", &dir);
        let archive = dir.join("archived_sessions");
        fs::create_dir_all(&archive).unwrap();
        fs::write(dir.join("config.toml"), UNIFIED_CONFIG).unwrap();
        let file = archive.join("rollout-old.jsonl");
        for line in [
            r#"{"type":"session_meta","payload":{"model_provider":"openai"}}"#,
            r#"{"type":"session_meta","payload":{"model_provider":"openai","id":3}}"#,
            &session_meta_line("", "openai"),
            &session_meta_line("  ", "openai"),
            &session_meta_line("custom", "custom"),
        ] {
            fs::write(&file, line).unwrap();
            assert!(offer::preview().unwrap().is_none());
        }
        fs::write(&file, session_meta_line("old", "openai")).unwrap();
        assert_eq!(offer::preview().unwrap().unwrap().count, None);
    }

    #[test]
    #[serial]
    fn history_offer_deduplicates_indexed_ids_and_only_falls_back_without_a_reliable_index() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        let dir = home.path().join(".codex");
        let secondary = home.path().join("sqlite-home");
        let _sqlite = EnvVarGuard::set("CODEX_SQLITE_HOME", &secondary);
        fs::create_dir_all(dir.join("sessions")).unwrap();
        fs::create_dir_all(&secondary).unwrap();
        fs::write(dir.join("config.toml"), UNIFIED_CONFIG).unwrap();
        let file = dir.join("sessions/rollout-old.jsonl.zst");
        fs::write(&file, b"broken").unwrap();
        let db = dir.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&db, &[("keep", "custom")]);
        assert!(offer::preview().unwrap().is_none());
        let db2 = secondary.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&db2, &[("same", "openai"), ("extra", "openai")]);
        Connection::open(&db)
            .unwrap()
            .execute("INSERT INTO threads VALUES ('same', 'openai')", [])
            .unwrap();
        assert_eq!(offer::preview().unwrap().unwrap().count, Some(2));
        fs::write(&db2, b"broken").unwrap();
        assert_eq!(
            offer::preview().err().as_deref(),
            Some("historyUnavailable")
        );
        codex_rollout_file::write_rollout(&file, session_meta_line("old", "openai").as_bytes())
            .unwrap();
        let preview = offer::preview().unwrap().unwrap();
        assert_eq!(preview.count, None);
        let before = fs::read(&file).unwrap();
        assert_eq!(
            offer::migrate_once(&preview.ticket).err().as_deref(),
            Some("historyUnavailable")
        );
        assert_eq!(fs::read(&file).unwrap(), before);
        assert!(!has_codex_official_history_unify_backup());
    }

    #[test]
    #[serial]
    fn history_offer_requires_custom_and_respects_legacy_choices() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        let dir = home.path().join(".codex");
        fs::create_dir_all(&dir).unwrap();
        let _sqlite = EnvVarGuard::set("CODEX_SQLITE_HOME", &dir);
        let db = dir.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&db, &[("official", "openai"), ("other", "custom")]);
        assert!(offer::preview().unwrap().is_none());
        let path = dir.join("config.toml");
        fs::write(
            &path,
            format!("profile = 'work'\n{UNIFIED_CONFIG}\n[profiles.work]\nmodel_provider='openai'"),
        )
        .unwrap();
        assert!(offer::preview().unwrap().is_none());
        fs::write(&path, UNIFIED_CONFIG).unwrap();
        let candidate = offer::preview().unwrap().unwrap();
        assert_eq!(candidate.count, Some(1));
        assert!(candidate.automatic);
        assert_eq!(
            serde_json::to_value(&candidate).unwrap(),
            serde_json::json!({
                "directoryKey": candidate.directory_key,
                "ticket": candidate.ticket,
                "count": 1,
                "automatic": true
            })
        );
        assert_eq!(candidate.directory_key.len(), 64);
        assert!(uuid::Uuid::parse_str(&candidate.ticket).is_ok());
        assert_eq!(
            crate::settings::get_settings().unify_codex_migrate_existing,
            None
        );
        assert_eq!(thread_provider(&db, "official"), "openai");
        assert_eq!(fs::read_to_string(path).unwrap(), UNIFIED_CONFIG);
        for permission in [Some(false), Some(true)] {
            let mut s = crate::settings::get_settings();
            s.unify_codex_migrate_existing = permission;
            crate::settings::update_settings(s).unwrap();
            assert!(!offer::preview().unwrap().unwrap().automatic);
        }
    }

    #[test]
    #[serial]
    fn history_offer_reads_archives_without_creating_a_database() {
        let home = TestHome::new();
        let dir = home.path().join(".codex");
        let _sqlite = EnvVarGuard::set("CODEX_SQLITE_HOME", &dir);
        let archive = dir.join("archived_sessions");
        fs::create_dir_all(&archive).unwrap();
        fs::write(dir.join("config.toml"), UNIFIED_CONFIG).unwrap();
        let file = archive.join("rollout-old.jsonl.zst");
        fs::write(&file, b"broken").unwrap();
        assert!(offer::preview().is_err());
        let line = session_meta_line("old", "openai");
        codex_rollout_file::write_rollout(&file, line.as_bytes()).unwrap();
        let before = fs::read(&file).unwrap();
        let candidate = offer::preview().unwrap().unwrap();
        assert_eq!(candidate.count, None);
        assert!(candidate.automatic);
        assert!(!dir.join(CODEX_STATE_DB_FILENAME).exists());
        assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    #[serial]
    fn one_time_history_restore_keeps_thread_ids_scoped_to_each_database() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        let dir = home.path().join(".codex");
        let secondary = dir.join("sqlite-home");
        fs::create_dir_all(&secondary).unwrap();
        fs::write(
            dir.join("config.toml"),
            format!("sqlite_home = '{}'\n{UNIFIED_CONFIG}", secondary.display()),
        )
        .unwrap();
        let first = dir.join(CODEX_STATE_DB_FILENAME);
        let second = secondary.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&first, &[("same", "openai"), ("other", "custom")]);
        seed_threads(&second, &[("same", "custom"), ("other", "openai")]);
        let ticket = offer::preview().unwrap().unwrap().ticket;
        assert_eq!(offer::migrate_once(&ticket).unwrap().rows, 2);
        let mut settings = crate::settings::get_settings();
        settings.unify_codex_session_history = false;
        crate::settings::update_settings(settings).unwrap();
        let restored = restore_codex_official_history_from_backups().unwrap();
        assert_eq!(restored.restored_state_rows, 2);
        assert_eq!(thread_provider(&first, "same"), "openai");
        assert_eq!(thread_provider(&first, "other"), "custom");
        assert_eq!(thread_provider(&second, "same"), "custom");
        assert_eq!(thread_provider(&second, "other"), "openai");
    }

    #[test]
    fn official_history_never_updates_rows_added_after_the_backup_snapshot() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = tempdir().unwrap();
        let dir = home.path();
        let db = dir.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&db, &[("original", "openai")]);
        let writer = Connection::open(&db).unwrap();
        writer
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 BEGIN IMMEDIATE;
                 INSERT INTO threads VALUES ('late', 'openai');",
            )
            .unwrap();
        let root = dir.join("backup");
        let backup = root.join("state").join(CODEX_STATE_DB_FILENAME);
        // 写锁一直持有至迁移读取了备份快照。此时新会话尚未提交，备份里没有它。
        std::thread::scope(|scope| {
            let migration = scope.spawn(|| {
                migrate_codex_state_db_provider_bucket(&db, dir, &source_ids(&["openai"]), &root)
            });
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !fs::metadata(&backup).is_ok_and(|m| m.len() > 0) {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            writer.execute_batch("COMMIT").unwrap();
            assert_eq!(migration.join().unwrap().unwrap(), 1);
        });
        assert_eq!(thread_provider(&db, "original"), "custom");
        assert_eq!(thread_provider(&db, "late"), "openai");
        assert_eq!(thread_provider(&backup, "original"), "openai");
        let count: i64 = Connection::open(backup)
            .unwrap()
            .query_row("SELECT count(*) FROM threads", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    #[serial]
    fn one_time_history_only_migrates_archives_with_restorable_ids() {
        let home = TestHome::new();
        let dir = home.path().join(".codex");
        let _sqlite = EnvVarGuard::set("CODEX_SQLITE_HOME", &dir);
        let archive = dir.join("archived_sessions");
        fs::create_dir_all(&archive).unwrap();
        fs::write(dir.join("config.toml"), UNIFIED_CONFIG).unwrap();
        let invalid = archive.join("rollout-invalid.jsonl");
        let content = concat!(
            "{\"type\":\"session_meta\",\"payload\":{\"model_provider\":\"openai\"}}\n",
            "{\"type\":\"session_meta\",\"payload\":{\"model_provider\":\"openai\",\"id\":3}}\n",
            "{\"type\":\"session_meta\",\"payload\":{\"model_provider\":\"openai\",\"id\":\"\"}}\n",
            "{\"type\":\"session_meta\",\"payload\":{\"model_provider\":\"openai\",\"id\":\"  \"}}\n"
        );
        fs::write(&invalid, content).unwrap();
        let valid = archive.join("rollout-official.jsonl");
        fs::write(&valid, session_meta_line("official", "openai")).unwrap();
        let ticket = offer::preview().unwrap().unwrap().ticket;
        let done = offer::migrate_once(&ticket).unwrap();
        assert_eq!((done.files, done.rows), (1, 0));
        assert_eq!(fs::read_to_string(&invalid).unwrap(), content);
        assert!(fs::read_to_string(&valid).unwrap().contains("custom"));
    }

    #[test]
    #[serial]
    #[allow(clippy::incompatible_msrv)]
    fn official_history_respects_native_writer_and_maintenance_during_migration_and_restore() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        let dir = home.path().join(".codex");
        let _sqlite = EnvVarGuard::set("CODEX_SQLITE_HOME", &dir);
        for subdir in ["sessions", ".tmp", "thread-writer-locks"] {
            fs::create_dir_all(dir.join(subdir)).unwrap();
        }
        fs::write(dir.join("config.toml"), UNIFIED_CONFIG).unwrap();
        let id = "0192aa80-ae99-7e02-9e84-ca7cb872458c";
        let rollout = "0192aa80-ae99-7e02-9e84-ca7cb872458d";
        let file = dir.join(format!(
            "sessions/rollout-2026-01-02T03-04-05-{rollout}.jsonl"
        ));
        let original = session_meta_line(id, "openai");
        fs::write(&file, &original).unwrap();
        let db = dir.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&db, &[(id, "openai")]);
        let locks = [
            dir.join(format!("thread-writer-locks/{id}.lock")),
            dir.join(".tmp/rollout-maintenance.lock"),
            dir.join("thread-writer-locks/.coordination.lock"),
        ];
        for path in &locks {
            fs::write(path, "").unwrap();
        }
        let hold = |path: &Path| {
            let lock = fs::File::options()
                .read(true)
                .write(true)
                .open(path)
                .unwrap();
            lock.try_lock().unwrap();
            lock
        };
        for path in &locks {
            let _lock = hold(path);
            let ticket = offer::preview().unwrap().unwrap().ticket;
            assert_eq!(
                offer::migrate_once(&ticket).err().as_deref(),
                Some("historyMigrationFailed")
            );
            assert_eq!(fs::read_to_string(&file).unwrap(), original);
            assert_eq!(thread_provider(&db, id), "openai");
        }
        // A different thread's writer must not block this session, even if its ID is the filename.
        let other = dir.join(format!("thread-writer-locks/{rollout}.lock"));
        fs::write(&other, "").unwrap();
        let _other = hold(&other);
        let ticket = offer::preview().unwrap().unwrap().ticket;
        let moved = offer::migrate_once(&ticket).unwrap();
        assert_eq!((moved.files, moved.rows), (1, 1));
        let migrated = fs::read_to_string(&file).unwrap();
        assert!(migrated.contains("custom"));
        let mut settings = crate::settings::get_settings();
        settings.unify_codex_session_history = false;
        crate::settings::update_settings(settings).unwrap();
        for path in &locks {
            let _lock = hold(path);
            assert!(restore_codex_official_history_from_backups().is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), migrated);
            assert_eq!(thread_provider(&db, id), "custom");
        }
        let restored = restore_codex_official_history_from_backups().unwrap();
        assert_eq!(
            (restored.restored_jsonl_files, restored.restored_state_rows),
            (1, 1)
        );
        assert!(fs::read_to_string(&file).unwrap().contains("openai"));
        assert_eq!(thread_provider(&db, id), "openai");
    }

    #[test]
    #[serial]
    fn official_history_enumerates_both_trees_before_writing_sessions_or_index() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        let dir = home.path().join(".codex");
        let _sqlite = EnvVarGuard::set("CODEX_SQLITE_HOME", &dir);
        fs::create_dir_all(dir.join("sessions")).unwrap();
        fs::write(dir.join("config.toml"), UNIFIED_CONFIG).unwrap();
        let file = dir.join("sessions/rollout-a.jsonl");
        let original = session_meta_line("a", "openai");
        fs::write(&file, &original).unwrap();
        let db = dir.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&db, &[("a", "openai")]);
        let archive = dir.join("archived_sessions");
        fs::write(&archive, "not a directory").unwrap();
        let ticket = offer::preview().unwrap().unwrap().ticket;
        assert_eq!(
            offer::migrate_once(&ticket).err().as_deref(),
            Some("historyMigrationFailed")
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
        assert_eq!(thread_provider(&db, "a"), "openai");

        fs::remove_file(&archive).unwrap();
        let ticket = offer::preview().unwrap().unwrap().ticket;
        let done = offer::migrate_once(&ticket).unwrap();
        assert_eq!((done.files, done.rows), (1, 1));
        assert!(!dir.join("thread-writer-locks").exists());
        assert!(!dir.join(".tmp/rollout-maintenance.lock").exists());
        let mut settings = crate::settings::get_settings();
        settings.unify_codex_session_history = false;
        crate::settings::update_settings(settings).unwrap();
        fs::write(&archive, "not a directory").unwrap();
        assert!(restore_codex_official_history_from_backups().is_err());
        assert!(fs::read_to_string(&file).unwrap().contains("custom"));
        assert_eq!(thread_provider(&db, "a"), "custom");
        fs::remove_file(&archive).unwrap();
        let restored = restore_codex_official_history_from_backups().unwrap();
        assert_eq!(
            (restored.restored_jsonl_files, restored.restored_state_rows),
            (1, 1)
        );
    }

    #[test]
    #[serial]
    fn one_time_history_retry_retains_the_original_backup_after_a_partial_failure() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        let dir = home.path().join(".codex");
        let _sqlite = EnvVarGuard::set("CODEX_SQLITE_HOME", &dir);
        fs::create_dir_all(dir.join("sessions")).unwrap();
        fs::write(dir.join("config.toml"), UNIFIED_CONFIG).unwrap();
        let file = dir.join("sessions/rollout-a.jsonl");
        fs::write(&file, session_meta_line("a", "openai")).unwrap();
        let db = dir.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&db, &[("a", "openai")]);
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER fail_migration BEFORE UPDATE ON threads
             BEGIN SELECT RAISE(ABORT, 'synthetic failure'); END;",
        )
        .unwrap();
        let first = offer::preview().unwrap().unwrap().ticket;
        assert_eq!(
            offer::migrate_once(&first).err().as_deref(),
            Some("historyMigrationFailed")
        );
        assert!(fs::read_to_string(&file).unwrap().contains("custom"));
        assert_eq!(thread_provider(&db, "a"), "openai");
        let ledger = official_history_unify_backup_parent();
        let generation = fs::read_dir(&ledger)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let meta: Value =
            serde_json::from_slice(&fs::read(generation.join("meta.json")).unwrap()).unwrap();
        assert_eq!(meta["codexConfigDir"], canonical_dir_string(&dir));
        conn.execute_batch("DROP TRIGGER fail_migration").unwrap();
        assert_eq!(
            offer::migrate_once(&first).err().as_deref(),
            Some("historyChanged")
        );
        let next = offer::preview().unwrap().unwrap().ticket;
        let done = offer::migrate_once(&next).unwrap();
        assert_eq!((done.files, done.rows), (0, 1));
        assert_eq!(fs::read_dir(&ledger).unwrap().count(), 2);
        let mut settings = crate::settings::get_settings();
        settings.unify_codex_session_history = false;
        crate::settings::update_settings(settings).unwrap();
        let restored = restore_codex_official_history_from_backups().unwrap();
        assert_eq!(
            (restored.restored_jsonl_files, restored.restored_state_rows),
            (1, 1)
        );
        assert!(fs::read_to_string(&file).unwrap().contains("openai"));
        assert_eq!(thread_provider(&db, "a"), "openai");
    }

    #[test]
    #[serial]
    fn one_time_history_migration_restores_without_granting_startup_access() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        let dir = home.path().join(".codex");
        let _sqlite = EnvVarGuard::set("CODEX_SQLITE_HOME", &dir);
        fs::create_dir_all(dir.join("archived_sessions")).unwrap();
        fs::write(dir.join("config.toml"), UNIFIED_CONFIG).unwrap();
        let file = dir.join("archived_sessions/rollout-a.jsonl.zst");
        codex_rollout_file::write_rollout(&file, session_meta_line("a", "openai").as_bytes())
            .unwrap();
        let db = dir.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&db, &[("a", "openai"), ("keep", "custom")]);
        let t = offer::preview().unwrap().unwrap().ticket;
        let done = offer::migrate_once(&t).unwrap();
        assert_eq!((done.files, done.rows), (1, 1));
        assert!(offer::migrate_once(&t).is_err());
        assert!(crate::settings::get_settings()
            .unify_codex_migrate_existing
            .is_none());
        assert_eq!(thread_provider(&db, "a"), "custom");
        assert!(has_codex_official_history_unify_backup());
        assert_eq!(
            maybe_migrate_codex_official_history_to_unified_bucket()
                .unwrap()
                .skipped_reason
                .as_deref(),
            Some("stock_migration_not_requested")
        );
        let mut settings = crate::settings::get_settings();
        settings.unify_codex_session_history = false;
        crate::settings::update_settings(settings).unwrap();
        let restored = restore_codex_official_history_from_backups().unwrap();
        assert_eq!(
            (restored.restored_jsonl_files, restored.restored_state_rows),
            (1, 1)
        );
        assert!(codex_rollout_file::read_to_string(&file)
            .unwrap()
            .contains("openai"));
        assert_eq!(thread_provider(&db, "a"), "openai");
        assert_eq!(thread_provider(&db, "keep"), "custom");
    }

    #[test]
    #[serial]
    fn one_time_history_consent_expires_when_the_directory_or_route_changes() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        let a = home.path().join(".codex");
        let b = home.path().join("other");
        let _sqlite = EnvVarGuard::set("CODEX_SQLITE_HOME", &home.path().join("empty"));
        for dir in [&a, &b] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("config.toml"), UNIFIED_CONFIG).unwrap();
            seed_threads(&dir.join(CODEX_STATE_DB_FILENAME), &[("same", "openai")]);
        }
        let first = offer::preview().unwrap().unwrap();
        let mut settings = crate::settings::get_settings();
        settings.codex_config_dir = Some(b.to_string_lossy().to_string());
        crate::settings::update_settings(settings).unwrap();
        let second = offer::preview().unwrap().unwrap();
        assert_ne!(first.directory_key, second.directory_key);
        assert!(offer::migrate_once(&first.ticket).is_err());
        fs::write(b.join("config.toml"), "model_provider='openai'").unwrap();
        assert!(offer::migrate_once(&second.ticket).is_err());
        for dir in [&a, &b] {
            assert_eq!(
                thread_provider(&dir.join(CODEX_STATE_DB_FILENAME), "same"),
                "openai"
            );
        }
    }

    thread_local! {
        pub(super) static AFTER_HISTORY_BACKUP: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
        pub(super) static BEFORE_HISTORY_LOCK: std::cell::Cell<Option<fn()>> = const { std::cell::Cell::new(None) };
    }

    #[test]
    #[serial]
    fn unify_migration_rechecks_recurring_grant_and_scope_after_waiting() {
        let home = TestHome::new();
        let dir = home.path().join(".codex");
        let other = home.path().join("other");
        let _sqlite = EnvVarGuard::set("CODEX_SQLITE_HOME", &dir);
        let original = session_meta_line("a", "openai");
        for root in [&dir, &other] {
            fs::create_dir_all(root.join("sessions")).unwrap();
            fs::write(root.join("sessions/rollout-a.jsonl"), &original).unwrap();
        }
        // Interpose the concurrent change deterministically after the fast path, before the mutex.
        let changes: [fn(); 4] = [
            || {
                let mut settings = crate::settings::get_settings();
                settings.unify_codex_session_history = false;
                crate::settings::update_settings(settings).unwrap();
            },
            || enable_unify_toggle(false),
            || {
                let mut settings = crate::settings::get_settings();
                let next = get_codex_config_dir().with_file_name("other");
                settings.codex_config_dir = Some(next.to_string_lossy().into_owned());
                crate::settings::update_settings(settings).unwrap();
            },
            || {
                fs::write(
                    get_codex_config_dir().join("config.toml"),
                    "model_provider='custom'",
                )
                .unwrap();
            },
        ];
        for change in changes {
            let mut settings = crate::settings::get_settings();
            settings.unify_codex_session_history = true;
            settings.unify_codex_migrate_existing = Some(true);
            settings.codex_config_dir = None;
            crate::settings::update_settings(settings).unwrap();
            for root in [&dir, &other] {
                fs::write(root.join("config.toml"), UNIFIED_CONFIG).unwrap();
            }
            BEFORE_HISTORY_LOCK.set(Some(change));
            let outcome = maybe_migrate_codex_official_history_to_unified_bucket().unwrap();
            assert_eq!(outcome.migrated_jsonl_files, 0);
            assert!(outcome.skipped_reason.is_some());
            for root in [&dir, &other] {
                assert_eq!(
                    fs::read_to_string(root.join("sessions/rollout-a.jsonl")).unwrap(),
                    original
                );
            }
            assert!(!has_codex_official_history_unify_backup());
        }
    }

    #[test]
    fn official_history_aborts_when_native_coordination_appears_during_backup() {
        let home = tempdir().unwrap();
        let dir = home.path();
        let file = dir.join("rollout-a.jsonl");
        let original = session_meta_line("a", "openai");
        fs::write(&file, &original).unwrap();
        AFTER_HISTORY_BACKUP.set(Some(|dir| {
            fs::create_dir_all(dir.join("thread-writer-locks")).unwrap();
            fs::write(dir.join("thread-writer-locks/.coordination.lock"), "").unwrap();
        }));
        let sources = HashSet::from(["openai".to_owned()]);
        assert!(rewrite_codex_session_file_for_provider_bucket(
            &file,
            dir,
            &sources,
            &dir.join("backup")
        )
        .is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
        assert!(rewrite_codex_session_file_for_provider_bucket(
            &file,
            dir,
            &sources,
            &dir.join("retry")
        )
        .unwrap());
    }

    #[test]
    fn official_history_refuses_to_split_hard_linked_sessions() {
        let home = tempdir().unwrap();
        let dir = home.path();
        let file = dir.join("rollout-a.jsonl");
        let original = session_meta_line("a", "openai");
        fs::write(&file, &original).unwrap();
        fs::hard_link(&file, dir.join("another-name")).unwrap();
        let sources = HashSet::from(["openai".to_owned()]);
        assert!(rewrite_codex_session_file_for_provider_bucket(
            &file,
            dir,
            &sources,
            &dir.join("backup")
        )
        .is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
    }

    #[test]
    fn official_history_rechecks_identity_even_if_length_and_mtime_match() {
        let home = tempdir().unwrap();
        let dir = home.path();
        let file = dir.join("rollout-a.jsonl");
        fs::write(&file, session_meta_line("a", "openai")).unwrap();
        let modified = fs::metadata(&file).unwrap().modified().unwrap();
        let replacement = session_meta_line("b", "openai");
        let result = rewrite_codex_session_file_lines(&file, dir, &dir.join("backup"), |line| {
            let other = dir.join("other");
            fs::write(&other, &replacement).unwrap();
            fs::File::options()
                .write(true)
                .open(&other)
                .unwrap()
                .set_modified(modified)
                .unwrap();
            fs::rename(other, &file).unwrap();
            Some(line.replace("openai", "custom"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), replacement);
    }

    #[test]
    #[serial]
    fn unify_migration_keeps_moving_new_official_sessions_after_opt_in() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        enable_unify_toggle(true);
        let codex_dir = home.path().join(".codex");
        let session_dir = codex_dir.join("sessions/2026/11/08");
        fs::create_dir_all(&session_dir).expect("create session dir");
        fs::write(codex_dir.join("config.toml"), UNIFIED_CONFIG).expect("write config");
        fs::write(
            session_dir.join("rollout-s1.jsonl"),
            session_meta_line("s1", "openai"),
        )
        .expect("write s1");
        fs::write(
            session_dir.join("rollout-s2.jsonl"),
            session_meta_line("s2", "custom"),
        )
        .expect("write s2");
        let state_db = codex_dir.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&state_db, &[("s1", "openai"), ("s2", "custom")]);

        let first = maybe_migrate_codex_official_history_to_unified_bucket().expect("first pass");
        assert_eq!(first.skipped_reason, None);
        assert_eq!(first.migrated_jsonl_files, 1);
        assert_eq!(first.migrated_state_rows, 1);
        assert_eq!(thread_provider(&state_db, "s1"), "custom");

        // 之后又冒出一个 openai 会话（例如开关关过又开、或绕过 CC Switch 用过 Codex）：
        // 完成标记不再挡住，下一次照样迁。
        fs::write(
            session_dir.join("rollout-s3.jsonl"),
            session_meta_line("s3", "openai"),
        )
        .expect("write s3");
        Connection::open(&state_db)
            .expect("open state db")
            .execute(
                "INSERT INTO threads (id, model_provider) VALUES ('s3', 'openai')",
                [],
            )
            .expect("insert s3");
        let second = maybe_migrate_codex_official_history_to_unified_bucket().expect("second pass");
        assert_eq!(second.skipped_reason, None);
        assert_eq!(second.migrated_state_rows, 1);
        assert_eq!(thread_provider(&state_db, "s3"), "custom");
        assert!(fs::read_to_string(session_dir.join("rollout-s3.jsonl"))
            .expect("read s3")
            .contains("\"model_provider\":\"custom\""));

        // 再没有 openai 线程：只查一次 state DB 就返回，不扫会话目录。
        let third = maybe_migrate_codex_official_history_to_unified_bucket().expect("third pass");
        assert_eq!(third.skipped_reason.as_deref(), Some("nothing_to_migrate"));
    }

    #[test]
    #[serial]
    fn unify_migration_waits_until_live_selects_the_shared_bucket() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        enable_unify_toggle(true);
        let codex_dir = home.path().join(".codex");
        fs::create_dir_all(&codex_dir).expect("create codex dir");
        fs::write(codex_dir.join("config.toml"), "model = \"gpt-5.5\"\n").expect("write config");
        let state_db = codex_dir.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&state_db, &[("s1", "openai")]);

        let outcome = maybe_migrate_codex_official_history_to_unified_bucket().expect("check");
        assert_eq!(outcome.skipped_reason.as_deref(), Some("live_not_unified"));
        assert_eq!(thread_provider(&state_db, "s1"), "openai");
    }

    #[test]
    #[serial]
    fn unify_migration_leaves_sessions_alone_without_opt_in() {
        if crate::config::sqlite_unsupported_in_temp_dir() {
            return;
        }
        let home = TestHome::new();
        enable_unify_toggle(false);
        let codex_dir = home.path().join(".codex");
        fs::create_dir_all(&codex_dir).expect("create codex dir");
        fs::write(codex_dir.join("config.toml"), UNIFIED_CONFIG).expect("write config");
        let state_db = codex_dir.join(CODEX_STATE_DB_FILENAME);
        seed_threads(&state_db, &[("s1", "openai")]);

        let outcome = maybe_migrate_codex_official_history_to_unified_bucket().expect("check");
        assert_eq!(
            outcome.skipped_reason.as_deref(),
            Some("stock_migration_not_requested")
        );
        assert_eq!(thread_provider(&state_db, "s1"), "openai");
    }

    #[test]
    fn history_bucket_defaults_to_builtin_openai() {
        assert_eq!(
            codex_config_text_history_bucket("model = \"gpt-5.5\"\n").as_deref(),
            Some("openai")
        );
        assert_eq!(
            codex_config_text_history_bucket(UNIFIED_CONFIG).as_deref(),
            Some("custom")
        );
        assert_eq!(codex_config_text_history_bucket("not = [valid"), None);
    }

    #[test]
    fn split_hint_only_when_switch_crosses_managed_buckets_with_old_threads() {
        let custom = UNIFIED_CONFIG;
        let official = "model = \"gpt-5.5\"\n";

        let hint = codex_history_split_hint_for("openai", custom, |bucket| {
            assert_eq!(bucket, "openai", "counts the bucket that just got locked");
            Some(3)
        });
        assert_eq!(
            hint,
            Some(CodexHistorySplitHint {
                previous_bucket: "openai".to_string(),
                current_bucket: "custom".to_string(),
                locked_threads: 3,
            })
        );
        assert!(codex_history_split_hint_for("custom", official, |_| Some(2)).is_some());

        // 没换组 / 换的不是 CC Switch 管的两组 / 旧组没线程 / 读不到 state DB：都不提示。
        assert_eq!(
            codex_history_split_hint_for("custom", custom, |_| Some(9)),
            None
        );
        assert_eq!(
            codex_history_split_hint_for("cc-switch-official", official, |_| Some(9)),
            None
        );
        assert_eq!(
            codex_history_split_hint_for("openai", custom, |_| Some(0)),
            None
        );
        assert_eq!(
            codex_history_split_hint_for("openai", custom, |_| None),
            None
        );
    }
}
