use crate::database::admission::{DbLocation, StartupDbIssue};
use crate::database::compat_catalog::{self, CatalogRules};
use crate::database::Database;
use crate::init_status::InitErrorPayload;
use crate::{cc_profile, config};
use std::{fs, io, path::Path};
use tauri::Manager;

/// A launch shares one verified rule set and at most one network check between the
/// first-run import and opening the resulting database.
pub(crate) struct StartupRules {
    rules: CatalogRules,
    refreshed: bool,
    unavailable: bool,
}

impl StartupRules {
    pub(crate) fn new() -> Self {
        Self {
            rules: compat_catalog::cached_rules(),
            refreshed: false,
            unavailable: false,
        }
    }

    pub(crate) fn run<T>(
        &mut self,
        operation: impl FnMut(&CatalogRules) -> Result<T, StartupDbIssue>,
    ) -> Result<T, Box<InitErrorPayload>> {
        self.run_with_refresh(operation, || {
            tauri::async_runtime::block_on(compat_catalog::refresh_catalog())
                .then(compat_catalog::cached_rules)
        })
    }

    pub(crate) fn open_database(
        &mut self,
        import_warning: Option<Box<InitErrorPayload>>,
    ) -> Result<(Database, Option<InitErrorPayload>), Box<InitErrorPayload>> {
        let original = match import_warning {
            Some(warning) => Err(warning),
            None => self.run(Database::init_for_startup_with_rules),
        };
        match original {
            Ok(db) => Ok((db, None)),
            Err(warning) if warning.reason.as_deref() == Some("unsupported_schema") => {
                let (db, warning) = self.open_fallback(*warning)?;
                Ok((db, Some(warning)))
            }
            Err(error) => Err(error),
        }
    }

    fn open_fallback(
        &mut self,
        mut warning: InitErrorPayload,
    ) -> Result<(Database, InitErrorPayload), Box<InitErrorPayload>> {
        let dir = config::get_app_config_dir().join("database-fallback");
        let path = dir.join(cc_profile::DB);
        let loc = DbLocation::existing(&path);
        self.run(|_| {
            // A redirected directory could point at the very profile we need
            // to preserve. The fallback profile must have its own data files.
            match fs::symlink_metadata(&dir) {
                Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(loc.io(&dir, "open_failed", error)),
                Ok(_) => {
                    return Err(loc.issue(
                        &dir,
                        "directory_conflict",
                        "Database fallback requires its own directory",
                    ))
                }
            }
            cc_profile::check_target_separate(&path)?;
            cc_profile::distinct_files(Path::new(&warning.path), &path, &loc)
        })?;
        config::set_database_fallback_dir(Some(dir));
        let _ = crate::settings::reload_settings();
        let db = self
            .run(Database::init_for_startup_with_rules)
            .inspect_err(|_| {
                config::set_database_fallback_dir(None);
                let _ = crate::settings::reload_settings();
            })?;
        warning.kind = Some("database_warning".into());
        warning.target_path = Some(path.display().to_string());
        Ok((db, warning))
    }

    fn run_with_refresh<T>(
        &mut self,
        mut operation: impl FnMut(&CatalogRules) -> Result<T, StartupDbIssue>,
        refresh: impl FnOnce() -> Option<CatalogRules>,
    ) -> Result<T, Box<InitErrorPayload>> {
        let mut issue = match operation(&self.rules) {
            Ok(value) => return Ok(value),
            Err(issue) => issue,
        };
        if issue.reason == "unsupported_schema" && !self.refreshed {
            self.refreshed = true;
            match refresh() {
                Some(rules) => {
                    self.rules = rules;
                    match operation(&self.rules) {
                        Ok(value) => return Ok(value),
                        Err(latest) => issue = latest,
                    }
                }
                None => self.unavailable = true,
            }
        }
        Err(Box::new(InitErrorPayload {
            path: issue.path.display().to_string(),
            error: issue.detail,
            reason: Some(issue.reason.to_owned()),
            kind: Some("database_recovery".into()),
            target_path: Some(issue.location.target.display().to_string()),
            source_path: issue.location.source.map(|p| p.display().to_string()),
            db_version: issue.db_version,
            supported_version: Some(crate::database::SCHEMA_VERSION),
            rules_unavailable: (self.unavailable && issue.reason == "unsupported_schema")
                .then_some(true),
        }))
    }
}

pub(crate) fn show_issue(app: &tauri::AppHandle, payload: InitErrorPayload) {
    log::warn!(
        "Database startup stopped: reason={:?}, version={:?}",
        payload.reason,
        payload.db_version
    );
    crate::init_status::set_init_error(payload);
    if let Some(window) = app.get_webview_window("main") {
        #[cfg(target_os = "windows")]
        let _ = window.set_skip_taskbar(false);
        crate::window_fit::fit_to_work_area(&window);
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub(crate) fn show_warning(payload: InitErrorPayload) {
    log::warn!(
        "Database startup continued with a separate profile: reason={:?}, version={:?}",
        payload.reason,
        payload.db_version
    );
    crate::init_status::set_init_error(payload);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn unsupported(reason: &'static str) -> Result<(), StartupDbIssue> {
        Err(StartupDbIssue {
            reason,
            detail: "test".into(),
            path: PathBuf::from("/source/db"),
            location: Box::new(DbLocation {
                source: Some(PathBuf::from("/source/db")),
                target: PathBuf::from("/target/db"),
            }),
            db_version: Some(31),
        })
    }

    #[test]
    fn one_catalog_refresh_covers_both_startup_entries() {
        let mut attempt = StartupRules {
            rules: CatalogRules::default(),
            refreshed: false,
            unavailable: false,
        };
        let mut opens = 0;
        let err = attempt
            .run_with_refresh(
                |_| {
                    opens += 1;
                    unsupported("unsupported_schema")
                },
                || Some(CatalogRules::default()),
            )
            .unwrap_err();
        assert_eq!(opens, 2);
        assert_eq!(err.source_path.as_deref(), Some("/source/db"));
        assert!(attempt
            .run_with_refresh(
                |_| unsupported("unsupported_schema"),
                || panic!("duplicate refresh")
            )
            .is_err());
    }

    #[test]
    fn locked_database_skips_network_and_offline_unknown_keeps_the_original() {
        let mut attempt = StartupRules {
            rules: CatalogRules::default(),
            refreshed: false,
            unavailable: false,
        };
        let busy = attempt
            .run_with_refresh(
                |_| unsupported("database_busy"),
                || panic!("unexpected refresh"),
            )
            .unwrap_err();
        assert_eq!(busy.rules_unavailable, None);
        let unknown = attempt
            .run_with_refresh(|_| unsupported("unsupported_schema"), || None)
            .unwrap_err();
        assert_eq!(unknown.rules_unavailable, Some(true));
    }

    #[test]
    #[serial_test::serial]
    fn incompatible_db_keeps_startup_usable_and_leaves_both_profiles_intact() -> anyhow::Result<()>
    {
        struct ResetFallback;
        impl Drop for ResetFallback {
            fn drop(&mut self) {
                config::set_database_fallback_dir(None);
            }
        }

        for name in [".cc-switch", ".cr-switch"] {
            let home = crate::test_support::TestHome::new();
            let _reset = ResetFallback;
            let path = home.path().join(name).join(cc_profile::DB);
            fs::create_dir_all(path.parent().unwrap())?;
            let original = rusqlite::Connection::open(&path)?;
            original.execute_batch(include_str!("database/fixtures/upstream-4.0.46-v30.sql"))?;
            original.execute_batch(
                "PRAGMA user_version=32;
                 ALTER TABLE settings ADD COLUMN future TEXT;
                 INSERT INTO settings(key,value) VALUES ('original','old');",
            )?;
            drop(original);
            let bytes = fs::read(&path)?;
            let primary_target = config::get_app_config_dir().join(cc_profile::DB);
            let fallback = config::get_app_config_dir().join("database-fallback");

            let start = || {
                let mut rules = StartupRules::new();
                rules.refreshed = true; // Offline
                let import_warning = rules.run(cc_profile::prepare_with_rules).err();
                rules
                    .open_database(import_warning)
                    .map_err(|err| anyhow::anyhow!("{}", err.error))
            };
            for launch in 1..=2 {
                let (db, warning) = start()?;
                let warning = warning.expect("incompatible database must be visible");
                assert!(!warning.is_database_recovery());
                assert_eq!(warning.kind.as_deref(), Some("database_warning"));
                assert_eq!(warning.reason.as_deref(), Some("unsupported_schema"));
                assert_eq!(warning.db_version, Some(32));
                assert_eq!(Path::new(&warning.path), path);
                assert_eq!(config::get_app_config_dir(), fallback);
                assert_eq!(config::device_dir(), fallback);
                assert_eq!(db.get_setting("original")?, None);
                if launch == 1 {
                    db.set_setting("working", "saved")?;
                    let backup = db.backup_database_file()?.unwrap();
                    assert_eq!(backup.parent(), Some(fallback.join("backups").as_path()));
                } else {
                    assert_eq!(db.get_setting("working")?.as_deref(), Some("saved"));
                }
                drop(db);
                config::set_database_fallback_dir(None);
                assert_eq!(fs::read(&path)?, bytes);
                assert!(!path.with_extension("db-wal").exists());
                assert!(!path.with_extension("db-shm").exists());
                assert_eq!(primary_target.exists(), name == ".cr-switch");
            }

            let original = rusqlite::Connection::open(&path)?;
            original.execute_batch("ALTER TABLE settings DROP COLUMN future;")?;
            drop(original);
            let (db, warning) = start()?;
            assert!(warning.is_none());
            assert_eq!(db.get_setting("original")?.as_deref(), Some("old"));
            assert_eq!(db.get_setting("working")?, None);
            let fallback = rusqlite::Connection::open(fallback.join(cc_profile::DB))?;
            assert_eq!(
                fallback.query_row(
                    "SELECT value FROM settings WHERE key='working'",
                    [],
                    |row| { row.get::<_, String>(0) }
                )?,
                "saved"
            );
        }
        Ok(())
    }
}
