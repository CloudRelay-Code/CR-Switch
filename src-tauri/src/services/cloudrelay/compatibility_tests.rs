use super::*;

#[test]
fn cloudrelay_cursor_prefers_direct_chat_and_supports_responses_through_the_personal_gateway() {
    let app: AppType = "cursor".parse().expect("Cursor client");
    assert_eq!(native_protocols(&app), &[Protocol::Chat]);
    for routing in [false, true] {
        assert_eq!(
            candidates(&app, true, Some("openai"), false, false, true, routing),
            Ok(vec![Protocol::Chat, Protocol::Responses])
        );
        assert_eq!(
            candidates(&app, true, Some("typesafe"), false, false, true, routing),
            Err(Reason::UnsupportedProtocol)
        );
        assert_eq!(
            candidates(&app, true, Some("anthropic"), true, false, true, routing),
            Err(Reason::ClaudeCodeOnly)
        );
    }
}

#[test]
fn cloudrelay_compat_default_uses_platform_order() {
    use Protocol::*;

    let table: &[(&str, &[Protocol])] = &[
        ("openai", &[Responses, Chat, Messages]),
        ("anthropic", &[Messages, Responses, Chat]),
        ("gemini", &[Gemini, Chat]),
        ("antigravity", &[Gemini, Messages, Responses, Chat]),
        ("grok", &[Responses, Chat, Messages]),
        ("kimi", &[Chat, Responses, Messages]),
        ("zhipu", &[Chat, Messages, Responses]),
        ("deepseek", &[Chat, Responses, Messages]),
        ("minimax", &[Messages, Chat, Responses]),
        ("opencode_go", &[Chat, Responses, Messages]),
        ("command_code", &[Chat, Messages, Responses]),
        ("cline", &[Chat, Responses, Messages]),
        ("composite", &[Chat, Responses, Messages, Gemini]),
    ];
    for &(platform, expected) in table {
        assert_eq!(
            candidates(
                &AppType::OpenCode,
                true,
                Some(platform),
                false,
                false,
                true,
                false
            )
            .unwrap(),
            expected,
            "{platform}"
        );
    }
    assert_eq!(
        candidates(
            &AppType::OpenCode,
            true,
            Some("typesafe"),
            false,
            false,
            false,
            true
        ),
        Err(Reason::UnsupportedProtocol)
    );
    assert_eq!(
        candidates(
            &AppType::OpenCode,
            true,
            Some("openai"),
            false,
            false,
            false,
            false
        )
        .unwrap(),
        [Responses, Chat]
    );
}

#[test]
fn cloudrelay_compat_default_keeps_native_before_conversion() {
    use Protocol::*;

    assert_eq!(
        candidates(
            &AppType::Codex,
            true,
            Some("anthropic"),
            false,
            false,
            false,
            true
        )
        .unwrap(),
        [Responses, Messages, Chat]
    );
    assert_eq!(
        candidates(
            &AppType::Claude,
            true,
            Some("antigravity"),
            false,
            false,
            false,
            true
        )
        .unwrap(),
        [Messages, Gemini, Responses, Chat]
    );
    assert_eq!(
        candidates(
            &AppType::WorkBuddy,
            true,
            Some("openai"),
            false,
            false,
            false,
            false
        )
        .unwrap(),
        [Chat]
    );
    assert_eq!(
        candidates(
            &AppType::Codex,
            true,
            Some("gemini"),
            false,
            false,
            false,
            false
        ),
        Err(Reason::RequiresRouting)
    );
    assert_eq!(
        candidates(
            &AppType::Codex,
            true,
            Some("gemini"),
            false,
            false,
            false,
            true
        )
        .unwrap(),
        [Chat]
    );
}

#[test]
fn cloudrelay_compat_matrix_covers_all_apps() {
    for app in AppType::ALL {
        assert!(!native_protocols(&app).is_empty(), "{app}");
        assert_eq!(
            candidates(&app, true, Some("anthropic"), true, false, false, false).is_ok(),
            app == AppType::Claude,
        );
        let usable = ["anthropic", "openai", "gemini", "grok"]
            .iter()
            .any(|platform| {
                candidates(&app, true, Some(platform), false, false, true, false).is_ok()
            });
        assert!(usable, "{app}");
    }
    assert_eq!(
        candidates(
            &AppType::Claude,
            true,
            Some("openai"),
            false,
            false,
            false,
            false
        ),
        Err(Reason::RequiresRouting),
    );
    assert_eq!(
        candidates(
            &AppType::Claude,
            true,
            Some("openai"),
            false,
            false,
            true,
            false
        )
        .unwrap(),
        vec![Protocol::Messages],
    );
}

#[test]
fn cloudrelay_compat_requires_visible_text_model() {
    let body = serde_json::json!({ "data": [
        {"id":"gpt-relay"}, {"id":"text-embedding-3-large"},
        {"id":"gpt-image-1"}, {"id":"private", "visibility":"hide"},
        {"id":"media-alias", "supported_endpoint_types":["image-generation", "openai-chat"]},
        {"id":"text-alias", "supported_endpoint_types":["openai"]},
        {"id":"invalid\nmulti"}, {"id":"gpt-relay"},
    ] });
    let models = parse_models(&body);
    assert_eq!(
        models.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["gpt-relay", "text-alias"]
    );
    assert!(match_model(
        &AppType::Codex,
        "openai",
        Protocol::Responses,
        &models[0]
    ));
    assert!(!match_model(
        &AppType::ClaudeDesktop,
        "openai",
        Protocol::Messages,
        &models[0]
    ));
    assert!(!match_model(
        &AppType::Codex,
        "composite",
        Protocol::Responses,
        &models[1]
    ));
    let gemini = parse_models(&serde_json::json!({"models":[
        {"name":"models/gemini-pro", "supportedGenerationMethods":["generateContent"]},
        {"name":"models/gemini-embed", "supportedGenerationMethods":["embedContent"]},
    ]}));
    assert_eq!(gemini[0].id, "gemini-pro");
    assert_eq!(gemini.len(), 1);
}

#[test]
fn cloudrelay_compat_endpoint_metadata_constrains_models() {
    let models = parse_models(&serde_json::json!({"data": [
        {"id": "gpt-unlisted"},
        {"id": "gpt-null", "supported_endpoint_types": null},
        {"id": "gpt-empty", "supported_endpoint_types": []},
        {"id": "gpt-unknown", "supported_endpoint_types": ["interactions"]},
        {"id": "gpt-malformed", "supported_endpoint_types": "openai-responses"},
        {"id": "gpt-chat", "supported_endpoint_types": ["openai-chat", "future-api"]},
        {"id": "public-alias"},
        {"id": "public-responses", "supported_endpoint_types": ["openai-responses"]},
        {"id": "messages-alias", "supported_endpoint_types": ["anthropic-messages"]}
    ]}));
    let supports = |app: &AppType, platform: &str, protocol, id: &str| {
        let model = models.iter().find(|model| model.id == id).unwrap();
        match_model(app, platform, protocol, model)
    };
    let opencode = |platform, protocol, id| supports(&AppType::OpenCode, platform, protocol, id);
    for id in ["gpt-unlisted", "gpt-null"] {
        assert!(opencode("openai", Protocol::Responses, id));
        assert!(opencode("composite", Protocol::Chat, id));
    }
    for id in ["gpt-empty", "gpt-unknown", "gpt-malformed"] {
        assert!(!opencode("openai", Protocol::Responses, id), "{id}");
        assert!(!opencode("openai", Protocol::Chat, id), "{id}");
        assert!(!opencode("composite", Protocol::Chat, id), "{id}");
    }
    assert!(opencode("openai", Protocol::Chat, "gpt-chat"));
    assert!(!opencode("openai", Protocol::Responses, "gpt-chat"));
    assert!(!opencode("composite", Protocol::Chat, "public-alias"));
    assert!(opencode(
        "composite",
        Protocol::Responses,
        "public-responses"
    ));
    assert!(supports(
        &AppType::Claude,
        "anthropic",
        Protocol::Messages,
        "messages-alias"
    ));
    assert!(!supports(
        &AppType::ClaudeDesktop,
        "anthropic",
        Protocol::Messages,
        "messages-alias"
    ));
}

#[test]
fn cloudrelay_compat_rejects_ineligible_keys_before_discovery() {
    assert_eq!(
        candidates(
            &AppType::Codex,
            false,
            Some("openai"),
            false,
            false,
            false,
            false
        ),
        Err(Reason::Inactive),
    );
    assert_eq!(
        candidates(&AppType::Codex, true, None, false, false, false, false),
        Err(Reason::Ungrouped),
    );
    assert_eq!(
        candidates(
            &AppType::Codex,
            true,
            Some("brand-new"),
            false,
            false,
            false,
            false
        ),
        Err(Reason::UnknownPlatform),
    );
}

#[test]
fn cloudrelay_compat_antigravity_only_prefixes_native_endpoints() {
    let root = "https://example.test/api";
    assert_eq!(
        endpoint_base(root, "antigravity", Protocol::Gemini),
        "https://example.test/api/antigravity"
    );
    assert_eq!(
        endpoint_base(root, "antigravity", Protocol::Messages),
        "https://example.test/api/antigravity"
    );
    assert_eq!(endpoint_base(root, "antigravity", Protocol::Chat), root);
    assert_eq!(
        endpoint_base(root, "antigravity", Protocol::Responses),
        root
    );
}

#[test]
fn cloudrelay_site_catalog_filters_media_families_only() {
    use serde_json::json;

    for id in [
        "openai/GPT-IMAGE-2.5-flare",
        "dall-e-3",
        "imagen-4.0-generate-001",
        "google/models/gemini-3.1-flash-image-4k",
        "gemini-3-pro-image",
        "NanoBanana3",
        "nano-banana-pro",
        "Nano Banana Pro",
        "gemini-nano-banana-2.1",
        "GEMINI_nano_banana_3_8K",
        "x-ai/grok-imagine-video-1.5",
        "grok-imagine-image-2.0",
        "grok-video-1.5",
        "xai/imagine",
        "imagine-edit",
        "grok-2-image-1212",
        "grok-5-video",
        "veo-3",
        "sora-2",
        "seedance-2.5",
        "dreamina-seedance-2-5-260628",
        "gpt-*",
        "vendor/*/chat",
        "text-embedding-3-small",
        "rerank-v3",
        "whisper-1",
        "gpt-tts",
        "gpt-transcribe",
    ] {
        let body = json!({"data": [{
            "id": id, "supported_endpoint_types": ["openai-chat"],
            "output_modalities": ["text"]
        }]});
        assert!(parse_models(&body).is_empty(), "{id}");
    }

    let rows = parse_models(&json!({"models": [
        {"name": "models/gemini-3-pro-image-preview",
         "supportedGenerationMethods": ["generateContent"]},
        {"slug": "MyTeam/Chat-V2", "display_name": "Nano Banana Pro"},
        {"id": "image-team-code"}, {"id": "grok-2-vision-1212"},
        {"id": "gemini-nano-banana-3-chat"}, {"id": "chat-nano-banana-3"},
        {"id": "my-chat"}, {"name": "models/gemini-3.5-flash"},
        {"id": "MyTeam/Chat-V2", "displayName": "Later"}
    ]}));
    assert_eq!(
        rows.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        [
            "MyTeam/Chat-V2",
            "image-team-code",
            "grok-2-vision-1212",
            "gemini-nano-banana-3-chat",
            "chat-nano-banana-3",
            "my-chat",
            "gemini-3.5-flash"
        ]
    );
    assert_eq!(rows[0].label, "Nano Banana Pro");
}

#[test]
fn cloudrelay_site_catalog_checks_outputs_and_all_media_endpoints() {
    use serde_json::json;

    for media in ["image-generation", "openai-video"] {
        for endpoints in [
            json!([media, "openai-chat"]),
            json!(["openai-responses", "openai-chat", media]),
        ] {
            let rows = parse_models(&json!({"data": [{
                "id": "alias", "supported_endpoint_types": endpoints,
                "output_modalities": ["text"]
            }]}));
            assert!(rows.is_empty(), "{endpoints}");
        }
    }
    let rows = parse_models(&json!({"data": [
        {"id":"mixed", "output_modalities":["text","image"]},
        {"id":"film", "output_modalities":["video","text"]},
        {"id":"still", "output_modalities":["image"]},
        {"id":"audio", "output_modalities":["audio"]},
        {"id":"empty", "output_modalities":[]},
        {"id":"read", "input_modalities":["image","video","audio"],
         "tools":[{"type":"image_generation"}], "output_modalities":["text"]},
        {"id":"mixed", "displayName":"Text entry", "output_modalities":["text"]},
        {"id":"unknown", "output_modalities":null},
        {"id":"bad-shape", "output_modalities":"image"},
        {"id":"no-api", "supported_in_api":false},
        {"id":"rerank-alias", "supported_endpoint_types":["jina-rerank","openai"]},
        {"id":"vector-alias", "supported_endpoint_types":["embeddings","openai"]},
        {"id":"chat", "supported_endpoint_types":["openai-chat","embeddings"]}
    ]}));
    assert_eq!(
        rows.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["read", "mixed", "unknown", "bad-shape", "chat"]
    );
    assert_eq!(rows[1].label, "Text entry");
    assert!(match_model(
        &AppType::OpenCode,
        "openai",
        Protocol::Chat,
        &rows[4]
    ));
    assert!(!match_model(
        &AppType::Codex,
        "openai",
        Protocol::Responses,
        &rows[4]
    ));
}
