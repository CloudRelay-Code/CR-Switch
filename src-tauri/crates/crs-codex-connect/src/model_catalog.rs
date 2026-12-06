//! Read the effective CRS Codex profile and its native model catalog.
use crate::connect::app_server::{AppServerConfig, CodexAppServer};
use serde_json::{Map, Value, json};
use std::path::Path;

const MAX_CATALOG_BYTES: u64 = 16 * 1024 * 1024;

fn read_catalog(path: &Path) -> Option<Value> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_CATALOG_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_CATALOG_BYTES as usize {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn collect_models(entries: &[Value], fallback: &str) -> (Vec<String>, Map<String, Value>, String) {
    let mut names = Vec::new();
    let mut metadata = Map::new();
    let mut default_model = fallback.to_string();
    for entry in entries {
        let name = entry["slug"]
            .as_str()
            .or_else(|| entry["model"].as_str())
            .or_else(|| entry["id"].as_str());
        let Some(name) = name else { continue };
        if entry["visibility"] == "hide" || entry["hidden"] == true {
            continue;
        }
        if !metadata.contains_key(name) {
            names.push(name.to_owned());
        }
        if default_model.is_empty() && entry["isDefault"] == true {
            default_model = name.to_owned();
        }
        let levels = entry
            .get("supported_reasoning_levels")
            .or_else(|| entry.get("supportedReasoningEfforts"))
            .and_then(Value::as_array);
        let efforts: Vec<_> = levels.into_iter().flatten().filter_map(|level| {
            let name = level.as_str().or_else(||level["effort"].as_str()).or_else(||level["reasoningEffort"].as_str())?;
            Some(json!({"reasoningEffort":name,"description":level["description"].as_str().unwrap_or_default()}))
        }).collect();
        metadata.insert(name.to_owned(),json!({
            "defaultReasoningEffort":entry.get("default_reasoning_level").or_else(||entry.get("defaultReasoningEffort")),
            "supportedReasoningEfforts":efforts,
            "displayName":entry.get("display_name").or_else(||entry.get("displayName")),
        }));
    }
    if !default_model.is_empty() && !names.contains(&default_model) {
        names.push(default_model.clone());
    }
    (names, metadata, default_model)
}

pub async fn read_codex_model_catalog() -> Value {
    tokio::task::spawn_blocking(|| {
        let home = crate::host::codex_home();
        let config = std::fs::read_to_string(home.join("config.toml"))
            .ok()
            .and_then(|text| text.parse::<toml::Table>().ok())
            .unwrap_or_default();
        let profile = config
            .get("profile")
            .and_then(toml::Value::as_str)
            .and_then(|name| config.get("profiles")?.get(name));
        let option = |key: &str| {
            profile
                .and_then(|profile| profile.get(key))
                .or_else(|| config.get(key))
                .and_then(toml::Value::as_str)
        };
        let catalog = option("model_catalog_json")
            .and_then(|p| read_catalog(&home.join(p)))
            .or_else(|| read_catalog(&home.join("models_cache.json")))
            .unwrap_or(Value::Null);
        let entries = catalog["models"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let (models, metadata, model) =
            collect_models(entries, option("model").unwrap_or_default());
        json!({"models":models,"model":model,"default_model":model,"modelMetadata":metadata,
            "model_reasoning_effort":option("model_reasoning_effort")})
    })
    .await
    .unwrap_or_else(|_| json!({"models":[],"modelMetadata":{}}))
}

pub async fn page_catalog() -> Value {
    let mut catalog = read_codex_model_catalog().await;
    if catalog["modelMetadata"]
        .as_object()
        .is_some_and(|models| !models.is_empty())
    {
        return catalog;
    }
    let read = async {
        let settings = crate::settings::SettingsStore::default().load()?;
        let mut server = CodexAppServer::start(AppServerConfig {
            executable: settings.weixin_connect_codex_path,
            work_dir: std::env::current_dir()?,
            model: String::new(),
            reasoning_effort: String::new(),
            sandbox: "read-only".into(),
        })
        .await?;
        let result = server
            .api_request("model/list", json!({"includeHidden":false,"limit":100}))
            .await;
        server.close().await;
        result
    }
    .await;
    match read {
        Ok(response) => {
            let entries = response["data"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let (models, metadata, model) =
                collect_models(entries, catalog["model"].as_str().unwrap_or_default());
            catalog["models"] = json!(models);
            catalog["modelMetadata"] = Value::Object(metadata);
            catalog["model"] = json!(model);
            catalog["default_model"] = json!(model);
        }
        Err(error) if catalog["models"].as_array().is_none_or(Vec::is_empty) => {
            catalog["status"] = json!("failed");
            catalog["message"] = json!(format!("无法读取本机 Codex 模型列表：{error}"));
        }
        Err(_) => {}
    }
    catalog
}
