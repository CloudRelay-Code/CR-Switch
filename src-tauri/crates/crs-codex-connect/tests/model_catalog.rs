use crs_codex_connect::{HostPaths, configure_host, request};
use serde_json::json;
mod common;

#[tokio::test]
async fn weixin_uses_crs_effective_profile_catalog_and_official_effort_shape() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("custom-codex-home");
    std::fs::create_dir_all(&home).unwrap();
    configure_host(HostPaths {
        state_dir: dir.path().join("state"),
        codex_home: home.clone(),
        desktop_dir: None,
        codex_cli: None,
    });
    std::fs::write(
        home.join("config.toml"),
        r#"
model = "root-model"
profile = "work"
[profiles.work]
model = "work-model"
model_catalog_json = "cc-switch-model-catalog.json"
model_reasoning_effort = "high"
"#,
    )
    .unwrap();
    std::fs::write(
        home.join("cc-switch-model-catalog.json"),
        json!({
            "models":[{"slug":"work-model","display_name":"Work","default_reasoning_level":"medium",
                "supported_reasoning_levels":[{"effort":"medium","description":"Default"},"high"]},
                {"slug":"hidden","visibility":"hide"}]
        })
        .to_string(),
    )
    .unwrap();
    let result = request("/weixin-connect", json!({"action":"catalog"}), false)
        .await
        .unwrap();
    assert_eq!(result["catalog"]["model"], "work-model");
    assert_eq!(result["catalog"]["models"], json!(["work-model"]));
    assert_eq!(
        result["catalog"]["modelMetadata"]["work-model"]["supportedReasoningEfforts"],
        json!([
            {"reasoningEffort":"medium","description":"Default"},{"reasoningEffort":"high","description":""}
        ])
    );
}
