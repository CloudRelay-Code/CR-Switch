//! 同卷 RENAME_SWAP 让正式路径始终指向完整 bundle。日志保留到正式路径复验结束。
use super::{
    bundle, check_signature, err, product, running_at, stat, validate_bundle, Bundle, DesktopAppId,
    Result,
};
use super::{read_installation, Installation};
use serde::{Deserialize, Serialize};
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

const JOURNAL: &str = "transaction.json";
const MARKER: &str = ".cr-switch-owned";
const KNOWN: &[&str] = &[
    "next.app",
    "payload.dmg",
    "payload.delta",
    "payload.zip",
    "unzip",
    "BinaryDelta",
    ".journal.tmp",
    JOURNAL,
    MARKER,
];

pub(super) fn move_bundle(from: &Path, to: &Path, exchange: bool) -> Result<()> {
    let from = CString::new(from.as_os_str().as_bytes()).map_err(err)?;
    let to = CString::new(to.as_os_str().as_bytes()).map_err(err)?;
    // 单次系统调用交换目录，首装使用排他 rename 避免覆盖并发出现的文件。
    #[cfg(target_os = "macos")]
    let result = unsafe {
        libc::renamex_np(
            from.as_ptr(),
            to.as_ptr(),
            if exchange {
                libc::RENAME_SWAP
            } else {
                libc::RENAME_EXCL
            },
        )
    };
    // 同一恢复状态机也能用 Linux 的等价原子操作运行文件系统测试。
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            if exchange {
                libc::RENAME_EXCHANGE
            } else {
                libc::RENAME_NOREPLACE
            },
        )
    };
    if result != 0 {
        return Err(format!(
            "无法在同卷提交 bundle：{}",
            io::Error::last_os_error()
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileId {
    volume: u64,
    inode: u64,
}
impl FileId {
    fn at(path: &Path) -> Result<Option<Self>> {
        Ok(stat(path)?.map(|m| Self {
            volume: m.dev(),
            inode: m.ino(),
        }))
    }
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BundleState {
    file: FileId,
    version: String,
    build: Option<String>,
}

impl BundleState {
    pub(super) fn read(path: &Path, info: &Bundle) -> Result<Self> {
        Ok(Self {
            file: FileId::at(path)?.ok_or("bundle 在复核期间消失")?,
            version: info.version.clone(),
            build: info.build.clone(),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    target: String,
    arch: String,
    old: Option<BundleState>,
    new: BundleState,
}

enum Outcome {
    Uncommitted,
    Installed,
    RolledBack(String),
}

// 通过 dev/inode 区分交换前后，即使进程在 syscall 与下一次写日志之间退出也能恢复。
fn settle(
    record: &Record,
    target: &Path,
    next: &Path,
    verify: impl Fn(&Path, &BundleState, bool) -> Result<()>,
    running: impl Fn() -> Result<bool>,
) -> Result<Outcome> {
    let at_target = FileId::at(target)?;
    let at_next = FileId::at(next)?;
    let original = record.old.as_ref().map(|s| s.file);
    if at_next == Some(record.new.file) && at_target != Some(record.new.file) {
        // 尚未发布，或已完成回滚。即使正式位置被其它软件占用也绝不触碰它。
        return Ok(Outcome::Uncommitted);
    }
    if at_target != Some(record.new.file) || (at_next.is_some() && at_next != original) {
        return Err(format!(
            "安装目录在恢复期间被外部更改，已保留备份：{}",
            next.display()
        ));
    }
    let reason = match verify(target, &record.new, true) {
        Ok(()) => return Ok(Outcome::Installed),
        Err(reason) => reason,
    };
    if running()? {
        return Err("app_running".into());
    }
    if let Some(old) = &record.old {
        if at_next != Some(old.file) {
            return Err("无法确认原 bundle 的备份，已保留现场".into());
        }
        verify(next, old, false)?;
    }
    if FileId::at(target)? != Some(record.new.file) || FileId::at(next)? != original {
        return Err("回滚前 bundle 已变化，已保留现场".into());
    }
    // 首装失败仅移回本次提交的 inode，更新失败则交换回原 bundle。
    move_bundle(target, next, record.old.is_some())?;
    if FileId::at(target)? != original || FileId::at(next)? != Some(record.new.file) {
        return Err("回滚后的文件身份异常，已保留现场".into());
    }
    Ok(Outcome::RolledBack(reason))
}

fn finish(id: DesktopAppId, record: &Record, root: &Path, dir: &Path) -> Result<Outcome> {
    let p = product(id);
    if !p.names.contains(&record.target.as_str())
        || !matches!(record.arch.as_str(), "arm64" | "x64")
    {
        return Err("安装日志中的目标不受支持，已保留现场".into());
    }
    let target = root.join(&record.target);
    let next = dir.join("next.app");
    settle(
        record,
        &target,
        &next,
        |path, state, new| {
            if new {
                validate_bundle(
                    id,
                    path,
                    &state.version,
                    state.build.as_deref(),
                    &record.arch,
                )?;
            } else {
                let info = bundle(path)?;
                if info.version != state.version || info.build != state.build {
                    return Err("备份版本与日志不一致".into());
                }
                check_signature(p, path, &info)?;
            }
            Ok(())
        },
        || running_at(p, Some(&target)),
    )
}

fn work_dir(id: DesktopAppId, root: &Path) -> PathBuf {
    let uid = unsafe { libc::geteuid() };
    root.join(format!(".cr-switch-update-{}-{uid}", product(id).channel))
}

const SYSTEM_STORE: &str = "/private/var/db/cr-switch-desktop-updates";

pub(super) fn protected_slots(id: DesktopAppId) -> Vec<(&'static str, PathBuf)> {
    product(id)
        .names
        .iter()
        .map(|&name| {
            (
                name,
                Path::new(SYSTEM_STORE).join(format!("{name}.installing")),
            )
        })
        .collect()
}

fn protected_store(create: bool) -> Result<bool> {
    let store = Path::new(SYSTEM_STORE);
    if !create && stat(store)?.is_none() {
        return Ok(false);
    }
    // /Applications 对 admin 组可能可写。只在系统私有 DB 的物理目录建 root 工区。
    for path in ["/private", "/private/var", "/private/var/db"] {
        let meta = fs::symlink_metadata(path).map_err(err)?;
        if !meta.is_dir() || meta.uid() != 0 || meta.mode() & 0o022 != 0 {
            return Err("系统事务目录的上级路径权限不安全".into());
        }
    }
    if stat(store)?.is_none() {
        if !create {
            return Ok(false);
        }
        if unsafe { libc::geteuid() } != 0 {
            return Err("系统安装需要管理员授权".into());
        }
        fs::create_dir(store).map_err(err)?;
        // 普通账户可检查已知事务目录是否存在，不能创建、改名、查看内部或删除事务。
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(store, fs::Permissions::from_mode(0o755)).map_err(err)?;
        sync_dir(store.parent().ok_or("缺少系统事务父目录")?)?;
    }
    let meta = fs::symlink_metadata(store).map_err(err)?;
    if !meta.is_dir() || meta.uid() != 0 || meta.mode() & 0o022 != 0 || meta.mode() & 0o001 == 0 {
        return Err("系统事务目录的所有者或权限异常".into());
    }
    if meta.dev() != fs::metadata("/Applications").map_err(err)?.dev() {
        return Err("系统事务目录与 /Applications 不在同一卷，请由管理员在所选路径更新".into());
    }
    Ok(true)
}

fn pending_slots(id: DesktopAppId) -> Result<Vec<(&'static str, PathBuf)>> {
    if !protected_store(false)? {
        return Ok(Vec::new());
    }
    let mut pending = Vec::new();
    for (name, slot) in protected_slots(id) {
        if let Some(meta) = stat(&slot)? {
            if !meta.is_dir() || meta.uid() != 0 || meta.mode() & 0o077 != 0 {
                return Err("无法确认系统安装日志的所有者或访问权限".into());
            }
            pending.push((name, slot));
        }
    }
    Ok(pending)
}

pub(super) fn needs_protected_recovery(id: DesktopAppId) -> Result<bool> {
    Ok(!pending_slots(id)?.is_empty())
}

fn lock(root: &Path) -> Result<Option<File>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(root)
        .map_err(err)?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::WouldBlock {
            return Ok(None);
        }
        return Err(format!("无法锁定安装卷：{e}"));
    }
    Ok(Some(file))
}

fn safe_read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .map_err(err)?;
    let meta = file.metadata().map_err(err)?;
    if !meta.is_file() || meta.len() > limit {
        return Err("安装日志无效，已保留现场".into());
    }
    let mut data = Vec::new();
    file.take(limit + 1).read_to_end(&mut data).map_err(err)?;
    if data.len() as u64 > limit {
        return Err("安装日志过大".into());
    }
    Ok(data)
}

fn check_workspace(id: DesktopAppId, dir: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(dir).map_err(err)?;
    if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
        return Err("无法确认安装暂存目录的所有者或权限，已保留目录".into());
    }
    if safe_read(&dir.join(MARKER), 128)? != product(id).bundle_id.as_bytes() {
        return Err("安装暂存目录标记不匹配，已保留目录".into());
    }
    for entry in fs::read_dir(dir).map_err(err)? {
        let entry = entry.map_err(err)?;
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|n| KNOWN.contains(&n))
        {
            return Err(format!("安装暂存目录含未知文件，已保留 {}", dir.display()));
        }
    }
    Ok(())
}

fn sync_dir(path: &Path) -> Result<()> {
    File::open(path).and_then(|f| f.sync_all()).map_err(err)
}

fn cleanup(id: DesktopAppId, dir: &Path) -> Result<()> {
    check_workspace(id, dir)?;
    // 先清私有 payload，再删除 journal 和 marker。中断后可据日志重复执行。
    for name in KNOWN {
        let path = dir.join(name);
        if let Some(meta) = stat(&path)? {
            if meta.is_dir() {
                fs::remove_dir_all(path).map_err(err)?;
            } else {
                fs::remove_file(path).map_err(err)?;
            }
        }
    }
    fs::remove_dir(dir).map_err(err)
}

fn installed_receipt(id: DesktopAppId, root: &Path, name: &str) -> Result<Installation> {
    let p = product(id);
    let path = root.join(name);
    let info = bundle(&path)?;
    check_signature(p, &path, &info)?;
    let receipt = read_installation(p, &path)?.ok_or("恢复后无法识别所选系统应用")?;
    if receipt.version.as_deref() != Some(&info.version) || receipt.build != info.build {
        return Err("恢复后正式安装版本又发生变化".into());
    }
    Ok(receipt)
}

fn recover_locked(
    id: DesktopAppId,
    root: &Path,
    dir: &Path,
    system_name: Option<&str>,
) -> Result<Option<Installation>> {
    let Some(meta) = stat(dir)? else {
        return Ok(None);
    };
    let receipt = || {
        system_name
            .map(|n| installed_receipt(id, root, n))
            .transpose()
    };
    // 上次成功清理可能停在删除 marker 与空目录之间。
    if meta.is_dir()
        && meta.uid() == unsafe { libc::geteuid() }
        && meta.mode() & 0o077 == 0
        && fs::read_dir(dir).map_err(err)?.next().is_none()
    {
        let verified = receipt()?;
        fs::remove_dir(dir).map_err(err)?;
        return Ok(verified);
    }
    check_workspace(id, dir)?;
    if stat(&dir.join(JOURNAL))?.is_some() {
        let bytes = safe_read(&dir.join(JOURNAL), 8192)?;
        let record: Record = serde_json::from_slice(&bytes).map_err(err)?;
        if system_name.is_some_and(|name| name != record.target || record.old.is_none()) {
            return Err("受保护事务与固定的安装目标不匹配，已保留备份".into());
        }
        if let Outcome::RolledBack(reason) = finish(id, &record, root, dir)? {
            log::warn!("macOS desktop bundle restored after interrupted install: {reason}");
        }
        sync_dir(root)?;
        sync_dir(dir)?;
    }
    // journal 尚未发布时，工区 basename 仍精确指出已选择的正式应用。
    let verified = receipt()?;
    cleanup(id, dir)?;
    sync_dir(dir.parent().ok_or("缺少事务父目录")?)?;
    Ok(verified)
}

#[cfg(any(feature = "macos-bundle-helper", test))]
#[allow(dead_code)]
pub(super) fn recover_as_admin(id: DesktopAppId) -> Result<Installation> {
    let root = Path::new("/Applications");
    if unsafe { libc::geteuid() } != 0 {
        return Err("系统恢复需要管理员授权".into());
    }
    let _held = lock(root)?.ok_or("系统安装卷正忙")?;
    let pending = pending_slots(id)?;
    let [(name, slot)] = pending.as_slice() else {
        return Err("无法确定唯一待恢复的系统安装，请刷新状态".into());
    };
    recover_locked(id, root, slot, Some(name))?.ok_or_else(|| "没有待恢复的系统安装".into())
}

pub(super) fn recover(id: DesktopAppId, root: &Path) -> Result<()> {
    if root == Path::new("/Applications") && unsafe { libc::geteuid() } == 0 {
        return Ok(());
    }
    let dir = work_dir(id, root);
    if stat(&dir)?.is_some() {
        if let Some(_held) = lock(root)? {
            recover_locked(id, root, &dir, None)?;
        }
    }
    Ok(())
}

pub(super) struct Work {
    id: DesktopAppId,
    root: PathBuf,
    dir: PathBuf,
    _lock: File,
    preserve: bool,
}

impl Work {
    pub(super) fn begin(id: DesktopAppId, root: &Path) -> Result<Self> {
        if root == Path::new("/Applications") && unsafe { libc::geteuid() } == 0 {
            return Err("请从普通桌面账户启动 CR-Switch，系统安装使用专用授权程序".into());
        }
        let held = lock(root)?.ok_or("此安装卷正在执行另一项安装")?;
        let dir = work_dir(id, root);
        recover_locked(id, root, &dir, None)?;
        Self::create(id, root, dir, held)
    }

    #[cfg(any(feature = "macos-bundle-helper", test))]
    #[allow(dead_code)]
    pub(super) fn begin_protected(id: DesktopAppId, name: &str) -> Result<Self> {
        let root = Path::new("/Applications");
        if unsafe { libc::geteuid() } != 0 {
            return Err("系统安装需要管理员授权".into());
        }
        let held = lock(root)?.ok_or("系统安装卷正忙")?;
        protected_store(true)?;
        if needs_protected_recovery(id)? {
            return Err("该应用已有待恢复的系统安装事务".into());
        }
        let (_, dir) = protected_slots(id)
            .into_iter()
            .find(|(n, _)| *n == name)
            .ok_or("系统安装名称无效")?;
        Self::create(id, root, dir, held)
    }

    fn create(id: DesktopAppId, root: &Path, dir: PathBuf, held: File) -> Result<Self> {
        let storage = dir.parent().ok_or("缺少安装暂存父目录")?;
        let temp = tempfile::Builder::new()
            .prefix(".cr-switch-stage-")
            .tempdir_in(storage)
            .map_err(|e| {
                format!(
                    "无法在 {} 暂存应用，请检查目录写入权限：{e}",
                    root.display()
                )
            })?;
        fs::set_permissions(
            temp.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .map_err(err)?;
        fs::write(temp.path().join(MARKER), product(id).bundle_id).map_err(err)?;
        move_bundle(temp.path(), &dir, false)?;
        let _ = temp.keep();
        sync_dir(storage)?;
        Ok(Self {
            id,
            root: root.to_owned(),
            dir,
            _lock: held,
            preserve: false,
        })
    }
    pub(super) fn path(&self) -> &Path {
        &self.dir
    }
    pub(super) fn next(&self) -> PathBuf {
        self.dir.join("next.app")
    }

    pub(super) fn commit(
        &mut self,
        target: &Path,
        old: Option<BundleState>,
        new: BundleState,
        arch: &str,
    ) -> Result<()> {
        let target_name = target
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("安装路径无效")?;
        if target.parent() != Some(self.root.as_path())
            || !product(self.id).names.contains(&target_name)
        {
            return Err("正式安装路径无效".into());
        }
        let record = Record {
            target: target_name.into(),
            arch: arch.into(),
            old,
            new,
        };
        let next = self.next();
        let original = record.old.as_ref().map(|s| s.file);
        if FileId::at(&next)? != Some(record.new.file) || FileId::at(target)? != original {
            return Err("提交前安装目录已变化，请重新检查".into());
        }
        if record.new.file.volume != fs::metadata(&self.root).map_err(err)?.dev()
            || original.is_some_and(|s| s.volume != record.new.file.volume)
        {
            return Err("暂存区与正式安装位置不在同卷".into());
        }
        let temp = self.dir.join(".journal.tmp");
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temp)
            .map_err(err)?;
        file.write_all(&serde_json::to_vec(&record).map_err(err)?)
            .map_err(err)?;
        file.sync_all().map_err(err)?;
        move_bundle(&temp, &self.dir.join(JOURNAL), false)?;
        sync_dir(&self.dir)?;
        sync_dir(&self.root)?;
        self.preserve = true;
        if let Err(reason) = move_bundle(&next, target, original.is_some()) {
            if FileId::at(&next)? == Some(record.new.file) {
                self.preserve = false;
            }
            return Err(reason);
        }
        // 外部更新器无需遵守本进程的锁。若它抢先放入了其它 bundle，立即原子交换回去。
        if FileId::at(target)? == Some(record.new.file)
            && original.is_some()
            && FileId::at(&next)? != original
        {
            move_bundle(target, &next, true)?;
            self.preserve = false;
            return Err("提交期间目标被其它更新器替换，已恢复其文件".into());
        }
        let outcome = finish(self.id, &record, &self.root, &self.dir)?;
        sync_dir(&self.root)?;
        sync_dir(&self.dir)?;
        self.preserve = false;
        match outcome {
            Outcome::Installed => Ok(()),
            Outcome::RolledBack(reason) => Err(format!("正式路径复验失败，安装已回滚：{reason}")),
            Outcome::Uncommitted => Err("提交未生效，请重新检查".into()),
        }
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        if !self.preserve {
            if let Err(reason) = cleanup(self.id, &self.dir) {
                log::warn!("macOS desktop staging cleanup pending: {reason}");
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(path: &Path, version: &str) -> BundleState {
        fs::create_dir(path).unwrap();
        fs::write(path.join("version"), version).unwrap();
        BundleState {
            file: FileId::at(path).unwrap().unwrap(),
            version: version.into(),
            build: None,
        }
    }

    fn check(path: &Path, state: &BundleState, _: bool) -> Result<()> {
        let version = fs::read_to_string(path.join("version")).map_err(err)?;
        (version == state.version)
            .then_some(())
            .ok_or_else(|| "wrong version".into())
    }

    #[test]
    fn restart_before_exchange_keeps_current_bundle() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("Claude.app");
        let next = root.path().join("next.app");
        let record = Record {
            target: "Claude.app".into(),
            arch: "x64".into(),
            old: Some(bundle(&target, "1")),
            new: bundle(&next, "2"),
        };
        assert!(matches!(
            settle(&record, &target, &next, check, || Ok(false)).unwrap(),
            Outcome::Uncommitted
        ));
        assert_eq!(fs::read_to_string(target.join("version")).unwrap(), "1");
    }

    #[test]
    fn restart_after_exchange_checks_the_new_bundle_and_can_restore_the_old() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("Claude.app");
        let next = root.path().join("next.app");
        let record = Record {
            target: "Claude.app".into(),
            arch: "x64".into(),
            old: Some(bundle(&target, "1")),
            new: bundle(&next, "2"),
        };
        move_bundle(&next, &target, true).unwrap();
        assert!(matches!(
            settle(&record, &target, &next, check, || Ok(false)).unwrap(),
            Outcome::Installed
        ));
        fs::write(target.join("version"), "damaged").unwrap();
        assert!(settle(&record, &target, &next, check, || Ok(true)).is_err());
        assert_eq!(fs::read_to_string(next.join("version")).unwrap(), "1");
        assert!(matches!(
            settle(&record, &target, &next, check, || Ok(false)).unwrap(),
            Outcome::RolledBack(_)
        ));
        assert_eq!(fs::read_to_string(target.join("version")).unwrap(), "1");
    }

    #[test]
    fn replaced_target_keeps_backup_for_recovery_without_touching_other_software() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("Claude.app");
        let next = root.path().join("next.app");
        let record = Record {
            target: "Claude.app".into(),
            arch: "x64".into(),
            old: Some(bundle(&target, "1")),
            new: bundle(&next, "2"),
        };
        move_bundle(&next, &target, true).unwrap();
        fs::rename(&target, root.path().join("elsewhere")).unwrap();
        bundle(&target, "unrelated");
        assert!(settle(&record, &target, &next, check, || Ok(false)).is_err());
        assert_eq!(
            fs::read_to_string(target.join("version")).unwrap(),
            "unrelated"
        );
        assert_eq!(fs::read_to_string(next.join("version")).unwrap(), "1");
    }
}
