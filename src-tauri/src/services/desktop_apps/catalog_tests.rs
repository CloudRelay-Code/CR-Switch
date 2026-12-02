use super::*;
use serde_json::json;

const DIGEST: &str = "28d8978b67dbe3aa822011d7aa25304a2d07f4a934b2649a71eb1793101eb3de";
const CLAUDE_SNAPSHOT: &str =
    "https://claude-download.cloudrelay.cn/files/6.25.0-0123456789abcdef/";
const CODEX_SNAPSHOT: &str = "https://codex-download.cloudrelay.cn/files/26.1.0-0123456789abcdef/";

#[test]
fn snapshot_pins_only_the_first_safe_version_key() {
    let mut catalog = json!({"releases": [
        {"version": "26.1.0", "key": "26.1.0-0123456789abcdef", "assets": []},
        {"version": "26.0.0", "key": "26.0.0-abcdef0123456789", "assets": []}
    ]});
    assert_eq!(
        latest_snapshot(&catalog).unwrap().0,
        "26.1.0-0123456789abcdef"
    );
    for invalid in [
        "26.1.0-0123456789abcde",
        "26.1.0-0123456789abcdeF",
        "26.2.0-0123456789abcdef",
        "26.1.0-0123456789ab%2F",
        "../26.1.0-0123456789abcdef",
    ] {
        catalog["releases"][0]["key"] = json!(invalid);
        assert!(latest_snapshot(&catalog).is_err(), "{invalid}");
    }
}

#[test]
fn claude_uses_per_arch_version_and_snapshot_file() {
    let manifest = json!({"schemaVersion": 2, "version":"6.25.0", "sources":{"windows":{
        "arm64":{"version":"6.26.0","contentLength":123,"sha256":DIGEST,"assetName":"Claude-win-arm64.msix",
                 "url":"https://downloads.claude.ai/example"}
    }}});
    let host = Host {
        platform: "windows",
        arch: "arm64",
    };
    let release = claude_release(&manifest, host, CLAUDE_SNAPSHOT).unwrap();
    assert_eq!(release.version, "6.26.0");
    assert_eq!(
        release.artifact.url,
        format!("{CLAUDE_SNAPSHOT}Claude-win-arm64.msix")
    );
    assert_eq!(release.artifact.sha256.as_deref(), Some(DIGEST));
    assert!(claude_release(
        &manifest,
        Host {
            platform: "windows",
            arch: "x64"
        },
        CLAUDE_SNAPSHOT,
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
        claude_release(&manifest, host, CLAUDE_SNAPSHOT)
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
    let published_name = "OpenAI.Codex_26.1120.6357.0_x64__2p2nqsd0c76g0.msix";
    let assets = [json!({
        "name": published_name,
        "url": "https://codexapp.agentsmirror.com/latest/win-x64",
        "bytes": 120,
        "sha256": "AB".repeat(32)
    })];
    let result = codex_windows_release(&manifest, "x64", CODEX_SNAPSHOT, &assets).unwrap();
    assert_eq!(result.version, "26.1120.6357.0");
    assert_eq!(
        result.artifact.url,
        format!("{CODEX_SNAPSHOT}{published_name}")
    );
    assert_eq!(result.artifact.filename, "Codex-Windows-x64.msix");
    assert_eq!(result.artifact.sha256.unwrap(), "ab".repeat(32));
    let mut invalid = assets.clone();
    invalid[0]["sha256"] = json!(DIGEST);
    assert!(codex_windows_release(&manifest, "x64", CODEX_SNAPSHOT, &invalid).is_err());
    manifest["sources"]["windows"]["architectures"]["x64"]["catalog"]["packageFamilyName"] =
        json!("OpenAI.CodexBeta_2p2nqsd0c76g0");
    assert!(codex_windows_release(&manifest, "x64", CODEX_SNAPSHOT, &assets).is_err());
}

#[test]
fn sparkle_pins_signed_full_and_deltas_to_the_same_snapshot() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let sig = STANDARD.encode([5; 64]);
    let feed = format!(
        r#"<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel>
    <item><sparkle:version>42</sparkle:version><sparkle:shortVersionString>26.1.0</sparkle:shortVersionString>
    <sparkle:minimumSystemVersion>13.0</sparkle:minimumSystemVersion><sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>
    <enclosure url="{CODEX_SNAPSHOT}new.zip" length="100" sparkle:edSignature="{sig}"/>
    <sparkle:deltas><enclosure url="{CODEX_SNAPSHOT}patch.delta" length="20" sparkle:deltaFrom="40" sparkle:edSignature="{sig}"/></sparkle:deltas>
    </item></channel></rss>"#
    );
    let sums = format!("{DIGEST}  new.zip\n{DIGEST}  patch.delta\n");
    let result = sparkle_release(&feed, &sums, "arm64", CODEX_SNAPSHOT).unwrap();
    assert_eq!(result.build.as_deref(), Some("42"));
    assert_eq!(result.minimum_os.as_deref(), Some("13.0"));
    assert_eq!(result.artifact.url, format!("{CODEX_SNAPSHOT}new.zip"));
    assert_eq!(result.deltas[0].0, "40");
    assert_eq!(
        result.deltas[0].1.url,
        format!("{CODEX_SNAPSHOT}patch.delta")
    );
    assert_eq!(result.artifact.size, 100);
    assert!(sparkle_release(
        &feed.replace(
            "codex-download.cloudrelay.cn",
            "claude-download.cloudrelay.cn"
        ),
        &sums,
        "arm64",
        CODEX_SNAPSHOT,
    )
    .is_err());
    assert!(sparkle_release(
        &feed.replace("codex-download.cloudrelay.cn", "codexapp.agentsmirror.com"),
        &sums,
        "arm64",
        CODEX_SNAPSHOT,
    )
    .is_err());
    let other_snapshot = CODEX_SNAPSHOT.replace("0123456789abcdef", "abcde0123456789f");
    let stale_delta = feed.replace(
        &format!("{CODEX_SNAPSHOT}patch.delta"),
        &format!("{other_snapshot}patch.delta"),
    );
    assert!(
        sparkle_release(&stale_delta, &sums, "arm64", CODEX_SNAPSHOT)
            .unwrap()
            .deltas
            .is_empty()
    );
    let stale_full = feed.replace(
        &format!("{CODEX_SNAPSHOT}new.zip"),
        &format!("{other_snapshot}new.zip"),
    );
    assert!(sparkle_release(&stale_full, &sums, "arm64", CODEX_SNAPSHOT).is_err());
    assert!(sparkle_release(&feed, "", "arm64", CODEX_SNAPSHOT).is_err());
}

/// Manual smoke against the CloudRelay download sites.
#[tokio::test]
#[ignore]
async fn live_cloudrelay_catalogs() {
    for (product, platform, arch) in [
        (DesktopAppId::ClaudeDesktop, "macos", "arm64"),
        (DesktopAppId::ClaudeDesktop, "macos", "x64"),
        (DesktopAppId::ClaudeDesktop, "windows", "x64"),
        (DesktopAppId::ClaudeDesktop, "windows", "arm64"),
        (DesktopAppId::ClaudeDesktop, "linux", "x64"),
        (DesktopAppId::ClaudeDesktop, "linux", "arm64"),
        (DesktopAppId::ChatgptDesktop, "macos", "arm64"),
        (DesktopAppId::ChatgptDesktop, "macos", "x64"),
        (DesktopAppId::ChatgptDesktop, "windows", "x64"),
        (DesktopAppId::ChatgptDesktop, "windows", "arm64"),
    ] {
        let release = fetch(product, Host { platform, arch }).await.unwrap();
        assert!(release.artifact.size > 0);
        assert!(release.artifact.sha256.is_some());
        let origin = match product {
            DesktopAppId::ClaudeDesktop => "https://claude-download.cloudrelay.cn",
            DesktopAppId::ChatgptDesktop => "https://codex-download.cloudrelay.cn",
        };
        assert!(release
            .artifact
            .url
            .starts_with(&format!("{origin}/files/")));
        let (snapshot, _) = release.artifact.url.rsplit_once('/').unwrap();
        for (_, delta) in &release.deltas {
            assert_eq!(delta.url.rsplit_once('/').unwrap().0, snapshot);
        }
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
