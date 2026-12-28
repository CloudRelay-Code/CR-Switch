//! Codex 会话压缩开关：`config.toml` 的 `[features] local_thread_store_compression`。
//!
//! 开启后 Codex 每次启动在后台把 7 天没动过的 rollout 压成 `.jsonl.zst`
//! （见 `codex_rollout_file`），CC Switch 的会话管理与用量统计照常读取。
//! Codex 的 rollout 编码器固定使用 zstd 3 级。CR-Switch 在后台维护时以 22 级重压冷归档。
//! 缺键时补上默认值；用户的选择保存在 `config.toml`，经写入引擎落盘。

mod archive;
pub(crate) use archive::{HistoryPublication, HistorySource};
pub(crate) mod maintenance;

use std::path::Path;
use toml_edit::value;

use crate::app_config::AppType;
use crate::codex_config::{codex_config_feature_value, get_codex_config_path};
use crate::database::Database;
use crate::error::AppError;
use crate::live::engine::{read_current, LiveFile};
use crate::live::patch::toml::{parse, TomlPatch};
use crate::live::patch::KeyPath;
use crate::mode::operation::{AppWrite, FileChange};
use crate::mode::state::{op, PendingTarget};
use crate::session_manager::providers::codex::session_roots;

const FEATURE_KEY: &str = "local_thread_store_compression";

fn read_enabled(path: &Path) -> Result<Option<bool>, AppError> {
    let bytes = read_current(path)?;
    let doc = parse(path, bytes.as_deref())?;
    Ok(codex_config_feature_value(&doc, FEATURE_KEY))
}

/// Codex 自身默认关闭，必须把缺失的开关写到它实际读取的文件。
pub fn ensure_default(db: &Database) -> Result<bool, AppError> {
    update(db, None)
}

pub fn set_enabled(db: &Database, enabled: bool) -> Result<bool, AppError> {
    update(db, Some(enabled))
}

fn update(db: &Database, requested: Option<bool>) -> Result<bool, AppError> {
    let write = AppWrite::begin(db, AppType::Codex.as_str())?;
    let path = get_codex_config_path();
    if let Some(current) = read_enabled(&path)? {
        if requested.is_none() || requested == Some(current) {
            return Ok(current);
        }
    }
    let key = KeyPath::new(&["features", FEATURE_KEY]);
    let patch = match requested {
        Some(enabled) => TomlPatch {
            set: vec![(key, value(enabled))],
            ..TomlPatch::default()
        },
        // 若用户恰好在引擎重读文件前保存了关闭，seed 会保留它。
        None => TomlPatch {
            seed: vec![(key, value(true))],
            ..TomlPatch::default()
        },
    };
    write.run(
        op::APPLY,
        &[FileChange {
            file: LiveFile::private(&path),
            patch: &patch,
        }],
        PendingTarget::default(),
    )?;
    read_enabled(&path)?
        .ok_or_else(|| AppError::Config(format!("无法读取 [features] {FEATURE_KEY}")))
}

/// Codex 会话目录（`sessions/` + `archived_sessions/`）当前占用的字节数。
pub fn sessions_disk_usage() -> u64 {
    session_roots()
        .iter()
        .map(|root| crate::services::backup_storage::path_size(root))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestHome;
    use serial_test::serial;
    use std::fs;

    #[test]
    #[serial]
    fn fresh_install_writes_default_and_saved_off_survives_restart() {
        let home = TestHome::new();
        let db = Database::memory().unwrap();
        let path = home.path().join(".codex/config.toml");
        assert_eq!(get_codex_config_path(), path);
        assert!(!path.exists());
        assert!(ensure_default(&db).unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[features]\nlocal_thread_store_compression = true\n"
        );

        assert!(!set_enabled(&db, false).unwrap());
        crate::settings::reload_settings().unwrap();
        assert!(!ensure_default(&db).unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[features]\nlocal_thread_store_compression = false\n"
        );
        assert!(set_enabled(&db, true).unwrap());
        assert!(ensure_default(&db).unwrap());
    }

    #[test]
    #[serial]
    fn missing_key_in_custom_directory_preserves_other_settings() {
        let home = TestHome::new();
        let db = Database::memory().unwrap();
        let dir = home.path().join("custom-codex");
        crate::settings::update_settings(crate::settings::AppSettings {
            codex_config_dir: Some(dir.to_str().unwrap().into()),
            ..Default::default()
        })
        .unwrap();
        fs::create_dir(&dir).unwrap();
        let path = dir.join("config.toml");
        let before = "# my config\nmodel = \"gpt-5\"\n\n[features]\nweb_search = true # keep\n";
        fs::write(&path, before).unwrap();
        assert!(ensure_default(&db).unwrap());
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            format!("{before}{FEATURE_KEY} = true\n")
        );
        assert!(!home.path().join(".codex/config.toml").exists());
    }

    #[test]
    #[serial]
    fn initializing_preserves_explicit_values_and_legacy_tables_byte_for_byte() {
        let _home = TestHome::new();
        let db = Database::memory().unwrap();
        let path = get_codex_config_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for (value, enabled) in [
            ("false", false),
            ("true", true),
            ("{ enabled = false }", false),
            ("{ enabled = true }", true),
        ] {
            let before = format!("[features]\r\n{FEATURE_KEY} = {value} # mine\r\n");
            fs::write(&path, &before).unwrap();
            assert_eq!(ensure_default(&db).unwrap(), enabled);
            assert_eq!(fs::read_to_string(&path).unwrap(), before);
            assert_eq!(set_enabled(&db, !enabled).unwrap(), !enabled);
            let text = fs::read_to_string(&path).unwrap();
            let config: toml::Table = toml::from_str(&text).unwrap();
            assert_eq!(config["features"][FEATURE_KEY].as_bool(), Some(!enabled));
        }
    }

    #[test]
    #[serial]
    fn concurrent_opt_out_wins_over_default() {
        let _home = TestHome::new();
        let db = Database::memory().unwrap();
        let before = "[features]\nlocal_thread_store_compression = false # saved externally\n";
        crate::mode::operation::failpoint::on_before_publish(Some(Box::new(move |_, path| {
            fs::write(path, before).unwrap();
        })));
        let result = ensure_default(&db);
        crate::mode::operation::failpoint::on_before_publish(None);
        assert!(!result.unwrap());
        assert_eq!(fs::read_to_string(get_codex_config_path()).unwrap(), before);
    }

    #[test]
    #[serial]
    fn malformed_config_is_reported_and_preserved() {
        let _home = TestHome::new();
        let db = Database::memory().unwrap();
        let path = get_codex_config_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let invalid = "[features\n";
        fs::write(&path, invalid).unwrap();
        assert!(ensure_default(&db).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), invalid);
    }
}
