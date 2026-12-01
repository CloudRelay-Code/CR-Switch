fn main() {
    // Plain cargo check/test and tauri dev can run without compiling a bundled gateway.
    // The package hook populates this private resource directory before tauri build.
    std::fs::create_dir_all("target/cr-code-bundle").expect("create gateway resource directory");
    println!("cargo:rerun-if-changed=target/cr-code-bundle");
    // WiX and NSIS install these resources explicitly for per-user installs. Keep
    // the same layout beside the raw executable for local and portable builds.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let staged = std::path::Path::new("target/cr-code-bundle");
        if staged.join("cr-code.exe").is_file() {
            let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
            let gateway = out
                .ancestors()
                .nth(3)
                .expect("Cargo profile directory")
                .join("gateway");
            std::fs::create_dir_all(&gateway).expect("create gateway directory by executable");
            for name in ["cr-code.exe", "LICENSE", "NOTICE.md", "source.json"] {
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
