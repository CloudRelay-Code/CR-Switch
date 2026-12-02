use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::io::Write;
use zip::write::SimpleFileOptions;

#[test]
fn publisher_and_product_must_both_match_the_signed_identifier() {
    let product = product(DesktopAppId::ChatgptDesktop);
    assert!(product.matches("com.openai.codex", "com.openai.codex", "2DC432GLL2"));
    assert!(!product.matches("com.openai.chat", "com.openai.chat", "2DC432GLL2"));
    assert!(!product.matches("com.openai.codex", "com.openai.chat", "2DC432GLL2"));
    assert!(!product.matches("com.openai.codex", "com.openai.codex", "ANOTHERTEAM"));
}

#[test]
fn exact_target_preserves_classic_and_unknown_files() {
    let root = tempfile::tempdir().unwrap();
    let product = product(DesktopAppId::ChatgptDesktop);
    std::fs::create_dir(root.path().join("ChatGPT.app")).unwrap();
    assert_eq!(
        vacant_name(product, root.path()).unwrap(),
        Some("Codex.app")
    );
    std::os::unix::fs::symlink("missing", root.path().join("Codex.app")).unwrap();
    assert_eq!(vacant_name(product, root.path()).unwrap(), None);
}

#[test]
fn versions_are_numeric_and_malformed_values_cannot_select_an_update() {
    assert_eq!(
        version_cmp("6.9.11", "6.10.2").unwrap(),
        std::cmp::Ordering::Less
    );
    assert_eq!(
        version_cmp("13.0", "13").unwrap(),
        std::cmp::Ordering::Equal
    );
    assert!(version_cmp("7.2.rc", "7.3").is_err());
    assert!(version_cmp("7..2", "7.3").is_err());
}

#[test]
fn reads_thin_and_universal_macho_headers_without_developer_tools() {
    let thin = [0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1];
    assert_eq!(macho_arches(thin.as_slice()).unwrap(), vec!["x64"]);
    let mut fat = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 2];
    for cpu in [0x01000007u32, 0x0100000c] {
        fat.extend(cpu.to_be_bytes());
        fat.extend([0; 16]);
    }
    assert_eq!(macho_arches(fat.as_slice()).unwrap(), vec!["x64", "arm64"]);
    assert!(macho_arches(&fat[..9]).is_err());
    assert!(macho_arches(b"data".as_slice()).is_err());
}

#[test]
fn verifies_sparkle_ed25519_bytes_and_rejects_tampering() {
    // RFC 8032, section 7.1, test vector 2.
    let hex = |s: &str| {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect::<Vec<_>>()
    };
    let pk = STANDARD.encode(hex(
        "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
    ));
    let sig = STANDARD.encode(hex(concat!(
        "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da",
        "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"
    )));
    assert!(archive::verify_ed25519(&pk, &[0x72], Some(&sig)).is_ok());
    assert!(archive::verify_ed25519(&pk, &[0x73], Some(&sig)).is_err());
    assert!(archive::verify_ed25519(&pk, &[0x72], None).is_err());
    assert!(archive::verify_ed25519(archive::SPARKLE_KEY, &[0x72], Some(&sig)).is_err());
}

fn make_zip(link: Option<(&str, &str)>, file: &str) -> tempfile::NamedTempFile {
    let mut tmp = tempfile::NamedTempFile::new().unwrap();
    let mut writer = zip::ZipWriter::new(tmp.as_file_mut());
    let options = SimpleFileOptions::default();
    if let Some((name, target)) = link {
        writer.add_symlink(name, target, options).unwrap();
    }
    writer.start_file(file, options).unwrap();
    writer.write_all(b"sealed file").unwrap();
    writer.finish().unwrap();
    tmp
}

#[test]
fn zip_preflight_measures_output_and_allows_internal_framework_links() {
    let zip = make_zip(
        Some(("ChatGPT.app/Framework/Current", "A")),
        "ChatGPT.app/Framework/A/data",
    );
    assert!(archive::preflight_zip(zip.path(), u64::MAX).is_ok());
    assert!(archive::preflight_zip(zip.path(), 1).is_err());
}

#[test]
fn zip_preflight_blocks_traversal_escaping_links_and_writes_through_links() {
    for (link, name) in [
        (None, "../outside"),
        (Some(("ChatGPT.app/link", "../outside")), "ChatGPT.app/data"),
        (Some(("ChatGPT.app/link", "safe")), "ChatGPT.app/LINK/data"),
        (
            Some(("ChatGPT.app/link", "/Applications")),
            "ChatGPT.app/data",
        ),
    ] {
        assert!(archive::preflight_zip(make_zip(link, name).path(), u64::MAX).is_err());
    }
}

#[test]
fn first_install_conflict_preserves_the_new_occupant() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first");
    let occupied = dir.path().join("occupied");
    std::fs::write(&first, b"signed app").unwrap();
    std::fs::write(&occupied, b"other app").unwrap();
    assert!(transaction::move_bundle(&first, &occupied, false).is_err());
    assert_eq!(std::fs::read(&occupied).unwrap(), b"other app");
}

#[test]
fn exchange_and_reverse_preserve_both_complete_bundles() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("installed");
    let b = dir.path().join("staged");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    std::fs::write(a.join("mark"), b"old").unwrap();
    std::fs::write(b.join("mark"), b"new").unwrap();
    transaction::move_bundle(&b, &a, true).unwrap();
    assert_eq!(std::fs::read(a.join("mark")).unwrap(), b"new");
    transaction::move_bundle(&b, &a, true).unwrap();
    assert_eq!(std::fs::read(a.join("mark")).unwrap(), b"old");
}

#[test]
fn zip_rejects_duplicate_central_directory_entries() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut writer = zip::ZipWriter::new(file.reopen().unwrap());
    for n in ["A.app/item1", "A.app/item2"] {
        writer.start_file(n, SimpleFileOptions::default()).unwrap();
        writer.write_all(b"data").unwrap();
    }
    writer.finish().unwrap();
    let mut bytes = fs::read(file.path()).unwrap();
    for i in 0..bytes.len() - 11 {
        if &bytes[i..i + 11] == b"A.app/item2" {
            bytes[i + 10] = b'1';
        }
    }
    fs::write(file.path(), bytes).unwrap();
    assert!(archive::preflight_zip(file.path(), u64::MAX).is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn macos_reports_running_state_through_appkit() {
    for id in [DesktopAppId::ClaudeDesktop, DesktopAppId::ChatgptDesktop] {
        running_at(product(id), None).unwrap();
    }
}

#[cfg(target_os = "macos")]
#[test]
fn native_dmg_and_zip_stage_the_physical_bundle_in_a_private_directory() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let app = source.join("Sample.app");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("marker"), b"verified staging").unwrap();
    let dmg = temp.path().join("sample.dmg");
    checked(
        Command::new("/usr/bin/hdiutil")
            .args([
                "create",
                "-fs",
                "HFS+",
                "-format",
                "UDZO",
                "-volname",
                "CR-Switch staging test",
                "-srcfolder",
            ])
            .arg(&source)
            .arg(&dmg),
    )
    .unwrap();
    let next = temp.path().join("dmg.app");
    archive::from_dmg(&dmg, temp.path(), &next).unwrap();
    assert_eq!(fs::read(next.join("marker")).unwrap(), b"verified staging");
    let zip = temp.path().join("sample.zip");
    checked(
        Command::new("/usr/bin/ditto")
            .args(["-c", "-k", "--sequesterRsrc", "--keepParent"])
            .arg(&app)
            .arg(&zip),
    )
    .unwrap();
    let next = temp.path().join("zip.app");
    archive::from_zip(&zip, temp.path(), &next).unwrap();
    assert_eq!(fs::read(next.join("marker")).unwrap(), b"verified staging");
}

#[test]
fn recovery_slots_bind_each_interrupted_transaction_to_its_system_name() {
    let slots = transaction::protected_slots(DesktopAppId::ChatgptDesktop);
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[0].0, "ChatGPT.app");
    assert_eq!(slots[1].0, "Codex.app");
    assert_ne!(slots[0].1, slots[1].1);
    assert!(slots
        .iter()
        .all(|(_, path)| path.parent()
            == Some(Path::new("/private/var/db/cr-switch-desktop-updates"))));
}

#[test]
fn cancelled_system_dialog_is_distinct_from_installer_failure() {
    assert_eq!(
        authorization::prompt_error("execution error: cr_switch_auth_cancelled (-128)".into()),
        "cancelled"
    );
    assert_eq!(
        authorization::prompt_error("app_running".into()),
        "app_running"
    );
    assert!(
        authorization::prompt_error("codesign verification failed".into()).contains("codesign")
    );
}

#[test]
fn a_recognized_but_broken_info_plist_is_reported_as_a_local_error() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("Claude.app");
    let contents = app.join("Contents");
    fs::create_dir_all(&contents).unwrap();
    let mut dict = Dictionary::new();
    dict.insert(
        "CFBundleIdentifier".into(),
        Value::String("com.anthropic.claudefordesktop".into()),
    );
    Value::Dictionary(dict)
        .to_file_xml(contents.join("Info.plist"))
        .unwrap();
    assert!(read_installation(product(DesktopAppId::ClaudeDesktop), &app).is_err());
    assert!(
        read_installation(product(DesktopAppId::ChatgptDesktop), &app)
            .unwrap()
            .is_none()
    );
}
