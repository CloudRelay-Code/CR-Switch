use super::*;

#[test]
fn host_matrix_uses_native_arch_and_real_distribution_id() {
    for (distro, version, arch, claude, chatgpt) in [
        ("ubuntu", "22.04", "arm64", true, false),
        ("ubuntu", "24.04", "amd64", true, true),
        ("ubuntu", "26.04", "arm64", true, true),
        ("ubuntu", "26.10", "amd64", true, false),
        ("ubuntu", "20.04", "amd64", false, false),
        ("debian", "12", "arm64", true, false),
        ("debian", "13", "amd64", true, true),
        ("linuxmint", "24", "amd64", false, false),
        ("debian", "13", "i386", false, false),
    ] {
        let release = format!("ID={distro}\nID_LIKE=debian\nVERSION_ID=\"{version}\"\n");
        assert_eq!(
            linux_host(DesktopAppId::ClaudeDesktop, &release, arch).is_ok(),
            claude
        );
        assert_eq!(
            linux_host(DesktopAppId::ChatgptDesktop, &release, arch).is_ok(),
            chatgpt
        );
    }
}

#[test]
fn actual_dpkg_status_and_identity_determine_installation() {
    let id = DesktopAppId::ClaudeDesktop;
    let found = parse_dpkg(id, "amd64", "installed\tclaude-desktop\tamd64\t6.2-1\n").unwrap();
    assert_eq!(found[0].version.as_deref(), Some("6.2-1"));
    assert_eq!(found[0].id, "claude-desktop:amd64");
    assert!(
        parse_dpkg(id, "amd64", "config-files\tclaude-desktop\tamd64\t6.2-1\n")
            .unwrap()
            .is_empty()
    );
    assert!(parse_dpkg(
        id,
        "amd64",
        "half-configured\tclaude-desktop\tamd64\t6.2-1\n"
    )
    .is_err());
    assert!(parse_dpkg(id, "amd64", "installed\tclaude-code\tamd64\t6.2-1\n").is_err());
    assert!(parse_dpkg(id, "arm64", "installed\tclaude-desktop\tamd64\t6.2-1\n").is_err());
}

#[test]
fn uses_debian_version_ordering_including_epoch_and_tilde() {
    assert_eq!(debian_cmp("1:1.0-1", "2.0-1").unwrap(), Ordering::Greater);
    assert_eq!(debian_cmp("1.0~rc1-2", "1.0-1").unwrap(), Ordering::Less);
    assert_eq!(debian_cmp("1.0-1", "1.0-1").unwrap(), Ordering::Equal);
    assert!(debian_cmp("", "1.0-1").is_err());
}

#[test]
fn package_owned_desktop_binaries_do_not_include_bundled_cli() {
    let paths = owned_executables(DesktopAppId::ChatgptDesktop,
        "/opt/ChatGPT/chatgpt\n/opt/ChatGPT/resources/codex\n/usr/bin/codex\n/usr/share/applications/chatgpt.desktop\n");
    assert_eq!(paths, vec![PathBuf::from("/opt/ChatGPT/chatgpt")]);
}

#[test]
fn apt_verification_requires_exact_signed_package_and_arch() {
    let sha = "a".repeat(64);
    let record = format!("Package: claude-desktop\nArchitecture: amd64\nVersion: 6.2-1\nFilename: pool/main/c/claude-desktop/claude-desktop_6.2-1_amd64.deb\nSize: 44\nSHA256: {sha}\n\n");
    assert!(apt::match_package(&record, "claude-desktop", "amd64", "6.2-1", 44, &sha).is_ok());
    assert!(apt::match_package(&record, "claude-desktop", "arm64", "6.2-1", 44, &sha).is_err());
    assert!(apt::match_package(&record, "claude-desktop", "amd64", "6.2", 44, &sha).is_err());
    assert!(apt::match_package(&record, "claude-desktop", "amd64", "6.2-1", 45, &sha).is_err());
    assert!(apt::match_package(
        &record,
        "claude-desktop",
        "amd64",
        "6.2-1",
        44,
        &"b".repeat(64)
    )
    .is_err());
    assert!(apt::match_package(
        &record.replace("pool/main/", "pool/../"),
        "claude-desktop",
        "amd64",
        "6.2-1",
        44,
        &sha
    )
    .is_err());
    assert!(apt::match_package(
        &format!("{record}{record}"),
        "claude-desktop",
        "amd64",
        "6.2-1",
        44,
        &sha
    )
    .is_err());
}

#[test]
fn recognizes_the_real_anthropic_deb_executable() {
    let files = "/usr/lib/claude-desktop/claude-desktop\n/usr/lib/claude-desktop/chrome_crashpad_handler\n/usr/bin/claude-desktop\n";
    assert_eq!(
        owned_executables(DesktopAppId::ClaudeDesktop, files),
        vec![PathBuf::from("/usr/lib/claude-desktop/claude-desktop")]
    );
}

#[test]
fn authorizes_only_verified_local_deb_and_prefetches_dependencies_before_offline_install() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::Builder::new()
        .prefix("desktop test ")
        .tempdir()
        .unwrap();
    let dir = tmp.path();
    let mock_bin = dir.join("bin");
    fs::create_dir(&mock_bin).unwrap();
    let ledger = dir.join("commands");
    let write_program = |name: &str, script: &str| {
        let path = mock_bin.join(name);
        fs::write(&path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    write_program("dpkg-query", "#!/bin/sh\nexit 1\n");
    write_program(
        "apt-get",
        r#"#!/bin/sh
echo "$*" >> "$LEDGER"
case " $* " in
    *" --print-uris "*)
        for path in "$@"; do :; done
        escaped=$(printf '%s' "$path" | sed 's/ /%20/g')
        printf "'file:%s' claude-desktop_1_amd64.deb 7 \n" "$escaped"
        printf '%s\n' "$URI_RECORD" ;;
esac
"#,
    );
    // Replace only filesystem/tool roots. The deployment program itself executes in full.
    let script = include_str!("install.sh")
        .replace(
            "PATH=/usr/sbin:/usr/bin:/sbin:/bin",
            "PATH=\"$MOCK_BIN\":/usr/sbin:/usr/bin:/sbin:/bin",
        )
        .replace(
            "mktemp -d /var/tmp/cr-switch-desktop.XXXXXXXXXX",
            "mktemp -d \"$TEST_ROOT/cr-switch-desktop.XXXXXXXXXX\"",
        );
    let original = dir.join("mirror package.deb");
    fs::write(&original, b"fixture").unwrap();
    let sha = format!("{:x}", Sha256::digest(b"fixture"));
    let run = |digest: &str, uri: &str| {
        Command::new("/bin/sh")
            .env("MOCK_BIN", &mock_bin)
            .env("TEST_ROOT", dir)
            .env("LEDGER", &ledger)
            .env("URI_RECORD", uri)
            .args(["-c", &script, "cr-switch-install"])
            .arg(&original)
            .args([digest, "claude-desktop", "amd64", "1.0", ""])
            .output()
            .unwrap()
    };
    let result = run(
        &sha,
        "'https://mirror.ubuntu.com/pool/libgtk.deb' libgtk_1_amd64.deb 2 SHA256:0000000000000000000000000000000000000000000000000000000000000000",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let commands = fs::read_to_string(&ledger).unwrap();
    let lines: Vec<_> = commands.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].contains("--print-uris install "));
    assert!(lines[1].contains("--download-only install "));
    assert!(lines[2].contains("Dir::Bin::Methods="));
    assert!(lines[2].contains(" install "));
    assert!(lines.iter().all(|l| l.contains("Dir::Cache::archives=")));
    assert!(lines
        .iter()
        .all(|l| l.contains("--no-remove") && l.ends_with("/desktop.deb")));
    fs::remove_file(&ledger).unwrap();

    let changed = run(&"b".repeat(64), "");
    assert!(!changed.status.success());
    assert!(!ledger.exists());
    let remote_app = run(
        &sha,
        "'https://other.invalid/claude.deb' claude-desktop_1_amd64.deb 44 SHA256:xx",
    );
    assert!(!remote_app.status.success());
    assert_eq!(fs::read_to_string(&ledger).unwrap().lines().count(), 1);
}

#[test]
fn identifies_only_running_package_executable_and_allows_exit() {
    use std::os::unix::fs::symlink;
    let directory = tempfile::tempdir().unwrap();
    let entry = directory.path().join("123");
    fs::create_dir(&entry).unwrap();
    let path = PathBuf::from("/usr/lib/claude-desktop/claude-desktop");
    let unrelated = "/home/user/other/claude-desktop";
    symlink(unrelated, entry.join("exe")).unwrap();
    assert!(!proc_running(std::slice::from_ref(&path), directory.path()).unwrap());
    fs::remove_file(entry.join("exe")).unwrap();
    symlink(&path, entry.join("exe")).unwrap();
    assert!(proc_running(std::slice::from_ref(&path), directory.path()).unwrap());
    fs::remove_file(entry.join("exe")).unwrap();
    assert!(!proc_running(&[path], directory.path()).unwrap());
}
