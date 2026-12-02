//! 先验证原厂对象，再使用 macOS 原生工具保留 resource fork 和签名元数据。
use super::{checked, err, single_component, stat, Artifact, DesktopAppId, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use icu_normalizer::DecomposingNormalizer;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) const SPARKLE_KEY: &str = "mNfr1v9t63BfgDtlw4C8lRvSY6uMggIXABDOCi3tS6k=";
const BINARY_DELTA_SHA256: &str =
    "5c31312b5dd6bbfa4d3adf79360f0851b9369a72b5facf7f7b4df0906f4fcf67";
const GIB: u64 = 1024 * 1024 * 1024;
const HEADROOM: u64 = GIB / 2;
pub(super) const MAX_EXPANDED: u64 = 8 * GIB;
pub(super) const MAX_ENTRIES: usize = 200_000;
const MAX_PATH: usize = 4096;

pub(super) fn verify_ed25519(key: &str, bytes: &[u8], signature: Option<&str>) -> Result<()> {
    let key = STANDARD.decode(key).map_err(err)?;
    let signature = STANDARD
        .decode(signature.ok_or("缺少 Sparkle Ed25519 签名")?)
        .map_err(err)?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &key)
        .verify(bytes, &signature)
        .map_err(|_| "Sparkle Ed25519 验签失败".into())
}

pub(super) fn free_space(path: &Path) -> Result<u64> {
    let path = CString::new(path.as_os_str().as_bytes()).map_err(err)?;
    let mut fs = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), fs.as_mut_ptr()) } != 0 {
        return Err(err(io::Error::last_os_error()));
    }
    // statvfs 只在成功时初始化结构。使用当前用户可用块数。
    let fs = unsafe { fs.assume_init() };
    #[cfg(target_os = "macos")]
    let blocks = u64::from(fs.f_bavail);
    #[cfg(target_os = "linux")]
    let blocks = fs.f_bavail;
    Ok(blocks.saturating_mul(fs.f_frsize))
}

fn require_space(available: u64, needed: u64) -> Result<()> {
    if available < needed.saturating_add(HEADROOM) {
        return Err(format!(
            "安装卷剩余空间不足，需要至少 {} MiB",
            (needed + HEADROOM).div_ceil(1024 * 1024)
        ));
    }
    Ok(())
}

fn open_regular(path: &Path) -> Result<(File, u64)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(err)?;
    let meta = file.metadata().map_err(err)?;
    if !meta.is_file() {
        return Err("安装对象不是普通文件".into());
    }
    Ok((file, meta.len()))
}

// Sparkle 对完整字节串签名。只映射工作目录中刚刚写完的私有只读副本。
fn with_bytes<T>(file: &File, size: usize, check: impl FnOnce(&[u8]) -> Result<T>) -> Result<T> {
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            size,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            file.as_raw_fd(),
            0,
        )
    };
    if ptr == libc::MAP_FAILED {
        return Err(err(io::Error::last_os_error()));
    }
    struct Mapping(*mut libc::c_void, usize);
    impl Drop for Mapping {
        fn drop(&mut self) {
            unsafe {
                libc::munmap(self.0, self.1);
            }
        }
    }
    let map = Mapping(ptr, size);
    check(unsafe { std::slice::from_raw_parts(map.0.cast(), map.1) })
}

fn delta_failure(e: impl std::fmt::Display) -> String {
    format!("delta_fallback: {e}")
}

pub(super) fn snapshot(
    id: DesktopAppId,
    a: &Artifact,
    path: &Path,
    work: &Path,
    delta: bool,
) -> Result<PathBuf> {
    let (source, _) = open_regular(path)?;
    snapshot_file(id, a, source, work, delta)
}

pub(super) fn snapshot_file(
    id: DesktopAppId,
    a: &Artifact,
    mut source: File,
    work: &Path,
    delta: bool,
) -> Result<PathBuf> {
    let meta = source.metadata().map_err(err)?;
    if !meta.is_file() {
        return Err("安装对象不是普通文件".into());
    }
    let size = meta.len();
    let limit = if delta { GIB / 2 } else { 2 * GIB };
    let mismatch = |reason: &str| {
        if delta {
            delta_failure(reason)
        } else {
            reason.to_owned()
        }
    };
    if size == 0 || size > limit || size != a.size {
        return Err(mismatch("安装对象大小与发行清单不符"));
    }
    let expected = a
        .sha256
        .as_deref()
        .ok_or_else(|| mismatch("缺少安装对象 SHA-256"))?;
    require_space(free_space(work)?, size)?;
    let filename = match (id, delta) {
        (DesktopAppId::ClaudeDesktop, false) => "payload.dmg",
        (DesktopAppId::ChatgptDesktop, false) => "payload.zip",
        (DesktopAppId::ChatgptDesktop, true) => "payload.delta",
        _ => return Err("不支持此差量对象".into()),
    };
    let private = work.join(filename);
    let mut saved = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&private)
        .map_err(err)?;
    let count = io::copy(&mut (&mut source).take(size + 1), &mut saved).map_err(err)?;
    drop(saved);
    if count != size {
        return Err(mismatch("下载文件在复制期间发生变化"));
    }
    let (file, size) = open_regular(&private)?;
    with_bytes(&file, size as usize, |bytes| {
        if format!("{:x}", Sha256::digest(bytes)) != expected {
            return Err(mismatch("安装对象 SHA-256 校验失败"));
        }
        if id == DesktopAppId::ChatgptDesktop {
            verify_ed25519(SPARKLE_KEY, bytes, a.signature.as_deref()).map_err(|e| mismatch(&e))?;
        }
        Ok(())
    })?;
    Ok(private)
}

fn folded(name: &str) -> String {
    DecomposingNormalizer::new_nfd()
        .normalize(&name.to_lowercase())
        .into_owned()
}

fn normalized_name(name: &str) -> Result<String> {
    let name = name.strip_suffix('/').unwrap_or(name);
    if name.len() > MAX_PATH || !name.split('/').all(single_component) {
        return Err("解压条目包含不安全路径".into());
    }
    Ok(folded(name))
}

fn validate_links(names: &HashSet<String>, links: &HashMap<String, String>) -> Result<()> {
    for name in names {
        let mut parent = name.as_str();
        while let Some((prefix, _)) = parent.rsplit_once('/') {
            if links.contains_key(prefix) {
                return Err("解压条目经过符号链接".into());
            }
            parent = prefix;
        }
    }
    for (link, target) in links {
        let mut components: Vec<&str> = link.split('/').collect();
        if components.len() < 2 || !components[0].ends_with(".app") {
            return Err("符号链接不在应用 bundle 内".into());
        }
        components.pop();
        let mut remaining: VecDeque<&str> = target.split('/').collect();
        let mut followed = 0;
        while let Some(part) = remaining.pop_front() {
            match part {
                "." => continue,
                ".." if components.len() > 1 => {
                    components.pop();
                }
                ".." => return Err("符号链接越出应用目录".into()),
                name if single_component(name) => {
                    components.push(name);
                    if let Some(next) = links.get(&components.join("/")) {
                        followed += 1;
                        if followed > 64 {
                            return Err("符号链接链循环或过深".into());
                        }
                        components.pop();
                        for part in next.split('/').rev() {
                            remaining.push_front(part);
                        }
                    }
                }
                _ => return Err("符号链接目标无效".into()),
            }
        }
    }
    Ok(())
}

// 同时核对 native 解包器可读的本地头路径和 Rust ZIP reader 的中央目录路径。
fn check_local_name(file: &mut File, offset: u64, expected: &[u8]) -> Result<()> {
    file.seek(SeekFrom::Start(offset)).map_err(err)?;
    let mut header = [0; 30];
    file.read_exact(&mut header).map_err(err)?;
    let len = u16::from_le_bytes([header[26], header[27]]) as usize;
    if &header[..4] != b"PK\x03\x04" || len != expected.len() || len > MAX_PATH {
        return Err("ZIP 本地头与中央目录不一致".into());
    }
    let mut name = vec![0; len];
    file.read_exact(&mut name).map_err(err)?;
    if name != expected {
        return Err("ZIP 本地头名称与中央目录不一致".into());
    }
    Ok(())
}

// zip-rs 按文件名建立索引。确认中央目录记录数与索引完全对应，原生解包才不会看到额外的同名记录。
fn check_central_count(file: &mut File, start: u64, count: usize) -> Result<()> {
    file.seek(SeekFrom::Start(start)).map_err(err)?;
    for _ in 0..count {
        let mut header = [0; 46];
        file.read_exact(&mut header).map_err(err)?;
        if &header[..4] != b"PK\x01\x02" {
            return Err("ZIP 中央目录记录数量不一致".into());
        }
        let variable = [28, 30, 32]
            .into_iter()
            .map(|i| i64::from(u16::from_le_bytes([header[i], header[i + 1]])))
            .sum();
        file.seek(SeekFrom::Current(variable)).map_err(err)?;
    }
    let mut next = [0; 4];
    file.read_exact(&mut next).map_err(err)?;
    if !matches!(&next, b"PK\x05\x06" | b"PK\x06\x06") {
        return Err("ZIP 有重复或额外的中央目录记录".into());
    }
    Ok(())
}

pub(super) fn preflight_zip(path: &Path, available: u64) -> Result<()> {
    let (file, size) = open_regular(path)?;
    if size == 0 || size > 2 * GIB {
        return Err("ZIP 大小超过范围".into());
    }
    let mut headers = File::open(path).map_err(err)?;
    let mut archive = zip::ZipArchive::new(file).map_err(err)?;
    if archive.is_empty() || archive.len() > MAX_ENTRIES {
        return Err("ZIP 条目数超出范围".into());
    }
    check_central_count(
        &mut headers,
        archive.central_directory_start(),
        archive.len(),
    )?;
    let mut names = HashSet::new();
    let mut links = HashMap::new();
    let mut total = 0;
    let budget = MAX_EXPANDED.min(available.saturating_sub(HEADROOM));
    for i in 0..archive.len() {
        let mut item = archive.by_index(i).map_err(err)?;
        check_local_name(&mut headers, item.header_start(), item.name_raw())?;
        let raw = std::str::from_utf8(item.name_raw()).map_err(err)?;
        let key = normalized_name(raw)?;
        if !names.insert(key.clone()) {
            return Err("ZIP 条目路径重复".into());
        }
        let remaining = budget - total;
        let declared = item.size();
        if declared > remaining {
            return Err("ZIP 展开大小超过限制或安装卷剩余空间".into());
        }
        if let Some(mode) = item.unix_mode() {
            if !matches!(mode & 0o170000, 0 | 0o100000 | 0o040000 | 0o120000) {
                return Err("ZIP 包含不支持的特殊文件".into());
            }
        }
        let actual = if item.is_symlink() {
            if declared == 0 || declared > MAX_PATH as u64 {
                return Err("ZIP 符号链接长度无效".into());
            }
            let mut target = String::new();
            (&mut item)
                .take(MAX_PATH as u64 + 1)
                .read_to_string(&mut target)
                .map_err(err)?;
            let length = target.len() as u64;
            links.insert(key, folded(&target));
            length
        } else {
            io::copy(&mut (&mut item).take(remaining + 1), &mut io::sink()).map_err(err)?
        };
        if actual != declared || actual > remaining {
            return Err("ZIP 实际解压长度与中央目录不符".into());
        }
        total += actual;
    }
    if total == 0 {
        return Err("ZIP 内容为空".into());
    }
    validate_links(&names, &links)?;
    require_space(available, total)
}

pub(super) fn tree_size(app: &Path) -> Result<u64> {
    if !stat(app)?.is_some_and(|m| m.is_dir()) {
        return Err("安装包缺少实际 bundle 目录".into());
    }
    let mut queue = vec![app.to_owned()];
    let mut names = HashSet::new();
    let mut links = HashMap::new();
    let mut size = 0_u64;
    while let Some(dir) = queue.pop() {
        for item in fs::read_dir(dir).map_err(err)? {
            let path = item.map_err(err)?.path();
            let relative = path
                .strip_prefix(app)
                .map_err(err)?
                .to_str()
                .ok_or("bundle 内容路径无效")?;
            let key = normalized_name(&format!("staged.app/{relative}"))?;
            if !names.insert(key.clone()) || names.len() > MAX_ENTRIES {
                return Err("bundle 条目重复或过多".into());
            }
            let metadata = fs::symlink_metadata(&path).map_err(err)?;
            if metadata.is_dir() {
                queue.push(path);
            } else if metadata.is_file() {
                size = size.checked_add(metadata.len()).ok_or("bundle 大小溢出")?;
            } else if metadata.is_symlink() {
                let target = fs::read_link(path).map_err(err)?;
                let target = target
                    .to_str()
                    .filter(|t| t.len() <= MAX_PATH)
                    .ok_or("bundle 符号链接目标无效")?;
                links.insert(key, folded(target));
            } else {
                return Err("bundle 包含特殊文件".into());
            }
            if size > MAX_EXPANDED {
                return Err("bundle 展开后超过大小限制".into());
            }
        }
    }
    if size == 0 {
        return Err("bundle 内容为空".into());
    }
    validate_links(&names, &links)?;
    Ok(size)
}

fn single_app(root: &Path) -> Result<PathBuf> {
    let mut app = None;
    for item in fs::read_dir(root).map_err(err)? {
        let item = item.map_err(err)?;
        let path = item.path();
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("app"))
        {
            if !item.file_type().map_err(err)?.is_dir() || app.is_some() {
                return Err("安装包必须含唯一的顶层 .app 目录".into());
            }
            app = Some(path);
        }
    }
    app.ok_or_else(|| "安装包缺少顶层 .app 目录".into())
}

pub(super) fn from_zip(object: &Path, work: &Path, out: &Path) -> Result<()> {
    preflight_zip(object, free_space(work)?)?;
    let expand = work.join("unzip");
    fs::create_dir(&expand).map_err(err)?;
    checked(
        Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(object)
            .arg(&expand),
    )?;
    let app = single_app(&expand)?;
    fs::rename(app, out).map_err(err)
}

struct Mount {
    path: PathBuf,
    attached: bool,
    device: Option<PathBuf>,
}

impl Mount {
    fn detach(&mut self) -> Result<()> {
        if self.attached {
            checked(
                Command::new("/usr/bin/hdiutil")
                    .arg("detach")
                    .arg(self.device.as_deref().unwrap_or(&self.path)),
            )?;
            self.attached = false;
        }
        Ok(())
    }
}
impl Drop for Mount {
    fn drop(&mut self) {
        let _ = self.detach();
        // 若卸载失败只保留挂载点，绝不递归删除挂载内容。
        let _ = fs::remove_dir(&self.path);
    }
}

pub(super) fn from_dmg(object: &Path, work: &Path, out: &Path) -> Result<()> {
    let path = tempfile::Builder::new()
        .prefix("cr-switch-dmg-")
        .tempdir()
        .map_err(err)?
        .keep();
    let mut mount = Mount {
        path,
        attached: true,
        device: None,
    };
    let result = checked(
        Command::new("/usr/bin/hdiutil")
            .args([
                "attach",
                "-readonly",
                "-nobrowse",
                "-noautoopen",
                "-plist",
                "-mountpoint",
            ])
            .arg(&mount.path)
            .arg(object),
    )?;
    let info = plist::Value::from_reader(io::Cursor::new(result.stdout)).map_err(err)?;
    let entities = info
        .as_dictionary()
        .and_then(|d| d.get("system-entities"))
        .and_then(plist::Value::as_array)
        .ok_or("无效的 DMG 挂载结果")?;
    mount.device = entities
        .iter()
        .filter_map(|v| v.as_dictionary()?.get("dev-entry")?.as_string())
        .find(|dev| {
            dev.strip_prefix("/dev/disk")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
        })
        .map(PathBuf::from);
    let mounts: Vec<_> = entities
        .iter()
        .filter_map(|v| v.as_dictionary()?.get("mount-point")?.as_string())
        .collect();
    if mounts.len() != 1
        || fs::canonicalize(mounts[0]).map_err(err)?
            != fs::canonicalize(&mount.path).map_err(err)?
    {
        return Err("DMG 未挂载到独立暂存目录".into());
    }
    let app = single_app(&mount.path)?;
    require_space(free_space(work)?, tree_size(&app)?)?;
    checked(Command::new("/usr/bin/ditto").arg(&app).arg(out))?;
    mount.detach()
}

pub(super) fn apply_delta(resources: &Path, basis: &Path, out: &Path, patch: &Path) -> Result<()> {
    // 用原厂、已核完摘要的副本运行。打包签名会改变原始字节，CI 将重签后的摘要编译进主程序。
    let helper_dir = resources.join("desktop-apps");
    if !stat(&helper_dir)?.is_some_and(|m| m.is_dir()) {
        return Err(delta_failure("缺少 Sparkle BinaryDelta"));
    }
    let helper = helper_dir.join("BinaryDelta");
    let (source, size) = open_regular(&helper).map_err(delta_failure)?;
    if size == 0 || size > 16 * 1024 * 1024 {
        return Err(delta_failure("BinaryDelta 大小无效"));
    }
    let work = out.parent().ok_or("差量缺少暂存目录")?;
    require_space(free_space(work)?, tree_size(basis)?)?;
    let copy = work.join("BinaryDelta");
    let mut cmd = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o700)
        .open(&copy)
        .map_err(err)?;
    let count = io::copy(&mut source.take(size + 1), &mut cmd).map_err(err)?;
    drop(cmd);
    let expected = option_env!("CR_SWITCH_BINARY_DELTA_SHA256").unwrap_or(BINARY_DELTA_SHA256);
    let bytes = fs::read(&copy).map_err(err)?;
    if count != size || format!("{:x}", Sha256::digest(bytes)) != expected {
        return Err(delta_failure("BinaryDelta SHA-256 不匹配"));
    }
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o700)).map_err(err)?;
    checked(
        Command::new(copy)
            .arg("apply")
            .arg(basis)
            .arg(out)
            .arg(patch),
    )
    .map_err(delta_failure)?;
    Ok(())
}
