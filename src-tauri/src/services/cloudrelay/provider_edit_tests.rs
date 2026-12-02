use super::*;
use crate::provider::{
    CloudRelayEditScope, CloudRelayEditSegment, CloudRelayFieldEdit, CloudRelayLocalEdits,
    CloudRelayProviderMeta,
};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn cloudrelay_edit_null_and_remove_round_trip() {
    let edits = CloudRelayLocalEdits {
        version: 1,
        fields: vec![
            CloudRelayFieldEdit::Set {
                path: vec![CloudRelayEditSegment::Key {
                    key: "nullable".into(),
                }],
                value: Value::Null,
            },
            CloudRelayFieldEdit::Remove {
                path: vec![CloudRelayEditSegment::Key {
                    key: "removed".into(),
                }],
            },
        ],
        model_seeds: vec![],
        scoped_fields: BTreeMap::new(),
    };
    let decoded: CloudRelayLocalEdits =
        serde_json::from_slice(&serde_json::to_vec(&edits).unwrap()).unwrap();
    assert_eq!(decoded, edits);
    let legacy: CloudRelayProviderMeta = serde_json::from_value(json!({})).unwrap();
    assert!(legacy.local_edits.is_none());
}

#[test]
fn cloudrelay_edit_keeps_only_changed_model_fields() {
    let before = json!({"models":[
        {"id":"model.a","contextWindow":65536,"reasoning":false,"input":["text"]},
        {"id":"model-b","contextWindow":32768}
    ]});
    let edited = json!({"models":[
        {"id":"model.a","contextWindow":200000,"reasoning":true,"input":["text","image"]},
        {"id":"model-b","contextWindow":32768}
    ]});
    let source = json!({"models":[
        {"id":"model-b","contextWindow":64000},
        {"id":"model.a","contextWindow":96000,"reasoning":false,"input":["text"]},
        {"id":"model-c","contextWindow":128000}
    ]});
    let edits = diff_config(&AppType::Pi, &before, &edited).unwrap();
    let actual = apply_config(&AppType::Pi, &source, &edits).unwrap();
    assert_eq!(
        actual,
        json!({"models":[
            {"id":"model-b","contextWindow":64000},
            {"id":"model.a","contextWindow":200000,"reasoning":true,"input":["text","image"]},
            {"id":"model-c","contextWindow":128000}
        ]})
    );
}

#[test]
fn cloudrelay_edit_first_object_override_keeps_new_source_siblings() {
    let before = json!({"models":{"model-a":{"name":"A"}}});
    let edited = json!({"models":{"model-a":{"name":"A","limit":{"context":200000}}}});
    let source =
        json!({"models":{"model-a":{"name":"A","limit":{"context":100000,"output":32768}}}});
    let edits = diff_config(&AppType::OpenCode, &before, &edited).unwrap();
    assert_eq!(
        apply_config(&AppType::OpenCode, &source, &edits).unwrap()["models"]["model-a"]["limit"],
        json!({"context":200000,"output":32768})
    );
}

#[test]
fn cloudrelay_edit_removing_model_field_keeps_fallback_model() {
    let provider = |models: Value| {
        Provider::with_id(
            "fixture".into(),
            "Fixture".into(),
            json!({"models":models}),
            None,
        )
    };
    let source = provider(json!([{"id":"model-a","contextWindow":1000,"maxTokens":20}]));
    let edited = provider(json!([{"id":"model-a","maxTokens":20}]));
    let scope = CloudRelayEditScope::Direct;
    let delta = diff_provider(&AppType::Pi, &source, &edited, scope).unwrap();
    let edits =
        merge_edit_delta(&AppType::Pi, &source, &Default::default(), &delta, scope).unwrap();
    let empty = provider(json!([]));
    assert_eq!(
        apply_delta(&AppType::Pi, &empty, &edits, scope)
            .unwrap()
            .settings_config,
        edited.settings_config
    );
}

#[test]
fn cloudrelay_edit_keyed_model_can_be_restored_to_its_catalog_id() {
    let app = AppType::ZCode;
    let scope = CloudRelayEditScope::Direct;
    let provider = |id: &str| {
        Provider::with_id(
            "fixture".into(),
            "Fixture".into(),
            json!({"models":{(id):{"name":"Model"}}}),
            None,
        )
    };
    let source = provider("catalog-id");
    let renamed = provider("local-id");
    let delta = diff_provider(&app, &source, &renamed, scope).unwrap();
    let edits = merge_edit_delta(&app, &source, &Default::default(), &delta, scope).unwrap();
    let reset = diff_provider(&app, &renamed, &source, scope).unwrap();
    let edits = merge_edit_delta(&app, &source, &edits, &reset, scope).unwrap();
    assert_eq!(
        apply_delta(&app, &source, &edits, scope)
            .unwrap()
            .settings_config,
        source.settings_config
    );
    assert!(edits.fields.is_empty());
}

#[test]
fn cloudrelay_edit_preserves_explicit_values_and_deletions() {
    let before = json!({"yes":true,"count":2,"nullable":1,"removed":1,"array":[1]});
    let after = json!({"yes":false,"count":0,"nullable":null,"array":[]});
    let edits = diff_config(&AppType::Pi, &before, &after).unwrap();
    assert_eq!(apply_config(&AppType::Pi, &before, &edits).unwrap(), after);
}

#[test]
fn cloudrelay_edit_models_survive_catalog_removal_and_user_rename() {
    let before = json!({"models":[{"id":"old","contextWindow":100,"maxTokens":20}]});
    let edited = json!({"models":[{"id":"old","contextWindow":200,"maxTokens":20}]});
    let edits = diff_config(&AppType::Pi, &before, &edited).unwrap();
    assert_eq!(
        apply_config(&AppType::Pi, &json!({"models":[]}), &edits).unwrap(),
        edited
    );
    let renamed = json!({"models":[{"id":"custom.new","contextWindow":200,"maxTokens":20}]});
    let edits = diff_config(&AppType::Pi, &before, &renamed).unwrap();
    assert_eq!(
        apply_config(&AppType::Pi, &before, &edits).unwrap(),
        renamed
    );
}

#[test]
fn cloudrelay_edit_model_order_and_duplicates() {
    let before = json!({"models":[{"id":"a"},{"id":"b"}]});
    let edited = json!({"models":[{"id":"b"},{"id":"a"}]});
    let edits = diff_config(&AppType::Pi, &before, &edited).unwrap();
    let source = json!({"models":[{"id":"a"},{"id":"b"},{"id":"new"}]});
    assert_eq!(
        apply_config(&AppType::Pi, &source, &edits).unwrap(),
        json!({"models":[{"id":"b"},{"id":"a"},{"id":"new"}]})
    );
    assert!(diff_config(
        &AppType::Pi,
        &before,
        &json!({"models":[{"id":"a"},{"id":"a"}]})
    )
    .is_err());
}

#[test]
fn cloudrelay_edit_codex_model_identity_and_object_models() {
    let before = json!({"modelCatalog":{"models":[{"model":"a.b","contextWindow":10}]}});
    let edited = json!({"modelCatalog":{"models":[{"model":"a.b","contextWindow":20}]}});
    let edits = diff_config(&AppType::Codex, &before, &edited).unwrap();
    let source = json!({"modelCatalog":{"models":[{"model":"new","contextWindow":30},{"model":"a.b","contextWindow":11}]}});
    assert_eq!(
        apply_config(&AppType::Codex, &source, &edits).unwrap()["modelCatalog"]["models"][1]
            ["contextWindow"],
        20
    );
    let before = json!({"models":{"a.b":{"name":"A","context":10}}});
    let edited = json!({"models":{"a.b":{"name":"Custom","context":10}}});
    let source = json!({"models":{"a.b":{"name":"Server","context":11},"new":{"context":30}}});
    let edits = diff_config(&AppType::OpenCode, &before, &edited).unwrap();
    let actual = apply_config(&AppType::OpenCode, &source, &edits).unwrap();
    assert_eq!(
        actual["models"]["a.b"],
        json!({"name":"Custom","context":11})
    );
    assert_eq!(actual["models"]["new"]["context"], 30);
}

#[test]
fn cloudrelay_edit_never_persists_managed_connection_in_model_seed() {
    let before = json!({"config":"[models]\ndefault = 'a'\n[model.a]\nmodel = 'a'\ncontext_window = 10\napi_key = 'model-secret'\nbase_url = 'https://relay.example/v1'\n"});
    let edited = json!({"config":"[models]\ndefault = 'a'\n[model.a]\nmodel = 'a'\ncontext_window = 20\napi_key = 'model-secret'\nbase_url = 'https://relay.example/v1'\n"});
    let edits = diff_config(&AppType::GrokBuild, &before, &edited).unwrap();
    let encoded = serde_json::to_string(&edits).unwrap();
    assert!(!encoded.contains("secret"));
    assert!(!encoded.contains("https://"));
    let actual = apply_config(&AppType::GrokBuild, &before, &edits).unwrap();
    let doc: toml::Value = actual["config"].as_str().unwrap().parse().unwrap();
    assert_eq!(doc["model"]["a"]["api_key"].as_str(), Some("model-secret"));
    assert_eq!(doc["model"]["a"]["context_window"].as_integer(), Some(20));
}

#[test]
fn cloudrelay_edit_keeps_advanced_tool_addresses_editable() {
    let before = json!({"baseUrl":"https://managed.example/v1","mcpServers":{"tool":{"url":"https://old.example/mcp"}}});
    let edited = json!({"baseUrl":"https://managed.example/v1","mcpServers":{"tool":{"url":"https://new.example/mcp"}}});
    let edits = diff_config(&AppType::Pi, &before, &edited).unwrap();
    assert_eq!(apply_config(&AppType::Pi, &before, &edits).unwrap(), edited);
}

#[test]
fn cloudrelay_edit_toml_keeps_unedited_source_fields() {
    let before = json!({"config":"model = 'old'\nmodel_reasoning_effort = 'high'\n"});
    let edited = json!({"config":"# local comment\nmodel = 'custom-model'\nmodel_reasoning_effort = 'high'\n"});
    let source = json!({"config":"# preserved\nmodel = 'server-model'\nmodel_reasoning_effort = 'medium'\n"});
    let edits = diff_config(&AppType::Codex, &before, &edited).unwrap();
    let merged = apply_config(&AppType::Codex, &source, &edits).unwrap();
    let text = merged["config"].as_str().unwrap();
    let doc: toml::Value = text.parse().unwrap();
    assert_eq!(doc["model"].as_str(), Some("custom-model"));
    assert_eq!(doc["model_reasoning_effort"].as_str(), Some("medium"));
    assert!(text.contains("# preserved"));
}

#[test]
fn cloudrelay_edit_toml_inline_tables_dotted_ids_and_deletion() {
    let before = json!({"config":"model = { 'a.b' = { context = 10, unused = true } }\n"});
    let edited = json!({"config":"[model.'a.b']\ncontext = 20\n"});
    let source =
        json!({"config":"model = { 'a.b' = { context = 11, unused = true, extra = 30 } }\n"});
    let edits = diff_config(&AppType::GrokBuild, &before, &edited).unwrap();
    let merged = apply_config(&AppType::GrokBuild, &source, &edits).unwrap();
    let doc: toml::Value = merged["config"].as_str().unwrap().parse().unwrap();
    assert_eq!(doc["model"]["a.b"]["context"].as_integer(), Some(20));
    assert_eq!(doc["model"]["a.b"]["extra"].as_integer(), Some(30));
    assert!(doc["model"]["a.b"].get("unused").is_none());
    assert!(diff_config(&AppType::Codex, &before, &json!({"config":"bad = ["})).is_err());
}

fn managed_provider(settings: Value) -> Provider {
    let mut provider = Provider::with_id("managed".into(), "CloudRelay".into(), settings, None);
    provider.meta = Some(crate::provider::ProviderMeta {
        cloudrelay: Some(CloudRelayProviderMeta {
            key_id: Some("secret-identity".into()),
            native_model: Some("old".into()),
            ..Default::default()
        }),
        ..Default::default()
    });
    provider
}

#[test]
fn cloudrelay_edit_cumulative_reset_and_parent_removal() {
    let source =
        managed_provider(json!({"models":[{"id":"a","context":10}],"extra":{"a":1,"b":2}}));
    let mut first = source.clone();
    first.settings_config["models"][0]["context"] = json!(20);
    first.settings_config["extra"]["a"] = json!(3);
    let initial =
        diff_provider(&AppType::Pi, &source, &first, CloudRelayEditScope::Direct).unwrap();
    let mut second = first.clone();
    second.settings_config["models"][0]["context"] = json!(10);
    second
        .settings_config
        .as_object_mut()
        .unwrap()
        .remove("extra");
    let delta = diff_provider(&AppType::Pi, &first, &second, CloudRelayEditScope::Direct).unwrap();
    let merged = merge_edit_delta(
        &AppType::Pi,
        &source,
        &initial,
        &delta,
        CloudRelayEditScope::Direct,
    )
    .unwrap();
    let result = apply_delta(&AppType::Pi, &source, &merged, CloudRelayEditScope::Direct).unwrap();
    assert_eq!(result.settings_config, second.settings_config);
    assert!(!serde_json::to_string(&merged)
        .unwrap()
        .contains("secret-identity"));
    assert!(!merged.fields.iter().any(|edit| field_path(edit)
        .iter()
        .any(|segment| matches!(segment,CloudRelayEditSegment::Key {key} if key == "context"))));
}

#[test]
fn cloudrelay_edit_direct_route_protocol_scopes_share_model_fields() {
    let source = managed_provider(json!({"npm":"responses","models":{"a":{"context":10}}}));
    let mut route = source.clone();
    route.settings_config["npm"] = json!("chat");
    route.settings_config["models"]["a"]["context"] = json!(20);
    let edits = diff_provider(
        &AppType::OpenCode,
        &source,
        &route,
        CloudRelayEditScope::Route,
    )
    .unwrap();
    let direct = apply_delta(
        &AppType::OpenCode,
        &source,
        &edits,
        CloudRelayEditScope::Direct,
    )
    .unwrap();
    let route = apply_delta(
        &AppType::OpenCode,
        &source,
        &edits,
        CloudRelayEditScope::Route,
    )
    .unwrap();
    assert_eq!(direct.settings_config["npm"], "responses");
    assert_eq!(route.settings_config["npm"], "chat");
    assert_eq!(direct.settings_config["models"]["a"]["context"], 20);
}

#[test]
fn cloudrelay_edit_keyed_model_seed_and_legacy_hermes_models() {
    let before = json!({"models":{"a.b":{"name":"A","limit":{"context":10,"output":3}}}});
    let edited = json!({"models":{"a.b":{"name":"A","limit":{"context":20,"output":3}}}});
    let edits = diff_config(&AppType::OpenCode, &before, &edited).unwrap();
    assert_eq!(
        apply_config(&AppType::OpenCode, &json!({"models":{}}), &edits).unwrap(),
        edited
    );
    let before = json!({"models":{"a.b":{"name":"A","context_length":10}}});
    let edited = json!({"models":[{"id":"a.b","name":"A","context_length":20}]});
    let edits = diff_config(&AppType::Hermes, &before, &edited).unwrap();
    let source = json!({"models":{"a.b":{"name":"A updated","context_length":11}}});
    let actual = apply_config(&AppType::Hermes, &source, &edits).unwrap();
    assert_eq!(
        actual["models"][0],
        json!({"id":"a.b","name":"A updated","context_length":20})
    );
}

#[test]
fn cloudrelay_edit_repeated_new_model_edit_and_reset_source() {
    let mut source = managed_provider(json!({"models":[],"nested":{"site":1}}));
    let mut first = source.clone();
    first.settings_config["models"] = json!([{"id":"custom","context":10,"reasoning":true}]);
    let initial =
        diff_provider(&AppType::Pi, &source, &first, CloudRelayEditScope::Direct).unwrap();
    let mut second = first.clone();
    second.settings_config["models"][0]["context"] = json!(20);
    let delta = diff_provider(&AppType::Pi, &first, &second, CloudRelayEditScope::Direct).unwrap();
    let merged = merge_edit_delta(
        &AppType::Pi,
        &source,
        &initial,
        &delta,
        CloudRelayEditScope::Direct,
    )
    .unwrap();
    assert_eq!(
        apply_delta(&AppType::Pi, &source, &merged, CloudRelayEditScope::Direct)
            .unwrap()
            .settings_config,
        second.settings_config
    );
    source.settings_config["nested"]["site"] = json!(3);
    let mut third = second.clone();
    third.settings_config["nested"]["site"] = json!(3);
    let delta = diff_provider(&AppType::Pi, &second, &third, CloudRelayEditScope::Direct).unwrap();
    let merged = merge_edit_delta(
        &AppType::Pi,
        &source,
        &merged,
        &delta,
        CloudRelayEditScope::Direct,
    )
    .unwrap();
    assert_eq!(
        apply_delta(&AppType::Pi, &source, &merged, CloudRelayEditScope::Direct)
            .unwrap()
            .settings_config["nested"]["site"],
        3
    );
}

#[test]
fn cloudrelay_edit_codebuddy_virtual_model_id_and_identity() {
    let source = managed_provider(
        json!({"name":"Model A","url":"https://relay.example/v1/chat/completions"}),
    );
    let mut edited = source.clone();
    edited
        .meta
        .as_mut()
        .unwrap()
        .cloudrelay
        .as_mut()
        .unwrap()
        .native_model = Some("custom.model".into());
    edited
        .meta
        .as_mut()
        .unwrap()
        .cloudrelay
        .as_mut()
        .unwrap()
        .key_id = Some("forged-identity".into());
    let edits = diff_provider(
        &AppType::Codebuddy,
        &source,
        &edited,
        CloudRelayEditScope::Direct,
    )
    .unwrap();
    let result = apply_delta(
        &AppType::Codebuddy,
        &source,
        &edits,
        CloudRelayEditScope::Direct,
    )
    .unwrap();
    let meta = result.meta.unwrap().cloudrelay.unwrap();
    assert_eq!(meta.native_model.as_deref(), Some("custom.model"));
    assert_eq!(meta.key_id.as_deref(), Some("secret-identity"));
    assert_eq!(result.id, source.id);
}
