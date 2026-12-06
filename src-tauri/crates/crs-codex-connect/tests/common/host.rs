// Each test process uses a private home. Stdio fixtures inherit explicitly provided temporary paths.
#[ctor::ctor]
fn enter_test_host() {
    use std::path::PathBuf;
    let root = std::env::temp_dir().join(format!("crs-connect-test-{}", std::process::id()));
    let inherited = std::env::var_os("CRS_CONNECT_TEST_HOME").map(PathBuf::from);
    let home = inherited.clone().unwrap_or_else(|| root.join("home"));
    std::fs::create_dir_all(&home).unwrap();
    // The constructor runs before Rust starts the test worker threads.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("USERPROFILE", &home);
        if inherited.is_none() {
            for name in [
                "CODEX_HOME",
                "CODEX_SQLITE_HOME",
                "CRS_STATE_DIR",
                "CODEX_ELECTRON_USER_DATA_PATH",
            ] {
                std::env::remove_var(name);
            }
            std::env::set_var("APPDATA", root.join("appdata"));
            std::env::set_var("LOCALAPPDATA", root.join("local"));
            std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
        }
        std::env::set_var("CRS_CONNECT_TEST_HOME", &home);
    }
    crate::configure_host(crate::HostPaths {
        state_dir: std::env::var_os("CRS_STATE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("state")),
        codex_home: std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex")),
        desktop_dir: None,
        codex_cli: None,
    });
}
