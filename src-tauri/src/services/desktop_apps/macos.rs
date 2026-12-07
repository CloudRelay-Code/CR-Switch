//! 安装镜像交付的原厂 bundle。下载、退出等待和同版本全包回退由共用操作层负责。
#[path = "macos/archive.rs"]
mod archive;
#[path = "macos/native.rs"]
mod native;
pub(crate) use native::{codex_native_close, codex_native_open, codex_native_probe};
#[path = "macos/transaction.rs"]
mod transaction;

#[path = "macos/authorization.rs"]
mod authorization;

#[cfg(all(target_os = "macos", feature = "macos-bundle-helper"))]
pub(crate) use authorization::macos_bundle_commit_helper;
pub(super) fn needs_protected_recovery(id: DesktopAppId) -> Result<bool> {
    transaction::needs_protected_recovery(id)
}
pub(super) fn recover_protected(id: DesktopAppId, resources: &Path) -> Result<Installation> {
    authorization::recover(id, resources)
}

use super::{Artifact, DesktopAppId, Host, Installation, Release};
use plist::{Dictionary, Value};
use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};

type Result<T> = std::result::Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Clone, Copy)]
struct Product {
    bundle_id: &'static str,
    team_id: &'static str,
    channel: &'static str,
    names: &'static [&'static str],
}

fn product(id: DesktopAppId) -> Product {
    match id {
        DesktopAppId::ClaudeDesktop => Product {
            bundle_id: "com.anthropic.claudefordesktop",
            team_id: "Q6L2SF6YDW",
            channel: "claude-direct",
            names: &["Claude.app"],
        },
        DesktopAppId::ChatgptDesktop => Product {
            bundle_id: "com.openai.codex",
            team_id: "2DC432GLL2",
            channel: "codex-stable",
            names: &["ChatGPT.app", "Codex.app"],
        },
    }
}

impl Product {
    fn matches(self, plist_id: &str, signature_id: &str, team: &str) -> bool {
        plist_id == self.bundle_id && signature_id == self.bundle_id && team == self.team_id
    }
}

fn checked(cmd: &mut Command) -> Result<Output> {
    let output = cmd
        .output()
        .map_err(|e| format!("{:?}: {e}", cmd.get_program()))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail: String = detail.trim().chars().take(400).collect();
        return Err(format!(
            "{:?} ({}): {detail}",
            cmd.get_program(),
            output.status
        ));
    }
    Ok(output)
}

fn roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("/Applications")];
    if let Some(home) = dirs::home_dir() {
        roots.push(home.join("Applications"));
    }
    roots
}

fn stat(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn single_component(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['/', '\\', ':', '\0'])
        && !name.chars().any(char::is_control)
        && matches!(
            Path::new(name).components().next(),
            Some(Component::Normal(_))
        )
}

struct Bundle {
    id: String,
    version: String,
    build: Option<String>,
    executable: PathBuf,
    minimum_os: Option<String>,
    minimum_by_arch: Option<Dictionary>,
}

fn bundle_dictionary(path: &Path) -> Result<Dictionary> {
    if !stat(path)?.is_some_and(|m| m.is_dir()) {
        return Err(format!("应用路径不是目录：{}", path.display()));
    }
    let contents = path.join("Contents");
    let info = contents.join("Info.plist");
    if !stat(&contents)?.is_some_and(|m| m.is_dir())
        || !stat(&info)?.is_some_and(|m| m.is_file() && m.len() <= 4 * 1024 * 1024)
    {
        return Err("应用缺少有效的 Contents/Info.plist".into());
    }
    Value::from_file(&info)
        .map_err(err)?
        .into_dictionary()
        .ok_or_else(|| "Info.plist 根元素无效".into())
}

fn bundle(path: &Path) -> Result<Bundle> {
    bundle_info(path, &bundle_dictionary(path)?)
}

fn bundle_info(path: &Path, dict: &Dictionary) -> Result<Bundle> {
    let field = |key: &str| {
        dict.get(key)
            .and_then(Value::as_string)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("Info.plist 缺少 {key}"))
    };
    let name = field("CFBundleExecutable")?;
    if !single_component(&name) {
        return Err("CFBundleExecutable 路径无效".into());
    }
    let executable = path.join("Contents/MacOS").join(name);
    if !executable
        .canonicalize()
        .map_err(err)?
        .starts_with(path.canonicalize().map_err(err)?)
        || !executable.is_file()
    {
        return Err("主程序不在应用 bundle 内".into());
    }
    Ok(Bundle {
        id: field("CFBundleIdentifier")?,
        version: field("CFBundleShortVersionString")?,
        build: dict.get("CFBundleVersion").and_then(|v| {
            v.as_string()
                .map(str::to_owned)
                .or_else(|| v.as_unsigned_integer().map(|n| n.to_string()))
        }),
        minimum_os: dict
            .get("LSMinimumSystemVersion")
            .and_then(Value::as_string)
            .map(str::to_owned),
        minimum_by_arch: dict
            .get("LSMinimumSystemVersionByArchitecture")
            .and_then(Value::as_dictionary)
            .cloned(),
        executable,
    })
}

fn check_publisher(p: Product, path: &Path, info: &Bundle) -> Result<()> {
    let details = checked(
        Command::new("/usr/bin/codesign")
            .args(["-dv", "--verbose=2"])
            .arg(path),
    )?;
    let text = String::from_utf8_lossy(&details.stderr);
    let get = |prefix| {
        text.lines()
            .find_map(|line| line.strip_prefix(prefix))
            .unwrap_or("")
    };
    if !p.matches(&info.id, get("Identifier="), get("TeamIdentifier=")) {
        return Err(format!(
            "bundle 身份或 Apple 签名 Team 不匹配，预期 {} ({})",
            p.bundle_id, p.team_id
        ));
    }
    Ok(())
}

fn check_signature(p: Product, path: &Path, info: &Bundle) -> Result<()> {
    check_publisher(p, path, info)?;
    checked(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict", "--all-architectures"])
            .arg(path),
    )?;
    // 将顶层 bundle 的每个架构都绑定到厂商 Developer ID（嵌套框架可以有自己的标识）。
    let requirement = format!(
        "=anchor apple generic and identifier \"{}\" and certificate leaf[subject.OU] = \"{}\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists",
        p.bundle_id, p.team_id
    );
    checked(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "--all-architectures", "-R"])
            .arg(requirement)
            .arg(path),
    )?;
    let mut gate = Command::new("/usr/sbin/spctl");
    gate.args(["--assess", "--type", "execute"]).arg(path);
    // 含数千文件的 Electron bundle 可能超过 GUI 进程默认软限额。只调整 Gatekeeper 子进程。
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } == 0 {
        let desired = 32768.min(limit.rlim_max);
        if limit.rlim_cur < desired {
            limit.rlim_cur = desired;
            unsafe {
                gate.pre_exec(move || {
                    libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
                    Ok(())
                });
            }
        }
    }
    checked(&mut gate)?;
    Ok(())
}

fn read_installation(p: Product, path: &Path) -> Result<Option<Installation>> {
    if !stat(path)?.is_some_and(|m| m.is_dir()) {
        return Ok(None);
    }
    if stat(&path.join("Contents/Info.plist"))?.is_none() {
        return Ok(None);
    }
    let dict = bundle_dictionary(path)?;
    if dict.get("CFBundleIdentifier").and_then(Value::as_string) != Some(p.bundle_id) {
        return Ok(None); // 首装仍将其它产品的文件名视为已占用。
    }
    // 已经认领的产品若数据损坏，保留明确诊断，防止界面将它误报成未安装。
    let info = bundle_info(path, &dict)?;
    check_publisher(p, path, &info)?;
    let location = path.to_str().ok_or("应用路径包含无效 UTF-8")?.to_owned();
    Ok(Some(Installation {
        id: location.clone(),
        location,
        channel: p.channel.into(),
        version: Some(info.version),
        build: info.build,
    }))
}

pub(super) fn detect(id: DesktopAppId) -> Result<Vec<Installation>> {
    let p = product(id);
    let mut found = Vec::new();
    for root in roots() {
        if !stat(&root)?.is_some_and(|m| m.is_dir()) {
            continue;
        }
        transaction::recover(id, &root)?;
        for name in p.names {
            if let Some(installed) = read_installation(p, &root.join(name))? {
                found.push(installed);
            }
        }
    }
    Ok(found)
}

fn vacant_name(p: Product, root: &Path) -> Result<Option<&'static str>> {
    for &name in p.names {
        if stat(&root.join(name))?.is_none() {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

fn target(p: Product, installed: Option<&Installation>) -> Result<PathBuf> {
    if let Some(installed) = installed {
        let path = Path::new(&installed.location);
        if installed.channel != p.channel
            || !roots().iter().any(|r| Some(r.as_path()) == path.parent())
            || !p
                .names
                .iter()
                .any(|&name| Some(std::ffi::OsStr::new(name)) == path.file_name())
            || !path
                .parent()
                .and_then(|r| stat(r).ok().flatten())
                .is_some_and(|m| m.is_dir())
        {
            return Err("安装位置已改变，请重新检查".into());
        }
        return Ok(path.to_owned());
    }
    for (idx, root) in roots().into_iter().enumerate() {
        if stat(&root)?.is_none() && idx > 0 {
            fs::create_dir(&root).map_err(|e| format!("无法创建 {}：{e}", root.display()))?;
        }
        if !stat(&root)?.is_some_and(|m| m.is_dir()) || !root_writable(&root)? {
            continue;
        }
        if let Some(name) = vacant_name(p, &root)? {
            return Ok(root.join(name));
        }
    }
    Err("应用目录内没有可写且未被占用的安装位置".into())
}

fn root_writable(root: &Path) -> Result<bool> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(root.as_os_str().as_bytes()).map_err(err)?;
    Ok(unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) } == 0)
}

fn version_cmp(a: &str, b: &str) -> Result<Ordering> {
    fn parts(s: &str) -> Result<Vec<u64>> {
        let mut parts: Vec<_> = s
            .split('.')
            .map(|n| {
                if n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()) {
                    return Err("版本号格式无效".to_owned());
                }
                n.parse::<u64>().map_err(err)
            })
            .collect::<Result<_>>()?;
        while parts.last() == Some(&0) {
            parts.pop();
        }
        Ok(parts)
    }
    Ok(parts(a)?.cmp(&parts(b)?))
}

pub(super) fn compare(
    id: DesktopAppId,
    installed: &Installation,
    release: &Release,
) -> Result<Ordering> {
    match id {
        DesktopAppId::ClaudeDesktop => version_cmp(
            installed.version.as_deref().ok_or("缺少本地版本")?,
            &release.version,
        ),
        DesktopAppId::ChatgptDesktop => {
            let current: u64 = installed
                .build
                .as_deref()
                .ok_or("缺少本地 Sparkle build")?
                .parse()
                .map_err(err)?;
            let desired: u64 = release
                .build
                .as_deref()
                .ok_or("缺少目标 Sparkle build")?
                .parse()
                .map_err(err)?;
            Ok(current.cmp(&desired))
        }
    }
}

fn macho_arches(mut input: impl Read) -> Result<Vec<&'static str>> {
    let mut header = [0; 8];
    input.read_exact(&mut header).map_err(err)?;
    let (fat, little, stride) = match header[..4] {
        [0xcf, 0xfa, 0xed, 0xfe] => (false, true, 0),
        [0xfe, 0xed, 0xfa, 0xcf] => (false, false, 0),
        [0xca, 0xfe, 0xba, 0xbe] => (true, false, 20),
        [0xbe, 0xba, 0xfe, 0xca] => (true, true, 20),
        [0xca, 0xfe, 0xba, 0xbf] => (true, false, 32),
        [0xbf, 0xba, 0xfe, 0xca] => (true, true, 32),
        _ => return Err("主程序不是受支持的 Mach-O".into()),
    };
    let number = |bytes: &[u8]| {
        let word: [u8; 4] = bytes[..4].try_into().unwrap();
        if little {
            u32::from_le_bytes(word)
        } else {
            u32::from_be_bytes(word)
        }
    };
    let mut arches = Vec::new();
    let mut add_cpu = |cpu| match cpu {
        0x0100_0007 => arches.push("x64"),
        0x0100_000c => arches.push("arm64"),
        _ => (),
    };
    if fat {
        let count = number(&header[4..]);
        if !(1..=64).contains(&count) {
            return Err("Mach-O 架构表无效".into());
        }
        let mut slice = [0; 32];
        for _ in 0..count {
            input.read_exact(&mut slice[..stride]).map_err(err)?;
            add_cpu(number(&slice));
        }
    } else {
        add_cpu(number(&header[4..]));
    }
    if arches.is_empty() {
        return Err("主程序没有 x86_64 或 arm64 架构".into());
    }
    Ok(arches)
}

fn native_arch() -> Result<&'static str> {
    #[cfg(target_arch = "aarch64")]
    {
        Ok("arm64")
    }
    #[cfg(target_arch = "x86_64")]
    {
        #[cfg(target_os = "macos")]
        {
            // Rosetta 进程的 uname -m 是 x86_64。Intel 原生系统可能没有该 sysctl。
            let mut translated: libc::c_int = 0;
            let mut len = std::mem::size_of_val(&translated);
            let status = unsafe {
                libc::sysctlbyname(
                    c"sysctl.proc_translated".as_ptr(),
                    (&mut translated as *mut libc::c_int).cast(),
                    &mut len,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if status == 0 && translated == 1 {
                return Ok("arm64");
            }
            if status != 0 && io::Error::last_os_error().raw_os_error() != Some(libc::ENOENT) {
                return Err("无法读取 macOS 原生架构".into());
            }
        }
        Ok("x64")
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        Err("不支持此 macOS 架构".into())
    }
}

pub(super) fn host(_id: DesktopAppId) -> Result<Host> {
    Ok(Host {
        platform: "macos",
        arch: native_arch()?,
    })
}

pub(super) fn host_for_install(id: DesktopAppId, installed: Option<&Installation>) -> Result<Host> {
    let mut host = host(id)?;
    if let (DesktopAppId::ChatgptDesktop, Some(installed)) = (id, installed) {
        let path = target(product(id), Some(installed))?;
        let arches = macho_arches(File::open(bundle(&path)?.executable).map_err(err)?)?;
        if !arches.contains(&host.arch) {
            if host.arch == "arm64" && arches.contains(&"x64") {
                host.arch = "x64";
            } else {
                return Err("已装应用与 Mac 架构不兼容".into());
            }
        }
    }
    Ok(host)
}

const RUNNING_APPS: &str = r#"function run(argv) {
    ObjC.import('AppKit');
    var apps = $.NSRunningApplication.runningApplicationsWithBundleIdentifier(argv[0]);
    for (var i = 0; i < apps.count; ++i) {
        if (argv.length == 1) return 'yes';
        var url = apps.objectAtIndex(i).bundleURL;
        if (!url || !url.path) return 'yes';
        var path = ObjC.unwrap(url.URLByResolvingSymlinksInPath.path);
        if (path == argv[1] || path.indexOf('/AppTranslocation/') >= 0) return 'yes';
    }
    return 'no';
}"#;

fn running_at(p: Product, path: Option<&Path>) -> Result<bool> {
    // AppKit 查询不会启动应用或发送 Apple Events。每个被选中的安装还检查其原生子进程。
    let path = path.map(fs::canonicalize).transpose().map_err(err)?;
    let mut query = Command::new("/usr/bin/osascript");
    query.args(["-l", "JavaScript", "-e", RUNNING_APPS, p.bundle_id]);
    if let Some(path) = &path {
        query.arg(path);
    }
    match checked(&mut query)?.stdout.trim_ascii() {
        b"yes" => return Ok(true),
        b"no" => (),
        _ => return Err("无法确认应用运行状态".into()),
    }
    if let Some(path) = path {
        let prefix = path
            .join("Contents")
            .to_str()
            .ok_or("无效安装路径")?
            .to_owned();
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("无效 bundle 名称")?;
        let pattern = format!(
            "^({}/|.*/AppTranslocation/[^/]+/d/{}/Contents/)",
            regex::escape(&prefix),
            regex::escape(name)
        );
        let result = Command::new("/usr/bin/pgrep")
            .args(["-f", &pattern])
            .output()
            .map_err(err)?;
        return match result.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err("无法检查应用子进程".into()),
        };
    }
    Ok(false)
}

pub(super) fn running(id: DesktopAppId, installed: Option<&Installation>) -> Result<bool> {
    let p = product(id);
    let path = installed.map(|i| target(p, Some(i))).transpose()?;
    running_at(p, path.as_deref())
}

pub(super) fn compatible(minimum: Option<&str>) -> Result<()> {
    if let Some(minimum) = minimum {
        let result = checked(Command::new("/usr/bin/sw_vers").arg("-productVersion"))?;
        let current = std::str::from_utf8(result.stdout.trim_ascii()).map_err(err)?;
        if version_cmp(current, minimum)? == Ordering::Less {
            return Err(format!(
                "此版本需要 macOS {minimum} 或更高版本，当前为 {current}"
            ));
        }
    }
    Ok(())
}

fn validate_bundle(
    id: DesktopAppId,
    path: &Path,
    version: &str,
    build: Option<&str>,
    arch: &str,
) -> Result<Bundle> {
    let info = bundle(path)?;
    if info.version != version || build.is_some_and(|wanted| info.build.as_deref() != Some(wanted))
    {
        return Err("签名 bundle 的版本或 build 与所选发行版本不一致".into());
    }
    check_signature(product(id), path, &info)?;
    let arches = macho_arches(File::open(&info.executable).map_err(err)?)?;
    if !arches.contains(&arch)
        || (id == DesktopAppId::ClaudeDesktop
            && !(arches.contains(&"arm64") && arches.contains(&"x64")))
    {
        return Err("签名 bundle 的 Mach-O 架构与所选发行包不一致".into());
    }
    compatible(info.minimum_os.as_deref())?;
    let cpu = if arch == "arm64" { "arm64" } else { "x86_64" };
    compatible(
        info.minimum_by_arch
            .as_ref()
            .and_then(|d| d.get(cpu))
            .and_then(Value::as_string),
    )?;
    Ok(info)
}

pub(super) fn install(
    id: DesktopAppId,
    installed: Option<&Installation>,
    release: &Release,
    artifact: &Artifact,
    path: &Path,
    is_delta: bool,
    resources: &Path,
) -> Result<()> {
    let p = product(id);
    let host = host_for_install(id, installed)?;
    compatible(release.minimum_os.as_deref())?;
    let installed_path = target(p, installed)?;
    let root = installed_path.parent().ok_or("安装位置缺少父目录")?;
    let needs_admin = installed.is_some()
        && root == Path::new("/Applications")
        && (!root_writable(root)?
            || stat(&installed_path)?.is_some_and(|m| m.uid() != unsafe { libc::geteuid() }));
    let private = if needs_admin {
        let dir = tempfile::Builder::new()
            .prefix("cr-switch-desktop-")
            .tempdir_in("/private/tmp")
            .map_err(err)?;
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).map_err(err)?;
        Some(dir)
    } else {
        None
    };
    let mut work = if needs_admin {
        None
    } else {
        Some(transaction::Work::begin(id, root)?)
    };
    let staging = private
        .as_ref()
        .map(|t| t.path())
        .or_else(|| work.as_ref().map(|w| w.path()))
        .ok_or("缺少安装暂存区")?
        .to_owned();
    let current = read_installation(p, &installed_path)?;
    if current.as_ref() != installed || (installed.is_none() && stat(&installed_path)?.is_some()) {
        return Err("目标安装已变化，请重新检查".into());
    }
    if let Some(existing) = installed {
        if compare(id, existing, release)? != Ordering::Less {
            return Err("安装版本已经变化，请重新检查".into());
        }
    }
    if running_at(p, installed.map(|_| installed_path.as_path()))? {
        return Err("app_running".into());
    }
    let old = if installed.is_some() {
        let info = bundle(&installed_path)?;
        check_signature(p, &installed_path, &info)?;
        Some(transaction::BundleState::read(&installed_path, &info)?)
    } else {
        None
    };
    if is_delta {
        let old_build = installed
            .and_then(|i| i.build.as_deref())
            .ok_or("差量缺少基础 build")?;
        if id != DesktopAppId::ChatgptDesktop
            || !release
                .deltas
                .iter()
                .any(|(from, a)| from == old_build && a == artifact)
        {
            return Err("差量与选定基础版本不一致".into());
        }
    } else if artifact != &release.artifact {
        return Err("完整包与所选发行版本不一致".into());
    }
    let staged = staging.join("next.app");
    let object = archive::snapshot(id, artifact, path, &staging, is_delta)?;
    match (id, is_delta) {
        (DesktopAppId::ClaudeDesktop, false) => archive::from_dmg(&object, &staging, &staged)?,
        (DesktopAppId::ChatgptDesktop, false) => archive::from_zip(&object, &staging, &staged)?,
        (DesktopAppId::ChatgptDesktop, true) => {
            archive::apply_delta(resources, &installed_path, &staged, &object)?
        }
        _ => return Err("Claude 安装包不支持 Sparkle 差量".into()),
    }
    archive::tree_size(&staged)?;
    let next = validate_bundle(
        id,
        &staged,
        &release.version,
        release.build.as_deref(),
        host.arch,
    )?;
    let next = transaction::BundleState::read(&staged, &next)?;
    if read_installation(p, &installed_path)?.as_ref() != installed {
        return Err("准备期间目标安装已变化，请重新检查".into());
    }
    if installed.is_none() {
        for root in roots() {
            for name in p.names {
                if read_installation(p, &root.join(name))?.is_some() {
                    return Err("准备期间已安装此应用，请重新检查".into());
                }
            }
        }
    }
    if running_at(p, installed.map(|_| installed_path.as_path()))? {
        return Err("app_running".into());
    }
    match work.as_mut() {
        Some(work) => work.commit(&installed_path, old, next, host.arch),
        None => {
            let existing = installed.ok_or("受保护目录缺少旧安装")?;
            let job = authorization::Job::new(
                id,
                (existing, old.ok_or("缺少旧 bundle 身份")?),
                release,
                artifact,
                &staging,
                host.arch,
                is_delta,
            )?;
            authorization::submit(resources, job)
        }
    }
}

#[cfg(test)]
#[path = "macos/tests.rs"]
mod tests;

pub(crate) fn codex_installation(installation_id: &str) -> Result<super::CodexInstallation> {
    let product = product(DesktopAppId::ChatgptDesktop);
    let path = Path::new(installation_id);
    if !roots()
        .iter()
        .any(|root| Some(root.as_path()) == path.parent())
        || !product
            .names
            .iter()
            .any(|name| Some(std::ffi::OsStr::new(name)) == path.file_name())
    {
        return Err("The selected Codex bundle is no longer installed".into());
    }
    let info = bundle(path)?;
    check_signature(product, path, &info)?;
    Ok(super::CodexInstallation {
        executable: info.executable.canonicalize().map_err(err)?,
        app_dir: path.to_path_buf(),
    })
}

pub(crate) fn codex_is_running(installed: &super::CodexInstallation) -> Result<bool> {
    let bundle_path = installed
        .executable
        .ancestors()
        .nth(3)
        .ok_or("Invalid Codex bundle path")?;
    running_at(product(DesktopAppId::ChatgptDesktop), Some(bundle_path))
}
