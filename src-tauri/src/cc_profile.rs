//! First-run import from CC Switch. Only CR-Switch opens the resulting database for writes.
use crate::{config, database::Database, error::AppError};
use rusqlite::{backup::Backup, Connection, OpenFlags};
use serde_json::Value;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

const DB: &str = "cc-switch.db";

fn legacy_device() -> PathBuf {
    config::get_home_dir().join(".cc-switch")
}

fn legacy_data_dir() -> PathBuf {
    let default = legacy_device();
    // Test and sandbox launches must never discover the actual user's profile.
    if config::test_home_override().is_some() {
        return default;
    }
    if let Some(store) = dirs::data_dir().map(|p| p.join("com.ccswitch.desktop/app_paths.json")) {
        if let Some(raw) = fs::read(store)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|v| {
                v["app_config_dir_override"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
        {
            let dir = crate::app_store::resolve_path(&raw);
            if dir.is_dir() {
                return dir;
            }
        }
    }
    #[cfg(windows)]
    if !default.join(DB).exists() {
        if let Some(home) = std::env::var_os("HOME") {
            let dir = PathBuf::from(home).join(".cc-switch");
            if dir.join(DB).is_file() {
                return dir;
            }
        }
    }
    default
}

pub(crate) fn is_legacy_directory(path: &Path) -> bool {
    let canonical = fs::canonicalize(path).ok();
    [legacy_device(), legacy_data_dir()].iter().any(|base| {
        config::path_is_within(base, path)
            || canonical
                .as_ref()
                .zip(fs::canonicalize(base).ok())
                .is_some_and(|(p, b)| config::path_is_within(&b, p))
    })
}

pub(crate) fn alongside_cc_switch() -> bool {
    let dir = legacy_data_dir();
    dir.join(DB).is_file() || dir.join("config.json").is_file()
}

pub(crate) fn prepare() -> Result<(), AppError> {
    let dest = config::get_app_config_dir();
    if is_legacy_directory(&dest) || is_legacy_directory(&config::device_dir()) {
        return Err(AppError::Config(
            "CR-Switch 需要独立于 CC Switch 的数据目录".into(),
        ));
    }
    if crate::app_store::get_app_config_dir_override().is_none() {
        import_profile(&legacy_data_dir(), &legacy_device(), &dest)?;
    }
    Ok(())
}

fn publish(tmp: NamedTempFile, dest: &Path) -> Result<(), AppError> {
    match tmp.persist_noclobber(dest) {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(AppError::io(dest, e.error)),
    }
}

fn temp_for(dest: &Path) -> Result<NamedTempFile, AppError> {
    NamedTempFile::new_in(dest.parent().expect("profile file has parent"))
        .map_err(|e| AppError::io(dest, e))
}

fn copy_profile_entry(source: &Path, dest: &Path) -> Result<(), AppError> {
    let ty = match fs::symlink_metadata(source) {
        Ok(meta) => meta.file_type(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(AppError::io(source, e)),
    };
    // Never follow a skill link out of the source or back into it from the destination.
    if ty.is_symlink() || dest.is_symlink() {
        return Ok(());
    }
    if ty.is_dir() {
        fs::create_dir_all(dest).map_err(|e| AppError::io(dest, e))?;
        for entry in fs::read_dir(source).map_err(|e| AppError::io(source, e))? {
            let entry = entry.map_err(|e| AppError::io(source, e))?;
            copy_profile_entry(&entry.path(), &dest.join(entry.file_name()))?;
        }
    } else if ty.is_file() && !dest.exists() {
        let mut tmp = temp_for(dest)?;
        let mut input = fs::File::open(source).map_err(|e| AppError::io(source, e))?;
        io::copy(&mut input, &mut tmp).map_err(|e| AppError::io(dest, e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if input
                .metadata()
                .map_err(|e| AppError::io(source, e))?
                .permissions()
                .mode()
                & 0o100
                != 0
            {
                tmp.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o700))
                    .map_err(|e| AppError::io(dest, e))?;
            }
        }
        publish(tmp, dest)?;
    }
    Ok(())
}

fn import_profile(source: &Path, device: &Path, dest: &Path) -> Result<(), AppError> {
    let legacy_db = source.join(DB);
    let legacy_json = source.join("config.json");
    if dest.join(DB).exists()
        || dest.join("config.json").exists()
        || (!legacy_db.is_file() && !legacy_json.is_file())
    {
        return Ok(());
    }
    fs::create_dir_all(dest).map_err(|e| AppError::io(dest, e))?;
    let tmp = if legacy_db.is_file() {
        let tmp = temp_for(&dest.join(DB))?;
        let old = Connection::open_with_flags(&legacy_db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut snapshot = Connection::open(tmp.path())?;
        // SQLite backup includes committed WAL pages while the other app is running.
        Database::complete_backup(&Backup::new(&old, &mut snapshot)?, "复制 CC Switch 数据库")?;
        drop(old);
        snapshot.pragma_update(None, "journal_mode", "DELETE")?;
        let version = Database::get_user_version(&snapshot)?;
        if version <= crate::database::SCHEMA_VERSION {
            Database::create_tables_on_conn(&snapshot)?;
            Database::apply_schema_migrations_on_conn(&snapshot)?;
            let alternate_port = snapshot.query_row(
                "SELECT EXISTS(SELECT 1 FROM proxy_config WHERE listen_port = 15722)",
                [],
                |r| r.get::<_, bool>(0),
            )?;
            let port = if alternate_port { 15723 } else { 15722 };
            snapshot.execute(
                "UPDATE proxy_config SET proxy_enabled=0, enabled=0, listen_port=?1",
                [port],
            )?;
            snapshot.execute("DELETE FROM proxy_live_backup", [])?;
        }
        snapshot
            .close()
            .map_err(|(_, e)| AppError::Database(e.to_string()))?;
        Some(tmp)
    } else {
        None
    };
    let settings_path = device.join("settings.json");
    let settings_dest = dest.join("settings.json");
    if settings_path.is_file() && !settings_dest.exists() {
        let mut settings: Value = config::read_json_file(&settings_path)?;
        if let Some(map) = settings.as_object_mut() {
            // Device automation, sync sessions and client ownership start fresh.
            map.retain(|key, _| {
                key.starts_with("currentProvider")
                    || matches!(
                        key.as_str(),
                        "language"
                            | "theme"
                            | "showInTray"
                            | "minimizeToTrayOnClose"
                            | "usageDisplay"
                            | "visibleApps"
                            | "preferredTerminal"
                            | "localMigrations"
                            | "firstRunNoticeConfirmed"
                            | "newLayoutNoticeConfirmed"
                    )
            });
        }
        let mut tmp = temp_for(&settings_dest)?;
        tmp.write_all(
            &serde_json::to_vec_pretty(&settings).map_err(|e| AppError::json(&settings_dest, e))?,
        )
        .map_err(|e| AppError::io(&settings_dest, e))?;
        publish(tmp, &settings_dest)?;
    }
    for name in ["skills", "model-pricing.json"] {
        copy_profile_entry(&source.join(name), &dest.join(name))?;
    }
    // Publish the primary file last. An interrupted import can safely be retried.
    if let Some(tmp) = tmp {
        publish(tmp, &dest.join(DB))
    } else {
        copy_profile_entry(&legacy_json, &dest.join("config.json"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn imports_committed_wal_once_and_leaves_cc_switch_running_on_its_old_schema() {
        let home = tempfile::tempdir().unwrap();
        let source = home.path().join(".cc-switch");
        let dest = home.path().join(".cr-switch");
        fs::create_dir(&source).unwrap();
        let old = Connection::open(source.join(DB)).unwrap();
        old.pragma_update(None, "journal_mode", "WAL").unwrap();
        old.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        Database::create_tables_on_conn(&old).unwrap();
        old.execute_batch(
            "PRAGMA user_version=28;
            UPDATE proxy_config SET enabled=1, proxy_enabled=1, listen_port=15721;
            INSERT INTO settings (key, value) VALUES ('example','before');",
        )
        .unwrap();
        fs::write(source.join("live-state.json"), b"private device attachment").unwrap();
        fs::write(
            source.join("settings.json"),
            br#"{"language":"en","currentProviderClaude":"example","launchOnStartup":true}"#,
        )
        .unwrap();
        fs::create_dir(source.join("skills")).unwrap();
        fs::write(source.join("skills/SKILL.md"), b"local skill").unwrap();
        old.execute_batch(
            "BEGIN IMMEDIATE; UPDATE settings SET value='uncommitted' WHERE key='example';",
        )
        .unwrap();
        import_profile(&source, &source, &dest).unwrap();
        old.execute_batch("ROLLBACK").unwrap();
        let current = Connection::open(dest.join(DB)).unwrap();
        let rows = |db: &Connection| {
            db.query_row(
                "SELECT enabled,listen_port FROM proxy_config WHERE app_type='claude'",
                [],
                |r| Ok((r.get::<_, i32>(0)?, r.get::<_, i32>(1)?)),
            )
            .unwrap()
        };
        assert_eq!(Database::get_user_version(&old).unwrap(), 28);
        assert_eq!(
            Database::get_user_version(&current).unwrap(),
            crate::database::SCHEMA_VERSION
        );
        assert_eq!(rows(&old), (1, 15721));
        assert_eq!(rows(&current), (0, 15722));
        assert_eq!(
            current
                .query_row("SELECT value FROM settings WHERE key='example'", [], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
            "before"
        );
        assert!(!dest.join("live-state.json").exists());
        assert_eq!(
            fs::read(dest.join("skills/SKILL.md")).unwrap(),
            b"local skill"
        );
        let settings: Value = config::read_json_file(&dest.join("settings.json")).unwrap();
        assert_eq!(
            settings,
            json!({"language":"en","currentProviderClaude":"example"})
        );
        current
            .execute("UPDATE settings SET value='cr' WHERE key='example'", [])
            .unwrap();
        import_profile(&source, &source, &dest).unwrap();
        assert_eq!(
            current
                .query_row("SELECT value FROM settings WHERE key='example'", [], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
            "cr"
        );
        assert_eq!(
            old.query_row("SELECT value FROM settings WHERE key='example'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "before"
        );
    }

    #[test]
    fn imports_json_only_once_and_never_publishes_a_failed_database_copy() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("old");
        let dest = root.path().join("new");
        fs::create_dir(&source).unwrap();
        fs::write(source.join(DB), b"invalid db").unwrap();
        assert!(import_profile(&source, &source, &dest).is_err());
        assert!(!dest.join(DB).exists());
        fs::remove_file(source.join(DB)).unwrap();
        fs::write(source.join("config.json"), b"{}").unwrap();
        import_profile(&source, &source, &dest).unwrap();
        fs::write(source.join("config.json"), b"changed").unwrap();
        import_profile(&source, &source, &dest).unwrap();
        assert_eq!(fs::read(dest.join("config.json")).unwrap(), b"{}");
    }
}
