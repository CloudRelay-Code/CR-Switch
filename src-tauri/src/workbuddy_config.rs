//! WorkBuddy（腾讯）的自定义模型配置：`~/.workbuddy/models.json`。
//!
//! WorkBuddy 桌面端内置 CodeBuddy 引擎，启动引擎时把 `CODEBUDDY_CONFIG_DIR` 指到
//! 自己的数据目录（默认 `~/.workbuddy`，可用 `WORKBUDDY_CONFIG_DIR` 覆盖），所以它和
//! CodeBuddy 的 `~/.codebuddy` 互不共享。文件格式：
//!
//! ```json
//! { "models": [{ "id": "...", "name": "...", "vendor": "...", "url": "...", "apiKey": "..." }],
//!   "availableModels": ["..."] }
//! ```
//!
//! 每个模型条目自带 `url` / `apiKey`，没有「供应商」这一层。CC Switch 的一个供应商展开成
//! 多条模型，条目上打 [`OWNER_FIELD`] 标记归属；没有标记的条目属于用户（或 WorkBuddy 自己
//! 的设置界面），这里只读不改。WorkBuddy 会热加载这个文件。
//!
//! 模型 `id` 在 WorkBuddy 里身兼三职：查找条目的唯一键（取第一条匹配的）、发给上游的
//! 模型名（去掉 `custom-local:` 前缀后原样发），以及模型菜单标签的后半段（自定义模型显示成
//! `name:id`，`name` 为空或与 id 相同时只显示 id）。所以同一个 id 只能属于一张卡，也没法
//! 改个 id 让两家共存；菜单上要分清是哪家，靠 `name` 写供应商名。
use crate::config::{
    atomic_write_private, commit_private_config, get_home_dir, read_optional_text,
};
use crate::error::AppError;
use crate::provider::Provider;
use indexmap::IndexMap;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static MODELS_LOCK: Mutex<()> = Mutex::new(());

/// 条目归属标记：值是 CC Switch 的供应商 id。WorkBuddy 不校验未知字段，会原样保留。
pub(crate) const OWNER_FIELD: &str = "ccSwitchProviderId";

/// 供应商层面的字段，写入时复制到每个模型条目（条目自己的同名字段优先）。
const SHARED_FIELDS: [&str; 4] = ["vendor", "url", "apiKey", "api"];

/// WorkBuddy 官方登录卡（`category: "official"`）：只绑定授权中心里的一个 WorkBuddy 账号，
/// 卡片「添加」时还原那个号的登录文件（同一时间只有一张在「已添加」）。它不是自定义模型，从不写进 models.json（添加、编辑、
/// 同步、移除、删除都跳过文件）。
pub(crate) fn is_official_provider(provider: &crate::provider::Provider) -> bool {
    provider.has_official_category()
}

pub(crate) fn data_dir() -> PathBuf {
    explicit_data_dir(std::env::var("WORKBUDDY_CONFIG_DIR").ok().as_deref())
        .unwrap_or_else(|| get_home_dir().join(".workbuddy"))
}

fn explicit_data_dir(value: Option<&str>) -> Option<PathBuf> {
    value
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn config_path() -> PathBuf {
    data_dir().join("models.json")
}

/// 读出整个文件；不存在或为空（WorkBuddy 首启会建一个 0 字节文件）都当作空对象。
/// 顶层是数组的旧写法也接受（WorkBuddy 同样接受），写回时统一成对象。
fn read(path: &Path) -> Result<Map<String, Value>, AppError> {
    let text = read_optional_text(path)?;
    parse_models(path, text.as_deref().unwrap_or_default())
}

fn parse_models(path: &Path, text: &str) -> Result<Map<String, Value>, AppError> {
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text).map_err(|e| AppError::json(path, e))? {
        Value::Object(map) => Ok(map),
        Value::Array(models) => {
            let mut map = Map::new();
            map.insert("models".into(), Value::Array(models));
            Ok(map)
        }
        Value::Null => Ok(Map::new()),
        _ => Err(AppError::Config(
            "WorkBuddy models.json must be a JSON object".into(),
        )),
    }
}

fn models_of(document: &Map<String, Value>) -> Result<&[Value], AppError> {
    match document.get("models") {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(models)) => Ok(models),
        Some(_) => Err(AppError::Config(
            "WorkBuddy models.json \"models\" must be an array".into(),
        )),
    }
}

fn owner_of(model: &Value) -> Option<&str> {
    model.get(OWNER_FIELD).and_then(Value::as_str)
}

fn model_id(model: &Value) -> Option<&str> {
    model
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
}

/// 按归属标记把条目还原成 CC Switch 的供应商配置：共享字段取第一条的值，
/// 每条模型只留自己的字段。
pub(crate) fn get_providers() -> Result<IndexMap<String, Value>, AppError> {
    providers_at(&config_path())
}

fn providers_at(path: &Path) -> Result<IndexMap<String, Value>, AppError> {
    let document = read(path)?;
    let mut grouped: IndexMap<String, Vec<Map<String, Value>>> = IndexMap::new();
    for model in models_of(&document)? {
        let (Some(owner), Some(object)) = (owner_of(model), model.as_object()) else {
            continue;
        };
        grouped
            .entry(owner.to_string())
            .or_default()
            .push(object.clone());
    }
    Ok(grouped
        .into_iter()
        .map(|(id, entries)| {
            let mut config = Map::new();
            for field in SHARED_FIELDS {
                if let Some(value) = entries.iter().find_map(|entry| entry.get(field)) {
                    config.insert(field.into(), value.clone());
                }
            }
            let models = entries
                .into_iter()
                .map(|mut entry| {
                    entry.remove(OWNER_FIELD);
                    // 写入时补的名字（= 厂商标签）不读回，改厂商标签后跟着变。
                    if entry.contains_key("name") && entry.get("name") == entry.get("vendor") {
                        entry.remove("name");
                    }
                    for field in SHARED_FIELDS {
                        if entry.get(field) == config.get(field) {
                            entry.remove(field);
                        }
                    }
                    Value::Object(entry)
                })
                .collect();
            config.insert("models".into(), Value::Array(models));
            (id, Value::Object(config))
        })
        .collect())
}

pub(crate) fn validate_provider(config: &Value) -> Result<(), AppError> {
    let Some(models) = config.get("models").and_then(Value::as_array) else {
        return Err(AppError::InvalidInput(
            "Add at least one WorkBuddy model".into(),
        ));
    };
    if models.is_empty() {
        return Err(AppError::InvalidInput(
            "Add at least one WorkBuddy model".into(),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for model in models {
        let Some(id) = model_id(model) else {
            return Err(AppError::InvalidInput(
                "Every WorkBuddy model needs a model ID".into(),
            ));
        };
        if !seen.insert(id) {
            return Err(AppError::InvalidInput(format!(
                "Duplicate WorkBuddy model ID '{id}'"
            )));
        }
        let url = model
            .get("url")
            .or_else(|| config.get("url"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        // `${VAR}` 形式由 WorkBuddy 启动时展开，这里放行。
        if !url.contains("${")
            && !url::Url::parse(url).is_ok_and(|url| {
                matches!(url.scheme(), "http" | "https") && url.host_str().is_some()
            })
        {
            return Err(AppError::InvalidInput(
                "Enter a valid WorkBuddy endpoint URL".into(),
            ));
        }
    }
    Ok(())
}

/// 供应商配置展开成写进 models.json 的条目。
fn expand_entries(id: &str, config: &Value) -> Vec<Value> {
    let models = config
        .get("models")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    models
        .into_iter()
        .filter_map(|model| {
            let Value::Object(model) = model else {
                return None;
            };
            let mut entry = Map::new();
            // id 放最前面，方便用户手看文件。
            if let Some(model_id) = model.get("id") {
                entry.insert("id".into(), model_id.clone());
            }
            for (key, value) in &model {
                if key != "id" && key != OWNER_FIELD {
                    entry.insert(key.clone(), value.clone());
                }
            }
            for field in SHARED_FIELDS {
                if entry.contains_key(field) {
                    continue;
                }
                if let Some(value) = config.get(field).filter(|value| !is_blank(value)) {
                    entry.insert(field.into(), value.clone());
                }
            }
            // 没起名字的模型用厂商标签当名字，WorkBuddy 菜单显示成「厂商:模型 ID」，
            // 不再是「模型名:模型 ID」两遍同一个模型。
            if entry.get("name").is_none_or(is_blank) {
                match entry
                    .get("vendor")
                    .filter(|value| !is_blank(value))
                    .cloned()
                {
                    Some(vendor) => {
                        entry.insert("name".into(), vendor);
                    }
                    None => {
                        entry.remove("name");
                    }
                }
            }
            entry.insert(OWNER_FIELD.into(), Value::String(id.to_string()));
            Some(Value::Object(entry))
        })
        .collect()
}

fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        _ => false,
    }
}

/// 替换（`Some`）或移除（`None`）一个供应商的全部条目，其余条目和顶层字段原样保留。
fn update(path: &Path, id: &str, config: Option<&Value>) -> Result<(), AppError> {
    let _guard = MODELS_LOCK.lock()?;
    let mut document = read(path)?;
    let existing = models_of(&document)?.to_vec();
    let removed_ids: Vec<String> = existing
        .iter()
        .filter(|model| owner_of(model) == Some(id))
        .filter_map(|model| model_id(model).map(str::to_string))
        .collect();
    let mut kept: Vec<Value> = existing
        .into_iter()
        .filter(|model| owner_of(model) != Some(id))
        .collect();

    let new_entries = config.map(|config| expand_entries(id, config));
    let new_ids: Vec<String> = new_entries
        .iter()
        .flatten()
        .filter_map(|model| model_id(model).map(str::to_string))
        .collect();

    if config.is_none() && removed_ids.is_empty() {
        return Ok(());
    }

    // 同一个模型 id 在 WorkBuddy 里只能有一条；别人的条目（用户自己的或别的供应商的）不覆盖。
    if let Some(conflict) = kept
        .iter()
        .filter_map(model_id)
        .find(|existing| new_ids.iter().any(|id| id == existing))
    {
        return Err(AppError::localized(
            "workbuddy.model.duplicate",
            format!("WorkBuddy 暂时不支持同一个模型添加多次，模型「{conflict}」已在别的卡里"),
            format!(
                "WorkBuddy doesn't support adding the same model more than once yet; \
                 model '{conflict}' is already in another card"
            ),
        ));
    }

    if let Some(entries) = new_entries {
        kept.extend(entries);
    }
    document.insert("models".into(), Value::Array(kept));
    update_available_models(&mut document, &removed_ids, &new_ids);
    atomic_write_private(path, serialize_models(document)?.as_bytes())
}

// An empty or absent allowlist shows every model. Preserve that behavior.
fn update_available_models(
    document: &mut Map<String, Value>,
    removed_ids: &[String],
    new_ids: &[String],
) {
    if let Some(Value::Array(available)) = document.get_mut("availableModels") {
        if !available.is_empty() {
            available.retain(|value| {
                value.as_str().is_none_or(|model| {
                    !removed_ids.iter().any(|id| id == model)
                        || new_ids.iter().any(|id| id == model)
                })
            });
            for model in new_ids {
                if !available.iter().any(|value| value.as_str() == Some(model)) {
                    available.push(Value::String(model.clone()));
                }
            }
        }
    }
}

fn serialize_models(document: Map<String, Value>) -> Result<String, AppError> {
    let json = serde_json::to_string_pretty(&Value::Object(document))
        .map_err(|e| AppError::JsonSerialize { source: e })?;
    Ok(format!("{json}\n"))
}

fn cloudrelay_entry(provider: &Provider) -> Result<Value, AppError> {
    validate_provider(&provider.settings_config)?;
    let entries = expand_entries(&provider.id, &provider.settings_config);
    let model = crate::services::cloudrelay::providers::managed_meta(provider)
        .and_then(|meta| meta.native_model.as_deref());
    match entries.as_slice() {
        [entry] if model.is_some() && model_id(entry) == model => Ok(entry.clone()),
        _ => Err(AppError::Config(
            "Invalid CloudRelay WorkBuddy model".into(),
        )),
    }
}

fn update_cloudrelay_model(
    path: &Path,
    replacement: Option<&Provider>,
    expected: Option<&Provider>,
    commit: impl FnOnce() -> Result<(), AppError>,
) -> Result<(), AppError> {
    let _guard = MODELS_LOCK.lock()?;
    let snapshot = read_optional_text(path)?;
    let content = cloudrelay_model_content(
        path,
        snapshot.as_deref().unwrap_or_default(),
        replacement,
        expected,
    )?;
    let native_id = |provider: &Provider| {
        crate::services::cloudrelay::providers::managed_meta(provider)
            .and_then(|meta| meta.native_model.clone())
            .ok_or_else(|| AppError::Config("Missing CloudRelay WorkBuddy model".into()))
    };
    let new_id = native_id(
        replacement
            .or(expected)
            .ok_or_else(|| AppError::Config("Missing CloudRelay WorkBuddy model".into()))?,
    )?;
    let old_id = expected
        .map(native_id)
        .transpose()?
        .unwrap_or_else(|| new_id.clone());
    commit_private_config(path, snapshot.as_deref(), &content, || {
        crate::codebuddy_config::commit_model_selection(
            &path.with_file_name("settings.json"),
            &old_id,
            &new_id,
            commit,
        )
    })
}

pub(crate) fn cloudrelay_edit_content(
    source: &str,
    previous: &Provider,
    target: &Provider,
) -> Result<String, AppError> {
    cloudrelay_model_content(&config_path(), source, Some(target), Some(previous))
}

fn cloudrelay_model_content(
    path: &Path,
    source: &str,
    replacement: Option<&Provider>,
    expected: Option<&Provider>,
) -> Result<String, AppError> {
    let replacement = replacement.map(cloudrelay_entry).transpose()?;
    let expected = expected.map(cloudrelay_entry).transpose()?;
    let id = replacement
        .as_ref()
        .or(expected.as_ref())
        .and_then(model_id)
        .ok_or_else(|| AppError::Config("Missing CloudRelay WorkBuddy model".into()))?
        .to_owned();
    let conflict = || {
        AppError::Conflict(
            "This WorkBuddy model is occupied or was edited outside CR-Switch".into(),
        )
    };
    let old_id = expected
        .as_ref()
        .and_then(model_id)
        .unwrap_or(&id)
        .to_owned();

    let mut document = parse_models(path, source)?;
    let mut models = models_of(&document)?.to_vec();
    let mut matching = models
        .iter()
        .enumerate()
        .filter(|(_, value)| model_id(value) == Some(old_id.as_str()));
    let current = matching.next();
    if matching.next().is_some()
        || current.is_some_and(|(_, entry)| {
            Some(entry) != expected.as_ref()
                && !(expected.is_some() && Some(entry) == replacement.as_ref())
        })
    {
        return Err(conflict());
    }
    if old_id != id {
        let mut destinations = models.iter().filter(|value| model_id(value) == Some(&id));
        if let Some(destination) = destinations.next() {
            if destinations.next().is_some()
                || current.is_some()
                || Some(destination) != replacement.as_ref()
            {
                return Err(conflict());
            }
            return Ok(source.to_owned());
        }
    }
    let position = current.map(|(position, _)| position);
    match (position, replacement) {
        (Some(position), Some(entry)) => {
            models[position] = entry;
            if old_id != id {
                update_available_models(
                    &mut document,
                    std::slice::from_ref(&old_id),
                    std::slice::from_ref(&id),
                );
            }
        }
        (None, Some(entry)) => {
            models.push(entry);
            update_available_models(&mut document, &[], std::slice::from_ref(&id));
        }
        (Some(position), None) => {
            models.remove(position);
            update_available_models(&mut document, std::slice::from_ref(&id), &[]);
        }
        (None, None) => return Ok(source.to_owned()),
    }
    document.insert("models".into(), Value::Array(models));
    serialize_models(document)
}

pub(crate) fn switch_cloudrelay_model(
    provider: &Provider,
    expected: Option<&Provider>,
    commit: impl FnOnce() -> Result<(), AppError>,
) -> Result<(), AppError> {
    update_cloudrelay_model(&config_path(), Some(provider), expected, commit)
}

pub(crate) fn remove_cloudrelay_model(
    provider: &Provider,
    commit: impl FnOnce() -> Result<(), AppError>,
) -> Result<(), AppError> {
    update_cloudrelay_model(&config_path(), None, Some(provider), commit)
}

/// models.json 里的一个模型 id 和它的归属（CC Switch 供应商 id；`None` 是用户自己加的）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WorkBuddyModelOwner {
    pub id: String,
    pub owner: Option<String>,
}

/// 列出 models.json 里已有的模型 id 及归属，添加 / 编辑表单据此避开被占用的 id。
pub(crate) fn model_owners() -> Result<Vec<WorkBuddyModelOwner>, AppError> {
    model_owners_at(&config_path())
}

fn model_owners_at(path: &Path) -> Result<Vec<WorkBuddyModelOwner>, AppError> {
    let document = read(path)?;
    Ok(models_of(&document)?
        .iter()
        .filter_map(|model| {
            Some(WorkBuddyModelOwner {
                id: model_id(model)?.to_string(),
                owner: owner_of(model).map(str::to_string),
            })
        })
        .collect())
}

pub(crate) fn set_provider(id: &str, config: &Value) -> Result<(), AppError> {
    validate_provider(config)?;
    update(&config_path(), id, Some(config))
}

pub(crate) fn remove_provider(id: &str) -> Result<(), AppError> {
    let path = config_path();
    if !path.exists() {
        return Ok(());
    }
    update(&path, id, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn cloudrelay_card(id: &str, key: &str) -> crate::provider::Provider {
        let mut card = crate::provider::Provider::with_id(
            id.into(),
            "CloudRelay".into(),
            json!({
                "vendor": "CloudRelay",
                "url": "https://relay.example/v1/chat/completions",
                "apiKey": key,
                "models": [{"id": "gpt-5", "name": "GPT-5"}]
            }),
            None,
        );
        card.meta =
            Some(serde_json::from_value(json!({"cloudrelay":{"nativeModel":"gpt-5"}})).unwrap());
        card
    }

    #[test]
    fn cloudrelay_edit_workbuddy_migrates_model_identity_and_selection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let settings = dir.path().join("settings.json");
        let before = cloudrelay_card("stable-card", "synthetic-key");
        let mut after = before.clone();
        after.settings_config["models"][0]["id"] = json!("custom-model");
        after
            .meta
            .as_mut()
            .unwrap()
            .cloudrelay
            .as_mut()
            .unwrap()
            .native_model = Some("custom-model".into());
        fs::write(&path, r#"{"models":[],"availableModels":["other"]}"#).unwrap();
        update_cloudrelay_model(&path, Some(&before), None, || Ok(())).unwrap();
        fs::write(
            &settings,
            "{\n  // selection\n  \"model\": \"custom-local:gpt-5\",\n  \"other\": true\n}\n",
        )
        .unwrap();
        let old_models = fs::read_to_string(&path).unwrap();
        let old_settings = fs::read_to_string(&settings).unwrap();
        assert!(
            update_cloudrelay_model(&path, Some(&after), Some(&before), || {
                Err(AppError::Database("synthetic commit failure".into()))
            })
            .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), old_models);
        assert_eq!(fs::read_to_string(&settings).unwrap(), old_settings);

        update_cloudrelay_model(&path, Some(&after), Some(&before), || Ok(())).unwrap();
        let document = read(&path).unwrap();
        assert_eq!(document["models"].as_array().unwrap().len(), 1);
        assert_eq!(document["models"][0]["id"], "custom-model");
        assert_eq!(
            document["availableModels"],
            json!(["other", "custom-model"])
        );
        let selected =
            crate::jsonc_document::JsoncDocument::parse(&fs::read_to_string(&settings).unwrap())
                .unwrap();
        assert_eq!(selected.value()["model"], "custom-local:custom-model");
        assert_eq!(selected.value()["other"], true);
        assert!(fs::read_to_string(&settings)
            .unwrap()
            .contains("// selection"));

        update_cloudrelay_model(&path, Some(&after), Some(&before), || Ok(())).unwrap();
        assert_eq!(read(&path).unwrap()["models"].as_array().unwrap().len(), 1);
        let mut occupied = read(&path).unwrap();
        occupied["models"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"gpt-5"}));
        fs::write(&path, serialize_models(occupied).unwrap()).unwrap();
        let current = fs::read_to_string(&path).unwrap();
        assert!(matches!(
            update_cloudrelay_model(&path, Some(&before), Some(&after), || panic!("occupied")),
            Err(AppError::Conflict(_))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), current);
    }

    #[test]
    fn cloudrelay_activation_workbuddy_compares_owner_and_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let first = cloudrelay_card("first-card", "synthetic-a");
        let second = cloudrelay_card("second-card", "synthetic-b");
        let user = r#"{"models":[{"id":"gpt-5"}],"availableModels":["other"]}"#;
        fs::write(&path, user).unwrap();
        assert!(matches!(
            update_cloudrelay_model(&path, Some(&first), None, || panic!("slot is occupied")),
            Err(AppError::Conflict(_))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), user);

        fs::write(
            &path,
            r#"{"models":[{"id":"other"}],"availableModels":["other"]}"#,
        )
        .unwrap();
        update_cloudrelay_model(&path, Some(&first), None, || Ok(())).unwrap();
        let before = fs::read_to_string(&path).unwrap();
        assert!(matches!(
            update_cloudrelay_model(&path, Some(&second), Some(&first), || Err(
                AppError::Database("synthetic commit failure".into())
            )),
            Err(AppError::Database(_))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), before);

        update_cloudrelay_model(&path, Some(&second), Some(&first), || Ok(())).unwrap();
        assert_eq!(
            providers_at(&path).unwrap()["second-card"]["apiKey"],
            "synthetic-b"
        );
        assert_eq!(
            read(&path).unwrap()["availableModels"],
            json!(["other", "gpt-5"])
        );

        let changed = fs::read_to_string(&path)
            .unwrap()
            .replace("synthetic-b", "user-edited");
        fs::write(&path, &changed).unwrap();
        assert!(matches!(
            update_cloudrelay_model(&path, None, Some(&second), || panic!("slot was edited")),
            Err(AppError::Conflict(_))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), changed);
    }

    fn provider() -> Value {
        json!({
            "vendor": "DeepSeek",
            "url": "https://api.deepseek.com/v1/chat/completions",
            "apiKey": "sk-test",
            "models": [
                { "id": "deepseek-chat", "name": "DeepSeek Chat", "supportsToolCall": true },
                { "id": "deepseek-reasoner", "supportsReasoning": true }
            ]
        })
    }

    #[test]
    fn data_dir_override_ignores_blank_values() {
        assert_eq!(explicit_data_dir(Some(" /wb ")), Some("/wb".into()));
        assert_eq!(explicit_data_dir(Some(" \t")), None);
        assert_eq!(explicit_data_dir(None), None);
    }

    #[test]
    fn writes_entries_and_preserves_user_models() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        fs::write(
            &path,
            r#"{"models":[{"id":"mine","url":"https://x.test/v1/chat/completions"}],"extra":1}"#,
        )
        .unwrap();

        update(&path, "ds", Some(&provider())).unwrap();
        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let models = doc["models"].as_array().unwrap();
        assert_eq!(models.len(), 3);
        assert_eq!(models[0]["id"], "mine");
        assert_eq!(models[1]["id"], "deepseek-chat");
        assert_eq!(models[1]["apiKey"], "sk-test");
        assert_eq!(models[1]["vendor"], "DeepSeek");
        assert_eq!(models[1][OWNER_FIELD], "ds");
        assert_eq!(models[2]["supportsReasoning"], true);
        // 起了名字的保留，没起的用厂商标签
        assert_eq!(models[1]["name"], "DeepSeek Chat");
        assert_eq!(models[2]["name"], "DeepSeek");
        assert_eq!(doc["extra"], 1);
        // 没有白名单时不创建白名单
        assert!(doc.get("availableModels").is_none());

        update(&path, "ds", None).unwrap();
        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            doc["models"],
            json!([{"id":"mine","url":"https://x.test/v1/chat/completions"}])
        );
    }

    #[test]
    fn existing_allow_list_is_kept_in_sync() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        fs::write(
            &path,
            r#"{"models":[],"availableModels":["default-model"]}"#,
        )
        .unwrap();

        update(&path, "ds", Some(&provider())).unwrap();
        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            doc["availableModels"],
            json!(["default-model", "deepseek-chat", "deepseek-reasoner"])
        );

        let mut edited = provider();
        edited["models"] = json!([{ "id": "deepseek-chat" }]);
        update(&path, "ds", Some(&edited)).unwrap();
        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            doc["availableModels"],
            json!(["default-model", "deepseek-chat"])
        );
    }

    #[test]
    fn refuses_to_overwrite_models_it_does_not_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        fs::write(&path, r#"{"models":[{"id":"deepseek-chat"}]}"#).unwrap();
        let before = fs::read_to_string(&path).unwrap();
        assert!(update(&path, "ds", Some(&provider())).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn empty_or_missing_file_is_treated_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        fs::write(&path, "").unwrap();
        update(&path, "ds", Some(&provider())).unwrap();
        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(doc["models"].as_array().unwrap().len(), 2);

        let missing = dir.path().join("nested").join("models.json");
        update(&missing, "ds", Some(&provider())).unwrap();
        assert!(missing.exists());
    }

    #[test]
    fn validation_requires_models_and_endpoint() {
        assert!(validate_provider(&provider()).is_ok());
        assert!(validate_provider(&json!({ "url": "https://a.test", "models": [] })).is_err());
        assert!(validate_provider(&json!({ "models": [{ "id": "m" }] })).is_err());
        assert!(validate_provider(&json!({
            "url": "https://a.test/v1/chat/completions",
            "models": [{ "id": "m" }, { "id": "m" }]
        }))
        .is_err());
        assert!(validate_provider(&json!({
            "url": "${WB_URL}",
            "models": [{ "id": "m" }]
        }))
        .is_ok());
    }

    #[test]
    fn blank_names_fall_back_to_vendor_only_when_there_is_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let config = json!({
            "url": "https://a.test/v1/chat/completions",
            "models": [
                { "id": "a", "name": "  " },
                { "id": "b", "vendor": "Own" }
            ]
        });
        update(&path, "p", Some(&config)).unwrap();
        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        // 没有厂商标签：不留空名字，WorkBuddy 只显示模型 id
        assert!(doc["models"][0].get("name").is_none());
        assert_eq!(doc["models"][1]["name"], "Own");
        // 读回时补上的名字去掉
        assert!(providers_at(&path).unwrap()["p"]["models"][1]
            .get("name")
            .is_none());
    }

    #[test]
    fn lists_model_owners() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        assert!(model_owners_at(&path).unwrap().is_empty());
        fs::write(
            &path,
            r#"{"models":[{"id":"mine","url":"https://x.test"},{"id":" "}]}"#,
        )
        .unwrap();
        update(&path, "ds", Some(&provider())).unwrap();
        assert_eq!(
            model_owners_at(&path).unwrap(),
            vec![
                WorkBuddyModelOwner {
                    id: "mine".into(),
                    owner: None
                },
                WorkBuddyModelOwner {
                    id: "deepseek-chat".into(),
                    owner: Some("ds".into())
                },
                WorkBuddyModelOwner {
                    id: "deepseek-reasoner".into(),
                    owner: Some("ds".into())
                },
            ]
        );
    }

    #[test]
    fn read_back_groups_by_owner() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        fs::write(
            &path,
            r#"{"models":[{"id":"mine","url":"https://x.test"}]}"#,
        )
        .unwrap();
        update(&path, "ds", Some(&provider())).unwrap();
        let providers = providers_at(&path).unwrap();
        assert_eq!(providers.len(), 1);
        assert_eq!(providers["ds"], provider());
    }
}
