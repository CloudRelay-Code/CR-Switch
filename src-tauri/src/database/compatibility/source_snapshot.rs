//! Read a SQLite source without letting its VFS create WAL coordination files.
//! A checkpointed database is read under a verified filesystem observation. For
//! an active WAL, SQLite recovers committed frames on a private streamed image.
use super::super::admission::{self, DbLocation, StartupDbIssue};
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

const RETRY_LIMIT: Duration = Duration::from_secs(4);
const HEADER_SIZE: usize = 100;

#[derive(PartialEq, Eq)]
struct Stamp {
    id: String,
    length: u64,
    modified: SystemTime,
    #[cfg(unix)]
    changed: (i64, i64),
}

impl Stamp {
    fn read(file: &File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            id: admission::file_id(file)?,
            length: metadata.len(),
            modified: metadata.modified()?,
            #[cfg(unix)]
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }
}

struct SourceFile {
    path: PathBuf,
    file: File,
    first: Stamp,
    header: Vec<u8>,
}

impl SourceFile {
    fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let first = Stamp::read(&file)?;
        let mut header = Vec::new();
        (&mut file)
            .take(HEADER_SIZE as u64)
            .read_to_end(&mut header)?;
        Ok(Self {
            path: path.to_owned(),
            file,
            first,
            header,
        })
    }

    fn optional(path: &Path) -> io::Result<Option<Self>> {
        match Self::open(path) {
            Ok(file) => Ok(Some(file)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn unchanged(&self) -> io::Result<bool> {
        let current = Self::optional(&self.path)?;
        Ok(current.is_some_and(|file| file.first == self.first && file.header == self.header))
    }

    fn copy_to(
        &mut self,
        target: &Path,
        until: Instant,
        loc: &DbLocation,
    ) -> Result<[u8; 32], StartupDbIssue> {
        let mut output = File::create(target).map_err(|e| loc.io(target, "backup_failed", e))?;
        self.stream(until, loc, |bytes| {
            output
                .write_all(bytes)
                .map_err(|e| loc.io(target, "backup_failed", e))
        })
    }

    fn stream(
        &mut self,
        until: Instant,
        loc: &DbLocation,
        mut consume: impl FnMut(&[u8]) -> Result<(), StartupDbIssue>,
    ) -> Result<[u8; 32], StartupDbIssue> {
        self.file
            .rewind()
            .map_err(|e| loc.io(&self.path, "open_failed", e))?;
        let mut digest = Sha256::new();
        let mut remaining = self.first.length;
        let mut buffer = [0u8; 65536];
        while remaining > 0 {
            if Instant::now() >= until {
                return Err(loc.issue(
                    &self.path,
                    "database_busy",
                    "Source snapshot exceeded its time limit",
                ));
            }
            let cap = remaining.min(buffer.len() as u64) as usize;
            let n = self
                .file
                .read(&mut buffer[..cap])
                .map_err(|e| loc.io(&self.path, "open_failed", e))?;
            if n == 0 {
                return Err(loc.issue(
                    &self.path,
                    "database_busy",
                    "Source file shortened during its snapshot",
                ));
            }
            digest.update(&buffer[..n]);
            consume(&buffer[..n])?;
            remaining -= n as u64;
        }
        Ok(digest.finalize().into())
    }
}

struct SourceSet {
    main: SourceFile,
    wal: Option<SourceFile>,
    journal: Option<SourceFile>,
}

pub(crate) fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

impl SourceSet {
    fn open(path: &Path, loc: &DbLocation) -> Result<Self, StartupDbIssue> {
        let main = SourceFile::open(path).map_err(|e| loc.io(path, "open_failed", e))?;
        let wal = sidecar(path, "-wal");
        let journal = sidecar(path, "-journal");
        Ok(Self {
            main,
            wal: SourceFile::optional(&wal).map_err(|e| loc.io(&wal, "open_failed", e))?,
            journal: SourceFile::optional(&journal)
                .map_err(|e| loc.io(&journal, "open_failed", e))?,
        })
    }

    fn unchanged(&self, loc: &DbLocation, allow_wal_append: bool) -> Result<bool, StartupDbIssue> {
        if !self
            .main
            .unchanged()
            .map_err(|e| loc.io(&self.main.path, "open_failed", e))?
        {
            return Ok(false);
        }
        for (side, suffix) in [(&self.wal, "-wal"), (&self.journal, "-journal")] {
            let path = sidecar(&self.main.path, suffix);
            let unchanged = match side {
                Some(file) if allow_wal_append && suffix == "-wal" && file.header.len() >= 32 => {
                    SourceFile::optional(&path).map(|current| {
                        current.is_some_and(|current| {
                            current.first == file.first && current.header == file.header
                                || current.first.id == file.first.id
                                    && current.first.length > file.first.length
                                    && current.header.get(..32) == file.header.get(..32)
                        })
                    })
                }
                Some(file) => file.unchanged(),
                None => SourceFile::optional(&path).map(|file| file.is_none()),
            };
            if !unchanged.map_err(|e| loc.io(&path, "open_failed", e))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn contains_journal(&self) -> bool {
        self.wal.as_ref().is_some_and(|f| f.first.length > 0)
            || self
                .journal
                .as_ref()
                .is_some_and(|f| f.header.iter().take(8).any(|b| *b != 0))
    }

    fn active_image(
        &mut self,
        directory: &Path,
        loc: &DbLocation,
        until: Instant,
    ) -> Result<Option<Connection>, StartupDbIssue> {
        let image = directory.join("snapshot.db");
        let mut copies = Vec::new();
        for (src, dst) in [
            (Some(&mut self.main), image.clone()),
            (self.wal.as_mut(), sidecar(&image, "-wal")),
            (self.journal.as_mut(), sidecar(&image, "-journal")),
        ] {
            if let Some(src) = src {
                let sha = src.copy_to(&dst, until, loc)?;
                copies.push((src, sha));
            }
        }
        // A checkpoint can rewrite a database page in place; Windows also
        // defers last-write timestamps for open handles. Compare the streamed
        // result against the source once, then verify identities and headers.
        for (source, expected) in copies {
            let observed = source.stream(until, loc, |_| Ok(()))?;
            if observed != expected {
                return Ok(None);
            }
        }
        if !self.unchanged(loc, true)? {
            return Ok(None);
        }
        let conn = Connection::open(&image).map_err(|e| loc.sqlite(&image, "backup_failed", e))?;
        Ok(Some(conn))
    }
}

pub(crate) fn read<T>(
    path: &Path,
    loc: &DbLocation,
    mut operation: impl FnMut(&Connection) -> Result<T, StartupDbIssue>,
) -> Result<T, StartupDbIssue> {
    let retry_until = Instant::now() + RETRY_LIMIT;
    let stream_until = Instant::now() + admission::SNAPSHOT_TIMEOUT;
    loop {
        let mut sources = SourceSet::open(path, loc)?;
        let attempt = (|| {
            if sources.contains_journal() {
                let mut scratch = tempfile::Builder::new();
                scratch.prefix("crs-sqlite-source-");
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    scratch.permissions(fs::Permissions::from_mode(0o700));
                }
                let dir = scratch
                    .tempdir()
                    .map_err(|e| loc.io(&std::env::temp_dir(), "backup_failed", e))?;
                let Some(conn) = sources.active_image(dir.path(), loc, stream_until)? else {
                    return Ok(None);
                };
                let tx = conn
                    .unchecked_transaction()
                    .map_err(|e| loc.sqlite(path, "open_failed", e))?;
                // Recovery uses only the private WAL/journal, and ignores any
                // uncommitted WAL suffix when rebuilding its private SHM.
                return operation(&tx).map(Some);
            }
            let canonical = fs::canonicalize(path).map_err(|e| loc.io(path, "open_failed", e))?;
            let mut uri = url::Url::from_file_path(canonical).map_err(|_| {
                loc.issue(
                    path,
                    "open_failed",
                    "Database path cannot be represented for SQLite",
                )
            })?;
            uri.set_query(Some("mode=ro&immutable=1"));
            // A Windows UNC share is a filesystem path. SQLite builds without
            // ALLOW_URI_AUTHORITY require an empty URI authority for such paths.
            let filename = if uri.host_str().is_some() {
                uri.as_str().replacen("file://", "file:////", 1)
            } else {
                String::from(uri)
            };
            let conn = Connection::open_with_flags(
                filename,
                OpenFlags::SQLITE_OPEN_URI
                    | OpenFlags::SQLITE_OPEN_READ_ONLY
                    | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(|e| loc.sqlite(path, "open_failed", e))?;
            let tx = conn
                .unchecked_transaction()
                .map_err(|e| loc.sqlite(path, "open_failed", e))?;
            admission::check_identity(&tx, path, &sources.main.first.id, loc)?;
            let result = operation(&tx);
            if !sources.unchanged(loc, false)? {
                return Ok(None);
            }
            admission::check_identity(&tx, path, &sources.main.first.id, loc)?;
            result.map(Some)
        })();
        match attempt {
            Ok(Some(value)) => return Ok(value),
            Err(err) if err.reason != "database_busy" => return Err(err),
            _ if Instant::now() < retry_until => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                return Err(loc.issue(
                    path,
                    "database_busy",
                    "Database or journal changed during capture",
                ))
            }
        }
    }
}
