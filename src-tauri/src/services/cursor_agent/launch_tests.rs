use super::{
    launch,
    peer::{self, Root},
};
use std::{ffi::OsStr, path::Path};

#[test]
fn only_the_launched_process_gets_proxy_settings() {
    let exe = Path::new("Cursor.exe");
    let cert = Path::new("temporary-public.pem");
    let old = std::env::var_os("HTTPS_PROXY");
    assert!(launch::command(exe, 51234, cert, true).is_err());
    assert!(launch::command(exe, 0, cert, false).is_err());
    let cmd = launch::command(exe, 51234, cert, false).unwrap();
    let env = |key: &str| {
        cmd.get_envs()
            .find_map(|(k, v)| if k == key { v } else { None })
    };
    for key in ["HTTP_PROXY", "HTTPS_PROXY"] {
        assert_eq!(env(key), Some(OsStr::new("http://127.0.0.1:51234")));
    }
    assert_eq!(env("NODE_EXTRA_CA_CERTS"), Some(cert.as_os_str()));
    assert_eq!(old, std::env::var_os("HTTPS_PROXY"));
    assert_eq!(
        cmd.get_args().collect::<Vec<_>>(),
        vec!["--proxy-server=http://127.0.0.1:51234"]
    );
}

#[test]
fn bypass_preserves_local_exceptions_but_rejects_target_hosts() {
    for denied in [
        "*",
        ".cursor.sh",
        "*.CURSOR.SH:443",
        "api2direct.cursor.sh",
        "api2.cursor.sh:443",
        "localhost,*.sh",
        "*.api5.cursor.sh",
        ".api5.cursor.sh:443",
        "agent.API5.cursor.sh.",
        "agentn-gcpp-eucentral.api5.cursor.sh:443",
        "localhost,other.api5.cursor.sh",
    ] {
        assert!(launch::bypass(denied).is_err(), "{denied}");
    }
    for accepted in [
        "api5.cursor.sh.example.org",
        "auth.cursor.sh",
        "api5cursor.sh",
        "local.example",
    ] {
        assert!(launch::bypass(accepted).is_ok(), "{accepted}");
    }
    let value = launch::bypass("example.org,.local").unwrap();
    assert!(value.contains("localhost") && value.ends_with("example.org,.local"));
}

#[test]
fn selected_install_requires_matching_metadata_and_no_symlink_escape() {
    use std::fs;
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let app = root.join("app");
    fs::create_dir(&app).unwrap();
    let exe = app.join("Cursor");
    let product = app.join("product.json");
    fs::write(&exe, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(&product, r#"{"applicationName":"other"}"#).unwrap();
    let verify = || {
        launch::verify(
            &root,
            Path::new("app/Cursor"),
            Path::new("app/product.json"),
        )
    };
    assert!(verify().is_none());
    fs::write(
        &product,
        r#"{"applicationName":"cursor","version":"3.35.4"}"#,
    )
    .unwrap();
    assert_eq!(verify().unwrap().0, exe);
    #[cfg(unix)]
    {
        fs::rename(&exe, root.join("other")).unwrap();
        std::os::unix::fs::symlink(root.join("other"), &exe).unwrap();
        assert!(verify().is_none());
    }
}

#[test]
fn rejects_reused_pid_or_untrusted_descendant() {
    let install = Path::new("/app");
    let root = Root {
        pid: 21,
        birth: "100".into(),
        exe: install.join("Cursor"),
    };
    let mut process = root.clone();
    assert!(peer::match_chain(&root, &[process.clone()], install));
    process.birth = "101".into();
    assert!(!peer::match_chain(&root, &[process.clone()], install));
    process.pid = 22;
    process.exe = install.join("arbitrary");
    assert!(!peer::match_chain(&root, &[process, root.clone()], install));
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn kernel_verifies_the_exact_loopback_socket_and_instance() {
    use std::net::{TcpListener, TcpStream};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let _connected = listener.accept().unwrap();
    let mut root = peer::identify(std::process::id(), &std::env::current_exe().unwrap()).unwrap();
    let local = client.local_addr().unwrap().port();
    let remote = listener.local_addr().unwrap().port();
    assert!(peer::owns(&root, local, remote));
    let unconnected = TcpListener::bind("127.0.0.1:0").unwrap();
    assert!(!peer::owns(
        &root,
        local,
        unconnected.local_addr().unwrap().port(),
    ));
    root.birth.push('0');
    assert!(!peer::owns(&root, local, remote));
}

#[test]
fn trust_directory_is_private_ephemeral_and_never_copies_a_key() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let cert = crate::proxy::upstream_pool::test_support::TLS_TEST_CERT_PEM;
    let ca = dir.path().join("extra.pem");
    fs::write(&ca, format!("{cert}\n-----BEGIN PRIVATE KEY-----")).unwrap();
    assert!(launch::trust(dir.path(), cert, Some(&ca)).is_err());
    fs::write(&ca, cert).unwrap();
    let trust = launch::trust(dir.path(), cert, Some(&ca)).unwrap();
    let path = trust.path().to_owned();
    assert_eq!(
        fs::read_to_string(&path)
            .unwrap()
            .matches("BEGIN CERTIFICATE")
            .count(),
        2
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    drop(trust);
    assert!(!path.exists());
}

#[cfg(any(target_os = "macos", windows))]
#[tokio::test]
#[ignore = "manual desktop check with a temporary workspace"]
async fn desktop_catalog_probe() {
    let dir = tempfile::tempdir().unwrap();
    let result = launch::probe_catalog(dir.path()).await;
    assert!(
        matches!(result, Ok(true)),
        "catalog probe failed: {result:?}"
    );
}

#[cfg(any(target_os = "macos", windows))]
#[tokio::test]
#[ignore = "manual, keyless Agent RPC check with an empty temporary workspace"]
async fn desktop_rpc_probe() {
    let dir = tempfile::tempdir().unwrap();
    let seen = launch::probe_rpc(dir.path()).await.unwrap();
    assert!(matches!(seen.protocol.as_str(), "classic" | "inference"));
}

#[test]
fn stale_cleanup_requires_a_matching_session_marker_and_preserves_other_files() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let trust = launch::trust(
        dir.path(),
        crate::proxy::upstream_pool::test_support::TLS_TEST_CERT_PEM,
        None,
    )
    .unwrap();
    let original = trust.path().to_owned();
    let other = dir.path().join("cursor-agent-123456789012345678901234");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("public.pem"), "not-managed").unwrap();
    launch::clean_stale(dir.path());
    assert!(!original.exists());
    assert!(other.join("public.pem").exists());
}
