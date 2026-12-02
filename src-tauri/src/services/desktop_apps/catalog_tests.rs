use super::*;
use serde_json::json;

const DIGEST: &str = "28d8978b67dbe3aa822011d7aa25304a2d07f4a934b2649a71eb1793101eb3de";

#[test]
fn claude_uses_per_arch_version_and_worker_alias() {
    let manifest = json!({"schemaVersion": 2, "version":"6.25.0", "sources":{"windows":{
        "arm64":{"version":"6.26.0","contentLength":123,"sha256":DIGEST,"assetName":"Claude-win-arm64.msix",
                 "url":"https://downloads.claude.ai/example"}
    }}});
    let host = Host {
        platform: "windows",
        arch: "arm64",
    };
    let release = claude_release(&manifest, host).unwrap();
    assert_eq!(release.version, "6.26.0");
    assert_eq!(
        release.artifact.url,
        "https://claudeapp.agentsmirror.com/latest/win-arm64"
    );
    assert_eq!(release.artifact.sha256.as_deref(), Some(DIGEST));
    assert!(claude_release(
        &manifest,
        Host {
            platform: "windows",
            arch: "x64"
        }
    )
    .is_err());
}

#[test]
fn claude_dmg_advertises_the_vendor_minimum_before_downloading() {
    let manifest = json!({"schemaVersion": 2, "sources": {"macos": {"universal": {
        "version": "6.1", "assetName": "Claude-mac-universal.dmg", "contentLength": 123, "sha256": DIGEST
    }}}});
    let host = Host {
        platform: "macos",
        arch: "x64",
    };
    assert_eq!(
        claude_release(&manifest, host)
            .unwrap()
            .minimum_os
            .as_deref(),
        Some("13.0")
    );
}

#[test]
fn windows_uses_store_package_version_and_rejects_another_family() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let sha = STANDARD.encode([0xab; 32]);
    let mut manifest = json!({"sources":{"windows":{"productId":"9PLM9XGG6VKS",
        "updateManifest":{"buildVersion":"99.1.2.3"}, "architectures":{"x64":{
        "architecture":"x64","downloadable":true,"version":"26.1120.6357.0","appVersion":"26.1120.50957",
        "packageMoniker":"OpenAI.Codex_26.1120.6357.0_x64__2p2nqsd0c76g0","contentLength":120,
        "catalog":{"packageFamilyName":"OpenAI.Codex_2p2nqsd0c76g0","hashAlgorithm":"SHA256","hash":sha,"contentLength":120}
    }}}}});
    let result = codex_windows_release(&manifest, "x64").unwrap();
    assert_eq!(result.version, "26.1120.6357.0");
    assert_eq!(result.artifact.sha256.unwrap(), "ab".repeat(32));
    manifest["sources"]["windows"]["architectures"]["x64"]["catalog"]["packageFamilyName"] =
        json!("OpenAI.CodexBeta_2p2nqsd0c76g0");
    assert!(codex_windows_release(&manifest, "x64").is_err());
}

#[test]
fn sparkle_pins_signed_full_and_deltas_to_same_mirror_item() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let sig = STANDARD.encode([5; 64]);
    let feed = format!(
        r#"<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel>
    <item><sparkle:version>42</sparkle:version><sparkle:shortVersionString>26.1</sparkle:shortVersionString>
    <sparkle:minimumSystemVersion>13.0</sparkle:minimumSystemVersion><sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>
    <enclosure url="https://codexapp.agentsmirror.com/latest/mac/arm64/new.zip" length="100" sparkle:edSignature="{sig}"/>
    <sparkle:deltas><enclosure url="https://codexapp.agentsmirror.com/latest/mac/arm64/patch.delta" length="20" sparkle:deltaFrom="40" sparkle:edSignature="{sig}"/></sparkle:deltas>
    </item></channel></rss>"#
    );
    let sums = format!("{DIGEST}  new.zip\n{DIGEST}  patch.delta\n");
    let result = sparkle_release(&feed, &sums, "arm64").unwrap();
    assert_eq!(result.build.as_deref(), Some("42"));
    assert_eq!(result.minimum_os.as_deref(), Some("13.0"));
    assert_eq!(result.deltas[0].0, "40");
    assert_eq!(result.artifact.size, 100);
    assert!(sparkle_release(
        &feed.replace("codexapp.agentsmirror.com", "bad.example"),
        &sums,
        "arm64"
    )
    .is_err());
    assert!(sparkle_release(&feed, "", "arm64").is_err());
}

/// Manual smoke against the approved upstream service; regular tests are offline.
#[tokio::test]
#[ignore]
async fn live_partner_catalogs() {
    for (product, platform, arch) in [
        (DesktopAppId::ClaudeDesktop, "macos", "arm64"),
        (DesktopAppId::ClaudeDesktop, "windows", "x64"),
        (DesktopAppId::ClaudeDesktop, "linux", "arm64"),
        (DesktopAppId::ChatgptDesktop, "macos", "arm64"),
        (DesktopAppId::ChatgptDesktop, "macos", "x64"),
        (DesktopAppId::ChatgptDesktop, "windows", "arm64"),
    ] {
        let release = fetch(product, Host { platform, arch }).await.unwrap();
        assert!(release.artifact.size > 0);
        assert!(release.artifact.sha256.is_some());
        println!(
            "{product:?} {platform} {arch}: {} ({})",
            release.version, release.artifact.filename
        );
    }
    let linux = fetch(
        DesktopAppId::ChatgptDesktop,
        Host {
            platform: "linux",
            arch: "x64",
        },
    )
    .await;
    assert_eq!(linux.unwrap_err(), LINUX_PREVIEW);
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore]
async fn live_download_claude_deb_without_installing() {
    let release = fetch(
        DesktopAppId::ClaudeDesktop,
        Host {
            platform: "linux",
            arch: "x64",
        },
    )
    .await
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(&release.artifact.filename);
    super::download::package(&release.artifact, &file, |_| {})
        .await
        .unwrap();
    let info = std::process::Command::new("/usr/bin/dpkg-deb")
        .args(["-f"])
        .arg(file)
        .args(["Package", "Version", "Architecture"])
        .output()
        .unwrap();
    assert!(info.status.success());
    let fields = String::from_utf8(info.stdout).unwrap();
    assert!(fields.lines().any(|s| s == "Package: claude-desktop"));
    assert!(fields.contains(&format!("Version: {}", release.version)));
    assert!(fields.lines().any(|s| s == "Architecture: amd64"));
    println!(
        "Verified {} bytes, sha256={}, {}",
        release.artifact.size,
        release.artifact.sha256.unwrap(),
        fields.replace('\n', " ")
    );
}
