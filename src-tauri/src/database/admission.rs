//! Admission records are local to a device and a particular database file.
use super::compat_catalog::CatalogRules;
use super::compatibility::{
    classify_snapshot_with_rules, schema_id, SchemaAdapter, SchemaDisposition,
};
use crate::error::AppError;
use rusqlite::{
    backup::{Backup, StepResult},
    config::DbConfig,
    Connection, ErrorCode, OpenFlags,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

const WAIT: Duration = Duration::from_secs(4);
pub(crate) const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_millis(20);
const BINDING_PREFIX: &str = "cr_switch/schema_admission/v1/";
const BINDING_VALUE: &str = "bound-v1";
// Only exact v1 metadata is non-portable. Keep unrelated user settings, even
// keys sharing part of the namespace. The nonce is a lower-case UUID v4 hex string.
pub(super) const BINDING_SQL: &str = "(key GLOB 'cr_switch/schema_admission/v1/*' AND length(substr(key,31))=32 AND substr(key,31) NOT GLOB '*[^a-f0-9]*' AND value='bound-v1')";

#[derive(Debug, thiserror::Error)]
#[error("{detail}")]
pub(crate) struct StartupDbIssue {
    pub(crate) reason: &'static str,
    pub(crate) path: PathBuf,
    pub(crate) source_path: Option<PathBuf>,
    pub(crate) target_path: PathBuf,
    pub(crate) db_version: Option<i32>,
    pub(crate) detail: String,
}

impl From<StartupDbIssue> for AppError {
    fn from(issue: StartupDbIssue) -> Self {
        AppError::Database(issue.to_string())
    }
}

#[derive(Clone)]
pub(crate) struct DbLocation {
    pub(crate) source: Option<PathBuf>,
    pub(crate) target: PathBuf,
}

impl DbLocation {
    pub(crate) fn existing(path: &Path) -> Self {
        Self {
            target: path.to_owned(),
            source: None,
        }
    }

    pub(crate) fn input(&self) -> &Path {
        self.source.as_deref().unwrap_or(&self.target)
    }

    pub(crate) fn issue(
        &self,
        path: &Path,
        reason: &'static str,
        detail: impl Into<String>,
    ) -> StartupDbIssue {
        StartupDbIssue {
            reason,
            path: path.to_owned(),
            target_path: self.target.clone(),
            source_path: self.source.clone(),
            db_version: None,
            detail: detail.into(),
        }
    }

    pub(crate) fn io(&self, path: &Path, fallback: &'static str, err: io::Error) -> StartupDbIssue {
        let reason = match err.kind() {
            #[cfg(windows)]
            _ if matches!(err.raw_os_error(), Some(32 | 33)) => "database_busy",
            io::ErrorKind::PermissionDenied => "permission_denied",
            io::ErrorKind::StorageFull => "disk_full",
            io::ErrorKind::WouldBlock => "database_busy",
            _ => fallback,
        };
        self.issue(path, reason, err.to_string())
    }

    pub(crate) fn sqlite(
        &self,
        path: &Path,
        fallback: &'static str,
        err: rusqlite::Error,
    ) -> StartupDbIssue {
        let Some(code) = err.sqlite_error() else {
            return self.issue(
                path,
                fallback,
                "SQLite could not read the database metadata",
            );
        };
        let reason = match code.code {
            ErrorCode::DatabaseBusy
            | ErrorCode::DatabaseLocked
            | ErrorCode::FileLockingProtocolFailed => "database_busy",
            ErrorCode::DiskFull => "disk_full",
            ErrorCode::PermissionDenied | ErrorCode::ReadOnly => "permission_denied",
            ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase => "damaged_database",
            _ => fallback,
        };
        self.issue(
            path,
            reason,
            format!("SQLite {:?} ({})", code.code, code.extended_code),
        )
    }

    pub(crate) fn app(&self, path: &Path, err: AppError) -> StartupDbIssue {
        match err {
            AppError::Io { path, source } => self.io(Path::new(&path), "open_failed", source),
            AppError::IoContext { source, .. } => self.io(path, "open_failed", source),
            AppError::Json { path, source } => self.issue(
                Path::new(&path),
                "open_failed",
                format!(
                    "Invalid JSON at line {}, column {}",
                    source.line(),
                    source.column()
                ),
            ),

            // Some legacy startup routines include values in their errors. The
            // recovery IPC only exposes the failing stage and filesystem paths.
            _ => self.issue(path, "open_failed", "Database initialization failed"),
        }
    }

    pub(crate) fn classify(
        &self,
        conn: &Connection,
        rules: &CatalogRules,
    ) -> Result<SchemaDisposition, StartupDbIssue> {
        let result = classify_snapshot_with_rules(conn, rules)
            .map_err(|e| self.sqlite(self.input(), "open_failed", e))?;
        if result == SchemaDisposition::Unsupported {
            let mut issue = self.issue(
                self.input(),
                "unsupported_schema",
                "The database schema has no compatible verified rule",
            );
            issue.db_version = conn
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .ok();
            return Err(issue);
        }
        Ok(result)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct SchemaOwnership {
    pub(crate) nonce: String,
    pub(crate) defer_routes: bool,
    pub(crate) imported_port: Option<u16>,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum Origin {
    Existing,
    CcImport,
    Restored,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    instance: SchemaOwnership,
    file_id: String,
    schema_id: String,
    user_version: i32,
    adapter: SchemaAdapter,
    snapshot_sha256: String,
    origin: Origin,
}

pub(crate) fn file_id(file: &File) -> io::Result<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata()?;
        Ok(format!("{}:{}", meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FileIdInfo, GetFileInformationByHandleEx, FILE_ID_INFO,
        };
        let mut info = FILE_ID_INFO::default();
        // SAFETY: the File keeps the handle alive; info is a sized writable buffer.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdInfo,
                std::ptr::addr_of_mut!(info).cast(),
                std::mem::size_of::<FILE_ID_INFO>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(format!(
            "{}:{:02x?}",
            info.VolumeSerialNumber, info.FileId.Identifier
        ))
    }
}

pub(crate) fn open_read_only(
    path: &Path,
    location: &DbLocation,
) -> Result<Connection, StartupDbIssue> {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| location.sqlite(path, "open_failed", err))
}

pub(crate) fn check_identity(
    conn: &Connection,
    path: &Path,
    expected: &str,
    loc: &DbLocation,
) -> Result<(), StartupDbIssue> {
    let current = File::open(path)
        .and_then(|file| file_id(&file))
        .map_err(|e| loc.io(path, "open_failed", e))?;
    if current != expected {
        return Err(loc.issue(
            path,
            "database_busy",
            "Database file was replaced during admission",
        ));
    }
    // SQLite checks its actual main-file handle against the pathname on Unix.
    // Windows' SQLite VFS holds the main file against replacement while open.
    #[cfg(unix)]
    {
        let mut moved: i32 = 0;
        // SAFETY: conn owns the live SQLite handle and the result is a writable int.
        let rc = unsafe {
            rusqlite::ffi::sqlite3_file_control(
                conn.handle(),
                c"main".as_ptr(),
                rusqlite::ffi::SQLITE_FCNTL_HAS_MOVED,
                std::ptr::addr_of_mut!(moved).cast(),
            )
        };
        if rc != rusqlite::ffi::SQLITE_OK || moved != 0 {
            return Err(loc.issue(
                path,
                "database_busy",
                "SQLite database handle no longer matches its path",
            ));
        }
    }
    #[cfg(windows)]
    let _ = conn;
    Ok(())
}

pub(crate) fn quick_check(
    conn: &Connection,
    path: &Path,
    loc: &DbLocation,
) -> Result<(), StartupDbIssue> {
    let ok: String = conn
        .query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
        .map_err(|e| loc.sqlite(path, "damaged_database", e))?;
    if ok != "ok" {
        return Err(loc.issue(path, "damaged_database", "SQLite quick_check failed"));
    }
    Ok(())
}

/// SQLite can replay even a correctly named WAL belonging to a deleted
/// database. Preserve orphaned sidecars for recovery before a primary file is
/// created or published. A concurrent winner is checked as an existing DB.
pub(crate) fn check_orphan_sidecars(path: &Path, loc: &DbLocation) -> Result<(), StartupDbIssue> {
    let main_initialized = || match fs::metadata(path) {
        Ok(meta) => Ok(meta.len() > 0),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(loc.io(path, "open_failed", e)),
    };
    if main_initialized()? {
        return Ok(());
    }

    for suffix in ["-wal", "-journal", "-shm"] {
        let side = super::compatibility::source_snapshot::sidecar(path, suffix);
        match fs::symlink_metadata(&side) {
            Ok(_) if !main_initialized()? => {
                return Err(loc.issue(
                    &side,
                    "damaged_database",
                    "SQLite sidecar exists without its primary database",
                ))
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(loc.io(&side, "open_failed", e))
            }
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn open_live(
    loc: &DbLocation,
    rules: &CatalogRules,
) -> Result<(Connection, File, bool), StartupDbIssue> {
    open_live_with_probe(loc, rules, || Ok(()))
}

pub(super) fn open_live_with_probe(
    loc: &DbLocation,
    rules: &CatalogRules,
    after_probe: impl FnOnce() -> Result<(), StartupDbIssue>,
) -> Result<(Connection, File, bool), StartupDbIssue> {
    let path = &loc.target;
    check_orphan_sidecars(path, loc)?;
    let (handle, created) = match File::open(path) {
        Ok(file) => (file, false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let parent = path.parent().expect("database has a parent directory");
            fs::create_dir_all(parent).map_err(|e| loc.io(parent, "open_failed", e))?;
            let mut options = OpenOptions::new();
            options.read(true).write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            check_orphan_sidecars(path, loc)?;
            match options.open(path) {
                Ok(file) => (file, true),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (
                    File::open(path).map_err(|e| loc.io(path, "open_failed", e))?,
                    false,
                ),
                Err(e) => return Err(loc.io(path, "open_failed", e)),
            }
        }
        Err(e) => return Err(loc.io(path, "open_failed", e)),
    };
    if created {
        check_orphan_sidecars(path, loc)?;
    }
    if !created {
        super::compatibility::source_snapshot::read(path, loc, |conn| loc.classify(conn, rules))?;
    }
    after_probe()?;
    let expected = file_id(&handle).map_err(|e| loc.io(path, "open_failed", e))?;
    let current = File::open(path)
        .and_then(|f| file_id(&f))
        .map_err(|e| loc.io(path, "open_failed", e))?;
    if expected != current {
        // A winner/replacement has a different file identity. Inspect it
        // without creating its WAL or SHM before touching a writable handle.
        super::compatibility::source_snapshot::read(path, loc, |db| loc.classify(db, rules))?;
        return Err(loc.issue(
            path,
            "database_busy",
            "Database file changed after its startup probe",
        ));
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| loc.sqlite(path, "open_failed", e))?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .map_err(|e| loc.sqlite(path, "open_failed", e))?;
    conn.busy_timeout(POLL)
        .map_err(|e| loc.sqlite(path, "open_failed", e))?;
    Ok((conn, handle, created))
}

pub(crate) fn backup_pages(
    src: &Connection,
    dst: &mut Connection,
    loc: &DbLocation,
    path: &Path,
    deadline: Instant,
) -> Result<(), StartupDbIssue> {
    let work_until = Instant::now() + SNAPSHOT_TIMEOUT;
    let backup = Backup::new(src, dst).map_err(|e| loc.sqlite(path, "backup_failed", e))?;
    loop {
        if Instant::now() >= work_until {
            return Err(loc.issue(
                path,
                "backup_failed",
                "SQLite snapshot exceeded its time limit",
            ));
        }
        match backup
            .step(256)
            .map_err(|e| loc.sqlite(path, "backup_failed", e))?
        {
            StepResult::Done => return Ok(()),
            StepResult::More => continue,
            StepResult::Busy | StepResult::Locked if Instant::now() < deadline => {
                std::thread::sleep(POLL)
            }
            StepResult::Busy | StepResult::Locked => {
                return Err(loc.issue(
                    path,
                    "database_busy",
                    "SQLite backup could not acquire a lock",
                ))
            }
            _ => {
                return Err(loc.issue(
                    path,
                    "backup_failed",
                    "SQLite backup returned an unknown status",
                ))
            }
        }
    }
}

fn file_digest(path: &Path) -> io::Result<String> {
    let mut reader = File::open(path)?;
    let mut sha = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        sha.update(&buffer[..count]);
    }
    Ok(format!("{:x}", sha.finalize()))
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()
    }
    #[cfg(windows)]
    {
        let _ = path;
        Ok(())
    } // Moves are write-through below.
}

fn durable_directory(path: &Path) -> io::Result<()> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    match builder.create(path) {
        Ok(()) => sync_directory(path.parent().expect("compat directory has a parent")),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => {
            sync_directory(path.parent().expect("compat directory has a parent"))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            durable_directory(path.parent().expect("compat directory has a parent"))?;
            durable_directory(path)
        }
        Err(e) => Err(e),
    }
}

/// Both platforms publish onto the same volume without ever replacing a winner.
pub(crate) fn publish(tmp: NamedTempFile, dest: &Path, deadline: Instant) -> io::Result<bool> {
    tmp.as_file().sync_all()?;
    #[cfg(unix)]
    {
        let _ = deadline;
        match tmp.persist_noclobber(dest) {
            Ok(_) => {
                sync_directory(dest.parent().expect("snapshot has a parent"))?;
                Ok(true)
            }
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e.error),
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
        let tmp = tmp.into_temp_path();
        let src_w: Vec<_> = tmp.as_os_str().encode_wide().chain(Some(0)).collect();
        let dst_w: Vec<_> = dest.as_os_str().encode_wide().chain(Some(0)).collect();
        loop {
            // SAFETY: both paths are NUL-terminated, valid for this synchronous call.
            if unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), MOVEFILE_WRITE_THROUGH) } != 0 {
                return Ok(true);
            }
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::AlreadyExists {
                return Ok(false);
            }
            if matches!(error.raw_os_error(), Some(32 | 33)) && Instant::now() < deadline {
                std::thread::sleep(POLL);
                continue;
            }
            return Err(error);
        }
    }
}

fn verify_snapshot(
    path: &Path,
    loc: &DbLocation,
    sha: &str,
    version: i32,
    id: &str,
) -> Result<(), StartupDbIssue> {
    // A published DELETE-mode image is self-contained. A later journal or WAL
    // is not covered by the recorded digest and must not participate in reuse.
    for ext in ["db-wal", "db-journal"] {
        let sidecar = path.with_extension(ext);
        match fs::metadata(&sidecar) {
            Ok(meta) if meta.len() != 0 => {
                return Err(loc.issue(
                    &sidecar,
                    "backup_failed",
                    "Published compatibility snapshot has an unexpected SQLite sidecar",
                ))
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(loc.io(&sidecar, "backup_failed", e))
            }
            _ => {}
        }
    }
    if file_digest(path).map_err(|e| loc.io(path, "backup_failed", e))? != sha {
        return Err(loc.issue(
            path,
            "backup_failed",
            "Compatibility snapshot SHA-256 mismatch",
        ));
    }
    let conn = open_read_only(path, loc)?;
    quick_check(&conn, path, loc)?;
    let saved_version: i32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|e| loc.sqlite(path, "backup_failed", e))?;
    let saved_id = schema_id(&conn).map_err(|e| loc.sqlite(path, "backup_failed", e))?;
    if saved_version != version || saved_id != id {
        return Err(loc.issue(
            path,
            "backup_failed",
            "Compatibility snapshot schema mismatch",
        ));
    }
    Ok(())
}

fn save_snapshot(
    conn: &Connection,
    loc: &DbLocation,
    root: &Path,
    version: i32,
    id: &str,
    deadline: Instant,
) -> Result<String, StartupDbIssue> {
    durable_directory(root).map_err(|e| loc.io(root, "backup_failed", e))?;
    let dir = root.join("snapshots");
    durable_directory(&dir).map_err(|e| loc.io(&dir, "backup_failed", e))?;
    let temp = NamedTempFile::new_in(&dir).map_err(|e| loc.io(&dir, "backup_failed", e))?;
    let mut snapshot =
        Connection::open(temp.path()).map_err(|e| loc.sqlite(&dir, "backup_failed", e))?;
    backup_pages(conn, &mut snapshot, loc, &dir, deadline)?;
    snapshot
        .pragma_update(None, "journal_mode", "DELETE")
        .map_err(|e| loc.sqlite(&dir, "backup_failed", e))?;
    quick_check(&snapshot, &dir, loc)?;
    let copied_version: i32 = snapshot
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|e| loc.sqlite(&dir, "backup_failed", e))?;
    let copied_id = schema_id(&snapshot).map_err(|e| loc.sqlite(&dir, "backup_failed", e))?;
    if copied_version != version || copied_id != id {
        return Err(loc.issue(
            &dir,
            "backup_failed",
            "SQLite backup does not match the source snapshot",
        ));
    }
    snapshot
        .close()
        .map_err(|(_, e)| loc.sqlite(&dir, "backup_failed", e))?;
    let sha = file_digest(temp.path()).map_err(|e| loc.io(&dir, "backup_failed", e))?;
    let dest = dir.join(format!("{sha}.db"));
    if !publish(temp, &dest, deadline).map_err(|e| loc.io(&dest, "backup_failed", e))? {
        verify_snapshot(&dest, loc, &sha, version, id)?;
        sync_directory(&dir).map_err(|e| loc.io(&dir, "backup_failed", e))?;
    }
    Ok(sha)
}

fn valid_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn trusted_receipt(
    conn: &Connection,
    loc: &DbLocation,
    root: &Path,
    id: &str,
    version: i32,
    file: &str,
    adapter: SchemaAdapter,
) -> Result<Option<SchemaOwnership>, StartupDbIssue> {
    let path = loc.input();
    let mut stmt = conn
        .prepare(&format!("SELECT key FROM settings WHERE {BINDING_SQL}"))
        .map_err(|e| loc.sqlite(path, "open_failed", e))?;
    let mut rows = stmt
        .query([])
        .map_err(|e| loc.sqlite(path, "open_failed", e))?;
    while let Some(row) = rows
        .next()
        .map_err(|e| loc.sqlite(path, "open_failed", e))?
    {
        let key: String = row.get(0).map_err(|e| loc.sqlite(path, "open_failed", e))?;
        let Some(nonce) = key
            .strip_prefix(BINDING_PREFIX)
            .filter(|s| valid_hex(s, 32))
        else {
            continue;
        };
        let receipt_path = root.join("receipts").join(format!("{nonce}.json"));
        let bytes = match fs::read(&receipt_path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(loc.io(&receipt_path, "backup_failed", e)),
        };
        let receipt: Receipt = serde_json::from_slice(&bytes).map_err(|_| {
            loc.issue(
                &receipt_path,
                "backup_failed",
                "Invalid local compatibility receipt",
            )
        })?;
        if receipt.instance.nonce != nonce
            || receipt.file_id != file
            || receipt.schema_id != id
            || receipt.user_version != version
            || receipt.adapter != adapter
        {
            continue;
        }
        if !valid_hex(&receipt.snapshot_sha256, 64) {
            return Err(loc.issue(
                &receipt_path,
                "backup_failed",
                "Invalid snapshot reference in local receipt",
            ));
        }
        let snapshot = root
            .join("snapshots")
            .join(format!("{}.db", receipt.snapshot_sha256));
        verify_snapshot(&snapshot, loc, &receipt.snapshot_sha256, version, id)?;
        return Ok(Some(receipt.instance));
    }
    Ok(None)
}

fn save_receipt(
    root: &Path,
    receipt: &Receipt,
    loc: &DbLocation,
    deadline: Instant,
) -> Result<(), StartupDbIssue> {
    let dir = root.join("receipts");
    durable_directory(&dir).map_err(|e| loc.io(&dir, "backup_failed", e))?;
    let dest = dir.join(format!("{}.json", receipt.instance.nonce));
    let mut tmp = NamedTempFile::new_in(&dir).map_err(|e| loc.io(&dir, "backup_failed", e))?;
    let bytes = serde_json::to_vec(receipt).map_err(|_| {
        loc.issue(
            &dir,
            "backup_failed",
            "Cannot serialize database admission receipt",
        )
    })?;
    tmp.write_all(&bytes)
        .map_err(|e| loc.io(&dir, "backup_failed", e))?;
    if !publish(tmp, &dest, deadline).map_err(|e| loc.io(&dest, "backup_failed", e))? {
        return Err(loc.issue(
            &dest,
            "backup_failed",
            "Local admission nonce already exists",
        ));
    }
    Ok(())
}

pub(super) fn strip_bindings(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(&format!("DELETE FROM settings WHERE {BINDING_SQL}"), [])?;
    Ok(())
}

// src is the live database or a private raw staging copy. In the latter case
// file identifies the eventual target; clone or restore must never trust the
// source database's existing binding.
pub(crate) fn admit(
    conn: &mut Connection,
    loc: &DbLocation,
    rules: &CatalogRules,
    origin: Origin,
    file: &str,
    device: &Path,
    check: impl Fn(&Connection) -> Result<(), StartupDbIssue>,
) -> Result<Option<SchemaOwnership>, StartupDbIssue> {
    let root = device.join("schema-compat");
    let deadline = Instant::now() + WAIT;
    loop {
        let attempt: Result<_, StartupDbIssue> = (|| {
            let tx = conn
                .transaction()
                .map_err(|e| loc.sqlite(loc.input(), "open_failed", e))?;
            check(&tx)?;
            let disposition = loc.classify(&tx, rules)?;
            let SchemaDisposition::Compatible(adapter) = disposition else {
                return Ok(None);
            };
            let version = tx
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .map_err(|e| loc.sqlite(loc.input(), "open_failed", e))?;
            let id = schema_id(&tx).map_err(|e| loc.sqlite(loc.input(), "open_failed", e))?;
            if origin == Origin::Existing {
                quick_check(&tx, loc.input(), loc)?;
                if let Some(instance) =
                    trusted_receipt(&tx, loc, &root, &id, version, file, adapter)?
                {
                    return Ok(Some(instance));
                }
            }
            let snapshot_sha256 = save_snapshot(&tx, loc, &root, version, &id, deadline)?;
            let imported_port = if origin == Origin::CcImport {
                let conflict = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM proxy_config WHERE listen_port=15722)",
                        [],
                        |r| r.get::<_, bool>(0),
                    )
                    .map_err(|e| loc.sqlite(loc.input(), "open_failed", e))?;
                Some(if conflict { 15723 } else { 15722 })
            } else {
                None
            };
            let instance = SchemaOwnership {
                nonce: uuid::Uuid::new_v4().simple().to_string(),
                defer_routes: origin != Origin::Existing
                    || crate::cc_profile::alongside_cc_switch(),
                imported_port,
            };
            let receipt = Receipt {
                instance: instance.clone(),
                file_id: file.to_owned(),
                schema_id: id,
                user_version: version,
                adapter,
                snapshot_sha256,
                origin,
            };
            check(&tx)?;
            // Promote the read snapshot first. A stale WAL snapshot rolls back
            // and restarts without publishing an orphan receipt for every retry.
            strip_bindings(&tx).map_err(|e| loc.sqlite(&loc.target, "open_failed", e))?;
            save_receipt(&root, &receipt, loc, deadline)?;
            check(&tx)?;
            tx.execute(
                "INSERT INTO settings(key,value) VALUES (?1,?2)",
                [
                    &format!("{BINDING_PREFIX}{}", instance.nonce),
                    BINDING_VALUE,
                ],
            )
            .map_err(|e| loc.sqlite(&loc.target, "open_failed", e))?;
            tx.commit()
                .map_err(|e| loc.sqlite(&loc.target, "open_failed", e))?;
            Ok(Some(instance))
        })();
        match attempt {
            Err(e) if e.reason == "database_busy" && Instant::now() < deadline => {
                // A new SQLite transaction may see different business data even
                // when the schema and file ID are unchanged. Never reuse its
                // predecessor's snapshot or receipt without reading it again.
                std::thread::sleep(POLL)
            }
            result => return result,
        }
    }
}

pub(crate) fn deadline() -> Instant {
    Instant::now() + WAIT
}
