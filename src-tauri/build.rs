fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").ok().as_deref() == Some("macos")
        && std::env::var_os("CARGO_FEATURE_MACOS_BUNDLE_HELPER").is_none()
    {
        desktop_helper_hashes();
    }
    // Plain cargo check/test and tauri dev can run without compiling a bundled gateway.
    // The package hook populates this private resource directory before tauri build.
    std::fs::create_dir_all("target/cr-code-bundle").expect("create gateway resource directory");
    println!("cargo:rerun-if-changed=target/cr-code-bundle");
    std::fs::create_dir_all("target/cursor-byok").expect("create Cursor helper resource directory");
    println!("cargo:rerun-if-changed=target/cursor-byok");
    // WiX and NSIS install these resources explicitly for per-user installs. Keep
    // the same layout beside the raw executable for local and portable builds.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        for (source, destination, names) in [
            (
                "target/cr-code-bundle",
                "gateway",
                &["cr-code.exe", "LICENSE", "NOTICE.md", "source.json"][..],
            ),
            (
                "target/cursor-byok",
                "cursor-byok",
                &["crs-cursor.exe", "THIRD_PARTY_NOTICES.md", "build.json"][..],
            ),
        ] {
            let staged = std::path::Path::new(source);
            if !staged.join(names[0]).is_file() {
                continue;
            }
            let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
            let gateway = out
                .ancestors()
                .nth(3)
                .expect("Cargo profile directory")
                .join(destination);
            std::fs::create_dir_all(&gateway).expect("create gateway directory by executable");
            for name in names {
                std::fs::copy(staged.join(name), gateway.join(name))
                    .expect("copy gateway resource");
            }
        }
    }
    tauri_build::build();

    // Windows: Embed Common Controls v6 manifest for test binaries
    //
    // When running `cargo test`, the generated test executables don't include
    // the standard Tauri application manifest. Without Common Controls v6,
    // `tauri::test` calls fail with STATUS_ENTRYPOINT_NOT_FOUND.
    //
    // This workaround:
    // 1. Embeds the manifest into test binaries via /MANIFEST:EMBED
    // 2. Uses /MANIFEST:NO for the main binary to avoid duplicate resources
    //    (Tauri already handles manifest embedding for the app binary)
    #[cfg(target_os = "windows")]
    {
        let manifest_path = std::path::PathBuf::from(
            std::env::var("CARGO_MANIFEST_DIR").expect("missing CARGO_MANIFEST_DIR"),
        )
        .join("common-controls.manifest");
        let manifest_arg = format!("/MANIFESTINPUT:{}", manifest_path.display());

        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg={}", manifest_arg);
        // Avoid duplicate manifest resources in binary builds.
        println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
        println!("cargo:rerun-if-changed={}", manifest_path.display());
    }
}

// Tauri's beforeBuildCommand runs in a child process. Persist both verified digests
// there, then bind them to the main binary here. The helper build never depends on itself.
fn desktop_helper_hashes() {
    use sha2::{Digest, Sha256};
    use std::path::Path;

    let resources = Path::new("resources");
    let manifest = resources.join(".desktop-app-helpers.sha256");
    println!("cargo:rerun-if-changed={}", resources.display());
    let contents = match std::fs::read_to_string(&manifest) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return, // cargo test / tauri dev
        Err(err) => panic!("read macOS helper digest manifest: {err}"),
    };
    let mut lines = contents.lines();
    for (name, variable) in [
        ("BinaryDelta", "CR_SWITCH_BINARY_DELTA_SHA256"),
        ("BundleCommit", "CR_SWITCH_BUNDLE_COMMIT_SHA256"),
    ] {
        let path = resources.join("desktop-apps").join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {name}: {e}"));
        let digest = format!("{:x}", Sha256::digest(bytes));
        assert_eq!(
            lines.next(), Some(format!("{digest}  {name}").as_str()),
            "macOS helper digest mismatch; re-run scripts/packages/prepare-macos-desktop-helpers.sh"
        );
        println!("cargo:rustc-env={variable}={digest}");
    }
    assert!(
        lines.next().is_none(),
        "unexpected macOS helper digest entry"
    );
}
