//! Native file evidence for the outgoing, running database's proxy contracts.

use super::route_release::{cannot_release, same_origin, ReleaseFile};
use super::state::{op, ModeState};
use crate::app_config::AppType;
use crate::database::Database;
use crate::error::AppError;
use crate::live::engine::{digest, read_current, LiveFile, Planned};
use crate::sync_utils::MutexExt;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Kept only in memory. The preimage may contain a native login.
pub(crate) struct Publication {
    live: LiveFile,
    target: PathBuf,
    direct: Option<Vec<u8>>,
    after: Option<String>,
    deleted_link: bool,
    interrupted_chain: bool,
}

impl Publication {
    /// Capture the final preimage after any conflict/replan, while the client entry
    /// is still present. A failed publication is never added to the active route.
    pub(crate) fn capture(plan: &Planned) -> Self {
        let deleting = plan.planned.is_none() && plan.pre.is_some();
        Self {
            live: plan.file.clone(),
            target: if deleting {
                plan.file.path.clone()
            } else {
                crate::config::resolve_symlink_target(&plan.file.path)
            },
            direct: plan.pre_bytes().map(<[u8]>::to_vec),
            after: plan.planned.clone(),
            deleted_link: deleting && plan.file.path.is_symlink(),
            interrupted_chain: false,
        }
    }
}

struct RecordedRoute {
    contract_key: String,
    files: BTreeMap<PathBuf, Publication>,
}

#[derive(Default)]
pub(crate) struct RouteFiles(Mutex<HashMap<String, RecordedRoute>>);

impl RouteFiles {
    pub(crate) fn clear(&self) {
        self.0.lock_recover().clear();
    }

    pub(crate) fn committed(
        &self,
        app: &str,
        op: &str,
        mode: Option<&ModeState>,
        files: Vec<Publication>,
    ) {
        let Some(mode) = mode else { return };
        let mut routes = self.0.lock_recover();
        let Some(contract) = mode.contract.as_ref().filter(|_| mode.attached) else {
            routes.remove(app);
            return;
        };
        // A route already attached in another process has no direct preimage here.
        if !routes.contains_key(app) && !matches!(op, op::ENTER | op::ATTACH) {
            return;
        }
        let route = routes
            .entry(app.to_owned())
            .or_insert_with(|| RecordedRoute {
                contract_key: String::new(),
                files: BTreeMap::new(),
            });
        route.contract_key.clone_from(&contract.key);
        for mut file in files {
            if let Some(previous) = route.files.remove(&file.live.path) {
                // Across consecutive CRS changes, keep the original direct bytes.
                // After an intervening external edit, the next preimage may still
                // point to an earlier CRS listener that already moved to another port.
                if previous.after == digest(file.direct.as_deref())
                    && previous.target == file.target
                {
                    file.direct = previous.direct;
                    file.deleted_link |= previous.deleted_link;
                    file.interrupted_chain = previous.interrupted_chain;
                } else {
                    file.interrupted_chain = true;
                }
            }
            route.files.insert(file.live.path.clone(), file);
        }
    }
}

pub(crate) fn plan(
    db: &Database,
    app: &AppType,
    mode: &ModeState,
    old_origin: &str,
) -> Result<Option<Vec<ReleaseFile>>, AppError> {
    let mut desktop_meta = None;
    let primary = match app {
        AppType::Claude => crate::config::get_claude_settings_path(),
        AppType::Codex => crate::codex_config::get_codex_config_path(),
        AppType::Gemini => crate::gemini_config::get_gemini_env_path(),
        AppType::GrokBuild => crate::grok_config::get_grok_config_path(),
        AppType::ClaudeDesktop => {
            let lib = crate::claude_desktop_config::get_config_library_path()?;
            let meta = lib.join("_meta.json");
            if !desktop_selected(read_current(&meta)?.as_deref()) {
                return Ok(None);
            }
            desktop_meta = Some(meta);
            lib.join(format!("{}.json", crate::claude_desktop_config::PROFILE_ID))
        }
        _ => return Ok(None),
    };
    if !routes_to(app, read_current(&primary)?.as_deref(), old_origin) {
        return Ok(None);
    }
    let routes = db.route_lifecycle.files.0.lock_recover();
    let owned = routes
        .get(app.as_str())
        .filter(|route| {
            mode.contract
                .as_ref()
                .is_some_and(|contract| contract.key == route.contract_key)
        })
        .ok_or_else(|| cannot_release(app))?;
    let before = |path: &Path| {
        owned
            .files
            .get(path)
            .map(|f| f.direct.as_deref())
            .ok_or_else(|| cannot_release(app))
    };
    let direct_primary = before(&primary)?;
    let direct_selected = match &desktop_meta {
        Some(meta) => desktop_selected(before(meta)?),
        None => true,
    };
    if direct_selected && routes_to(app, direct_primary, old_origin) {
        return Err(cannot_release(app));
    }

    let mut plans = Vec::new();
    for record in owned.files.values() {
        let file = &record.live;
        let current = read_current(&file.path)?;
        if digest(current.as_deref()) != record.after
            || record.deleted_link
            || record.interrupted_chain
            || crate::config::resolve_symlink_target(&file.path) != record.target
        {
            return Err(cannot_release(app));
        }
        plans.push(ReleaseFile {
            // A dangling client symlink may have acquired its target on entry.
            // Removing that new target must preserve the client's link.
            file: LiveFile {
                path: record.target.clone(),
                private: file.private,
            },
            current,
            direct: record.direct.clone(),
        });
    }
    Ok(Some(plans))
}

fn desktop_selected(bytes: Option<&[u8]>) -> bool {
    bytes
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
        .is_some_and(|doc| {
            doc.get("appliedId").and_then(|value| value.as_str())
                == Some(crate::claude_desktop_config::PROFILE_ID)
        })
}

fn codex_routes_to(text: &str, old_origin: &str) -> bool {
    let Ok(document) = text.parse::<toml::Value>() else {
        return false;
    };
    let profile = document
        .get("profile")
        .and_then(toml::Value::as_str)
        .and_then(|name| document.get("profiles")?.get(name));
    let field = |key| {
        profile
            .and_then(|p| p.get(key))
            .or_else(|| document.get(key))
            .and_then(toml::Value::as_str)
    };
    // A user-selected profile can route through another provider while leaving
    // the old openai_base_url dormant at the top level of config.toml.
    let endpoint = match field("model_provider") {
        None | Some("openai") => field("openai_base_url").or_else(|| field("base_url")),
        Some(provider) => document
            .get("model_providers")
            .and_then(|tables| tables.get(provider))
            .and_then(|table| table.get("base_url"))
            .and_then(toml::Value::as_str)
            .or_else(|| field("base_url")),
    };
    endpoint.is_some_and(|url| same_origin(url, old_origin))
}

fn routes_to(app: &AppType, bytes: Option<&[u8]>, old_origin: &str) -> bool {
    let Some(text) = bytes.and_then(|b| std::str::from_utf8(b).ok()) else {
        return false;
    };
    let matches = |url: &str| same_origin(url, old_origin);
    match app {
        AppType::Codex => codex_routes_to(text, old_origin),
        AppType::Gemini => crate::gemini_config::parse_env_file(text)
            .get(crate::live::project::gemini::BASE_URL_ENV)
            .is_some_and(|url| matches(url)),
        AppType::GrokBuild => {
            crate::grok_config::extract_base_url(text).is_some_and(|url| matches(&url))
        }
        AppType::Claude | AppType::ClaudeDesktop => serde_json::from_str::<serde_json::Value>(text)
            .ok()
            .is_some_and(|value| {
                value
                    .pointer(if *app == AppType::Claude {
                        "/env/ANTHROPIC_BASE_URL"
                    } else {
                        "/inferenceGatewayBaseUrl"
                    })
                    .and_then(|value| value.as_str())
                    .is_some_and(matches)
            }),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
