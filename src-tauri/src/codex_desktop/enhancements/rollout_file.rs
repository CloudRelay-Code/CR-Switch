//! Codex 原生会话文件（rollout jsonl）的定位、读取与原子写入，供侧聊保存使用。
//!
//! 原先还有会话分享的导出 / 导入 / 加密链接，分享下线后只留文件读写这一块。

use anyhow::{bail, Context};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// 共用文件定位和读取；length 仅指定读取截止位置，不包含保存的大小策略。
pub(crate) fn read_rollout(
    home: &Path,
    session_id: &str,
    length: Option<u64>,
) -> anyhow::Result<(PathBuf, Vec<u8>)> {
    let session_id = session_id.trim();
    if session_id.is_empty() {
        bail!("会话 ID 为空");
    }
    let path =
        find_rollout(home, session_id).ok_or_else(|| anyhow::anyhow!("找不到原生会话文件"))?;
    let mut bytes = Vec::new();
    crate::codex_rollout_file::open_reader(&path)
        .and_then(|file| {
            file.take(length.unwrap_or(u64::MAX))
                .read_to_end(&mut bytes)
        })
        .with_context(|| format!("读取会话文件失败：{}", path.display()))?;
    Ok((path, bytes))
}

/// 原子写入完整历史。索引登记由调用方或原生 thread/resume 完成。
pub(crate) fn write_rollout(
    home: &Path,
    directory: &Path,
    filename: &str,
    content: &str,
) -> anyhow::Result<PathBuf> {
    let root = home.canonicalize().context("Codex 配置目录不可用")?;
    let relative = directory
        .strip_prefix(home)
        .context("会话目录超出当前配置目录")?;
    if !relative.starts_with("sessions")
        || !relative
            .components()
            .all(|p| matches!(p, std::path::Component::Normal(_)))
        || Path::new(filename).components().count() != 1
        || !matches!(
            Path::new(filename).components().next(),
            Some(std::path::Component::Normal(_))
        )
    {
        bail!("会话文件路径超出原生会话目录");
    }
    let mut dir = root.clone();
    for component in relative.components() {
        dir.push(component);
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            Ok(_) => bail!("原生会话目录包含非目录或链接"),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => match fs::create_dir(&dir) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err.into()),
            },
            Err(err) => return Err(err.into()),
        }
        if dir.canonicalize()? != dir {
            bail!("原生会话目录实际位置发生变化");
        }
    }
    let directory = &dir;
    let path = directory.join(filename);
    if let Ok(meta) = fs::symlink_metadata(&path) {
        if meta.is_file() && !meta.file_type().is_symlink() && fs::read_to_string(&path)? == content
        {
            return Ok(path);
        }
        bail!("保存目标已存在且内容不同，未覆盖原文件");
    }
    let temporary = directory.join(format!("{}.tmp", Uuid::new_v4()));
    let result = (|| -> anyhow::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        // 原子发布且不覆盖同名文件，避免并发重试时 rename 覆盖已有内容。
        if let Err(err) = fs::hard_link(&temporary, &path) {
            if err.kind() != std::io::ErrorKind::AlreadyExists
                || !fs::symlink_metadata(&path)?.is_file()
                || fs::read_to_string(&path)? != content
            {
                return Err(err.into());
            }
        }
        Ok(())
    })();
    let _ = fs::remove_file(&temporary);
    result.context("写入会话文件失败")?;
    Ok(path)
}

fn find_rollout(home: &Path, session_id: &str) -> Option<PathBuf> {
    for root in [home.join("sessions"), home.join("archived_sessions")] {
        if fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
            if let Some(path) = find_rollout_in(&root, session_id) {
                return Some(path);
            }
        }
    }
    None
}

fn find_rollout_in(root: &Path, session_id: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let kind = entry.file_type().ok()?;
        if kind.is_dir() {
            if let Some(found) = find_rollout_in(&path, session_id) {
                return Some(found);
            }
        } else if kind.is_file()
            && crate::codex_rollout_file::is_rollout_file(&path)
            && path
                .file_name()
                .and_then(|value| value.to_str())
                .is_some_and(|name| name.contains(session_id))
        {
            return Some(path);
        }
    }
    None
}

#[cfg(all(test, unix))]
mod boundary_tests {
    use super::*;
    #[test]
    fn aliased_session_directories_cannot_publish_or_discover_another_home() {
        let home = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let filename = "rollout-abcd.jsonl";
        let alien = elsewhere.path().join(filename);
        fs::write(&alien, "unchanged").unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), home.path().join("sessions")).unwrap();
        assert!(find_rollout(home.path(), "abcd").is_none());
        assert!(write_rollout(
            home.path(),
            &home.path().join("sessions"),
            filename,
            "changed"
        )
        .is_err());
        assert_eq!(fs::read_to_string(alien).unwrap(), "unchanged");
    }
}
