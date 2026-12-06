use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use serde_json::{json, Map, Value};

const GLOBAL_STATE_FILE: &str = ".codex-global-state.json";
const GLOBAL_STATE_BACKUP_FILE: &str = ".codex-global-state.json.bak";
const BACKUP_ROOT: &str = "backups_state/crs-app-state-sync";

const SNAPSHOT_VERSION: u64 = 1;
const ACCOUNT_RENDERER_STATE_KEY: &str = "electron-account-renderer-state-v1";
/// 非官方登录时被挪走的账号隔离容器（见 [`reconcile_account_scope`]）。
const DETACHED_ACCOUNT_STATE_FILE: &str =
    "backups_state/crs-account-scope/detached-renderer-state.json";
const DETACHED_ACCOUNT_STATE_VERSION: u64 = 1;
/// 合并旧账号项目时不带过来的键：排队中的追问搬到别的身份下可能被重放。
const ACCOUNT_SCOPE_MERGE_SKIP_KEYS: &[&str] = &["queued-follow-ups"];
/// [`reconcile_account_scope`] 做了什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountScopeOutcome {
    /// 没有需要处理的情况。
    Unchanged,
    /// 容器已挪到旁路文件；`source_owner` 是项目被并入顶层的那个身份（顶层原本就属于它时也记它）。
    Detached {
        source_owner: Option<String>,
        root_project_count: usize,
        backup_path: PathBuf,
    },
    /// 容器已放回状态文件；顶层项目归属 `owner`。
    Reattached {
        owner: Option<String>,
        backup_path: PathBuf,
    },
}

/// 新版 Codex（26.1103+）按 ChatGPT 账号隔离本地项目：登录过一次就会在
/// `.codex-global-state.json` 里建 `electron-account-renderer-state-v1` 容器。
/// Codex 每次启动都会在构造函数里调用 `selectRendererOwner(null)`：
/// owner 是账号时把顶层项目存进 `inactive` 再清空顶层，owner 已是 null 时直接清空顶层。
/// 没有 ChatGPT 身份的 API Key / 网关 / 聚合模式一直停在匿名身份，于是项目列表永远是空的，
/// 在匿名身份下新建的项目下次启动也会消失（#2947 / #3018 / #3011，原生 Codex 同样复现）。
///
/// 容器不存在时构造函数什么都不做，所以：
/// - `keep_projects` 为真（开关打开且当前不是官方登录）：把容器原样挪到旁路文件，
///   并把最近活跃的那个账号的项目合并到顶层（只加不删）；
/// - `keep_projects` 为假：有旁路文件就把容器放回去，顶层项目归还给当初合并来源的账号。
///
/// 只能在 Codex 未运行时调用，否则 Codex 会用内存里的状态覆盖回去。写之前整份备份。
pub fn reconcile_account_scope(
    home: &Path,
    keep_projects: bool,
) -> anyhow::Result<AccountScopeOutcome> {
    let Some(mut state) = load_global_state(home)? else {
        return Ok(AccountScopeOutcome::Unchanged);
    };
    let detached = load_detached_account_state(home)?;
    if keep_projects {
        if !state.contains_key(ACCOUNT_RENDERER_STATE_KEY) {
            return Ok(AccountScopeOutcome::Unchanged);
        }
        let Some(accounts) = account_renderer_state(&state).cloned() else {
            anyhow::bail!("unrecognized account renderer state; refusing to detach");
        };
        let original = Value::Object(state.clone());
        // 已经挪过一次、Codex 又建了新容器（例如在 Codex 里直接登录过）：旧旁路里的身份也要留住。
        let mut container = accounts;
        if let Some(previous) = detached.as_ref() {
            merge_missing_inactive_scopes(&mut container, &previous.container);
        }
        let source_owner = match container["owner"].as_str() {
            // 顶层就是这个账号的数据，原样保留即可。
            Some(owner) => Some(owner.to_string()),
            None => {
                let source = latest_project_scope(&container);
                if let Some(owner) = source.as_deref() {
                    let scope = container["inactive"][owner].clone();
                    merge_scope_into_root(&mut state, &scope);
                }
                source
            }
        };
        state.remove(ACCOUNT_RENDERER_STATE_KEY);
        let backup_path = create_backup(home, &original)?;
        write_detached_account_state(
            home,
            &DetachedAccountState {
                container: Value::Object(container),
                source_owner: source_owner.clone(),
            },
        )?;
        write_global_state(home, &Value::Object(state.clone()))?;
        return Ok(AccountScopeOutcome::Detached {
            source_owner,
            root_project_count: project_count(&state),
            backup_path,
        });
    }

    let Some(detached) = detached else {
        return Ok(AccountScopeOutcome::Unchanged);
    };
    if !state.contains_key(ACCOUNT_RENDERER_STATE_KEY) && looks_like_truncated_state(&state) {
        anyhow::bail!(
            "incomplete local project state; keep the saved account scope for the next launch"
        );
    }
    let original = Value::Object(state.clone());
    let owner = if let Some(current) = account_renderer_state(&state).cloned() {
        // Codex 自己重建了容器（登录过 ChatGPT），顶层已归属当前账号；只补回旁路里有、文件里没有的身份。
        let mut current = current;
        merge_missing_inactive_scopes(&mut current, &detached.container);
        let owner = current["owner"].as_str().map(str::to_owned);
        state.insert(
            ACCOUNT_RENDERER_STATE_KEY.to_string(),
            Value::Object(current),
        );
        owner
    } else if state.contains_key(ACCOUNT_RENDERER_STATE_KEY) {
        anyhow::bail!("unrecognized account renderer state; refusing to reattach");
    } else {
        let mut container = detached
            .container
            .as_object()
            .cloned()
            .context("detached account state has no container")?;
        let owner = detached.source_owner.clone();
        // 顶层（含非官方模式期间新建的项目）归还给合并来源的账号；它在 inactive 里的旧副本已并进顶层。
        if let (Some(owner), Some(inactive)) = (
            owner.as_deref(),
            container.get_mut("inactive").and_then(Value::as_object_mut),
        ) {
            inactive.remove(owner);
        }
        container.insert("owner".to_string(), json!(owner));
        state.insert(
            ACCOUNT_RENDERER_STATE_KEY.to_string(),
            Value::Object(container),
        );
        if account_renderer_state(&state).is_none() {
            anyhow::bail!("detached account state is malformed; refusing to reattach");
        }
        owner
    };
    let backup_path = create_backup(home, &original)?;
    write_global_state(home, &Value::Object(state))?;
    let _ = fs::remove_file(detached_account_state_path(home));
    Ok(AccountScopeOutcome::Reattached { owner, backup_path })
}

struct DetachedAccountState {
    container: Value,
    source_owner: Option<String>,
}

fn detached_account_state_path(home: &Path) -> PathBuf {
    home.join(DETACHED_ACCOUNT_STATE_FILE)
}

fn load_detached_account_state(home: &Path) -> anyhow::Result<Option<DetachedAccountState>> {
    let path = detached_account_state_path(home);
    if !path.exists() {
        return Ok(None);
    }
    let text =
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    let value: Value = serde_json::from_str(&text)
        .with_context(|| format!("failed to parse {}", path.display()))?;
    let container = value
        .get("container")
        .filter(|container| {
            let mut probe = Map::new();
            probe.insert(ACCOUNT_RENDERER_STATE_KEY.to_string(), (*container).clone());
            account_renderer_state(&probe).is_some()
        })
        .cloned()
        .with_context(|| format!("{} has no valid container", path.display()))?;
    Ok(Some(DetachedAccountState {
        container,
        source_owner: value
            .get("sourceOwner")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }))
}

fn write_detached_account_state(
    home: &Path,
    detached: &DetachedAccountState,
) -> anyhow::Result<()> {
    let path = detached_account_state_path(home);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = json!({
        "version": DETACHED_ACCOUNT_STATE_VERSION,
        "managedBy": "CRS keepProjectsWithoutAccount",
        "detachedAtMs": now_ms() as u64,
        "sourceOwner": detached.source_owner,
        "container": detached.container,
    });
    super::atomic_write(&path, serde_json::to_string_pretty(&body)?.as_bytes())
}

/// 旁路里有、当前容器里没有的 inactive 身份补进来；当前 owner 不补（它的数据在顶层）。
fn merge_missing_inactive_scopes(target: &mut Map<String, Value>, saved: &Value) {
    let owner = target
        .get("owner")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let Some(saved) = saved.get("inactive").and_then(Value::as_object) else {
        return;
    };
    let Some(inactive) = target.get_mut("inactive").and_then(Value::as_object_mut) else {
        return;
    };
    for (id, scope) in saved {
        if owner.as_deref() != Some(id.as_str()) && !inactive.contains_key(id) {
            inactive.insert(id.clone(), scope.clone());
        }
    }
}

/// 有项目的身份里，项目最近更新过的那个（同为 0 时取项目多的）。
fn latest_project_scope(container: &Map<String, Value>) -> Option<String> {
    container["inactive"]
        .as_object()?
        .iter()
        .filter_map(|(owner, scope)| {
            let projects = scope["globals"].get("local-projects")?.as_object()?;
            if projects.is_empty() {
                return None;
            }
            let latest = projects
                .values()
                .filter_map(|project| project.get("updatedAt").and_then(Value::as_u64))
                .max()
                .unwrap_or(0);
            Some((latest, projects.len(), owner.clone()))
        })
        .max()
        .map(|(_, _, owner)| owner)
}

/// 把身份的 globals / atoms 并进顶层：顶层已有的条目优先，只加不删。
fn merge_scope_into_root(state: &mut Map<String, Value>, scope: &Value) {
    if let Some(globals) = scope.get("globals").and_then(Value::as_object) {
        for (key, saved) in globals {
            if ACCOUNT_SCOPE_MERGE_SKIP_KEYS.contains(&key.as_str()) {
                continue;
            }
            let merged = match state.get(key) {
                None | Some(Value::Null) => saved.clone(),
                Some(current) => merge_root_first(current, saved),
            };
            state.insert(key.clone(), merged);
        }
    }
    if let Some(atoms) = scope
        .get("atoms")
        .and_then(Value::as_object)
        .filter(|atoms| !atoms.is_empty())
    {
        let root = state
            .entry("electron-persisted-atom-state".to_string())
            .or_insert_with(|| json!({}));
        if let Some(root) = root.as_object_mut() {
            for (key, value) in atoms {
                root.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
    }
}

fn merge_root_first(current: &Value, saved: &Value) -> Value {
    match (current, saved) {
        (Value::Object(current), Value::Object(saved)) => {
            let mut merged = saved.clone();
            for (key, value) in current {
                merged.insert(key.clone(), value.clone());
            }
            Value::Object(merged)
        }
        // 列表（项目顺序、无项目会话）：来源账号的在前，顶层多出来的接在后面。
        (Value::Array(current), Value::Array(saved)) => {
            let mut merged = saved.clone();
            for value in current {
                if !merged.contains(value) {
                    merged.push(value.clone());
                }
            }
            Value::Array(merged)
        }
        _ => current.clone(),
    }
}

fn project_count(state: &Map<String, Value>) -> usize {
    state
        .get("local-projects")
        .and_then(Value::as_object)
        .map_or(0, Map::len)
}

fn write_global_state(home: &Path, state: &Value) -> anyhow::Result<()> {
    let text = serde_json::to_string_pretty(state)?;
    let path = state_path(home);
    super::atomic_write(&path, text.as_bytes())?;
    if let Some(parent) = path.parent() {
        let _ = super::atomic_write(&parent.join(GLOBAL_STATE_BACKUP_FILE), text.as_bytes());
    }
    Ok(())
}

fn load_global_state(home: &Path) -> anyhow::Result<Option<Map<String, Value>>> {
    let path = state_path(home);
    if !path.exists() {
        return Ok(None);
    }
    let text =
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    let value: Value = serde_json::from_str(&text)
        .with_context(|| format!("failed to parse {}", path.display()))?;
    value
        .as_object()
        .cloned()
        .map(Some)
        .ok_or_else(|| anyhow::anyhow!("{} must be a JSON object", path.display()))
}

/// 检测疑似「Codex 新版（26.10xx+）写入中途被读到」的 state：
/// 新版项目归属用 `thread-project-*` / `local-projects` / `app-server-projects-*`，
/// 这些键在写入时一起出现。如果 state 有 `thread-project-*` 数据但所有顶层项目键
/// （`local-projects`、`selected-project`、`app-server-projects-migration-by-host`）都缺，
/// 说明读到的是写了一半的文件，继续 merge 写回会把项目归属永久截掉（#2876 / #2707）。
/// 旧版 Codex（electron-saved-workspace-roots）没有这些键是正常状态，不拦。
fn looks_like_truncated_state(state: &Map<String, Value>) -> bool {
    let has_new_thread_keys = state
        .keys()
        .any(|key| key.starts_with("thread-project-") || key.starts_with("sidebar-project-"));
    if !has_new_thread_keys {
        return false;
    }
    !state.contains_key("local-projects")
        && !state.contains_key("selected-project")
        && !state.contains_key("app-server-projects-migration-by-host")
}
// owner 只作为 Codex 已保存的作用域标识；不读取 auth.json，也不推算或创建身份。
fn account_renderer_state(state: &Map<String, Value>) -> Option<&Map<String, Value>> {
    let accounts = state.get(ACCOUNT_RENDERER_STATE_KEY)?.as_object()?;
    let owner = accounts.get("owner")?;
    if !owner.is_string() && !owner.is_null() {
        return None;
    }
    let inactive = accounts.get("inactive")?.as_object()?;
    if inactive.values().any(|scope| {
        scope.get("globals").and_then(Value::as_object).is_none()
            || scope.get("atoms").and_then(Value::as_object).is_none()
    }) {
        return None;
    }
    if owner
        .as_str()
        .is_some_and(|owner| inactive.contains_key(owner))
    {
        return None;
    }
    Some(accounts)
}
fn create_backup(home: &Path, original: &Value) -> anyhow::Result<PathBuf> {
    let root = home.join(BACKUP_ROOT).join(format!("{}", now_ms()));
    fs::create_dir_all(&root)?;
    fs::write(
        root.join(GLOBAL_STATE_FILE),
        serde_json::to_string_pretty(original)?,
    )?;
    fs::write(
        root.join("metadata.json"),
        serde_json::to_string_pretty(&json!({
            "version": SNAPSHOT_VERSION,
            "managedBy": "CRS app state sync",
            "createdAtMs": now_ms(),
        }))?,
    )?;
    Ok(root)
}

fn state_path(home: &Path) -> PathBuf {
    home.join(GLOBAL_STATE_FILE)
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

#[cfg(test)]
mod tests {
    use super::*;
    const DETACHED: &str = DETACHED_ACCOUNT_STATE_FILE;
    const ACCOUNTS: &str = ACCOUNT_RENDERER_STATE_KEY;
    fn project(id: &str, updated_at: u64) -> Value {
        json!({ "id": id, "name": id, "rootPaths": [format!("/work/{id}")], "createdAt": 1, "updatedAt": updated_at })
    }

    fn read_state(home: &std::path::Path) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(home.join(".codex-global-state.json")).unwrap(),
        )
        .unwrap()
    }

    fn write_state(home: &std::path::Path, state: Value) {
        std::fs::write(
            home.join(".codex-global-state.json"),
            serde_json::to_string_pretty(&state).unwrap(),
        )
        .unwrap();
    }

    /// 登录过两个 ChatGPT 账号、现在改用 API Key：owner=null，匿名身份在顶层新建了一个项目。
    fn anonymous_state_with_two_accounts() -> Value {
        json!({
            "local-projects": { "anon": project("anon", 5) },
            "project-order": ["anon"],
            "electron-persisted-atom-state": { "sidebar-width": 300 },
            ACCOUNTS: {
                "owner": null,
                "inactive": {
                    "old-account": {
                        "atoms": { "sidebar-width": 999, "unified-sidebar-project-order-v1": ["old"] },
                        "globals": {
                            "local-projects": { "old": project("old", 1) },
                            "project-order": ["old"],
                            "thread-project-assignments": { "t1": { "projectId": "old" } },
                            "queued-follow-ups": { "t1": ["replay me"] }
                        }
                    },
                    "recent-account": {
                        "atoms": {},
                        "globals": {
                            "local-projects": { "recent": project("recent", 9) },
                            "project-order": ["recent"],
                            "thread-project-assignments": { "t2": { "projectId": "recent" } }
                        }
                    }
                }
            }
        })
    }

    #[test]
    fn keep_projects_detaches_container_and_merges_latest_account_projects() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        write_state(home, anonymous_state_with_two_accounts());

        let outcome = reconcile_account_scope(home, true).unwrap();
        let AccountScopeOutcome::Detached {
            source_owner,
            root_project_count,
            backup_path,
        } = outcome
        else {
            panic!("expected detach, got {outcome:?}");
        };
        assert_eq!(source_owner.as_deref(), Some("recent-account"));
        assert_eq!(root_project_count, 2);
        assert!(backup_path.join(".codex-global-state.json").exists());

        let state = read_state(home);
        // 容器不在了：Codex 启动时 selectRendererOwner(null) 就不会清空顶层。
        assert!(state.get(ACCOUNTS).is_none());
        assert!(state["local-projects"].get("anon").is_some());
        assert!(state["local-projects"].get("recent").is_some());
        assert!(state["local-projects"].get("old").is_none());
        assert_eq!(state["project-order"], json!(["recent", "anon"]));
        assert_eq!(
            state["thread-project-assignments"]["t2"]["projectId"],
            "recent"
        );

        // 旁路文件原样保存了整个容器（含没被合并的旧账号）。
        let detached: Value =
            serde_json::from_str(&std::fs::read_to_string(home.join(DETACHED)).unwrap()).unwrap();
        assert_eq!(detached["sourceOwner"], "recent-account");
        assert_eq!(
            detached["container"],
            anonymous_state_with_two_accounts()[ACCOUNTS]
        );

        // 稳定状态下再跑一次什么都不做。
        assert_eq!(
            reconcile_account_scope(home, true).unwrap(),
            AccountScopeOutcome::Unchanged
        );
    }

    #[test]
    fn keep_projects_merge_is_additive_and_skips_queued_follow_ups() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let mut state = anonymous_state_with_two_accounts();
        // 只剩旧账号有项目：它的 atoms 只补缺失键，排队追问不带过来。
        state[ACCOUNTS]["inactive"]
            .as_object_mut()
            .unwrap()
            .remove("recent-account");
        write_state(home, state);

        reconcile_account_scope(home, true).unwrap();
        let state = read_state(home);
        assert_eq!(state["project-order"], json!(["old", "anon"]));
        assert_eq!(state["electron-persisted-atom-state"]["sidebar-width"], 300);
        assert_eq!(
            state["electron-persisted-atom-state"]["unified-sidebar-project-order-v1"],
            json!(["old"])
        );
        assert!(state.get("queued-follow-ups").is_none());
    }

    #[test]
    fn keep_projects_keeps_root_when_owner_is_an_account() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let mut state = anonymous_state_with_two_accounts();
        state[ACCOUNTS]["owner"] = json!("current-account");
        write_state(home, state);

        let outcome = reconcile_account_scope(home, true).unwrap();
        assert!(matches!(
            outcome,
            AccountScopeOutcome::Detached { ref source_owner, root_project_count: 1, .. }
                if source_owner.as_deref() == Some("current-account")
        ));
        let state = read_state(home);
        assert_eq!(state["project-order"], json!(["anon"]));
        assert!(state.get(ACCOUNTS).is_none());
    }

    #[test]
    fn incomplete_local_projects_keep_the_saved_account_scope_for_a_later_launch() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        write_state(home, anonymous_state_with_two_accounts());
        reconcile_account_scope(home, true).unwrap();
        let detached = home.join(super::DETACHED_ACCOUNT_STATE_FILE);
        let backup = std::fs::read(&detached).unwrap();
        let partial = json!({"thread-project-assignments":{"abc":"temporary"}});
        write_state(home, partial.clone());
        assert!(reconcile_account_scope(home, false).is_err());
        assert_eq!(read_state(home), partial);
        assert_eq!(std::fs::read(detached).unwrap(), backup);
    }

    #[test]
    fn reattach_returns_root_projects_to_source_account() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        write_state(home, anonymous_state_with_two_accounts());
        reconcile_account_scope(home, true).unwrap();

        // 非官方模式期间又新建了一个项目。
        let mut state = read_state(home);
        state["local-projects"]["later"] = project("later", 20);
        write_state(home, state);

        let outcome = reconcile_account_scope(home, false).unwrap();
        assert!(matches!(
            outcome,
            AccountScopeOutcome::Reattached { ref owner, .. } if owner.as_deref() == Some("recent-account")
        ));
        let state = read_state(home);
        assert_eq!(state[ACCOUNTS]["owner"], "recent-account");
        let inactive = state[ACCOUNTS]["inactive"].as_object().unwrap();
        // 来源账号的旧副本已并进顶层，不再留在 inactive；没合并的旧账号原样回来。
        assert!(!inactive.contains_key("recent-account"));
        assert_eq!(
            inactive["old-account"],
            anonymous_state_with_two_accounts()[ACCOUNTS]["inactive"]["old-account"]
        );
        for id in ["anon", "recent", "later"] {
            assert!(
                state["local-projects"].get(id).is_some(),
                "{id} stays with the account"
            );
        }
        assert!(!home.join(DETACHED).exists());
        assert_eq!(
            reconcile_account_scope(home, false).unwrap(),
            AccountScopeOutcome::Unchanged
        );
    }

    #[test]
    fn reattach_keeps_container_codex_rebuilt_and_restores_missing_scopes() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        write_state(home, anonymous_state_with_two_accounts());
        reconcile_account_scope(home, true).unwrap();

        // 用户在 Codex 里直接登录了第三个账号，Codex 重建了只有它自己的容器。
        let mut state = read_state(home);
        state[ACCOUNTS] = json!({ "owner": "third-account", "inactive": {} });
        write_state(home, state);

        reconcile_account_scope(home, false).unwrap();
        let state = read_state(home);
        assert_eq!(state[ACCOUNTS]["owner"], "third-account");
        let inactive = state[ACCOUNTS]["inactive"].as_object().unwrap();
        assert!(inactive.contains_key("old-account"));
        assert!(inactive.contains_key("recent-account"));
        assert!(!home.join(DETACHED).exists());
    }

    #[test]
    fn account_scope_without_container_or_detached_file_is_untouched() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let state = json!({ "local-projects": { "anon": project("anon", 1) } });
        write_state(home, state.clone());

        assert_eq!(
            reconcile_account_scope(home, true).unwrap(),
            AccountScopeOutcome::Unchanged
        );
        assert_eq!(
            reconcile_account_scope(home, false).unwrap(),
            AccountScopeOutcome::Unchanged
        );
        assert_eq!(read_state(home), state);
        assert!(!home.join("backups_state").exists());
    }

    #[test]
    fn keep_projects_refuses_unknown_container_shape_without_writing() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let state = json!({ ACCOUNTS: { "owner": 42, "inactive": {} } });
        write_state(home, state.clone());

        assert!(reconcile_account_scope(home, true).is_err());
        assert_eq!(read_state(home), state);
        assert!(!home.join(DETACHED).exists());
    }
}
