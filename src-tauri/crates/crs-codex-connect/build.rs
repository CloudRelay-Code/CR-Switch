//! Produce the corresponding source from the build inputs. Standalone builds serve it
//! offline. The CloudRelay pipeline publishes it alongside the versioned installers.
use flate2::{Compression, write::GzEncoder};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, BufWriter},
    path::{Component, Path, PathBuf},
    process::Command,
};
use tar::{Builder, Header};

const MANIFEST: &str = "CR-Switch-source-files.txt";
const NEW_FILES: &str = "src-tauri/crates/crs-codex-connect/build/source-files.txt";
const ROOT_FILES: &[&str] = &[
    ".gitattributes",
    ".gitignore",
    ".node-version",
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "CONTRIBUTING.md",
    "README.md",
    "README_DE.md",
    "README_JA.md",
    "README_KO.md",
    "README_RU.md",
    "README_TR.md",
    "README_ZH.md",
    "README_ZH-TW.md",
    "CHANGELOG.md",
    "docs/user-manual/en/2-providers/2.7-cursor.md",
    "docs/user-manual/ja/2-providers/2.7-cursor.md",
    "docs/user-manual/zh/2-providers/2.7-cursor.md",

    "components.json",
    "knip.json",
    "package.json",
    "pnpm-lock.yaml",
    "pnpm-workspace.yaml",
    "postcss.config.cjs",
    "rust-toolchain.toml",
    "tailwind.config.cjs",
    "tsconfig.json",
    "tsconfig.node.json",
    "vite.config.ts",
    "vitest.config.ts",
    "vitest.workspace.ts",
];

fn part_of_source(path: &str) -> bool {
    Path::new(path)
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
        && (ROOT_FILES.contains(&path)
            || [
                "src/",
                "src-tauri/",
                "assets/",
                "scripts/",
                "gateway/cursor/",
                "gateway/relay/",
                "flatpak/",
                "tests/",
                ".github/workflows/",
                "deploy/cr-switch-download/",
                "deploy/crs-relay/",
                "deploy/cursor-gateway/",
                "docs/release-notes/",
                "docs/guides/",
            ]
            .iter()
            .any(|prefix| path.starts_with(prefix)))
}

fn manifest_files(manifest: &Path) -> io::Result<BTreeSet<String>> {
    let data = fs::read_to_string(manifest)?;
    let mut files = BTreeSet::new();
    for line in data.lines() {
        if !part_of_source(line) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid source manifest path",
            ));
        }
        files.insert(line.to_owned());
    }
    Ok(files)
}

fn source_files(root: &Path) -> io::Result<BTreeSet<String>> {
    let exported = root.join(MANIFEST);
    if exported.is_file() {
        println!("cargo:rerun-if-changed={}", exported.display());
        return manifest_files(&exported);
    }
    // ls-files sees only version-controlled files; never enumerate private files in a checkout.
    // The checked-in manifest also describes new integration files in a staged local build.
    let output = Command::new("git")
        .args(["ls-files", "-z", "--cached"])
        .current_dir(root)
        .output();
    let mut files = manifest_files(&root.join(NEW_FILES))?;
    if let Ok(output) = output {
        if output.status.success() {
            for record in output
                .stdout
                .split(|byte| *byte == 0)
                .filter(|s| !s.is_empty())
            {
                let path = std::str::from_utf8(record).map_err(io::Error::other)?;
                if part_of_source(path) {
                    files.insert(path.to_owned());
                }
            }
            if let Ok(index) = Command::new("git")
                .args(["rev-parse", "--git-path", "index"])
                .current_dir(root)
                .output()
            {
                if index.status.success() {
                    let path = String::from_utf8_lossy(&index.stdout);
                    println!(
                        "cargo:rerun-if-changed={}",
                        root.join(path.trim()).display()
                    );
                }
            }
        }
    }
    Ok(files)
}

fn append<R: io::Read>(
    tar: &mut Builder<GzEncoder<BufWriter<fs::File>>>,
    path: &str,
    bytes: R,
    size: u64,
    mode: u32,
) -> io::Result<()> {
    let mut header = Header::new_gnu();
    header.set_mode(mode);
    header.set_size(size);
    header.set_mtime(0);
    header.set_uid(0);
    header.set_gid(0);
    header.set_cksum();
    tar.append_data(&mut header, format!("CR-Switch/{path}"), bytes)
}

fn build_archive(root: &Path, output: &Path) -> io::Result<()> {
    let paths = source_files(root)?;
    let mut included = BTreeMap::new();
    // Use canonical paths for containment, even when a developer's working copy has symlinks.
    let root = root.canonicalize()?;
    for path in paths {
        let joined = root.join(&path);
        if !joined.is_file() {
            continue;
        }
        let resolved = joined.canonicalize()?;
        if resolved == joined && resolved.starts_with(&root) {
            included.insert(path, resolved);
        }
    }
    let archive = fs::File::create(output)?;
    let mut tar = Builder::new(GzEncoder::new(BufWriter::new(archive), Compression::default()));
    for (path, absolute) in &included {
        println!("cargo:rerun-if-changed={}", absolute.display());
        let file = fs::File::open(absolute)?;
        let mode = if path.ends_with(".sh") || path == "deploy/cr-switch-download/publish.py" {
            0o755
        } else {
            0o644
        };
        append(&mut tar, path, &file, file.metadata()?.len(), mode)?;
    }
    let manifest = included.into_keys().collect::<Vec<_>>().join("\n") + "\n";
    append(
        &mut tar,
        MANIFEST,
        manifest.as_bytes(),
        manifest.len() as u64,
        0o644,
    )?;
    tar.into_inner()?
        .finish()?
        .into_inner()
        .map_err(io::Error::other)?;
    Ok(())
}

fn main() {
    let krate = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let root = krate.parent().unwrap().parent().unwrap().parent().unwrap();
    const NAME: &str = "CR-Switch-source.tar.gz";
    println!("cargo:rustc-check-cfg=cfg(crs_external_source)");
    println!("cargo:rerun-if-env-changed=CR_SWITCH_SOURCE_DIR");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(NAME);
    build_archive(root, &output).expect("package the CR-Switch corresponding source");

    let Some(directory) = env::var_os("CR_SWITCH_SOURCE_DIR") else { return };
    let directory = PathBuf::from(directory);
    assert!(directory.is_absolute() && directory.is_dir(), "expected an absolute source output directory");
    let package: serde_json::Value = serde_json::from_slice(&fs::read(root.join("package.json")).unwrap()).unwrap();
    let version = package["version"].as_str().expect("missing application version");
    assert!(version.split('.').count() == 3 && version.split('.').all(|p| {
        !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())
    }), "invalid application version");

    // Universal builds use two targets. Neither may silently replace a different source archive.
    let destination = directory.join(NAME);
    println!("cargo:rerun-if-changed={}", destination.display());
    let staged = directory.join(format!(".{NAME}.{}", std::process::id()));
    fs::copy(&output, &staged).expect("stage corresponding source");
    let result = fs::hard_link(&staged, &destination);
    fs::remove_file(&staged).unwrap();
    if let Err(err) = result {
        assert!(err.kind() == io::ErrorKind::AlreadyExists
            && fs::read(&output).unwrap() == fs::read(&destination).unwrap(),
            "cannot publish identical source at {}: {err}", destination.display());
    }
    println!("cargo:rustc-cfg=crs_external_source");
    println!("cargo:rustc-env=CRS_SOURCE_URL=https://downloads.vpsairobot.com/cr-switch/releases/v{version}/{NAME}");
}
