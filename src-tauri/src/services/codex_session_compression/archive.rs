//! Single-file cold maintenance. The caller owns discovery, scheduling and the fingerprint cache.
//! Lock protocol: openai/codex@b6a53810, codex-rs/rollout/src/{maintenance,writer_lock,compression}.rs.

use std::fs::{self, File, FileTimes};
use std::io::{self, BufReader, Seek};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::{Builder, TempPath};
use uuid::Uuid;
use zstd::stream::{read::Decoder, write::Encoder};

use crate::codex_history_migration::lock_codex_official_history_op;
use crate::codex_rollout_file::MAX_COMPRESSION_LEVEL;

const MAINTENANCE: &str = ".tmp/rollout-maintenance.lock";
const COORDINATION: &str = "thread-writer-locks/.coordination.lock";

/// Some(final compressed length) is cacheable, including a verified attempt with no savings.
/// None means skip/retry. An I/O or verification error must not be cached.
pub(super) fn recompress(home: &Path, path: &Path) -> io::Result<Option<u64>> {
    let Some((home, path)) = rollout_path(home, path)? else {
        return Ok(None);
    };
    if has_plain_sibling(&path)? {
        return Ok(None);
    }
    let Some(candidate) = Candidate::prepare(&home, &path)? else {
        return Ok(None);
    };
    candidate.publish(&home, &path)
}

fn rollout_path(home: &Path, path: &Path) -> io::Result<Option<(PathBuf, PathBuf)>> {
    let Ok(relative) = path.strip_prefix(home) else {
        return Ok(None);
    };
    let mut parts = relative.components();
    if !matches!(parts.next(), Some(Component::Normal(root)) if root == "sessions" || root == "archived_sessions")
        || !parts.all(|part| matches!(part, Component::Normal(_)))
    {
        return Ok(None);
    }
    let Some(name) = relative.file_name().and_then(|name| name.to_str()) else {
        return Ok(None);
    };
    let Some(core) = name
        .strip_prefix("rollout-")
        .and_then(|s| s.strip_suffix(".jsonl.zst"))
    else {
        return Ok(None);
    };
    // Upstream also accepts reverted rollouts with a separate rollout UUID after the underscore.
    let Some((timestamp, ids)) = core.split_at_checked(19) else {
        return Ok(None);
    };
    let Some(ids) = ids.strip_prefix('-') else {
        return Ok(None);
    };
    let (first, second) = ids.split_once('_').unwrap_or((ids, ids));
    if chrono::NaiveDateTime::parse_from_str(timestamp, "%Y-%m-%dT%H-%M-%S").is_err()
        || Uuid::try_parse(first).is_err()
        || Uuid::try_parse(second).is_err()
    {
        return Ok(None);
    }
    // A symlink/junction to a different session tree would select the wrong home locks.
    let Some(parent) = if_present(fs::canonicalize(path.parent().unwrap()))? else {
        return Ok(None);
    };
    let home = fs::canonicalize(home)?;
    if parent != home.join(relative.parent().unwrap()) {
        return Ok(None);
    }
    Ok(Some((home, parent.join(name))))
}

fn if_present<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn has_plain_sibling(path: &Path) -> io::Result<bool> {
    // A dangling link also occupies the plain name. Never open or change it.
    Ok(if_present(fs::symlink_metadata(path.with_extension("")))?.is_some())
}

fn lock_existing(path: &Path) -> io::Result<Option<File>> {
    let Some(file) = open_regular(path, true)? else {
        return Ok(None);
    };
    try_exclusive(file)
}

// The repository pins Rust 1.95. Use the very same OS locking primitive as Codex.
#[allow(clippy::incompatible_msrv)]
fn try_exclusive(file: File) -> io::Result<Option<File>> {
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(err)) => Err(err),
    }
}

fn publication_guard(home: &Path, thread_id: Uuid) -> io::Result<Option<File>> {
    let directory = home.join("thread-writer-locks");
    let Some(coordination) = lock_existing(&home.join(COORDINATION))? else {
        return Ok(None);
    };
    let writer = File::options()
        .read(true)
        .write(true)
        .open(directory.join(format!("{thread_id}.lock")));
    if let Some(writer) = if_present(writer)? {
        if try_exclusive(writer)?.is_none() {
            return Ok(None);
        }
    }
    // Writers acquire coordination before opening/cleaning their per-thread locks. The short
    // probe can now drop. Keep coordination exclusive until the rename has completed.
    Ok(Some(coordination))
}

fn open_regular(path: &Path, writable: bool) -> io::Result<Option<File>> {
    let Some(meta) = if_present(fs::symlink_metadata(path))? else {
        return Ok(None);
    };
    if !platform::regular(&meta) {
        return Ok(None);
    }
    let mut options = File::options();
    options.read(true).write(writable);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let Some(file) = if_present(options.open(path))? else {
        return Ok(None);
    };
    Ok(platform::regular(&file.metadata()?).then_some(file))
}

#[derive(PartialEq, Eq)]
struct FileState {
    len: u64,
    modified: SystemTime,
    permissions: fs::Permissions,
    identity_and_change: platform::IdentityAndChange,
}

impl FileState {
    fn read(file: &File) -> io::Result<Self> {
        let meta = file.metadata()?;
        Ok(Self {
            len: meta.len(),
            modified: meta.modified()?,
            permissions: meta.permissions(),
            identity_and_change: platform::identity_and_change(file, &meta)?,
        })
    }
}

pub(crate) struct HistoryPublication(Vec<(PathBuf, Option<File>)>);

impl HistoryPublication {
    /// The caller may already own the history mutex. Compression can hold maintenance
    /// while waiting for that mutex, so all native lock attempts must be nonblocking.
    pub(crate) fn acquire(
        home: &Path,
        threads: &std::collections::BTreeSet<Uuid>,
    ) -> io::Result<Self> {
        let mut guards = Vec::new();
        let paths = [home.join(MAINTENANCE), home.join(COORDINATION)]
            .into_iter()
            .chain(
                threads
                    .iter()
                    .map(|id| home.join("thread-writer-locks").join(format!("{id}.lock"))),
            );
        for path in paths {
            // Older imports may have no native locks. Only Codex may create them.
            let lock = if if_present(fs::symlink_metadata(&path))?.is_some() {
                Some(lock_existing(&path)?.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::WouldBlock, "Codex rollout is busy")
                })?)
            } else {
                None
            };
            guards.push((path, lock));
        }
        Ok(Self(guards))
    }

    /// A native client may have initialized locks for a legacy home during the backup.
    pub(crate) fn verify(&self) -> io::Result<()> {
        for (path, guard) in &self.0 {
            match guard {
                Some(held) => {
                    if let Some(current) = open_regular(path, false)? {
                        if FileState::read(&current)? == FileState::read(held)? {
                            continue;
                        }
                    }
                }
                None if if_present(fs::symlink_metadata(path))?.is_none() => continue,
                None => {}
            }
            return Err(io::Error::other(
                "Codex rollout lock changed during migration",
            ));
        }
        Ok(())
    }
}

/// Keep the file that supplied the session IDs open until the replacement has been published.
pub(crate) struct HistorySource {
    _file: File,
    before: FileState,
}

impl HistorySource {
    pub(crate) fn read(path: &Path) -> io::Result<(Self, String)> {
        use std::io::Read;
        let file = open_regular(path, false)?.ok_or_else(|| io::Error::other("Invalid rollout"))?;
        let before = FileState::read(&file)?;
        let mut content = String::new();
        crate::codex_rollout_file::reader_from_file(path, file.try_clone()?)?
            .read_to_string(&mut content)?;
        Ok((
            Self {
                _file: file,
                before,
            },
            content,
        ))
    }

    pub(crate) fn verify(&self, path: &Path) -> io::Result<()> {
        if let Some(current) = open_regular(path, false)? {
            if FileState::read(&current)? == self.before {
                #[cfg(windows)]
                if !platform::can_replace(&current)? {
                    return Err(io::Error::other("Cannot safely replace Codex rollout"));
                }
                return Ok(());
            }
        }
        Err(io::Error::other("Codex rollout changed during migration"))
    }
}

/// Pin the old file so its identity cannot be recycled during a concurrent restore.
struct Candidate {
    maintenance: File,
    _source: File,
    before: FileState,
    thread_id: Uuid,
    temporary: TempPath,
    _verified: File,
    verified_state: FileState,
}

impl Candidate {
    fn prepare(home: &Path, path: &Path) -> io::Result<Option<Self>> {
        // Old clients could create .zst files before publication was coordinated. Only Codex
        // initializes these locks. rollout-compression.lock is a separate scan throttle.
        if if_present(fs::symlink_metadata(home.join(COORDINATION)))?
            .is_none_or(|meta| !platform::regular(&meta))
        {
            return Ok(None);
        }
        let Some(maintenance) = lock_existing(&home.join(MAINTENANCE))? else {
            return Ok(None);
        };
        let Some(mut source) = open_regular(path, false)? else {
            return Ok(None);
        };
        #[cfg(windows)]
        if !platform::can_replace(&source)? {
            return Ok(None);
        }
        let before = FileState::read(&source)?;
        let Some(thread_id) = session_thread_id(&source)? else {
            return Ok(None);
        };
        source.rewind()?;
        let mut digest = Sha256::new();
        let length = io::copy(&mut Decoder::new(&source)?, &mut digest)?;
        let mut temporary = Builder::new()
            .prefix(".cr-switch-archive-")
            .make_in(path.parent().unwrap(), platform::create_temp)?;
        platform::protect_temp(&source, temporary.as_file())?;
        source.rewind()?;
        {
            let mut encoder = Encoder::new(temporary.as_file_mut(), MAX_COMPRESSION_LEVEL)?;
            // A level-22 stream of unknown length reserves the large-input tables even for a
            // tiny rollout. Pledge the actual total (also correct for legacy concatenated frames).
            encoder.set_pledged_src_size(Some(length))?;
            io::copy(&mut Decoder::new(&source)?, &mut encoder)?;
            encoder.finish()?;
        }
        platform::finish_metadata(&source, temporary.as_file())?;
        temporary
            .as_file()
            .set_times(FileTimes::new().set_modified(before.modified))?;
        temporary.as_file().sync_all()?;
        // Close the writing handle before checking the actual mtime and reading the file back.
        let temporary = temporary.into_temp_path();
        let check = File::open(&temporary)?;
        let verified_state = FileState::read(&check)?;
        if verified_state.modified != before.modified
            || verified_state.permissions != before.permissions
        {
            return Err(io::Error::other(
                "archive permissions or modification time changed",
            ));
        }
        let mut restored = Sha256::new();
        let restored_len = io::copy(&mut Decoder::new(&check)?, &mut restored)?;
        if restored_len != length || restored.finalize() != digest.finalize() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "archive round-trip mismatch",
            ));
        }
        Ok(Some(Self {
            maintenance,
            _source: source,
            before,
            thread_id,
            temporary,
            _verified: check,
            verified_state,
        }))
    }

    fn publish(mut self, home: &Path, path: &Path) -> io::Result<Option<u64>> {
        let _history = lock_codex_official_history_op();
        let Some(_publication) = publication_guard(home, self.thread_id)? else {
            return Ok(None);
        };
        let Some(maintenance) = open_regular(&home.join(MAINTENANCE), false)? else {
            return Ok(None);
        };
        if FileState::read(&maintenance)? != FileState::read(&self.maintenance)? {
            return Ok(None);
        }
        let Some(current) = open_regular(path, false)? else {
            return Ok(None);
        };
        if has_plain_sibling(path)? || FileState::read(&current)? != self.before {
            return Ok(None);
        }
        // Even a no-gain result may only be cached after rechecking the actual file under lock.
        if self.verified_state.len >= self.before.len {
            return Ok(Some(self.before.len));
        }
        let Some(temporary) = open_regular(&self.temporary, false)? else {
            return Ok(None);
        };
        if FileState::read(&temporary)? != self.verified_state {
            return Ok(None);
        }
        #[cfg(windows)]
        if let Err(err) = platform::replace(&self.temporary, path) {
            if matches!(err.raw_os_error(), Some(32 | 33)) {
                return Ok(None);
            }
            return Err(err);
        }
        #[cfg(not(windows))]
        platform::replace(&self.temporary, path)?;
        self.temporary.disable_cleanup(true);
        Ok(Some(self.verified_state.len))
    }
}

#[derive(Deserialize)]
struct Header {
    #[serde(rename = "type")]
    kind: String,
    payload: HeaderPayload,
}

#[derive(Deserialize)]
struct HeaderPayload {
    id: Option<String>,
}

/// The native compressor obtains ownership from session_meta.payload.id. In older files the
/// name can carry only the rollout ID. Serde streams past unneeded fields (such as instructions)
/// without keeping an entire potentially large first JSON line in memory.
fn session_thread_id(source: &File) -> io::Result<Option<Uuid>> {
    let reader = BufReader::new(Decoder::new(source)?);
    for record in serde_json::Deserializer::from_reader(reader).into_iter::<Header>() {
        let header = match record {
            Ok(header) => header,
            Err(err) if err.is_io() => return Err(err.into()),
            Err(_) => return Ok(None),
        };
        match header.kind.as_str() {
            "session_meta" => {
                return Ok(header.payload.id.and_then(|id| Uuid::try_parse(&id).ok()))
            }
            "response_item" | "inter_agent_communication" => return Ok(None),
            _ => continue,
        }
    }
    Ok(None)
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    pub(super) type IdentityAndChange = (u64, u64, i64, i64);

    pub(super) fn regular(meta: &fs::Metadata) -> bool {
        meta.is_file() && meta.nlink() == 1
    }

    pub(super) fn identity_and_change(
        _: &File,
        meta: &fs::Metadata,
    ) -> io::Result<IdentityAndChange> {
        Ok((meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()))
    }

    pub(super) fn create_temp(path: &Path) -> io::Result<File> {
        File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
    }

    pub(super) fn protect_temp(_source: &File, _temp: &File) -> io::Result<()> {
        // Linux's 0600 creation mode masks inherited POSIX ACL grants. macOS ACLs can
        // grant access independently of the mode, so install the original ACL before writing.
        #[cfg(target_os = "macos")]
        mac_acl::copy(_source, _temp)?;
        Ok(())
    }

    pub(super) fn finish_metadata(source: &File, temp: &File) -> io::Result<()> {
        let original = source.metadata()?;
        let destination = temp.metadata()?;
        if (original.uid(), original.gid()) != (destination.uid(), destination.gid()) {
            std::os::unix::fs::fchown(temp, Some(original.uid()), Some(original.gid()))?;
        }
        // Set owner first; ownership changes and writes can clear special mode bits.
        #[cfg(target_os = "linux")]
        linux_xattrs::copy(source, temp)?;
        #[cfg(target_os = "macos")]
        {
            // SAFETY: both fds stay open. COPYFILE_XATTR does not copy data or merge ACLs.
            if unsafe {
                libc::fcopyfile(
                    source.as_raw_fd(),
                    temp.as_raw_fd(),
                    std::ptr::null_mut(),
                    libc::COPYFILE_XATTR,
                )
            } != 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        temp.set_permissions(original.permissions())?;
        #[cfg(target_os = "macos")]
        mac_acl::copy(source, temp)?;
        Ok(())
    }

    pub(super) fn replace(from: &Path, to: &Path) -> io::Result<()> {
        let parent = File::open(to.parent().unwrap())?;
        fs::rename(from, to)?;
        parent.sync_all().map_err(|err| {
            io::Error::new(
                err.kind(),
                format!("archive was installed but the directory sync failed: {err}"),
            )
        })
    }

    #[cfg(target_os = "linux")]
    mod linux_xattrs {
        use super::*;
        use std::ffi::{CStr, CString};

        // Linux limits both the entire name list and any one value to 64 KiB.
        const XATTR_LIMIT: usize = 64 * 1024;

        fn names(file: &File) -> io::Result<Vec<CString>> {
            let mut bytes = vec![0u8; XATTR_LIMIT];
            // SAFETY: the buffer has the advertised size and file owns the fd.
            let size = unsafe {
                libc::flistxattr(file.as_raw_fd(), bytes.as_mut_ptr().cast(), bytes.len())
            };
            if size < 0 {
                let err = io::Error::last_os_error();
                return if err.raw_os_error() == Some(libc::ENOTSUP) {
                    Ok(vec![])
                } else {
                    Err(err)
                };
            }
            Ok(bytes[..size as usize]
                .split_inclusive(|b| *b == 0)
                .map(CStr::from_bytes_with_nul)
                .collect::<Result<Vec<_>, _>>()
                .map_err(io::Error::other)?
                .into_iter()
                .map(CStr::to_owned)
                .collect())
        }

        fn value(file: &File, name: &CStr) -> io::Result<Vec<u8>> {
            let mut bytes = vec![0u8; XATTR_LIMIT];
            // SAFETY: name is NUL-terminated and the output buffer is writable.
            let size = unsafe {
                libc::fgetxattr(
                    file.as_raw_fd(),
                    name.as_ptr(),
                    bytes.as_mut_ptr().cast(),
                    bytes.len(),
                )
            };
            if size < 0 {
                return Err(io::Error::last_os_error());
            }
            bytes.truncate(size as usize);
            Ok(bytes)
        }

        pub(super) fn copy(source: &File, temp: &File) -> io::Result<()> {
            let original = names(source)?;
            let inherited = names(temp)?;
            for name in &inherited {
                if !original.contains(name) {
                    // SAFETY: operate on the open temporary file only.
                    if unsafe { libc::fremovexattr(temp.as_raw_fd(), name.as_ptr()) } != 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            for name in &original {
                let bytes = value(source, name)?;
                if inherited.contains(name) && value(temp, name)? == bytes {
                    continue;
                }
                // Includes system.posix_acl_access, capabilities and security labels.
                // SAFETY: name and bytes remain valid for the entire call.
                if unsafe {
                    libc::fsetxattr(
                        temp.as_raw_fd(),
                        name.as_ptr(),
                        bytes.as_ptr().cast(),
                        bytes.len(),
                        0,
                    )
                } != 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        }
    }

    #[cfg(target_os = "macos")]
    mod mac_acl {
        use super::*;
        use libc::{c_int, c_uint, c_void};
        use std::ptr;

        unsafe extern "C" {
            fn acl_get_fd(fd: c_int) -> *mut c_void;
            fn acl_init(count: c_int) -> *mut c_void;
            fn acl_get_entry(acl: *mut c_void, id: c_int, entry: *mut *mut c_void) -> c_int;
            fn acl_get_tag_type(entry: *mut c_void, tag: *mut c_uint) -> c_int;
            fn acl_get_permset_mask_np(entry: *mut c_void, mask: *mut u64) -> c_int;
            fn acl_set_fd(fd: c_int, acl: *mut c_void) -> c_int;
            fn acl_free(acl: *mut c_void) -> c_int;
        }

        struct Acl(*mut c_void);
        impl Drop for Acl {
            fn drop(&mut self) {
                // SAFETY: this owns the sole allocation returned by acl_get_fd/acl_init.
                unsafe { acl_free(self.0) };
            }
        }

        pub(super) fn copy(source: &File, temp: &File) -> io::Result<()> {
            // SAFETY: descriptors and output pointers remain valid for each call. acl entries
            // borrow the ACL allocation and are used only within its lifetime.
            unsafe {
                let mut raw = acl_get_fd(source.as_raw_fd());
                let empty = raw.is_null();
                if empty {
                    let err = io::Error::last_os_error();
                    if err.raw_os_error() != Some(libc::ENOENT) {
                        return Err(err);
                    }
                    raw = acl_init(0);
                    if raw.is_null() {
                        return Err(io::Error::last_os_error());
                    }
                }
                let acl = Acl(raw);
                let mut index = 0;
                loop {
                    let mut entry = ptr::null_mut();
                    if acl_get_entry(acl.0, index, &mut entry) != 0 {
                        let err = io::Error::last_os_error();
                        if err.raw_os_error() == Some(libc::EINVAL) {
                            break;
                        }
                        return Err(err);
                    }
                    let mut tag = 0;
                    let mut mask = 0;
                    if acl_get_tag_type(entry, &mut tag) != 0
                        || acl_get_permset_mask_np(entry, &mut mask) != 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                    // ACL_EXTENDED_DENY, ACL_DELETE from <sys/acl.h>. Installing such an
                    // ACL could prevent removal of the temporary on any subsequent failure.
                    if tag == 2 && mask & (1 << 4) != 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "rollout ACL denies deletion",
                        ));
                    }
                    index += 1;
                }
                if acl_set_fd(temp.as_raw_fd(), acl.0) != 0 {
                    let err = io::Error::last_os_error();
                    if !empty || err.raw_os_error() != Some(libc::ENOTSUP) {
                        return Err(err);
                    }
                }
            }
            Ok(())
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, GENERIC_READ, GENERIC_WRITE};
    use windows_sys::Win32::Security::*;
    use windows_sys::Win32::Storage::FileSystem::*;

    pub(super) type IdentityAndChange = (u64, [u8; 16], i64);

    pub(super) fn regular(meta: &fs::Metadata) -> bool {
        // Respect the file's read-only attribute, including on filesystems with POSIX rename.
        meta.is_file()
            && meta.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_READONLY)
                == 0
    }

    pub(super) fn identity_and_change(
        file: &File,
        _: &fs::Metadata,
    ) -> io::Result<IdentityAndChange> {
        let mut id = FILE_ID_INFO::default();
        let mut basic = FILE_BASIC_INFO::default();
        // SAFETY: each class is paired with its documented output structure and exact size.
        unsafe {
            if GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdInfo,
                (&mut id as *mut FILE_ID_INFO).cast(),
                size_of_val(&id) as u32,
            ) == 0
                || GetFileInformationByHandleEx(
                    file.as_raw_handle(),
                    FileBasicInfo,
                    (&mut basic as *mut FILE_BASIC_INFO).cast(),
                    size_of_val(&basic) as u32,
                ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok((
            id.VolumeSerialNumber,
            id.FileId.Identifier,
            basic.ChangeTime,
        ))
    }

    pub(super) fn create_temp(path: &Path) -> io::Result<File> {
        File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .access_mode(GENERIC_READ | GENERIC_WRITE | WRITE_DAC)
            .open(path)
    }

    pub(super) fn can_replace(source: &File) -> io::Result<bool> {
        // A fresh data file cannot reproduce hard-link topology or NTFS alternate streams.
        let mut standard = FILE_STANDARD_INFO::default();
        let mut streams = [0u64; 32];
        // SAFETY: storage is aligned for each documented output class, with its exact capacity.
        unsafe {
            if GetFileInformationByHandleEx(
                source.as_raw_handle(),
                FileStandardInfo,
                (&mut standard as *mut FILE_STANDARD_INFO).cast(),
                size_of_val(&standard) as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            if GetFileInformationByHandleEx(
                source.as_raw_handle(),
                FileStreamInfo,
                streams.as_mut_ptr().cast(),
                size_of_val(&streams) as u32,
            ) == 0
            {
                let err = io::Error::last_os_error();
                // The sole unnamed data stream always fits in this buffer.
                if matches!(err.raw_os_error(), Some(234 | 122)) {
                    return Ok(false);
                }
                return Err(err);
            }
            Ok(standard.NumberOfLinks == 1
                && (*streams.as_ptr().cast::<FILE_STREAM_INFO>()).NextEntryOffset == 0)
        }
    }

    fn security(file: &File, flags: u32) -> io::Result<Vec<u32>> {
        let mut needed = 0;
        // SAFETY: first query the required size, then provide a DWORD-aligned self-relative buffer.
        unsafe {
            GetKernelObjectSecurity(
                file.as_raw_handle(),
                flags,
                std::ptr::null_mut(),
                0,
                &mut needed,
            );
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
                return Err(err);
            }
            let mut data = vec![0u32; (needed as usize).div_ceil(4)];
            if GetKernelObjectSecurity(
                file.as_raw_handle(),
                flags,
                data.as_mut_ptr().cast(),
                needed,
                &mut needed,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(data)
        }
    }

    pub(super) fn protect_temp(source: &File, temp: &File) -> io::Result<()> {
        let ownership =
            OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION;
        if security(source, ownership)? != security(temp, ownership)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "cannot preserve rollout ownership or integrity label",
            ));
        }
        let mut acl = security(source, DACL_SECURITY_INFORMATION)?;
        if acl == security(temp, DACL_SECURITY_INFORMATION)? {
            return Ok(());
        }
        let sd = acl.as_mut_ptr().cast();
        let mut control = 0;
        let mut revision = 0;
        // SAFETY: sd is a self-relative descriptor from GetKernelObjectSecurity; temp owns
        // a handle opened with WRITE_DAC. Apply the restrictive ACL while the temp is empty.
        unsafe {
            if GetSecurityDescriptorControl(sd, &mut control, &mut revision) == 0 {
                return Err(io::Error::last_os_error());
            }
            // NT retains AUTO_INHERITED when the incoming descriptor also requests inheritance.
            if control & SE_DACL_AUTO_INHERITED != 0
                && SetSecurityDescriptorControl(
                    sd,
                    SE_DACL_AUTO_INHERIT_REQ,
                    SE_DACL_AUTO_INHERIT_REQ,
                ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let protection = if control & SE_DACL_PROTECTED != 0 {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
            if SetKernelObjectSecurity(
                temp.as_raw_handle(),
                DACL_SECURITY_INFORMATION | protection,
                sd,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        if security(temp, DACL_SECURITY_INFORMATION)?
            != security(source, DACL_SECURITY_INFORMATION)?
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "could not reproduce rollout DACL",
            ));
        }
        Ok(())
    }

    pub(super) fn finish_metadata(source: &File, temp: &File) -> io::Result<()> {
        // Keep attribute changes fail-closed, including EFS, compressed, hidden and system files.
        let original = source.metadata()?.file_attributes();
        let replacement = temp.metadata()?.file_attributes();
        if original != replacement {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "different Windows file attributes on archive temporary",
            ));
        }
        Ok(())
    }

    pub(super) fn replace(from: &Path, to: &Path) -> io::Result<()> {
        // Test delete sharing explicitly: std's POSIX-rename fallback can otherwise report
        // ACCESS_DENIED for a reader that disallows delete sharing. Keep this handle until commit.
        let _delete = File::options().access_mode(DELETE).open(to)?;
        // Rust 1.95 tries MoveFileExW, then FileRenameInfoEx with POSIX semantics for open
        // readers. Both are same-volume renames. The replacement was already synced and closed.
        fs::rename(from, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::process::Command;
    use std::time::{Duration, UNIX_EPOCH};
    use tempfile::{tempdir, TempDir};

    const THREAD: &str = "11000000-0000-4000-8000-000000000001";
    const ROLLOUT: &str = "22000000-0000-4000-8000-000000000002";

    fn native_lock_file(path: &Path) -> io::Result<File> {
        fs::create_dir_all(path.parent().unwrap())?;
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
    }

    fn fixture() -> io::Result<(TempDir, PathBuf, Vec<u8>)> {
        let directory = tempdir()?;
        for name in [MAINTENANCE, COORDINATION] {
            native_lock_file(&directory.path().join(name))?;
        }
        let parent = directory.path().join("sessions/2026/01/02");
        fs::create_dir_all(&parent)?;
        // Some legacy names carry only the rollout UUID. The writer lock still uses THREAD.
        let path = parent.join(format!("rollout-2026-01-02T03-04-05-{ROLLOUT}.jsonl.zst"));
        let mut bytes = format!(
            "\r\n{{\"type\":\"event_msg\",\"payload\":{{}}}}\r\n{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{THREAD}\"}}}}\r\n"
        ).into_bytes();
        for i in 0..400 {
            writeln!(bytes, "{{\"type\":\"event_msg\",\"payload\":{{\"step\":{},\"group\":{},\"text\":\"synthetic archive fixture\"}}}}", i, i % 17)?;
        }
        // Preserve even opaque bytes and a missing last newline in the body.
        bytes.extend_from_slice(b"tail\xff\0");
        fs::write(&path, zstd::bulk::compress(&bytes, 3)?)?;
        Ok((directory, path, bytes))
    }

    fn stamp(path: &Path) -> io::Result<FileState> {
        FileState::read(&File::open(path)?)
    }

    fn old_time(path: &Path) -> io::Result<()> {
        File::options().write(true).open(path)?.set_times(
            FileTimes::new().set_modified(UNIX_EPOCH + Duration::new(1_600_000_000, 123_456_700)),
        )
    }

    fn no_temps(path: &Path) -> io::Result<()> {
        for entry in fs::read_dir(path.parent().unwrap())? {
            assert!(!entry?
                .file_name()
                .to_string_lossy()
                .starts_with(".cr-switch-archive-"));
        }
        Ok(())
    }

    #[test]
    fn level_22_round_trip_preserves_bytes_time_and_permissions() -> io::Result<()> {
        let (home, path, bytes) = fixture()?;
        old_time(&path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o640))?;
        }
        let original = stamp(&path)?;
        let mut old_handle = File::open(&path)?;
        let old_bytes = fs::read(&path)?;
        let size = recompress(home.path(), &path)?.expect("cacheable");
        assert!(size < original.len);
        let installed = fs::read(&path)?;
        assert_eq!(size, installed.len() as u64);
        assert_eq!(
            zstd::zstd_safe::get_frame_content_size(&installed).unwrap(),
            Some(bytes.len() as u64)
        );
        assert_eq!(zstd::stream::decode_all(&installed[..])?, bytes);
        assert_eq!(MAX_COMPRESSION_LEVEL, 22);
        // An independent level-22 encoding of this small pledged input is identical.
        assert_eq!(installed, zstd::bulk::compress(&bytes, 22)?);
        let after = stamp(&path)?;
        assert_eq!(after.modified, original.modified);
        assert_eq!(after.permissions, original.permissions);
        let mut still_readable = Vec::new();
        old_handle.read_to_end(&mut still_readable)?;
        assert_eq!(still_readable, old_bytes);
        assert_eq!(recompress(home.path(), &path)?, Some(size));
        assert!(stamp(&path)? == after, "a no-gain retry replaced the file");
        no_temps(&path)
    }

    #[test]
    fn old_unknown_size_and_concatenated_frames_include_every_byte() -> io::Result<()> {
        let (home, path, bytes) = fixture()?;
        let parent = home.path().join("archived_sessions");
        fs::create_dir(&parent)?;
        let target = parent.join(format!(
            "rollout-2026-01-02T03-04-05-{THREAD}_{ROLLOUT}.jsonl.zst"
        ));
        let mut frames = Vec::new();
        for segment in bytes.chunks(701) {
            let frame = zstd::stream::encode_all(segment, 3)?;
            assert_eq!(
                zstd::zstd_safe::get_frame_content_size(&frame).unwrap(),
                None
            );
            frames.extend(frame);
        }
        fs::write(&target, frames)?;
        let final_size = recompress(home.path(), &target)?.unwrap();
        assert!(final_size < fs::metadata(&path)?.len());
        let encoded = fs::read(&target)?;
        assert_eq!(
            zstd::zstd_safe::get_frame_content_size(&encoded).unwrap(),
            Some(bytes.len() as u64)
        );
        assert_eq!(zstd::stream::decode_all(&encoded[..])?, bytes);
        Ok(())
    }

    #[test]
    fn corrupt_truncated_and_trailing_frames_cannot_be_published() -> io::Result<()> {
        let (home, path, _) = fixture()?;
        let good = fs::read(&path)?;
        for corrupt in [
            b"not zstd".to_vec(),
            good[..good.len() - 1].to_vec(),
            [good.as_slice(), b"trailing junk"].concat(),
        ] {
            fs::write(&path, &corrupt)?;
            assert!(recompress(home.path(), &path).is_err());
            assert_eq!(fs::read(&path)?, corrupt);
            no_temps(&path)?;
        }
        for header in [
            r#"{"type":"session_meta","payload":{"id":"invalid"}}"#,
            r#"{"type":"response_item","payload":{}}"#,
        ] {
            let encoded = zstd::bulk::compress(header.as_bytes(), 3)?;
            fs::write(&path, &encoded)?;
            assert_eq!(recompress(home.path(), &path)?, None);
            assert_eq!(fs::read(&path)?, encoded);
        }
        Ok(())
    }

    #[test]
    fn requires_the_correct_home_and_an_existing_compressed_only_rollout() -> io::Result<()> {
        let (home, path, _) = fixture()?;
        let other = tempdir()?;
        assert_eq!(recompress(other.path(), &path)?, None);
        let plain = path.with_extension("");
        fs::write(&plain, b"active plain bytes")?;
        let original = fs::read(&path)?;
        assert_eq!(recompress(home.path(), &plain)?, None);
        assert_eq!(recompress(home.path(), &path)?, None);
        assert_eq!(fs::read(&plain)?, b"active plain bytes");
        assert_eq!(fs::read(&path)?, original);
        fs::remove_file(&plain)?;
        fs::remove_file(&path)?;
        assert_eq!(recompress(home.path(), &path)?, None);
        assert!(!plain.exists() && !path.exists());
        Ok(())
    }

    #[test]
    fn never_creates_missing_native_locks_even_if_an_archive_exists() -> io::Result<()> {
        let (home, path, _) = fixture()?;
        let before = stamp(&path)?;
        for name in [COORDINATION, MAINTENANCE] {
            let lock = home.path().join(name);
            fs::remove_file(&lock)?;
            fs::remove_dir(lock.parent().unwrap())?;
            assert_eq!(recompress(home.path(), &path)?, None);
            assert!(!lock.parent().unwrap().exists());
            assert!(stamp(&path)? == before);
            native_lock_file(&lock)?;
        }
        let candidate = Candidate::prepare(home.path(), &path)?.unwrap();
        let coordination = home.path().join(COORDINATION);
        fs::remove_file(&coordination)?;
        assert_eq!(candidate.publish(home.path(), &path)?, None);
        assert!(!coordination.exists());
        assert!(stamp(&path)? == before);
        native_lock_file(&coordination)?;
        let candidate = Candidate::prepare(home.path(), &path)?.unwrap();
        let maintenance = home.path().join(MAINTENANCE);
        fs::remove_file(&maintenance)?;
        native_lock_file(&maintenance)?;
        assert_eq!(candidate.publish(home.path(), &path)?, None);
        assert!(stamp(&path)? == before);
        no_temps(&path)
    }

    #[test]
    fn materialization_during_encoding_never_resurrects_the_archive() -> io::Result<()> {
        let (home, path, _) = fixture()?;
        for remove_archive in [false, true] {
            let original = fs::read(&path)?;
            let candidate = Candidate::prepare(home.path(), &path)?.unwrap();
            let plain = path.with_extension("");
            fs::write(&plain, b"new transcript")?;
            if remove_archive {
                fs::remove_file(&path)?
            }
            assert_eq!(candidate.publish(home.path(), &path)?, None);
            assert_eq!(fs::read(&plain)?, b"new transcript");
            if remove_archive {
                assert!(!path.exists())
            } else {
                assert_eq!(fs::read(&path)?, original)
            }
            fs::remove_file(plain)?;
            no_temps(&path)?;
        }
        Ok(())
    }

    #[test]
    fn history_restore_replacing_same_size_and_time_wins() -> io::Result<()> {
        use std::sync::mpsc;
        let (home, path, _) = fixture()?;
        old_time(&path)?;
        let original = fs::read(&path)?;
        let mut replacement = original.clone();
        replacement[0] ^= 1;
        let guard = lock_codex_official_history_op();
        let work_path = path.clone();
        let work_home = home.path().to_owned();
        let (ready, prepared) = mpsc::channel();
        let (done, published) = mpsc::channel();
        let work = std::thread::spawn(move || -> io::Result<()> {
            let candidate = Candidate::prepare(&work_home, &work_path)?.unwrap();
            ready.send(()).unwrap();
            done.send(candidate.publish(&work_home, &work_path)?)
                .unwrap();
            Ok(())
        });
        prepared
            .recv_timeout(Duration::from_secs(10))
            .expect("encoding can finish while migration holds the mutex");
        assert!(matches!(
            published.recv_timeout(Duration::from_millis(60)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        let restored = path.with_file_name("restored");
        fs::write(&restored, &replacement)?;
        old_time(&restored)?;
        fs::rename(restored, &path)?;
        drop(guard);
        assert_eq!(
            published.recv_timeout(Duration::from_secs(10)).unwrap(),
            None
        );
        work.join().unwrap()?;
        assert_eq!(fs::read(&path)?, replacement);
        no_temps(&path)
    }

    #[test]
    fn replacing_verified_temp_or_changing_original_in_place_aborts() -> io::Result<()> {
        let (home, path, _) = fixture()?;
        let original = fs::read(&path)?;
        let candidate = Candidate::prepare(home.path(), &path)?.unwrap();
        fs::write(&candidate.temporary, b"tampered")?;
        assert_eq!(candidate.publish(home.path(), &path)?, None);
        assert_eq!(fs::read(&path)?, original);
        let candidate = Candidate::prepare(home.path(), &path)?.unwrap();
        fs::write(&path, b"independent replacement")?;
        assert_eq!(candidate.publish(home.path(), &path)?, None);
        assert_eq!(fs::read(&path)?, b"independent replacement");
        no_temps(&path)
    }

    #[test]
    #[allow(clippy::incompatible_msrv)]
    fn honors_native_locks_in_a_separate_process() -> io::Result<()> {
        const CHILD_HOME: &str = "CR_SWITCH_ARCHIVE_LOCK_TEST_HOME";
        if let Some(home) = std::env::var_os(CHILD_HOME) {
            let home = PathBuf::from(home);
            let path = home.join(format!(
                "sessions/2026/01/02/rollout-2026-01-02T03-04-05-{ROLLOUT}.jsonl.zst"
            ));
            assert_eq!(recompress(&home, &path)?, None);
            return Ok(());
        }
        let (home, path, _) = fixture()?;
        let before = stamp(&path)?;
        for lock in [
            ".tmp/rollout-maintenance.lock".to_owned(),
            "thread-writer-locks/.coordination.lock".to_owned(),
            format!("thread-writer-locks/{THREAD}.lock"),
        ] {
            let lock = native_lock_file(&home.path().join(lock))?;
            lock.try_lock().unwrap();
            let child = Command::new(std::env::current_exe()?)
                .arg("archive::tests::honors_native_locks_in_a_separate_process")
                .arg("--nocapture")
                .env(CHILD_HOME, home.path())
                .output()?;
            assert!(
                child.status.success(),
                "{}",
                String::from_utf8_lossy(&child.stderr)
            );
            assert!(
                String::from_utf8_lossy(&child.stdout).contains("1 passed"),
                "child test did not run"
            );
            assert!(stamp(&path)? == before);
            drop(lock);
        }
        // The on-disk writer lock is now stale. Codex treats it as idle.
        let other = native_lock_file(
            &home
                .path()
                .join(format!("thread-writer-locks/{ROLLOUT}.lock")),
        )?;
        other.try_lock().unwrap();
        assert!(recompress(home.path(), &path)?.unwrap() < before.len);
        no_temps(&path)
    }

    #[cfg(unix)]
    #[test]
    fn skips_symlinks_and_hard_links() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let (home, path, _) = fixture()?;
        let target = path.with_file_name("private");
        fs::rename(&path, &target)?;
        symlink(&target, &path)?;
        assert_eq!(recompress(home.path(), &path)?, None);
        fs::remove_file(&path)?;
        fs::hard_link(&target, &path)?;
        assert_eq!(recompress(home.path(), &path)?, None);
        fs::remove_file(&target)?;
        symlink("missing", path.with_extension(""))?;
        assert_eq!(recompress(home.path(), &path)?, None);
        let link_dir = home.path().join("archived_sessions");
        symlink(path.parent().unwrap(), &link_dir)?;
        assert_eq!(
            recompress(home.path(), &link_dir.join(path.file_name().unwrap()))?,
            None
        );
        no_temps(&path)
    }

    #[cfg(windows)]
    #[test]
    fn leaves_windows_named_streams_and_read_only_archives_intact() -> io::Result<()> {
        let (home, path, _) = fixture()?;
        let mut name = path.as_os_str().to_owned();
        name.push(":metadata");
        let stream = PathBuf::from(name);
        fs::write(&stream, b"attached data")?;
        let original = fs::read(&path)?;
        assert_eq!(recompress(home.path(), &path)?, None);
        assert_eq!(fs::read(&stream)?, b"attached data");
        fs::remove_file(stream)?;
        let permissions = fs::metadata(&path)?.permissions();
        let mut read_only = permissions.clone();
        read_only.set_readonly(true);
        fs::set_permissions(&path, read_only)?;
        let result = recompress(home.path(), &path);
        let retained = fs::metadata(&path)?.permissions().readonly();
        fs::set_permissions(&path, permissions)?;
        assert!(retained);
        assert_eq!(result?, None);
        assert_eq!(fs::read(&path)?, original);
        no_temps(&path)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn preserves_linux_posix_access_acl() -> io::Result<()> {
        use std::os::fd::AsRawFd;
        let (home, path, _) = fixture()?;
        // Linux posix_acl_xattr_header (version 2) followed by uid/gid-tagged entries.
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, perm, id) in [
            (1u16, 6u16, u32::MAX),
            (2, 4, 65534),
            (4, 0, u32::MAX),
            (16, 4, u32::MAX),
            (32, 0, u32::MAX),
        ] {
            acl.extend(tag.to_le_bytes());
            acl.extend(perm.to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        let name = c"system.posix_acl_access";
        let source = File::open(&path)?;
        // SAFETY: the name, fd and value are valid for these calls.
        if unsafe {
            libc::fsetxattr(
                source.as_raw_fd(),
                name.as_ptr(),
                acl.as_ptr().cast(),
                acl.len(),
                0,
            )
        } != 0
        {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ENOTSUP) {
                return Ok(());
            }
            return Err(err);
        }
        assert!(recompress(home.path(), &path)?.unwrap() < source.metadata()?.len());
        let new = File::open(&path)?;
        let mut actual = vec![0u8; acl.len()];
        // SAFETY: actual is writable for exactly the supplied length.
        let size = unsafe {
            libc::fgetxattr(
                new.as_raw_fd(),
                name.as_ptr(),
                actual.as_mut_ptr().cast(),
                actual.len(),
            )
        };
        assert_eq!(size, acl.len() as isize);
        assert_eq!(actual, acl);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn preserves_explicit_windows_dacl_and_handles_sharing_failure() -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
        let (home, path, _) = fixture()?;
        let status = Command::new("icacls")
            .arg(&path)
            .arg("/inheritance:d")
            .output()?;
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
        let acl = || {
            Command::new("icacls")
                .arg(&path)
                .output()
                .map(|result| result.stdout)
        };
        let before_acl = acl()?;
        let before = fs::read(&path)?;
        let reader = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&path)?;
        assert_eq!(recompress(home.path(), &path)?, None);
        assert_eq!(fs::read(&path)?, before);
        drop(reader);
        assert!(recompress(home.path(), &path)?.unwrap() < before.len() as u64);
        assert_eq!(acl()?, before_acl);
        no_temps(&path)
    }
}
