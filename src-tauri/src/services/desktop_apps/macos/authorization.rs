//! 受保护的系统安装只通过已签名、摘要编译在主程序内的专用 helper 提交。
use super::{
    checked, err, product, stat, transaction::BundleState, Artifact, DesktopAppId, Installation,
    Release, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Job {
    id: DesktopAppId,
    target: String,
    source: PathBuf,
    old: BundleState,
    version: String,
    build: Option<String>,
    minimum_os: Option<String>,
    arch: String,
    delta: bool,
    size: u64,
    sha256: String,
    signature: Option<String>,
}

fn valid_paths(id: DesktopAppId, target: &str, source: &Path) -> bool {
    product(id).names.contains(&target)
        && source.parent() == Some(Path::new("/private/tmp"))
        && source
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("cr-switch-desktop-"))
            .is_some_and(|suffix| {
                !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_alphanumeric())
            })
}

impl Job {
    pub(super) fn new(
        id: DesktopAppId,
        installed: (&Installation, BundleState),
        release: &Release,
        artifact: &Artifact,
        staging: &Path,
        arch: &str,
        delta: bool,
    ) -> Result<Self> {
        let path = Path::new(&installed.0.location);
        let target = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("系统安装名称无效")?;
        if path.parent() != Some(Path::new("/Applications")) || !valid_paths(id, target, staging) {
            return Err("系统授权只支持选定的 /Applications 应用".into());
        }
        Ok(Self {
            id,
            target: target.to_owned(),
            source: staging.to_owned(),
            old: installed.1,
            version: release.version.clone(),
            build: release.build.clone(),
            minimum_os: release.minimum_os.clone(),
            arch: arch.to_owned(),
            delta,
            size: artifact.size,
            sha256: artifact.sha256.clone().ok_or("缺少安装对象摘要")?,
            signature: artifact.signature.clone(),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(
    tag = "action",
    content = "data",
    deny_unknown_fields,
    rename_all = "camelCase"
)]
enum Request {
    Update(Box<Job>),
    Recover(DesktopAppId),
}

const AUTHORIZATION: &str = r#"on run argv
    set cmd to "/bin/sh -c " & quoted form of (item 1 of argv) & " cr-switch " & quoted form of (item 2 of argv) & " " & quoted form of (item 3 of argv) & " " & quoted form of (item 4 of argv)
    try
        return do shell script cmd with administrator privileges
    on error messageText number errorNumber
        if errorNumber is -128 or errorNumber is -60006 then error "cr_switch_auth_cancelled" number errorNumber
        error messageText number errorNumber
    end try
end run"#;

// 参数由 AppleScript 的 quoted form 单独传递。所有系统工具均使用绝对路径；宿主 GUI 不获得 root。
const BOOTSTRAP: &str = r#"set -eu
umask 077
d=$(/usr/bin/mktemp -d /private/var/root/.cr-switch-bundle-helper.XXXXXXXX)
trap '/bin/rm -rf "$d"' EXIT
/bin/dd if="$1" of="$d/commit" bs=1048576 count=128 2>/dev/null
hash=$(/usr/bin/shasum -a 256 "$d/commit")
test "${hash%% *}" = "$2"
/bin/chmod 0500 "$d/commit"
/usr/bin/codesign --verify --strict "$d/commit"
/usr/bin/env -i HOME=/var/root PATH=/usr/bin:/bin:/usr/sbin:/sbin "$d/commit" "$3"
"#;

pub(super) fn prompt_error(e: String) -> String {
    if e.contains("cr_switch_auth_cancelled") {
        return "cancelled".into();
    }
    if e.contains("app_running") {
        return "app_running".into();
    }
    format!("系统原位更新未完成：{e}。请确认管理员授权后重试。")
}

pub(super) fn submit(resources: &Path, job: Job) -> Result<()> {
    dispatch(resources, Request::Update(Box::new(job))).map(|_| ())
}

pub(super) fn recover(id: DesktopAppId, resources: &Path) -> Result<Installation> {
    let bytes = dispatch(resources, Request::Recover(id))?;
    let receipt: Installation = serde_json::from_slice(&bytes).map_err(err)?;
    let path = Path::new(&receipt.location);
    if receipt.channel != product(id).channel
        || receipt.id != receipt.location
        || path.parent() != Some(Path::new("/Applications"))
        || !path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| product(id).names.contains(&n))
    {
        return Err("系统恢复结果与目标应用不一致".into());
    }
    Ok(receipt)
}

fn dispatch(resources: &Path, request: Request) -> Result<Vec<u8>> {
    let missing = "此安装需要管理员授权。当前构建缺少经验证的系统更新 helper，请使用完整 CR-Switch macOS 安装包重试，或交由管理员在所选原路径更新。";
    let expected = option_env!("CR_SWITCH_BUNDLE_COMMIT_SHA256").ok_or(missing)?;
    let dir = resources.join("desktop-apps");
    let path = dir.join("BundleCommit");
    if !stat(&dir)?.is_some_and(|m| m.is_dir())
        || !stat(&path)?.is_some_and(|m| m.is_file() && m.len() < 128 * 1024 * 1024)
        || format!(
            "{:x}",
            Sha256::digest(fs::read(&path).map_err(|_| missing)?)
        ) != expected
    {
        return Err(missing.into());
    }
    let job = serde_json::to_string(&request).map_err(err)?;
    let result = checked(
        Command::new("/usr/bin/osascript")
            .args(["-e", AUTHORIZATION, BOOTSTRAP])
            .arg(path)
            .arg(expected)
            .arg(job),
    );
    result.map(|out| out.stdout).map_err(prompt_error)
}

#[cfg(any(feature = "macos-bundle-helper", test))]
mod helper {
    #![allow(dead_code)]

    use super::super::{
        archive, bundle, check_signature, compare, compatible, host_for_install, read_installation,
        running_at, single_component, transaction, validate_bundle,
    };
    use super::*;
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    #[cfg(target_os = "macos")]
    use std::os::unix::io::AsRawFd;

    pub(super) enum Reader {
        User {
            uid: libc::uid_t,
            gid: libc::gid_t,
        },
        #[cfg(test)]
        Current,
    }

    impl Reader {
        fn console() -> Result<Self> {
            if unsafe { libc::geteuid() } != 0 {
                return Err("系统安装需要管理员授权".into());
            }
            let uid = fs::metadata("/dev/console").map_err(err)?.uid();
            if uid == 0 {
                return Err("没有活动的普通 macOS 桌面账户".into());
            }
            // 这是单线程 CLI，用户权限仅用于打开源文件，永远不加载用户代码。
            let account = unsafe { libc::getpwuid(uid) };
            if account.is_null() {
                return Err("无法识别当前 macOS 桌面账户".into());
            }
            let gid = unsafe { (*account).pw_gid };
            if unsafe { libc::setgroups(0, std::ptr::null()) } != 0 {
                return Err(err(io::Error::last_os_error()));
            }
            Ok(Self::User { uid, gid })
        }

        fn credentials(&self) -> Option<(libc::uid_t, libc::gid_t)> {
            match self {
                Self::User { uid, gid } => Some((*uid, *gid)),
                #[cfg(test)]
                Self::Current => None,
            }
        }

        fn read<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
            let Some((uid, gid)) = self.credentials() else {
                return action();
            };
            let old_gid = unsafe { libc::getegid() };
            if unsafe { libc::setegid(gid) } != 0 || unsafe { libc::seteuid(uid) } != 0 {
                return Err("无法以当前桌面账户权限读取暂存文件".into());
            }
            let result = action();
            if unsafe { libc::seteuid(0) } != 0 || unsafe { libc::setegid(old_gid) } != 0 {
                // 进程仅服务一次授权，失去身份后绝不能继续提交或清理工作区。
                std::process::exit(1);
            }
            result
        }

        fn open(&self, path: &Path, directory: bool) -> Result<File> {
            self.read(|| {
                let flags = libc::O_NOFOLLOW
                    | libc::O_NONBLOCK
                    | if directory { libc::O_DIRECTORY } else { 0 };
                let file = OpenOptions::new()
                    .read(true)
                    .custom_flags(flags)
                    .open(path)
                    .map_err(err)?;
                let meta = file.metadata().map_err(err)?;
                if !(if directory {
                    meta.is_dir()
                } else {
                    meta.is_file()
                }) {
                    return Err("暂存内容类型已变化".into());
                }
                Ok(file)
            })
        }
    }

    // 只复制 bundle 的 Finder/资源叉、隔离和代码签名属性，不继承 ACL 或特权文件位。
    #[cfg(target_os = "macos")]
    fn copy_xattrs(src: &File, dst: &File, budget: &mut u64) -> Result<()> {
        use std::ffi::CString;
        let from = src.as_raw_fd();
        let to = dst.as_raw_fd();
        let mut list = vec![0u8; 64 * 1024];
        let n = unsafe { libc::flistxattr(from, list.as_mut_ptr().cast(), list.len(), 0) };
        if n < 0 {
            return Err(err(io::Error::last_os_error()));
        }
        for raw in list[..n as usize].split(|&c| c == 0) {
            if !matches!(
                raw,
                b"com.apple.ResourceFork" | b"com.apple.FinderInfo" | b"com.apple.quarantine"
            ) && !raw.starts_with(b"com.apple.cs.")
            {
                continue;
            }
            let name = CString::new(raw).map_err(err)?;
            let len =
                unsafe { libc::fgetxattr(from, name.as_ptr(), std::ptr::null_mut(), 0, 0, 0) };
            if !(0..=64 * 1024 * 1024).contains(&len) || len as u64 > *budget {
                return Err("bundle 扩展属性大小超限".into());
            }
            let mut data = vec![0u8; len as usize];
            let got = unsafe {
                libc::fgetxattr(
                    from,
                    name.as_ptr(),
                    data.as_mut_ptr().cast(),
                    data.len(),
                    0,
                    0,
                )
            };
            if got != len {
                return Err("bundle 扩展属性在复制时发生变化".into());
            }
            if unsafe { libc::fsetxattr(to, name.as_ptr(), data.as_ptr().cast(), data.len(), 0, 0) }
                != 0
            {
                return Err(err(io::Error::last_os_error()));
            }
            *budget -= len as u64;
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    fn copy_xattrs(_: &File, _: &File, _: &mut u64) -> Result<()> {
        Ok(())
    }

    pub(super) fn copy_bundle(src: &Path, dst: &Path, user: &Reader) -> Result<()> {
        let mut todo = vec![(src.to_owned(), dst.to_owned())];
        let mut symlinks = Vec::new();
        let mut count = 0;
        let mut budget = archive::MAX_EXPANDED.min(
            archive::free_space(dst.parent().ok_or("缺少系统工作区")?)?
                .saturating_sub(512 * 1024 * 1024),
        );
        while let Some((from, to)) = todo.pop() {
            let input = user.open(&from, true)?;
            fs::create_dir(&to).map_err(err)?;
            fs::set_permissions(&to, fs::Permissions::from_mode(0o755)).map_err(err)?;
            copy_xattrs(&input, &File::open(&to).map_err(err)?, &mut budget)?;
            let children = user.read(|| {
                let mut items = Vec::new();
                for entry in fs::read_dir(&from).map_err(err)? {
                    let entry = entry.map_err(err)?;
                    let name = entry.file_name();
                    if !name.to_str().is_some_and(single_component)
                        || count + items.len() >= archive::MAX_ENTRIES
                    {
                        return Err("bundle 条目数或名称无效".into());
                    }
                    items.push((name, entry.file_type().map_err(err)?));
                }
                Ok(items)
            })?;
            count += children.len();
            for (name, kind) in children {
                let from = from.join(&name);
                let to = to.join(name);
                if kind.is_dir() {
                    todo.push((from, to));
                } else if kind.is_symlink() {
                    symlinks.push((user.read(|| fs::read_link(&from).map_err(err))?, to));
                } else if kind.is_file() {
                    let mut input = user.open(&from, false)?;
                    let meta = input.metadata().map_err(err)?;
                    let size = meta.len();
                    if size > budget {
                        return Err("bundle 超出安装卷可用空间".into());
                    }
                    let mut output = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&to)
                        .map_err(err)?;
                    if io::copy(&mut (&mut input).take(size + 1), &mut output).map_err(err)? != size
                    {
                        return Err("暂存内容在复制时发生变化".into());
                    }
                    budget -= size;
                    copy_xattrs(&input, &output, &mut budget)?;
                    let mode = if meta.mode() & 0o111 != 0 {
                        0o755
                    } else {
                        0o644
                    };
                    fs::set_permissions(to, fs::Permissions::from_mode(mode)).map_err(err)?;
                } else {
                    return Err("暂存 bundle 含特殊文件".into());
                }
            }
        }
        // 只有所有普通文件均已独占创建后才放下链接，整个复制过程不会通过链接写数据。
        for (target, path) in symlinks {
            std::os::unix::fs::symlink(target, path).map_err(err)?;
        }
        archive::tree_size(dst)?;
        Ok(())
    }

    pub(crate) fn run() -> Result<()> {
        let mut args = std::env::args().skip(1);
        let value = args
            .next()
            .filter(|v| v.len() <= 8192)
            .ok_or("授权请求无效")?;
        if args.next().is_some() {
            return Err("授权请求含多余参数".into());
        }
        if unsafe { libc::geteuid() } != 0 {
            return Err("系统操作需要管理员授权".into());
        }
        let request: Request = serde_json::from_str(&value).map_err(err)?;
        let job = match request {
            Request::Update(job) => *job,
            Request::Recover(id) => {
                let installed = transaction::recover_as_admin(id)?;
                println!("{}", serde_json::to_string(&installed).map_err(err)?);
                return Ok(());
            }
        };
        if !valid_paths(job.id, &job.target, &job.source)
            || !matches!(job.arch.as_str(), "arm64" | "x64")
            || (job.delta && job.id != DesktopAppId::ChatgptDesktop)
        {
            return Err("授权目标或架构无效".into());
        }
        let user = Reader::console()?;
        let (uid, _) = user.credentials().ok_or("缺少当前桌面账户")?;
        let meta = user.read(|| fs::symlink_metadata(&job.source).map_err(err))?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
            return Err("无法确认用户的私有暂存目录".into());
        }
        compatible(job.minimum_os.as_deref())?;
        let id = job.id;
        let p = product(id);
        let root = Path::new("/Applications");
        let target = root.join(&job.target);
        let mut work = transaction::Work::begin_protected(id, &job.target)?;
        let prior = read_installation(p, &target)?.ok_or("所选系统安装不再存在")?;
        let old_info = bundle(&target)?;
        let old = BundleState::read(&target, &old_info)?;
        if old != job.old || host_for_install(id, Some(&prior))?.arch != job.arch {
            return Err("系统安装在授权期间已变化".into());
        }
        let filename = match (id, job.delta) {
            (DesktopAppId::ChatgptDesktop, true) => "payload.delta",
            (DesktopAppId::ChatgptDesktop, false) => "payload.zip",
            (DesktopAppId::ClaudeDesktop, false) => "payload.dmg",
            _ => return Err("不支持的原厂对象".into()),
        };
        let artifact = Artifact {
            url: String::new(),
            filename: filename.into(),
            size: job.size,
            sha256: Some(job.sha256),
            signature: job.signature,
        };
        let release = Release {
            version: job.version,
            build: job.build,
            minimum_os: job.minimum_os,
            artifact,
            deltas: Vec::new(),
        };
        if compare(id, &prior, &release)? != std::cmp::Ordering::Less {
            return Err("系统安装已是相同或更高版本".into());
        }
        check_signature(p, &target, &old_info)?;
        if user.read(|| running_at(p, Some(&target)))? {
            return Err("app_running".into());
        }
        // 原始 DMG/ZIP/patch 在 root 私有目录重新核摘要，OpenAI 对象也重新核原厂 Ed25519。
        let object = user.open(&job.source.join(filename), false)?;
        archive::snapshot_file(id, &release.artifact, object, work.path(), job.delta)
            .map_err(|e| format!("系统安装对象复验失败：{e}"))?;
        let next = work.next();
        copy_bundle(&job.source.join("next.app"), &next, &user)?;
        let new_info = validate_bundle(
            id,
            &next,
            &release.version,
            release.build.as_deref(),
            &job.arch,
        )?;
        let new = BundleState::read(&next, &new_info)?;
        if read_installation(p, &target)?.as_ref() != Some(&prior) {
            return Err("系统安装已变化".into());
        }
        if user.read(|| running_at(p, Some(&target)))? {
            return Err("app_running".into());
        }
        work.commit(&target, Some(old), new, &job.arch)
    }
}

#[cfg(all(target_os = "macos", feature = "macos-bundle-helper"))]
pub(crate) use helper::run as macos_bundle_commit_helper;

#[cfg(test)]
use helper::{copy_bundle, Reader};
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    #[test]
    fn authorization_only_accepts_known_system_bundles_and_private_source() {
        assert!(valid_paths(
            DesktopAppId::ClaudeDesktop,
            "Claude.app",
            Path::new("/private/tmp/cr-switch-desktop-abc123")
        ));
        assert!(!valid_paths(
            DesktopAppId::ClaudeDesktop,
            "Codex.app",
            Path::new("/private/tmp/cr-switch-desktop-abc123")
        ));
        assert!(!valid_paths(
            DesktopAppId::ChatgptDesktop,
            "../ChatGPT.app",
            Path::new("/private/tmp/cr-switch-desktop-abc123")
        ));
        assert!(!valid_paths(
            DesktopAppId::ChatgptDesktop,
            "ChatGPT.app",
            Path::new("/tmp/user-supplied")
        ));
    }

    #[test]
    fn transfer_copies_files_and_links_with_independent_ownership_and_no_setuid() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("source.app");
        let out = temp.path().join("next.app");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("program"), b"original").unwrap();
        fs::set_permissions(src.join("program"), fs::Permissions::from_mode(0o4755)).unwrap();
        std::os::unix::fs::symlink("program", src.join("link")).unwrap();
        copy_bundle(&src, &out, &Reader::Current).unwrap();
        assert_eq!(
            fs::read_link(out.join("link")).unwrap(),
            Path::new("program")
        );
        assert_eq!(
            fs::metadata(out.join("program")).unwrap().mode() & 0o7777,
            0o755
        );
        fs::write(src.join("program"), b"changed").unwrap();
        assert_eq!(fs::read(out.join("program")).unwrap(), b"original");
    }

    #[test]
    fn transfer_rejects_a_link_leaving_the_bundle() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("source.app");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("payload"), b"file").unwrap();
        std::os::unix::fs::symlink("../other", src.join("link")).unwrap();
        assert!(copy_bundle(&src, &temp.path().join("next.app"), &Reader::Current).is_err());
    }
}
