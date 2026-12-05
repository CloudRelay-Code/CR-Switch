//! First-run import from CC Switch. Only CR-Switch opens the resulting database for writes.
#[cfg(test)]
use crate::database::compat_catalog;
use crate::database::{
    admission::{self, DbLocation, Origin, StartupDbIssue},
    compat_catalog::CatalogRules,
};
use crate::{config, database::Database, error::AppError};
use rusqlite::Connection;
#[cfg(test)]
use rusqlite::OpenFlags;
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

fn optional_file(path: &Path, loc: &DbLocation) -> Result<Option<fs::File>, StartupDbIssue> {
    match fs::File::open(path) {
        Ok(file) => Ok(Some(file)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(loc.io(path, "open_failed", err)),
    }
}

fn distinct_files(source: &Path, target: &Path, loc: &DbLocation) -> Result<(), StartupDbIssue> {
    if let Some(target_file) = optional_file(target, loc)? {
        if let Some(source_file) = optional_file(source, loc)? {
            let src_id =
                admission::file_id(&source_file).map_err(|e| loc.io(source, "open_failed", e))?;
            let dst_id =
                admission::file_id(&target_file).map_err(|e| loc.io(target, "open_failed", e))?;
            if src_id == dst_id {
                return Err(loc.issue(
                    target,
                    "directory_conflict",
                    "CC Switch and CR-Switch refer to the same database file",
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn check_target_separate(target: &Path) -> Result<(), StartupDbIssue> {
    let source = legacy_data_dir().join(DB);
    let loc = DbLocation {
        source: Some(source.clone()),
        target: target.to_owned(),
    };
    if is_legacy_directory(target) || is_legacy_directory(&config::device_dir()) {
        return Err(loc.issue(
            target,
            "directory_conflict",
            "CR-Switch requires a data directory separate from CC Switch",
        ));
    }
    distinct_files(&source, target, &loc)
}

#[cfg(test)]
pub(crate) fn prepare() -> Result<(), StartupDbIssue> {
    prepare_with_rules(&compat_catalog::cached_rules())
}

pub(crate) fn prepare_with_rules(rules: &CatalogRules) -> Result<(), StartupDbIssue> {
    let dest = config::get_app_config_dir();
    check_target_separate(&dest.join(DB))?;
    if crate::app_store::get_app_config_dir_override().is_none() {
        import_profile_with_rules(&legacy_data_dir(), &legacy_device(), &dest, rules)?;
    }
    Ok(())
}

fn publish(tmp: NamedTempFile, dest: &Path) -> Result<(), AppError> {
    admission::publish(tmp, dest, admission::deadline()).map_err(|e| AppError::io(dest, e))?;
    Ok(())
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

#[cfg(test)]
fn import_profile(source: &Path, device: &Path, dest: &Path) -> Result<(), StartupDbIssue> {
    import_profile_with_rules(source, device, dest, &compat_catalog::cached_rules())
}

fn import_profile_with_rules(
    source: &Path,
    device: &Path,
    dest: &Path,
    rules: &CatalogRules,
) -> Result<(), StartupDbIssue> {
    let legacy_db = source.join(DB);
    let legacy_json = source.join("config.json");
    let target = dest.join(DB);
    let loc = DbLocation {
        source: Some(legacy_db.clone()),
        target: target.clone(),
    };
    if optional_file(&target, &loc)?.is_some() {
        // No import takes place. Admission of the winner occurs during Database::init.
        return distinct_files(&legacy_db, &target, &loc);
    }
    admission::check_orphan_sidecars(&target, &loc)?;
    if optional_file(&dest.join("config.json"), &loc)?.is_some() {
        return Ok(());
    }
    admission::check_orphan_sidecars(&legacy_db, &loc)?;
    let source_db = optional_file(&legacy_db, &loc)?;
    if source_db.is_none() && optional_file(&legacy_json, &loc)?.is_none() {
        return Ok(());
    }
    let tmp = if source_db.is_some() {
        let (mut snapshot, tmp) =
            crate::database::compatibility::source_snapshot::read(&legacy_db, &loc, |old| {
                loc.classify(old, rules)?;
                fs::create_dir_all(dest).map_err(|e| loc.io(dest, "open_failed", e))?;
                let tmp = temp_for(&target).map_err(|e| loc.app(&target, e))?;
                let mut snapshot = Connection::open(tmp.path())
                    .map_err(|e| loc.sqlite(&target, "backup_failed", e))?;
                admission::backup_pages(old, &mut snapshot, &loc, &target, admission::deadline())?;
                Ok((snapshot, tmp))
            })?;
        snapshot
            .pragma_update(None, "journal_mode", "DELETE")
            .map_err(|e| loc.sqlite(&target, "backup_failed", e))?;
        admission::quick_check(&snapshot, &legacy_db, &loc)?;
        let file =
            admission::file_id(tmp.as_file()).map_err(|e| loc.io(&target, "open_failed", e))?;
        let admitted = admission::admit(
            &mut snapshot,
            &loc,
            rules,
            Origin::CcImport,
            &file,
            &config::device_dir(),
            |_| Ok(()),
        )?;
        if admitted.is_none() {
            Database::create_tables_on_conn(&snapshot).map_err(|e| loc.app(&target, e))?;
            Database::apply_schema_migrations_on_conn(&snapshot)
                .map_err(|e| loc.app(&target, e))?;
            let conflict = snapshot
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM proxy_config WHERE listen_port=15722)",
                    [],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(|e| loc.sqlite(&target, "open_failed", e))?;
            snapshot
                .execute(
                    "UPDATE proxy_config SET proxy_enabled=0,enabled=0,listen_port=?1",
                    [if conflict { 15723 } else { 15722 }],
                )
                .map_err(|e| loc.sqlite(&target, "open_failed", e))?;
            snapshot
                .execute("DELETE FROM proxy_live_backup", [])
                .map_err(|e| loc.sqlite(&target, "open_failed", e))?;
        }
        snapshot
            .close()
            .map_err(|(_, e)| loc.sqlite(&target, "backup_failed", e))?;
        Some(tmp)
    } else {
        None
    };
    admission::check_orphan_sidecars(&target, &loc)?;
    fs::create_dir_all(dest).map_err(|e| loc.io(dest, "open_failed", e))?;
    copy_companion_files(source, device, dest).map_err(|e| loc.app(&target, e))?;
    if let Some(tmp) = tmp {
        admission::check_orphan_sidecars(&target, &loc)?;
        if !admission::publish(tmp, &target, admission::deadline())
            .map_err(|e| loc.io(&target, "backup_failed", e))?
        {
            distinct_files(&legacy_db, &target, &loc)?;
            let winner = DbLocation::existing(&target);
            crate::database::compatibility::source_snapshot::read(&target, &winner, |conn| {
                winner.classify(conn, rules)
            })?;
        }
    } else {
        copy_profile_entry(&legacy_json, &dest.join("config.json"))
            .map_err(|e| loc.app(&legacy_json, e))?;
    }
    Ok(())
}

fn copy_companion_files(source: &Path, device: &Path, dest: &Path) -> Result<(), AppError> {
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
    Ok(())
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
    #[test]
    #[serial_test::serial]
    fn schema_admission_import_keeps_committed_wal_and_original_proxy_rows() -> anyhow::Result<()> {
        assert_v30_profile_import("")
    }

    #[test]
    #[serial_test::serial]
    fn historical_v30_profile_import_keeps_source_and_committed_wal() -> anyhow::Result<()> {
        assert_v30_profile_import(include_str!(
            "database/fixtures/historical-v30-migrations.sql"
        ))
    }

    fn assert_v30_profile_import(migrations: &str) -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let _env = crate::test_support::EnvVars::new().set("CC_SWITCH_TEST_HOME", home.path());
        let source = home.path().join(".cc-switch");
        let dest = home.path().join(".cr-switch");
        fs::create_dir(&source)?;
        let old = Connection::open(source.join(DB))?;
        old.execute_batch(include_str!("database/fixtures/upstream-4.0.46-v30.sql"))?;
        old.execute_batch(migrations)?;
        let schema_id = crate::database::compatibility::schema_id(&old)?;
        old.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
              INSERT INTO proxy_config(app_type,enabled,listen_port) VALUES ('agy',1,15722);
              INSERT INTO proxy_live_backup VALUES ('claude','pending','now');
              INSERT INTO settings VALUES ('fixture','committed');
              BEGIN IMMEDIATE; UPDATE settings SET value='pending' WHERE key='fixture';",
        )?;
        import_profile(&source, &source, &dest)?;
        old.execute_batch("ROLLBACK")?;
        let dir = dest.join("schema-compat/snapshots");
        let saved = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
        assert_eq!(saved.len(), 1);
        for path in [source.join(DB), dest.join(DB), saved[0].path()] {
            let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            assert_eq!(Database::get_user_version(&db)?, 30);
            assert_eq!(crate::database::compatibility::schema_id(&db)?, schema_id);
            assert_eq!(
                db.query_row("SELECT value FROM settings WHERE key='fixture'", [], |r| {
                    r.get::<_, String>(0)
                })?,
                "committed"
            );
            assert_eq!(
                db.query_row(
                    "SELECT enabled,listen_port FROM proxy_config WHERE app_type='agy'",
                    [],
                    |r| Ok((r.get::<_, bool>(0)?, r.get::<_, u16>(1)?))
                )?,
                (true, 15722)
            );
            assert_eq!(
                db.query_row(
                    "SELECT original_config FROM proxy_live_backup WHERE app_type='claude'",
                    [],
                    |r| r.get::<_, String>(0)
                )?,
                "pending"
            );
        }
        Ok(())
    }

    #[test]
    fn schema_admission_unknown_import_leaves_target_unpublished() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let source = home.path().join("old");
        let dest = home.path().join("new");
        fs::create_dir(&source)?;
        let old = Connection::open(source.join(DB))?;
        Database::create_tables_on_conn(&old)?;
        old.execute_batch(
            "PRAGMA user_version=31; INSERT INTO settings VALUES ('marker','original')",
        )?;
        fs::write(source.join("settings.json"), br#"{"language":"en"}"#)?;
        assert!(import_profile(&source, &source, &dest).is_err());
        assert!(!dest.join(DB).exists());
        assert!(!dest.join("settings.json").exists());
        assert_eq!(Database::get_user_version(&old)?, 31);
        Ok(())
    }
    #[test]
    #[serial_test::serial]
    fn schema_admission_refuses_shared_file_identity_even_in_separate_directories(
    ) -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let _env = crate::test_support::EnvVars::new().set("CC_SWITCH_TEST_HOME", home.path());
        let source = home.path().join(".cc-switch");
        let dest = home.path().join(".cr-switch");
        fs::create_dir(&source)?;
        fs::create_dir(&dest)?;
        let db = Connection::open(source.join(DB))?;
        db.execute_batch("CREATE TABLE sentinel(value TEXT); INSERT INTO sentinel VALUES ('source'); PRAGMA user_version=30;")?;
        drop(db);
        fs::hard_link(source.join(DB), dest.join(DB))?;
        let before = fs::read(source.join(DB))?;
        assert_eq!(prepare().unwrap_err().reason, "directory_conflict");
        assert_eq!(
            Database::init_for_startup().err().unwrap().reason,
            "directory_conflict"
        );
        assert_eq!(fs::read(source.join(DB))?, before);
        assert!(!dest.join("schema-compat").exists());
        Ok(())
    }
    #[test]
    #[serial_test::serial]
    fn schema_admission_closed_wal_source_directory_stays_byte_exact() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let _env = crate::test_support::EnvVars::new().set("CC_SWITCH_TEST_HOME", home.path());
        let source = home.path().join(".cc-switch");
        let dest = home.path().join(".cr-switch");
        fs::create_dir(&source)?;
        let path = source.join(DB);
        let db = Connection::open(&path)?;
        db.execute_batch(include_str!("database/fixtures/upstream-4.0.46-v30.sql"))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; INSERT INTO settings VALUES ('wal-mode','closed');",
        )?;
        drop(db);
        let capture = || -> io::Result<Vec<(std::ffi::OsString, Vec<u8>)>> {
            let mut files = fs::read_dir(&source)?
                .map(|entry| {
                    let entry = entry?;
                    Ok((entry.file_name(), fs::read(entry.path())?))
                })
                .collect::<io::Result<Vec<_>>>()?;
            files.sort_by(|a, b| a.0.cmp(&b.0));
            Ok(files)
        };
        let before = capture()?;
        assert_eq!(before.len(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&source, fs::Permissions::from_mode(0o555))?;
        }
        let result = import_profile(&source, &source, &dest);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&source, fs::Permissions::from_mode(0o700))?;
        }
        result?;
        assert!(
            capture()? == before,
            "CC source directory and files must stay byte-exact"
        );
        let copy = Connection::open(dest.join(DB))?;
        assert_eq!(
            copy.query_row("SELECT value FROM settings WHERE key='wal-mode'", [], |r| r
                .get::<_, String>(0))?,
            "closed"
        );
        Ok(())
    }

    #[test]
    #[serial_test::serial]
    fn schema_admission_unknown_closed_wal_never_creates_source_sidecars() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let _env = crate::test_support::EnvVars::new().set("CC_SWITCH_TEST_HOME", home.path());
        for first_import in [true, false] {
            let source = if first_import {
                home.path().join(".cc-switch")
            } else {
                home.path().join(".cr-switch")
            };
            fs::create_dir_all(&source)?;
            let path = source.join(DB);
            let db = Connection::open(&path)?;
            db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA user_version=31; CREATE TABLE future(data TEXT); INSERT INTO future VALUES ('test');")?;
            drop(db);
            let image = fs::read(&path)?;
            if first_import {
                assert_eq!(prepare().unwrap_err().reason, "unsupported_schema");
                assert!(!home.path().join(".cr-switch").exists());
            } else {
                assert_eq!(
                    Database::init_for_startup().err().unwrap().reason,
                    "unsupported_schema"
                );
            }
            assert_eq!(fs::read(&path)?, image);
            assert!(!path.with_extension("db-wal").exists());
            assert!(!path.with_extension("db-shm").exists());
        }
        Ok(())
    }
    #[test]
    #[serial_test::serial]
    fn schema_admission_orphaned_destination_wal_survives_creation_and_import() -> anyhow::Result<()>
    {
        let home = tempfile::tempdir()?;
        let _env = crate::test_support::EnvVars::new().set("CC_SWITCH_TEST_HOME", home.path());
        let source = home.path().join(".cc-switch");
        let dest = home.path().join(".cr-switch");
        fs::create_dir_all(&source)?;
        fs::create_dir_all(&dest)?;
        let wal_src = home.path().join("previous.db");
        let db = Connection::open(&wal_src)?;
        db.execute_batch(include_str!("database/fixtures/upstream-4.0.46-v30.sql"))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; INSERT INTO settings VALUES ('old-credential','previous profile');")?;
        let raw = fs::read(wal_src.with_extension("db-wal"))?;
        assert!(raw.len() > 32);
        let orphan = dest.join("cc-switch.db-wal");
        fs::write(&orphan, &raw)?;
        let old = Connection::open(source.join(DB))?;
        old.execute_batch(include_str!("database/fixtures/upstream-4.0.46-v30.sql"))?;
        drop(old);
        assert!(prepare().is_err());
        assert!(!dest.join(DB).exists());
        assert_eq!(fs::read(&orphan)?, raw);
        assert!(Database::init_for_startup().is_err());
        assert!(!dest.join(DB).exists());
        assert_eq!(fs::read(&orphan)?, raw);
        Ok(())
    }
    #[test]
    #[serial_test::serial]
    fn schema_admission_private_image_ignores_spilled_uncommitted_wal_frames() -> anyhow::Result<()>
    {
        let home = tempfile::tempdir()?;
        let _env = crate::test_support::EnvVars::new().set("CC_SWITCH_TEST_HOME", home.path());
        let source = home.path().join(".cc-switch");
        let dest = home.path().join(".cr-switch");
        fs::create_dir_all(&source)?;
        let path = source.join(DB);
        let db = Connection::open(&path)?;
        db.execute_batch(include_str!("database/fixtures/upstream-4.0.46-v30.sql"))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; PRAGMA cache_size=4; INSERT INTO settings VALUES ('committed','present');")?;
        let wal = path.with_extension("db-wal");
        let committed_len = fs::metadata(&wal)?.len();
        db.execute_batch("BEGIN IMMEDIATE; WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<256) INSERT INTO settings(key,value) SELECT 'uncommitted-'||i,hex(zeroblob(2048)) FROM seq;")?;
        assert!(fs::metadata(&wal)?.len() > committed_len);
        let capture = || -> io::Result<Vec<Vec<u8>>> {
            [path.clone(), wal.clone(), path.with_extension("db-shm")]
                .iter()
                .map(fs::read)
                .collect()
        };
        let before = capture()?;
        import_profile(&source, &source, &dest)?;
        assert!(
            capture()? == before,
            "CC source DB, WAL and SHM must stay byte-exact"
        );
        db.execute_batch("ROLLBACK")?;
        let copy = Connection::open(dest.join(DB))?;
        assert_eq!(
            copy.query_row(
                "SELECT count(*) FROM settings WHERE key GLOB 'uncommitted-*'",
                [],
                |r| r.get::<_, usize>(0)
            )?,
            0
        );
        assert_eq!(
            copy.query_row(
                "SELECT value FROM settings WHERE key='committed'",
                [],
                |r| r.get::<_, String>(0)
            )?,
            "present"
        );
        Ok(())
    }
}
