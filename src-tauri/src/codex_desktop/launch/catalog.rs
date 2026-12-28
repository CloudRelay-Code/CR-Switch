//! Fixed native presentation functions. The app's default world never receives a CRS binding.
use super::{identity::Instance, protocol};
use crate::services::desktop_apps::CodexInstallation;
use serde_json::{json, Value};
use std::{collections::VecDeque, time::Duration};
use tokio::time::Instant;

pub(super) fn catalog_context(events: &VecDeque<Value>, frame: &str) -> Option<String> {
    let mut context = None;
    for event in events
        .iter()
        .filter(|e| e["method"] == "Runtime.executionContextCreated")
    {
        let ctx = &event["params"]["context"];
        if !matches!(ctx["origin"].as_str(), Some("app://-" | "app://-/"))
            || ctx["auxData"]["isDefault"] != true
            || ctx["auxData"]["frameId"] != frame
        {
            continue;
        }
        let unique = ctx["uniqueId"].as_str().filter(|id| !id.is_empty())?;
        if context
            .as_deref()
            .is_some_and(|previous| previous != unique)
        {
            return None;
        }
        context = Some(unique.to_owned());
    }
    context
}

#[derive(Default)]
pub(super) struct CatalogSchedule {
    attempted: Option<(String, Instant)>,
}

impl CatalogSchedule {
    pub fn due(&mut self, revision: &str) -> bool {
        let now = Instant::now();
        if self.attempted.as_ref().is_some_and(|(last, at)| {
            last == revision && now.duration_since(*at) < Duration::from_secs(30)
        }) {
            return false;
        }
        self.attempted = Some((revision.to_owned(), now));
        true
    }
}

pub(super) struct CatalogBinding {
    installation: CodexInstallation,
    instance: Instance,
    target_id: String,
    context: String,
}

impl CatalogBinding {
    pub fn new(
        installation: CodexInstallation,
        instance: Instance,
        target_id: String,
        context: String,
    ) -> Self {
        Self {
            installation,
            instance,
            target_id,
            context,
        }
    }

    pub async fn refresh(&self, install: bool, entries: Option<Value>) -> Result<(), String> {
        let mut instance = self.instance.clone();
        let mut connection = protocol::attach(&self.installation, &mut instance).await?;
        if connection.target_id != self.target_id {
            return Err("The native Codex target changed".into());
        }
        if install {
            // Presentation scripts are compiled into CRS. Neither routes nor page input provide executable code.
            let enhancements = crate::codex_desktop::enhancements::native_renderer();
            let script = format!("(() => {{ const u = new URL(location.href); if (self !== top || u.protocol !== 'app:' || u.host !== '-' || u.pathname !== '/index.html' || u.username || u.password || [...u.searchParams].some(([k,v]) => !((k === 'initialRoute' && v === '/') || (k === 'restoreLastRoute' && v === '1') || (k === 'hostId' && v === 'local')))) return false;\n{}\n{}\nreturn true; }})()",
                include_str!("../renderer/weixin-sync.js"), enhancements);
            let result = connection.command("Runtime.evaluate", json!({
                "expression":script,"uniqueContextId":self.context,"returnByValue":true,"allowUnsafeEvalBlockedByCSP":false,
            })).await?;
            if result.get("exceptionDetails").is_some() || result["result"]["value"] != true {
                return Err("The native Codex presentation module is unavailable".into());
            }
        }
        if let Some(entries) = entries {
            if entries.as_array().is_none_or(|list| list.len() > 128) {
                return Err("The desktop sync snapshot is invalid".into());
            }
            let result = connection.command("Runtime.callFunctionOn", json!({
                "functionDeclaration":"function(entries){ return window.__crsSyncWeixinThreads(entries); }",
                "uniqueContextId":self.context,"returnByValue":true,"awaitPromise":true,
                "arguments":[{"value":entries}],
            })).await?;
            if result.get("exceptionDetails").is_some() {
                return Err("The native Codex catalog is unavailable".into());
            }
        }
        Ok(())
    }
}
