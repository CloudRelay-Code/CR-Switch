use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub fn find_bundled_codex_cli(app_dir: &Path) -> Option<PathBuf> {
    let candidates = if app_dir.extension() == Some(OsStr::new("app")) {
        let resources = app_dir.join("Contents/Resources");
        vec![
            resources.join("codex-cli/bin/codex"),
            resources.join("codex"),
        ]
    } else {
        vec![
            app_dir.join("resources").join("codex.exe"),
            app_dir.join("Resources").join("codex.exe"),
            app_dir.join("resources").join("codex"),
            app_dir.join("Resources").join("codex"),
        ]
    };
    candidates.into_iter().find(|candidate| candidate.is_file())
}

pub fn is_windows_store_cli_path(executable: &str) -> bool {
    executable
        .replace('/', "\\")
        .to_ascii_lowercase()
        .contains("\\windowsapps\\")
}

pub fn find_desktop_managed_codex_cli() -> Option<PathBuf> {
    find_desktop_managed_codex_cli_from_var(
        std::env::var_os("LOCALAPPDATA").as_deref().map(Path::new),
    )
}

pub(crate) fn find_desktop_managed_codex_cli_from_var(
    local_appdata: Option<&Path>,
) -> Option<PathBuf> {
    let bin = local_appdata?.join("OpenAI").join("Codex").join("bin");
    let mut candidates = vec![bin.join("codex.exe")];
    if let Ok(entries) = std::fs::read_dir(&bin) {
        for entry in entries.filter_map(Result::ok) {
            candidates.push(entry.path().join("codex.exe"));
        }
    }
    candidates
        .into_iter()
        .filter(|exe| exe.is_file())
        .filter_map(|exe| {
            let modified = std::fs::metadata(&exe)
                .and_then(|metadata| metadata.modified())
                .ok()?;
            Some((modified, exe))
        })
        .max_by(|left, right| left.0.cmp(&right.0))
        .map(|(_, exe)| exe)
}
