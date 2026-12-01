use super::*;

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
