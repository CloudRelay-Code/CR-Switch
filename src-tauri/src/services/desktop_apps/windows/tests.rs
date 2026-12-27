use super::*;

#[test]
fn msix_versions_are_four_unsigned_16_bit_components() {
    assert_eq!(
        msix_version("6.28899.6").unwrap(),
        msix_version("6.28899.6.0").unwrap()
    );
    assert!(msix_version("26.10.2.0").unwrap() > msix_version("26.9.31029.0").unwrap());
    for bad in ["", "1..2", "26.10.70000", "1.2.3.4.5", "-1.2.3", "1.2-beta"] {
        assert!(msix_version(bad).is_err(), "{bad}");
    }
}

#[test]
fn detects_the_two_claude_registrations_and_ignores_other_products() {
    let all = r#"[{"family":"Claude_pzs8sxrjxfjjc","version":"6.2.1.0","location":"C:\\Direct"},{"family":"AnthropicPBC.Claude_fnn82j28hfe8t","version":"6.2.1.0","location":"C:\\Store"},{"family":"OpenAI.Codex_2p2nqsd0c76g0","version":"26.2.1.0","location":"C:\\Codex"},{"family":"Claude_anotherpublisher","version":"6.2.1.0","location":"C:\\Unknown"}]"#;
    let found = parse_registrations(DesktopAppId::ClaudeDesktop, all).unwrap();
    assert_eq!(
        found.iter().map(|i| i.channel.as_str()).collect::<Vec<_>>(),
        ["claude-direct", "claude-store"]
    );
    let codex = parse_registrations(DesktopAppId::ChatgptDesktop, all).unwrap();
    assert_eq!(codex[0].id, "OpenAI.Codex_2p2nqsd0c76g0");
    assert_eq!(codex.len(), 1);
    assert!(parse_registrations(DesktopAppId::ChatgptDesktop, "{}").is_err());
}

#[test]
fn selected_store_and_legacy_never_accept_a_direct_package() {
    let id = DesktopAppId::ClaudeDesktop;
    assert_eq!(target_family(id, None).unwrap(), "Claude_pzs8sxrjxfjjc");
    for (family, channel) in [
        ("AnthropicPBC.Claude_fnn82j28hfe8t", "claude-store"),
        ("AnthropicClaude", "legacy"),
        ("OpenAI.Codex_2p2nqsd0c76g0", "codex-stable"),
    ] {
        let selected = Installation {
            id: family.to_owned(),
            channel: channel.to_owned(),
            location: String::new(),
            version: None,
            build: None,
        };
        assert!(target_family(id, Some(&selected)).is_err());
    }
}

#[test]
fn publisher_family_uses_the_windows_encoding() {
    assert_eq!(
        publisher_id(
            "CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US"
        ),
        "8wekyb3d8bbwe"
    );
}

#[test]
fn provisioned_package_is_diagnosed_before_a_current_user_registration_exists() {
    let rows = r#"[{"family":"OpenAI.Codex_2p2nqsd0c76g0","version":"26.1120.6357.0","location":"","provisioned":true}]"#;
    let error = parse_registrations(DesktopAppId::ChatgptDesktop, rows).unwrap_err();
    assert!(error.contains("provisioned") && error.contains("26.1120.6357.0"));
}

#[test]
fn verifies_signed_manifest_against_version_arch_and_publisher_family() {
    let package = PackageManifest {
        name: "OpenAI.Codex".into(),
        publisher: "CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B".into(),
        arch: "x64".into(),
        version: "26.1120.6357.0".into(),
        services: true,
        sid: String::new(),
    };
    verify_identity(&package, CODEX, "x64", "26.1120.6357.0").unwrap();
    assert!(verify_identity(&package, CLAUDE_DIRECT, "x64", "26.1120.6357.0").is_err());
    assert!(verify_identity(&package, CODEX, "arm64", "26.1120.6357.0").is_err());
    assert!(verify_identity(&package, CODEX, "x64", "26.1120.6356.0").is_err());
    assert_eq!(
        deployment_error(b"MSIX deployment failed (0x80073D02)"),
        "app_running"
    );
    assert!(deployment_error(b"0x800704C7").starts_with("cancelled:"));
}

#[cfg(windows)]
#[test]
fn a_short_probe_deadline_limits_the_powershell_query() {
    use std::time::{Duration, Instant};

    let start = Instant::now();
    let error = invoke_query_until(
        "Start-Sleep -Seconds 15",
        &serde_json::Value::Null,
        start + Duration::from_millis(100),
    )
    .unwrap_err();
    assert!(error.contains("timed out"), "{error}");
    assert!(start.elapsed() < Duration::from_secs(5));
}
