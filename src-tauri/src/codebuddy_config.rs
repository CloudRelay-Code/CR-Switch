//! CodeBuddy (Tencent) user-level custom models: `~/.codebuddy/models.json`.
//!
//! Each CC Switch provider owns exactly one entry of the native `models` array; the
//! provider key is the model `id`. Every other entry, `availableModels` and any unknown
//! top-level key are preserved, and the existing layout survives through `JsoncDocument`.
//! The file must stay strict JSON: CodeBuddy ignores it entirely when it has comments.
//! CodeBuddy watches this file and reloads it on its own, so no restart is needed.
//!
//! Docs: <https://www.codebuddy.ai/docs/cli/models>, <https://www.codebuddy.ai/docs/cli/env-vars>
use crate::config::{
    atomic_write_private, commit_private_config, get_home_dir, read_optional_text,
};
use crate::error::AppError;
use crate::jsonc_document::JsoncDocument;
use crate::provider::Provider;
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Serializes CC Switch's own read-modify-write cycles on `models.json`.
static MODELS_LOCK: Mutex<()> = Mutex::new(());

/// Prefix CodeBuddy shows for models.json entries (e.g. in `--help` and `/model`).
const CUSTOM_MODEL_PREFIX: &str = "custom-local:";

/// `CODEBUDDY_CONFIG_DIR` relocates CodeBuddy's configuration and data files.
pub(crate) fn data_dir() -> PathBuf {
    explicit_data_dir(std::env::var("CODEBUDDY_CONFIG_DIR").ok().as_deref())
        .unwrap_or_else(|| get_home_dir().join(".codebuddy"))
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

pub(crate) fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

/// An empty or whitespace-only file is treated as `{}` (CodeBuddy may create it empty).
fn read_document(path: &Path) -> Result<JsoncDocument, AppError> {
    let text = read_optional_text(path)?;
    parse_document(text.as_deref().unwrap_or_default())
}

fn parse_document(text: &str) -> Result<JsoncDocument, AppError> {
    let source = text.trim_start_matches('\u{feff}');
    if source.trim().is_empty() {
        return JsoncDocument::parse("{}");
    }
    // CodeBuddy parses models.json as strict JSON and ignores the whole file
    // otherwise (verified with 2.164: one `//` comment hides every custom model).
    serde_json::from_str::<Value>(source).map_err(|_| {
        AppError::Config(
            "CodeBuddy models.json is not valid JSON (comments and trailing commas are not supported)"
                .into(),
        )
    })?;
    // Strict JSON is a JSONC subset; editing through JsoncDocument keeps the user's layout.
    JsoncDocument::parse(source)
        .map_err(|_| AppError::Config("Invalid CodeBuddy models.json".into()))
}

fn models_of(value: &Value) -> Result<Vec<Value>, AppError> {
    match value.get("models") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(models)) => Ok(models.clone()),
        Some(_) => Err(AppError::Config(
            "CodeBuddy models.json \"models\" must be an array".into(),
        )),
    }
}

fn entry_id(entry: &Value) -> Option<&str> {
    entry
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
}

fn providers_in(value: &Value) -> Result<IndexMap<String, Value>, AppError> {
    let mut providers = IndexMap::new();
    for entry in models_of(value)? {
        if !entry.is_object() {
            continue;
        }
        if let Some(id) = entry_id(&entry) {
            providers.entry(id.to_string()).or_insert(entry.clone());
        }
    }
    Ok(providers)
}

/// User-level custom models, keyed by model id.
pub(crate) fn get_providers() -> Result<IndexMap<String, Value>, AppError> {
    let document = read_document(&config_path())?;
    providers_in(document.value())
}

pub(crate) fn provider_key_exists(id: &str) -> Result<bool, AppError> {
    Ok(get_providers()?.contains_key(id))
}

fn is_env_reference(value: &str) -> bool {
    value.contains("${")
}

/// Auth binding provider for CodeBuddy official sign-in cards (see `services::codebuddy_account`).
pub(crate) const OFFICIAL_AUTH_PROVIDER: &str = "codebuddy_oauth";

/// A CodeBuddy "official sign-in" card binds one managed CodeBuddy account; using it switches
/// CodeBuddy's global sign-in. It is never a models.json entry, so live writes skip it.
pub(crate) fn is_official_provider(provider: &crate::provider::Provider) -> bool {
    provider.category.as_deref() == Some("official")
}

/// The managed account an official card is bound to, if any.
pub(crate) fn official_account_id(provider: &crate::provider::Provider) -> Option<String> {
    provider
        .meta
        .as_ref()
        .and_then(|meta| meta.managed_account_id_for(OFFICIAL_AUTH_PROVIDER))
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
}

pub(crate) fn validate_provider(id: &str, config: &Value) -> Result<(), AppError> {
    if id.trim().is_empty() || id.trim() != id || id.chars().any(char::is_control) {
        return Err(AppError::InvalidInput(
            "Enter a CodeBuddy model ID without leading or trailing spaces".into(),
        ));
    }
    if !config.is_object() {
        return Err(AppError::InvalidInput(
            "CodeBuddy model configuration must be a JSON object".into(),
        ));
    }
    let url = config
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let valid_url = is_env_reference(url)
        || url::Url::parse(url)
            .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some());
    if !valid_url {
        return Err(AppError::InvalidInput(
            "Enter a valid CodeBuddy endpoint URL".into(),
        ));
    }
    for field in ["name", "vendor", "apiKey", "api"] {
        if config.get(field).is_some_and(|value| !value.is_string()) {
            return Err(AppError::InvalidInput(format!(
                "CodeBuddy model field \"{field}\" must be a string"
            )));
        }
    }
    for field in ["maxInputTokens", "maxOutputTokens"] {
        if config
            .get(field)
            .is_some_and(|value| value.as_u64().is_none_or(|n| n == 0))
        {
            return Err(AppError::InvalidInput(format!(
                "CodeBuddy model field \"{field}\" must be a positive integer"
            )));
        }
    }
    for field in ["supportsToolCall", "supportsImages", "supportsReasoning"] {
        if config.get(field).is_some_and(|value| !value.is_boolean()) {
            return Err(AppError::InvalidInput(format!(
                "CodeBuddy model field \"{field}\" must be true or false"
            )));
        }
    }
    Ok(())
}

/// The default model in user settings (`settings.json` → `model`), if readable.
fn selected_model(settings: &Path) -> Option<String> {
    let text = read_optional_text(settings).ok()??;
    let document = JsoncDocument::parse(text.trim_start_matches('\u{feff}')).ok()?;
    document
        .value()
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// WorkBuddy 的内置引擎使用同样的 settings.json 模型选择格式。
pub(crate) fn commit_model_selection(
    settings: &Path,
    old_id: &str,
    new_id: &str,
    commit: impl FnOnce() -> Result<(), AppError>,
) -> Result<(), AppError> {
    if old_id == new_id {
        return commit();
    }
    let Some(snapshot) = read_optional_text(settings)? else {
        return commit();
    };
    if snapshot.trim().is_empty() {
        return commit();
    }
    let content = model_selection_content(&snapshot, old_id, new_id)?;
    commit_private_config(settings, Some(&snapshot), &content, commit)
}

pub(crate) fn model_selection_content(
    source: &str,
    old_id: &str,
    new_id: &str,
) -> Result<String, AppError> {
    if old_id == new_id || source.trim().is_empty() {
        return Ok(source.to_owned());
    }
    let mut document = JsoncDocument::parse(source.trim_start_matches('\u{feff}'))?;
    let selected = document.value().get("model").and_then(Value::as_str);
    let uses_prefix = selected.is_some_and(|value| value.starts_with(CUSTOM_MODEL_PREFIX));
    if selected.map(|value| value.strip_prefix(CUSTOM_MODEL_PREFIX).unwrap_or(value))
        != Some(old_id)
    {
        return Ok(source.to_owned());
    }
    let mut desired = document.value().clone();
    desired["model"] = json!(if uses_prefix {
        format!("{CUSTOM_MODEL_PREFIX}{new_id}")
    } else {
        new_id.to_owned()
    });
    document.apply(&desired)?;
    document.validated_source()
}

fn write_entry(
    path: &Path,
    settings: &Path,
    id: &str,
    entry: Option<Value>,
    create_only: bool,
) -> Result<(), AppError> {
    let _guard = MODELS_LOCK.lock()?;
    let mut document = read_document(path)?;
    let models = models_of(document.value())?;
    let position = models
        .iter()
        .position(|model| model.is_object() && entry_id(model) == Some(id));

    if create_only && position.is_some() {
        return Err(AppError::InvalidInput(format!(
            "CodeBuddy model '{id}' already exists"
        )));
    }
    let entry = entry.map(|entry| with_model_id(id, entry));
    if let Some(source) = edit_entry(&mut document, settings, id, models, position, entry)? {
        atomic_write_private(path, source.as_bytes())?;
    }
    Ok(())
}

fn with_model_id(id: &str, mut entry: Value) -> Value {
    entry
        .as_object_mut()
        .expect("validated object")
        .insert("id".into(), json!(id));
    entry
}

fn edit_entry(
    document: &mut JsoncDocument,
    settings: &Path,
    id: &str,
    mut models: Vec<Value>,
    position: Option<usize>,
    entry: Option<Value>,
) -> Result<Option<String>, AppError> {
    let mut desired = document.value().clone();
    let replaced_id = position
        .and_then(|index| entry_id(&models[index]))
        .filter(|old| *old != id)
        .map(str::to_owned);
    match entry {
        Some(entry) => {
            match position {
                Some(index) => models[index] = entry,
                None => models.push(entry),
            }
            // A non-empty availableModels hides every model not listed; keep a newly
            // managed model visible in CodeBuddy's /model picker.
            if position.is_none() || replaced_id.is_some() {
                if let Some(Value::Array(available)) = desired.get_mut("availableModels") {
                    if !available.is_empty() {
                        available.retain(|value| {
                            replaced_id
                                .as_deref()
                                .is_none_or(|old| value.as_str() != Some(old))
                        });
                        if !available.iter().any(|v| v.as_str() == Some(id)) {
                            available.push(json!(id));
                        }
                    }
                }
            }
        }
        None => {
            let Some(index) = position else {
                return Ok(None);
            };
            // CodeBuddy lists custom models as `custom-local:<id>` and accepts either form.
            let selected = selected_model(settings);
            let selected = selected
                .as_deref()
                .map(|model| model.strip_prefix(CUSTOM_MODEL_PREFIX).unwrap_or(model));
            if selected == Some(id) {
                return Err(AppError::InvalidInput(
                    "Select another default model in CodeBuddy before removing this model".into(),
                ));
            }
            models.remove(index);
        }
    }

    desired
        .as_object_mut()
        .expect("JsoncDocument root is an object")
        .insert("models".into(), Value::Array(models));
    if document.apply(&desired)? {
        return Ok(Some(document.validated_source()?));
    }
    Ok(None)
}

fn cloudrelay_entry(provider: &Provider) -> Result<Value, AppError> {
    let id = crate::services::cloudrelay::providers::managed_meta(provider)
        .and_then(|meta| meta.native_model.as_deref())
        .ok_or_else(|| AppError::Config("Missing CloudRelay CodeBuddy model".into()))?;
    validate_provider(id, &provider.settings_config)?;
    Ok(with_model_id(id, provider.settings_config.clone()))
}

fn update_cloudrelay_model(
    path: &Path,
    settings: &Path,
    replacement: Option<&Provider>,
    expected: Option<&Provider>,
    commit: impl FnOnce() -> Result<(), AppError>,
) -> Result<(), AppError> {
    let _guard = MODELS_LOCK.lock()?;
    let snapshot = read_optional_text(path)?;
    let content = cloudrelay_model_content(
        settings,
        snapshot.as_deref().unwrap_or_default(),
        replacement,
        expected,
    )?;
    let native_id = |provider: &Provider| {
        crate::services::cloudrelay::providers::managed_meta(provider)
            .and_then(|meta| meta.native_model.clone())
            .ok_or_else(|| AppError::Config("Missing CloudRelay CodeBuddy model".into()))
    };
    let new_id = native_id(
        replacement
            .or(expected)
            .ok_or_else(|| AppError::Config("Missing CloudRelay CodeBuddy model".into()))?,
    )?;
    let old_id = expected
        .map(native_id)
        .transpose()?
        .unwrap_or_else(|| new_id.clone());
    commit_private_config(path, snapshot.as_deref(), &content, || {
        commit_model_selection(settings, &old_id, &new_id, commit)
    })
}

pub(crate) fn cloudrelay_edit_content(
    source: &str,
    previous: &Provider,
    target: &Provider,
) -> Result<String, AppError> {
    cloudrelay_model_content(&settings_path(), source, Some(target), Some(previous))
}

fn cloudrelay_model_content(
    settings: &Path,
    source: &str,
    replacement: Option<&Provider>,
    expected: Option<&Provider>,
) -> Result<String, AppError> {
    let replacement = replacement.map(cloudrelay_entry).transpose()?;
    let expected = expected.map(cloudrelay_entry).transpose()?;
    let id = replacement
        .as_ref()
        .or(expected.as_ref())
        .and_then(entry_id)
        .ok_or_else(|| AppError::Config("Missing CloudRelay CodeBuddy model".into()))?
        .to_owned();
    let conflict = || {
        AppError::Conflict(
            "This CodeBuddy model is occupied or was edited outside CR-Switch".into(),
        )
    };
    let old_id = expected
        .as_ref()
        .and_then(entry_id)
        .unwrap_or(&id)
        .to_owned();

    let mut document = parse_document(source)?;
    let models = models_of(document.value())?;
    let mut matching = models
        .iter()
        .enumerate()
        .filter(|(_, value)| entry_id(value) == Some(old_id.as_str()));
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
        let mut destinations = models.iter().filter(|value| entry_id(value) == Some(&id));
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
    Ok(
        edit_entry(&mut document, settings, &id, models, position, replacement)?
            .unwrap_or_else(|| source.to_owned()),
    )
}

pub(crate) fn switch_cloudrelay_model(
    provider: &Provider,
    expected: Option<&Provider>,
    commit: impl FnOnce() -> Result<(), AppError>,
) -> Result<(), AppError> {
    update_cloudrelay_model(
        &config_path(),
        &settings_path(),
        Some(provider),
        expected,
        commit,
    )
}

pub(crate) fn remove_cloudrelay_model(
    provider: &Provider,
    commit: impl FnOnce() -> Result<(), AppError>,
) -> Result<(), AppError> {
    update_cloudrelay_model(
        &config_path(),
        &settings_path(),
        None,
        Some(provider),
        commit,
    )
}

pub(crate) fn set_provider(id: &str, config: Value) -> Result<(), AppError> {
    validate_provider(id, &config)?;
    write_entry(&config_path(), &settings_path(), id, Some(config), false)
}

/// Like `set_provider`, but never replaces an existing model entry.
pub(crate) fn add_provider(id: &str, config: Value) -> Result<(), AppError> {
    validate_provider(id, &config)?;
    write_entry(&config_path(), &settings_path(), id, Some(config), true)
}

pub(crate) fn remove_provider(id: &str) -> Result<(), AppError> {
    if !config_path().exists() {
        return Ok(());
    }
    write_entry(&config_path(), &settings_path(), id, None, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn cloudrelay_card(id: &str, key: &str) -> crate::provider::Provider {
        let mut card = crate::provider::Provider::with_id(
            id.into(),
            "CloudRelay".into(),
            json!({
                "vendor": "CloudRelay",
                "url": "https://relay.example/v1/chat/completions",
                "apiKey": key,
                "name": "GPT-5"
            }),
            None,
        );
        card.meta =
            Some(serde_json::from_value(json!({"cloudrelay":{"nativeModel":"gpt-5"}})).unwrap());
        card
    }

    #[test]
    fn cloudrelay_edit_codebuddy_migrates_model_identity_and_selection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let settings = dir.path().join("settings.json");
        let before = cloudrelay_card("stable-card", "synthetic-key");
        let mut after = before.clone();
        after
            .meta
            .as_mut()
            .unwrap()
            .cloudrelay
            .as_mut()
            .unwrap()
            .native_model = Some("custom-model".into());
        fs::write(
            &path,
            r#"{"models":[],"availableModels":["other"],"extra":true}"#,
        )
        .unwrap();
        update_cloudrelay_model(&path, &settings, Some(&before), None, || Ok(())).unwrap();
        fs::write(
            &settings,
            "{\n  // selection\n  \"model\": \"custom-local:gpt-5\",\n  \"other\": true\n}\n",
        )
        .unwrap();
        let old_models = fs::read_to_string(&path).unwrap();
        let old_settings = fs::read_to_string(&settings).unwrap();
        assert!(
            update_cloudrelay_model(&path, &settings, Some(&after), Some(&before), || {
                Err(AppError::Database("synthetic commit failure".into()))
            })
            .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), old_models);
        assert_eq!(fs::read_to_string(&settings).unwrap(), old_settings);

        update_cloudrelay_model(&path, &settings, Some(&after), Some(&before), || Ok(())).unwrap();
        let document = read_document(&path).unwrap();
        assert_eq!(models_of(document.value()).unwrap().len(), 1);
        assert_eq!(document.value()["models"][0]["id"], "custom-model");
        assert_eq!(
            document.value()["availableModels"],
            json!(["other", "custom-model"])
        );
        assert_eq!(
            selected_model(&settings).as_deref(),
            Some("custom-local:custom-model")
        );
        assert!(fs::read_to_string(&settings)
            .unwrap()
            .contains("// selection"));

        update_cloudrelay_model(&path, &settings, Some(&after), Some(&before), || Ok(())).unwrap();
        assert_eq!(
            models_of(read_document(&path).unwrap().value())
                .unwrap()
                .len(),
            1
        );
        let mut occupied = read_document(&path).unwrap().value().clone();
        occupied["models"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"gpt-5"}));
        fs::write(&path, serde_json::to_string(&occupied).unwrap()).unwrap();
        let current = fs::read_to_string(&path).unwrap();
        assert!(matches!(
            update_cloudrelay_model(&path, &settings, Some(&before), Some(&after), || panic!(
                "occupied"
            )),
            Err(AppError::Conflict(_))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), current);
    }

    #[test]
    fn cloudrelay_activation_codebuddy_compares_native_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let settings = dir.path().join("settings.json");
        let first = cloudrelay_card("first-card", "synthetic-a");
        let second = cloudrelay_card("second-card", "synthetic-b");
        let user = r#"{"models":[{"id":"gpt-5"}],"extra":"kept"}"#;
        fs::write(&path, user).unwrap();
        assert!(matches!(
            update_cloudrelay_model(&path, &settings, Some(&first), None, || panic!(
                "slot is occupied"
            )),
            Err(AppError::Conflict(_))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), user);

        let other = r#"{"models":[{"id":"other"}],"availableModels":["other"],"extra":"kept"}"#;
        fs::write(&path, other).unwrap();
        assert!(matches!(
            update_cloudrelay_model(&path, &settings, Some(&first), None, || Err(
                AppError::Database("synthetic commit failure".into())
            )),
            Err(AppError::Database(_))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), other);

        update_cloudrelay_model(&path, &settings, Some(&first), None, || Ok(())).unwrap();
        fs::write(&settings, r#"{"model":"custom-local:gpt-5"}"#).unwrap();
        update_cloudrelay_model(&path, &settings, Some(&second), Some(&first), || Ok(())).unwrap();
        let document = read_document(&path).unwrap();
        let providers = providers_in(document.value()).unwrap();
        assert_eq!(providers.keys().collect::<Vec<_>>(), ["other", "gpt-5"]);
        assert_eq!(providers["gpt-5"]["apiKey"], "synthetic-b");
        assert_eq!(document.value()["extra"], "kept");
        assert!(
            update_cloudrelay_model(&path, &settings, None, Some(&second), || panic!(
                "default model is selected"
            ))
            .is_err()
        );

        fs::write(&settings, "{}").unwrap();
        let changed = fs::read_to_string(&path)
            .unwrap()
            .replace("synthetic-b", "user-edited");
        fs::write(&path, &changed).unwrap();
        assert!(matches!(
            update_cloudrelay_model(&path, &settings, None, Some(&second), || panic!(
                "slot was edited"
            )),
            Err(AppError::Conflict(_))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), changed);
    }

    fn model(url: &str) -> Value {
        json!({
            "name": "DeepSeek V3",
            "vendor": "DeepSeek",
            "url": url,
            "apiKey": "test-key",
            "maxInputTokens": 128000,
            "maxOutputTokens": 8192,
            "supportsToolCall": true
        })
    }

    #[test]
    fn official_cards_resolve_their_bound_account() {
        use crate::provider::Provider;
        let mut card = Provider::with_id("official".into(), "Official".into(), json!({}), None);
        assert!(!is_official_provider(&card));
        card.category = Some("official".into());
        assert!(is_official_provider(&card));
        assert_eq!(official_account_id(&card), None);

        let bind = |provider: &str, account: &str| {
            serde_json::from_value(json!({"authBinding": {
                "source": "managed_account",
                "authProvider": provider,
                "accountId": account
            }}))
            .unwrap()
        };
        card.meta = Some(bind("codebuddy_oauth", " u1@codebuddy.ai "));
        assert_eq!(
            official_account_id(&card).as_deref(),
            Some("u1@codebuddy.ai")
        );
        card.meta = Some(bind("codebuddy_oauth", "  "));
        assert_eq!(official_account_id(&card), None);
        card.meta = Some(bind("codex_oauth", "u1@codebuddy.ai"));
        assert_eq!(official_account_id(&card), None);
    }

    #[test]
    fn config_dir_override_ignores_blank_values() {
        assert_eq!(explicit_data_dir(Some(" /custom ")), Some("/custom".into()));
        assert_eq!(explicit_data_dir(Some("  ")), None);
        assert_eq!(explicit_data_dir(None), None);
    }

    #[test]
    fn validation_requires_an_endpoint_and_typed_fields() {
        validate_provider(
            "deepseek-chat",
            &model("https://api.deepseek.com/v1/chat/completions"),
        )
        .unwrap();
        validate_provider("env-url", &model("${MY_URL}")).unwrap();
        assert!(validate_provider("", &model("https://example.com")).is_err());
        assert!(validate_provider(" padded", &model("https://example.com")).is_err());
        assert!(validate_provider("bad-url", &model("not a url")).is_err());
        let mut bad = model("https://example.com");
        bad["maxOutputTokens"] = json!("lots");
        assert!(validate_provider("bad-tokens", &bad).is_err());
        let mut bad = model("https://example.com");
        bad["supportsImages"] = json!("yes");
        assert!(validate_provider("bad-flag", &bad).is_err());
    }

    #[test]
    fn additive_changes_preserve_other_models_and_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let settings = dir.path().join("settings.json");
        let original = "{\n  \"models\": [\n    {\"id\": \"keep\", \"name\": \"Keep\", \"url\": \"https://keep.example/v1/chat/completions\"}\n  ],\n  \"extra\": [1, 2]\n}\n";
        fs::write(&path, original).unwrap();

        write_entry(
            &path,
            &settings,
            "cc-model",
            Some(model("https://api.example.com/v1/chat/completions")),
            true,
        )
        .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        // Strict JSON in, strict JSON out (CodeBuddy rejects anything else).
        serde_json::from_str::<Value>(&text).unwrap();
        assert!(text.contains("\"extra\": [1, 2]"));
        let value = read_document(&path).unwrap().value().clone();
        let providers = providers_in(&value).unwrap();
        assert_eq!(providers.keys().collect::<Vec<_>>(), ["keep", "cc-model"]);
        assert_eq!(providers["cc-model"]["id"], "cc-model");
        assert_eq!(value["extra"], json!([1, 2]));

        assert!(write_entry(
            &path,
            &settings,
            "cc-model",
            Some(model("https://x.example")),
            true
        )
        .is_err());

        write_entry(&path, &settings, "cc-model", None, false).unwrap();
        let value = read_document(&path).unwrap().value().clone();
        assert_eq!(
            providers_in(&value).unwrap().keys().collect::<Vec<_>>(),
            ["keep"]
        );
        assert_eq!(value["extra"], json!([1, 2]));
    }

    #[test]
    fn empty_file_is_an_empty_document_and_written_privately() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let settings = dir.path().join("settings.json");
        fs::write(&path, "").unwrap();
        write_entry(
            &path,
            &settings,
            "m",
            Some(model("https://api.example.com/v1/chat/completions")),
            false,
        )
        .unwrap();
        let value: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["models"][0]["id"], "m");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn new_models_stay_visible_when_available_models_filters_the_picker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let settings = dir.path().join("settings.json");
        fs::write(&path, r#"{"availableModels":["gpt-5"]}"#).unwrap();
        write_entry(
            &path,
            &settings,
            "m",
            Some(model("https://e.example")),
            false,
        )
        .unwrap();
        let value = read_document(&path).unwrap().value().clone();
        assert_eq!(value["availableModels"], json!(["gpt-5", "m"]));

        fs::write(&path, r#"{"availableModels":[]}"#).unwrap();
        write_entry(
            &path,
            &settings,
            "m",
            Some(model("https://e.example")),
            false,
        )
        .unwrap();
        let value = read_document(&path).unwrap().value().clone();
        assert_eq!(value["availableModels"], json!([]));
    }

    #[test]
    fn refuses_to_remove_the_default_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let settings = dir.path().join("settings.json");
        write_entry(
            &path,
            &settings,
            "chosen",
            Some(model("https://e.example")),
            false,
        )
        .unwrap();
        fs::write(&settings, r#"{"model":"chosen"}"#).unwrap();
        let before = fs::read_to_string(&path).unwrap();
        assert!(write_entry(&path, &settings, "chosen", None, false).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        fs::write(&settings, r#"{"model":"custom-local:chosen"}"#).unwrap();
        assert!(write_entry(&path, &settings, "chosen", None, false).is_err());
        fs::write(&settings, r#"{"model":"other"}"#).unwrap();
        write_entry(&path, &settings, "chosen", None, false).unwrap();
    }

    #[test]
    fn rejects_files_codebuddy_cannot_parse() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let settings = dir.path().join("settings.json");
        let text = "{\n  // comment\n  \"models\": []\n}\n";
        fs::write(&path, text).unwrap();
        assert!(write_entry(
            &path,
            &settings,
            "m",
            Some(model("https://e.example")),
            false
        )
        .is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn rejects_non_array_models() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let settings = dir.path().join("settings.json");
        fs::write(&path, r#"{"models":{"a":1}}"#).unwrap();
        assert!(write_entry(
            &path,
            &settings,
            "m",
            Some(model("https://e.example")),
            false
        )
        .is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"models":{"a":1}}"#);
    }
}
