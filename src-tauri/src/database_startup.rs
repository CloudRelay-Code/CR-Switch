use crate::database::admission::StartupDbIssue;
use crate::database::compat_catalog::{self, CatalogRules};
use crate::init_status::InitErrorPayload;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::admission::DbLocation;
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
}
