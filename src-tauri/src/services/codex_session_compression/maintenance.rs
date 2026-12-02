//! Repack cold archives once per version of each file. The cache is device-local and disposable.
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::codex_config::get_codex_config_dir;
use crate::config::atomic_write_private;
use crate::error::AppError;

type Fingerprints = BTreeMap<PathBuf, (SystemTime, u64)>;

const COLD_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

pub(crate) fn run(cache_dir: &Path) -> Result<(), AppError> {
    let home = get_codex_config_dir();
    let config = home.join("config.toml");
    run_in(&home, cache_dir, || {
        Ok(get_codex_config_dir() == home && super::read_enabled(&config)? == Some(true))
    })
}

fn run_in(
    home: &Path,
    cache_dir: &Path,
    enabled: impl Fn() -> Result<bool, AppError>,
) -> Result<(), AppError> {
    if !enabled()? {
        return Ok(());
    }
    let cache_file = cache_dir.join("codex-archives-zstd22.json");
    let mut previous: Fingerprints = fs::read(&cache_file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut current = Fingerprints::new();
    let mut checkpoint = Instant::now();
    let mut dirs = vec![home.join("sessions"), home.join("archived_sessions")];
    while let Some(dir) = dirs.pop() {
        // A session directory can be absent on a fresh install.
        if !fs::symlink_metadata(&dir).is_ok_and(|meta| meta.file_type().is_dir()) {
            continue;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) => {
                log::debug!("Skipping Codex archive directory {}: {err}", dir.display());
                continue;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                dirs.push(path);
                continue;
            }
            if !kind.is_file()
                || !entry.file_name().to_str().is_some_and(|name| {
                    name.starts_with("rollout-") && name.ends_with(".jsonl.zst")
                })
            {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let Ok(modified) = meta.modified() else {
                continue;
            };
            if modified.elapsed().unwrap_or_default() < COLD_AGE {
                continue;
            }
            let stamp = (modified, meta.len());
            if previous.get(&path) == Some(&stamp) {
                current.insert(path, stamp);
                continue;
            }
            if !enabled()? {
                previous.extend(current);
                save_cache(&cache_file, &previous)?;
                return Ok(());
            }
            match super::archive::recompress(home, &path) {
                Ok(Some(len)) => {
                    current.insert(path, (modified, len));
                    // A large archive collection may need several launches to finish.
                    if checkpoint.elapsed() >= Duration::from_secs(60) {
                        previous.extend(current.clone());
                        save_cache(&cache_file, &previous)?;
                        checkpoint = Instant::now();
                    }
                }
                Ok(None) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => log::warn!(
                    "Could not recompress Codex archive {}: {err}",
                    path.display()
                ),
            }
        }
    }
    if current != previous {
        save_cache(&cache_file, &current)?;
    }
    Ok(())
}

fn save_cache(path: &Path, entries: &Fingerprints) -> Result<(), AppError> {
    let bytes = serde_json::to_vec(entries).map_err(|source| AppError::JsonSerialize { source })?;
    atomic_write_private(path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{File, FileTimes};

    #[test]
    fn only_attempts_cold_archives_and_remembers_completed_files() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("codex");
        let cache = temp.path().join("cache");
        let sessions = home.join("sessions/2025/05/01");
        fs::create_dir_all(&sessions).unwrap();
        fs::create_dir_all(home.join("thread-writer-locks")).unwrap();
        File::create(home.join("thread-writer-locks/.coordination.lock")).unwrap();
        fs::create_dir_all(home.join(".tmp")).unwrap();
        File::create(home.join(".tmp/rollout-maintenance.lock")).unwrap();
        let mut raw = b"{\"type\":\"session_meta\",\"payload\":{\"id\":\"12345678-1234-4123-8123-123456789012\"}}\n".to_vec();
        raw.extend(b"{\"type\":\"response_item\",\"payload\":{}}\n".repeat(4096));
        let compressed = zstd::bulk::compress(&raw, 3).unwrap();
        let name = "rollout-2025-05-01T01-00-00-12345678-1234-4123-8123-123456789012.jsonl.zst";
        let cold = sessions.join(name);
        let warm = sessions.join(name.replace("9012", "9013"));
        let plain = sessions.join("rollout-active.jsonl");
        for path in [&cold, &warm] {
            fs::write(path, &compressed).unwrap();
        }
        fs::write(&plain, &raw).unwrap();
        let modified = SystemTime::now() - COLD_AGE - Duration::from_secs(1);
        File::options()
            .write(true)
            .open(&cold)
            .unwrap()
            .set_times(FileTimes::new().set_modified(modified))
            .unwrap();

        run_in(&home, &cache, || Ok(false)).unwrap();
        assert!(!cache.exists());
        run_in(&home, &cache, || Ok(true)).unwrap();
        let cache_file = cache.join("codex-archives-zstd22.json");
        let entries: Fingerprints =
            serde_json::from_slice(&fs::read(&cache_file).unwrap()).unwrap();
        assert_eq!(entries.keys().collect::<Vec<_>>(), vec![&cold]);
        assert_eq!(
            crate::codex_rollout_file::read_to_string(&cold)
                .unwrap()
                .as_bytes(),
            raw
        );
        assert_eq!(fs::read(&warm).unwrap(), compressed);
        assert_eq!(fs::read(&plain).unwrap(), raw);

        // A second pass with an unchanged file only reads the initial enabled flag.
        let calls = std::cell::Cell::new(0);
        run_in(&home, &cache, || {
            calls.set(calls.get() + 1);
            Ok(true)
        })
        .unwrap();
        assert_eq!(calls.get(), 1);
    }
}
