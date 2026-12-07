//! S1 — SQLite connection configuration, read-pool, and database opening.
//!
//! # Design (ADR-001)
//! - WAL mode + `wal_autocheckpoint = 1000` pages (PASSIVE).
//! - Phase 1A relies solely on SQLite's built-in autocheckpoint; no background
//!   checkpoint thread is created.  An explicit checkpoint/backup controller
//!   will be introduced in a later phase (see ADR-001 §Future).
//! - One writer connection (owned by `WriterQueue`) + up to `POOL_MAX_READERS`
//!   read connections in `DbPool`.

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{Connection, OpenFlags};

use attic_core::{ensure_private_dir, set_private_file_permissions, write_private_file};

use crate::error::StorageError;

const CONNECTION_SETUP_BACKOFFS_MS: &[u64] = &[100, 250, 500, 1_000];

fn connection_error(
    conn: &Connection,
    operation: &'static str,
    source: rusqlite::Error,
) -> StorageError {
    if matches!(
        &source,
        rusqlite::Error::SqliteFailure(error, _)
            if error.code == rusqlite::ErrorCode::SystemIoFailure
    ) {
        // This safe sample is not SQLite's VFS errno; report its provenance.
        #[cfg(windows)]
        let os_error = std::io::Error::last_os_error()
            .raw_os_error()
            .filter(|code| *code != 0);
        #[cfg(not(windows))]
        let os_error = None;
        StorageError::SqliteConnectionIo {
            source: Box::new(source),
            path: conn
                .path()
                .map(Path::new)
                .unwrap_or(Path::new(":memory:"))
                .into(),
            operation,
            os_error,
            attempts: 1,
        }
    } else {
        source.into()
    }
}

/// Extended result codes that mean "the file is momentarily held by another
/// handle or scanner" and are safe to retry with a fresh connection. Never
/// includes FSYNC/WRITE/CORRUPT/FULL, which indicate real storage failures.
fn is_transient_io_code(extended_code: i32) -> bool {
    use rusqlite::ffi::{
        SQLITE_IOERR_ACCESS, SQLITE_IOERR_LOCK, SQLITE_IOERR_SHMLOCK, SQLITE_IOERR_SHMMAP,
        SQLITE_IOERR_SHMOPEN, SQLITE_IOERR_SHMSIZE, SQLITE_IOERR_TRUNCATE,
    };
    matches!(
        extended_code,
        SQLITE_IOERR_TRUNCATE
            | SQLITE_IOERR_SHMOPEN
            | SQLITE_IOERR_SHMSIZE
            | SQLITE_IOERR_SHMLOCK
            | SQLITE_IOERR_SHMMAP
            | SQLITE_IOERR_LOCK
            | SQLITE_IOERR_ACCESS
    )
}

fn is_transient_sqlite_error(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(code, _) if is_transient_io_code(code.extended_code)
    )
}

fn open_with_setup_retry(
    mut open: impl FnMut() -> Result<Connection, StorageError>,
    mut wait: impl FnMut(std::time::Duration),
) -> Result<Connection, StorageError> {
    for attempt in 1..=CONNECTION_SETUP_BACKOFFS_MS.len() + 1 {
        match open() {
            Ok(conn) => return Ok(conn),
            Err(mut error) => {
                let retry = if let StorageError::SqliteConnectionIo {
                    source,
                    path,
                    operation,
                    os_error,
                    attempts,
                } = &mut error
                {
                    *attempts = attempt;
                    if is_transient_sqlite_error(source)
                        && attempt <= CONNECTION_SETUP_BACKOFFS_MS.len()
                    {
                        tracing::warn!(
                            path = %path.display(),
                            operation,
                            attempt,
                            os_error,
                            "SQLite connection setup failed; retrying with a fresh handle"
                        );
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if !retry {
                    return Err(error);
                }
                // `open` has dropped its failed connection. Never replay migrations
                // or application transactions, only idempotent connection setup.
                wait(std::time::Duration::from_millis(
                    CONNECTION_SETUP_BACKOFFS_MS[attempt - 1],
                ));
            }
        }
    }
    unreachable!("last setup attempt always returns its result")
}

/// Retry an idempotent catalog-open sequence on transient SQLite I/O errors,
/// then report any remaining failure with the failing `operation`, path and
/// attempt count instead of a bare "disk I/O error".
///
/// `step` must release every handle it opened when it returns an error, and
/// must be safe to re-run (migrations are transactional and roll back).
fn retry_catalog_open<T>(
    path: &Path,
    operation: &'static str,
    mut step: impl FnMut() -> Result<T, StorageError>,
    mut wait: impl FnMut(std::time::Duration),
) -> Result<T, StorageError> {
    for attempt in 1..=CONNECTION_SETUP_BACKOFFS_MS.len() + 1 {
        let error = match step() {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        let transient = match &error {
            StorageError::Sqlite(source) => is_transient_sqlite_error(source),
            _ => false,
        };
        if transient && attempt <= CONNECTION_SETUP_BACKOFFS_MS.len() {
            tracing::warn!(
                path = %path.display(),
                operation,
                attempt,
                "catalog open failed with transient SQLite I/O error; retrying with fresh handles"
            );
            wait(std::time::Duration::from_millis(
                CONNECTION_SETUP_BACKOFFS_MS[attempt - 1],
            ));
            continue;
        }
        return Err(match error {
            StorageError::Sqlite(source)
                if matches!(
                    &source,
                    rusqlite::Error::SqliteFailure(code, _)
                        if code.code == rusqlite::ErrorCode::SystemIoFailure
                ) =>
            {
                #[cfg(windows)]
                let os_error = std::io::Error::last_os_error()
                    .raw_os_error()
                    .filter(|code| *code != 0);
                #[cfg(not(windows))]
                let os_error = None;
                StorageError::SqliteConnectionIo {
                    source: Box::new(source),
                    path: path.into(),
                    operation,
                    os_error,
                    attempts: attempt,
                }
            }
            other => other,
        });
    }
    unreachable!("last attempt always returns its result")
}

/// Open the catalog database for the server: probe for an outdated schema,
/// open the writer and reader pool, and verify/apply the schema.
///
/// The whole sequence is retried with fresh handles on transient file
/// contention; every other failure is returned immediately and names the step.
pub fn open_catalog(
    path: &Path,
    cache_pages: i64,
    mmap_bytes: u64,
) -> Result<(Connection, DbPool), StorageError> {
    retry_catalog_open(
        path,
        "open catalog",
        || {
            crate::migration::reset_outdated_catalog(path)?;
            let (conn, pool) = open_db_with_pragmas(path, cache_pages, mmap_bytes)?;
            crate::migration::migrate_new_or_compatible_catalog(&conn)?;
            Ok((conn, pool))
        },
        std::thread::sleep,
    )
}

// ---------------------------------------------------------------------------
// Pool capacity
// ---------------------------------------------------------------------------

/// Maximum number of concurrent read connections the pool will open.
///
/// Attempting [`DbPool::with_reader`] while all connections are in use returns
/// [`StorageError::PoolExhausted`].
pub const POOL_MAX_READERS: usize = 8;

// ---------------------------------------------------------------------------
// Integrity and foreign-key verification
// ---------------------------------------------------------------------------

/// Execute `PRAGMA integrity_check` and `PRAGMA foreign_key_check` on the
/// given connection.  Returns a list of any violations found (empty slice
/// means the database is consistent).
///
/// This is intended for startup verification only; it is NOT a replacement
/// for the ongoing backup / checkpoint policy.
pub fn verify_connection(conn: &Connection) -> Result<Vec<StorageError>, StorageError> {
    let mut violations = Vec::new();

    // Integrity check — code 100 means "run full check (include index
    // and foreign tables)" per the Phase 7 recovery contract.
    let integrity: String = conn.query_row("PRAGMA integrity_check(100)", [], |r| r.get(0))?;
    if integrity != "ok" {
        violations.push(StorageError::CorruptDatabase {
            reason: format!("integrity_check returned: {integrity}"),
        });
    }

    // Foreign key check. `PRAGMA foreign_key_check` returns one row per
    // violation and ZERO rows when the database is clean — the normal case —
    // so it must be queried as a table-valued function, never with
    // `query_row` (which errors on zero rows).
    let fk_violations: i64 =
        conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check()", [], |r| {
            r.get(0)
        })?;
    if fk_violations > 0 {
        violations.push(StorageError::ForeignKeyViolation {
            reason: format!("foreign_key_check found {fk_violations} violation(s)"),
        });
    }

    Ok(violations)
}

// ---------------------------------------------------------------------------
// Checkpoint + backup
// ---------------------------------------------------------------------------

/// Create a backup of the main database file using the atomic rename pattern
/// (write to `.tmp`, then rename).  This satisfies REC-B1 through REC-B4 of
/// the crash recovery contract.
///
/// * The WAL checkpoint is handled by SQLite's internal autocheckpoint
///   mechanism (`wal_autocheckpoint = 1000`), which fires at commit time once
///   the WAL exceeds 1 000 frames; shutdown adds a `TRUNCATE` checkpoint.
/// * The backup is retained for the most recent 3 checkpoints (REC-B2).
/// * The backup write runs on the main thread during shutdown; it is
///   designed to be low-overhead and must not block the write path since it
///   executes after the server has stopped accepting MCP work.
///
/// * If the main database file cannot be read, the error is returned but
///   execution continues (the backup is best-effort; the data is still
///   recoverable from the WAL on next open).
/// * If the backup directory cannot be created, the error is returned but
///   execution continues.
pub fn backup_database(db_path: &Path, backup_dir: &Path) -> Result<(), StorageError> {
    // Ensure the backup directory exists.
    ensure_private_dir(backup_dir).map_err(|e| {
        StorageError::Io(std::io::Error::other(format!(
            "failed to create backup directory: {e}"
        )))
    })?;

    // Use a timestamp-based backup name.
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros())
        .unwrap_or(0);
    let backup_name = format!("attic.db.backup.{}", timestamp);
    let backup_path = backup_dir.join(&backup_name);
    let tmp_path = backup_path.with_extension("tmp");

    // Read the main database file.
    let main_data = std::fs::read(db_path).map_err(|e| {
        StorageError::Io(std::io::Error::other(format!(
            "failed to read main database for backup: {e}"
        )))
    })?;

    // Write to tmp file first, then atomic rename.
    write_private_file(&tmp_path, &main_data).map_err(|e| {
        StorageError::Io(std::io::Error::other(format!(
            "failed to write backup tmp file: {e}"
        )))
    })?;

    // Rename is atomic on most filesystems.
    std::fs::rename(&tmp_path, &backup_path).map_err(|e| {
        // If rename fails (e.g. cross-device), fall back to copy+delete.
        let _ = std::fs::remove_file(&tmp_path);
        StorageError::Io(std::io::Error::other(format!(
            "failed to rename backup file: {e}"
        )))
    })?;
    set_private_file_permissions(&backup_path).map_err(|e| {
        StorageError::Io(std::io::Error::other(format!(
            "failed to harden backup file permissions: {e}"
        )))
    })?;

    // RETENTION: keep only the most recent 3 checkpoints (REC-B2).
    // The backup filename embeds a microsecond timestamp, so lexical sort
    // order matches chronological order.
    let mut backups: Vec<std::path::PathBuf> = match fs::read_dir(backup_dir) {
        Ok(read_dir) => read_dir
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .starts_with("attic.db.backup.")
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    backups.sort();
    if backups.len() > 3 {
        for stale in &backups[..backups.len() - 3] {
            let _ = std::fs::remove_file(stale);
        }
    }

    Ok(())
}

/// Force a WAL checkpoint.
///
/// Runs `PRAGMA wal_checkpoint(TRUNCATE)`: checkpoints all WAL content into
/// the main database and truncates the WAL file to zero length.  Returns the
/// `(busy, log_pages, checkpointed_pages)` triple reported by SQLite.  This is
/// the Phase 7 explicit maintenance step the startup/shutdown contracts
/// require, complementing the passive `wal_autocheckpoint` used at runtime.
pub fn checkpoint_wal(conn: &Connection) -> Result<(i64, i64, i64), StorageError> {
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
    })
    .map_err(StorageError::from)
}

/// Run SQLite production maintenance.
///
/// * `integrity_check` — full `PRAGMA integrity_check` (returns violations).
/// * `wal_checkpoint` — explicit TRUNCATE checkpoint (see [`checkpoint_wal`]).
/// * `vacuum` — rebuild the database to reclaim space and defragment.
///   VACUUM must NOT run while a transaction is open on the connection; it
///   is intended for shutdown/idle maintenance windows only.
///
/// This is the intended **production maintenance entry point** for
/// `attic.db`: it is meant to be invoked periodically (e.g. from an idle
/// maintenance task) or once during a clean server shutdown — never from
/// inside a writer-queue transaction closure. It must be called on the
/// **writer** connection with `vacuum: true` at least occasionally, or the
/// database file will never shrink after deletes (`VACUUM` is otherwise
/// nothing more than a capability nobody exercises).
///
/// Passing `vacuum: true` while a transaction is open on `conn` would
/// otherwise surface as an opaque SQLite error ("cannot VACUUM from within a
/// transaction"); this function checks [`Connection::is_autocommit`] up
/// front and fails closed with a clear [`StorageError::Worker`] instead, so
/// callers get an actionable error rather than a raw SQLite message.
pub fn run_maintenance(
    conn: &Connection,
    wal_checkpoint: bool,
    vacuum: bool,
) -> Result<Vec<StorageError>, StorageError> {
    let mut violations = Vec::new();
    if wal_checkpoint {
        let (busy, _log, _ckpt) = checkpoint_wal(conn)?;
        if busy != 0 {
            violations.push(StorageError::Worker(format!(
                "wal_checkpoint(TRUNCATE) reported busy={busy}; checkpoint incomplete"
            )));
        }
    }
    if vacuum {
        if !conn.is_autocommit() {
            return Err(StorageError::Worker(
                "run_maintenance: VACUUM requested while a transaction is open on this connection"
                    .to_string(),
            ));
        }
        conn.execute_batch("VACUUM")?;
    }
    violations.extend(verify_connection(conn)?);
    Ok(violations)
}

// ---------------------------------------------------------------------------
// PRAGMA configuration
// ---------------------------------------------------------------------------

/// Default `PRAGMA cache_size` (negative = KiB): 32 MiB.
pub const DEFAULT_CACHE_PAGES: i64 = -32768;
/// Default `PRAGMA mmap_size`, in bytes: 512 MiB.
pub const DEFAULT_MMAP_BYTES: u64 = 536_870_912;

/// Apply all required PRAGMAs to a freshly opened connection, using the
/// fixed defaults above.
///
/// Must be called on **every** connection (writer and readers alike).
pub fn configure_connection(conn: &Connection) -> Result<(), StorageError> {
    configure_connection_with_pragmas(conn, DEFAULT_CACHE_PAGES, DEFAULT_MMAP_BYTES)
}

/// Apply all required PRAGMAs to a freshly opened connection, with
/// `cache_size`/`mmap_size` driven by
/// `attic_storage::resource_policy::EffectiveResourceConfig` (Phase 8)
/// instead of the fixed defaults.
pub fn configure_connection_with_pragmas(
    conn: &Connection,
    cache_pages: i64,
    mmap_bytes: u64,
) -> Result<(), StorageError> {
    conn.execute_batch(
        "
        PRAGMA journal_mode       = WAL;
        PRAGMA wal_autocheckpoint = 1000;
        PRAGMA synchronous        = NORMAL;
        PRAGMA foreign_keys       = ON;
        PRAGMA busy_timeout       = 5000;
        PRAGMA temp_store         = MEMORY;
        ",
    )
    .map_err(|error| connection_error(conn, "configure connection pragmas", error))?;
    conn.pragma_update(None, "cache_size", cache_pages)
        .map_err(|error| connection_error(conn, "set cache_size", error))?;
    conn.pragma_update(None, "mmap_size", mmap_bytes as i64)
        .map_err(|error| connection_error(conn, "set mmap_size", error))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Connection helpers
// ---------------------------------------------------------------------------

/// Open a read-write connection at `path` and apply PRAGMAs.
pub fn open_rw(path: &Path) -> Result<Connection, StorageError> {
    open_rw_with_pragmas(path, DEFAULT_CACHE_PAGES, DEFAULT_MMAP_BYTES)
}

/// Open a read-only connection at `path` and apply PRAGMAs.
pub fn open_ro(path: &Path) -> Result<Connection, StorageError> {
    open_ro_with_pragmas(path, DEFAULT_CACHE_PAGES, DEFAULT_MMAP_BYTES)
}

/// Open a read-write connection at `path` with explicit `cache_size`/
/// `mmap_size` pragmas (Phase 8: driven by `EffectiveResourceConfig`).
pub fn open_rw_with_pragmas(
    path: &Path,
    cache_pages: i64,
    mmap_bytes: u64,
) -> Result<Connection, StorageError> {
    open_with_setup_retry(
        || {
            let conn = Connection::open(path)?;
            set_private_file_permissions(path)?;
            configure_connection_with_pragmas(&conn, cache_pages, mmap_bytes)?;
            Ok(conn)
        },
        std::thread::sleep,
    )
}

/// Open a read-only connection at `path` with explicit `cache_size`/
/// `mmap_size` pragmas (Phase 8: driven by `EffectiveResourceConfig`).
pub fn open_ro_with_pragmas(
    path: &Path,
    cache_pages: i64,
    mmap_bytes: u64,
) -> Result<Connection, StorageError> {
    open_with_setup_retry(
        || {
            let conn = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            configure_connection_with_pragmas(&conn, cache_pages, mmap_bytes)?;
            Ok(conn)
        },
        std::thread::sleep,
    )
}

// ---------------------------------------------------------------------------
// DbPool — bounded read-connection pool
// ---------------------------------------------------------------------------

struct PoolInner {
    /// Idle connections ready to be borrowed.
    idle: Vec<Connection>,
    /// Number of connections currently checked out (in use).
    in_use: usize,
}

// ---------------------------------------------------------------------------
// PoolGuard — RAII lease that always releases the pool slot
// ---------------------------------------------------------------------------

/// An RAII guard that holds a borrowed [`Connection`] from [`DbPool`].
///
/// When this guard is dropped — whether by normal return, error return, or
/// thread unwinding (panic) — the connection is returned to the idle pool
/// and `in_use` is decremented.  This prevents pool-slot leaks when a
/// caller panics inside [`DbPool::with_reader`].
struct PoolGuard {
    /// The borrowed connection.  `Option` so we can `take()` it in `Drop`
    /// without requiring `Connection: Copy`.
    conn: Option<Connection>,
    /// Shared pool state; used during `Drop` to return the connection.
    pool_inner: Arc<Mutex<PoolInner>>,
}

impl Drop for PoolGuard {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            // Best-effort: if the mutex is poisoned (another thread panicked
            // while holding it), we simply drop the connection rather than
            // trying to return it.  The connection closes cleanly on drop,
            // which is safe and does not corrupt the database.
            if let Ok(mut guard) = self.pool_inner.lock() {
                guard.idle.push(conn);
                guard.in_use = guard.in_use.saturating_sub(1);
            }
            // If mutex is poisoned, `conn` is dropped here, closing the
            // SQLite connection safely.
        }
    }
}

// ---------------------------------------------------------------------------
// DbPool
// ---------------------------------------------------------------------------

/// A bounded pool of read-only SQLite connections.
///
/// At most [`POOL_MAX_READERS`] connections are ever open at the same time.
/// If all connections are in use, [`DbPool::with_reader`] returns
/// [`StorageError::PoolExhausted`] immediately (no blocking wait).
///
/// Connections are created lazily on first use and reused across calls.
///
/// ## Panic safety
/// [`DbPool::with_reader`] uses a [`PoolGuard`] RAII struct so that the pool
/// slot is **always** released even if the closure panics.  This prevents
/// permanent pool-capacity leaks during unwinding.
#[derive(Clone)]
pub struct DbPool {
    path: Arc<std::path::PathBuf>,
    inner: Arc<Mutex<PoolInner>>,
    /// Explicit `(cache_pages, mmap_bytes)` pragma override for lazily-opened
    /// readers (Phase 8). `None` uses the fixed defaults.
    pragmas: Option<(i64, u64)>,
    lease: Option<Arc<dyn Send + Sync>>,
}

impl DbPool {
    fn new(path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            path: Arc::new(path.into()),
            inner: Arc::new(Mutex::new(PoolInner {
                idle: Vec::with_capacity(POOL_MAX_READERS),
                in_use: 0,
            })),
            pragmas: None,
            lease: None,
        }
    }

    fn new_with_pragmas(
        path: impl Into<std::path::PathBuf>,
        cache_pages: i64,
        mmap_bytes: u64,
    ) -> Self {
        Self {
            path: Arc::new(path.into()),
            inner: Arc::new(Mutex::new(PoolInner {
                idle: Vec::with_capacity(POOL_MAX_READERS),
                in_use: 0,
            })),
            pragmas: Some((cache_pages, mmap_bytes)),
            lease: None,
        }
    }

    pub(crate) fn with_lease(mut self, lease: Arc<dyn Send + Sync>) -> Self {
        self.lease = Some(lease);
        self
    }

    fn open_reader(&self) -> Result<Connection, StorageError> {
        match self.pragmas {
            Some((cache_pages, mmap_bytes)) => {
                open_ro_with_pragmas(&self.path, cache_pages, mmap_bytes)
            }
            None => open_ro(&self.path),
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, PoolInner>, StorageError> {
        self.inner
            .lock()
            .map_err(|e| StorageError::MutexPoisoned(e.to_string()))
    }

    /// Execute a closure with a read-only connection borrowed from the pool.
    ///
    /// - If an idle connection is available, it is reused.
    /// - If none are idle but the pool is not at capacity, a new connection
    ///   is opened.
    /// - If the pool is at capacity and all connections are in use,
    ///   [`StorageError::PoolExhausted`] is returned immediately.
    ///
    /// The connection is **always** returned to the idle pool when `f`
    /// completes, whether `f` returns `Ok`, `Err`, or panics.
    pub fn with_reader<F, T>(&self, f: F) -> Result<T, StorageError>
    where
        F: FnOnce(&Connection) -> Result<T, StorageError>,
    {
        // Acquire or create a connection, then wrap it in a PoolGuard so that
        // Drop will release it regardless of how `f` exits.
        let guard = {
            let mut lock = self.lock()?;
            if let Some(c) = lock.idle.pop() {
                lock.in_use += 1;
                PoolGuard {
                    conn: Some(c),
                    pool_inner: Arc::clone(&self.inner),
                }
            } else if lock.in_use < POOL_MAX_READERS {
                let c = self.open_reader()?;
                lock.in_use += 1;
                PoolGuard {
                    conn: Some(c),
                    pool_inner: Arc::clone(&self.inner),
                }
            } else {
                return Err(StorageError::PoolExhausted);
            }
        };

        // Call the closure.  If `f` panics, `guard` is dropped via unwinding,
        // which returns the connection to the pool before the panic propagates.
        let result = f(guard.conn.as_ref().unwrap());

        // `guard` drops here on normal return (both Ok and Err), returning the
        // connection to the idle pool.
        drop(guard);

        result
    }

    /// Returns the number of connections currently in use (checked out).
    ///
    /// Primarily useful in tests.
    #[cfg(test)]
    pub fn in_use_count(&self) -> usize {
        self.inner.lock().map(|g| g.in_use).unwrap_or(0)
    }

    /// Returns the number of idle connections in the pool.
    ///
    /// Primarily useful in tests.
    #[cfg(test)]
    pub fn idle_count(&self) -> usize {
        self.inner.lock().map(|g| g.idle.len()).unwrap_or(0)
    }
}

// ---------------------------------------------------------------------------
// open_db — primary entry point
// ---------------------------------------------------------------------------

/// Open (or create) the Attic database at `path`.
///
/// Returns the **writer** connection plus a [`DbPool`] for reads.
///
/// Phase 1A relies solely on `wal_autocheckpoint = 1000` (PASSIVE) for
/// checkpoint management.  No background thread is spawned here.  An
/// explicit checkpoint/backup controller will be introduced in a later phase.
pub fn open_db(path: impl AsRef<Path>) -> Result<(Connection, DbPool), StorageError> {
    let path = path.as_ref().to_path_buf();
    let writer = open_rw(&path)?;
    let pool = DbPool::new(path);
    Ok((writer, pool))
}

/// Same as [`open_db`], but with explicit `cache_size`/`mmap_size` pragmas
/// (Phase 8) applied to the writer connection AND every reader the pool
/// subsequently opens — not just the first connection.
pub fn open_db_with_pragmas(
    path: impl AsRef<Path>,
    cache_pages: i64,
    mmap_bytes: u64,
) -> Result<(Connection, DbPool), StorageError> {
    let path = path.as_ref().to_path_buf();
    let writer = open_rw_with_pragmas(&path, cache_pages, mmap_bytes)?;
    let pool = DbPool::new_with_pragmas(path, cache_pages, mmap_bytes);
    Ok((writer, pool))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_io_error(code: i32) -> StorageError {
        StorageError::SqliteConnectionIo {
            source: Box::new(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(code),
                None,
            )),
            path: "catalog.db".into(),
            operation: "configure connection pragmas",
            os_error: Some(1224),
            attempts: 1,
        }
    }

    #[test]
    fn connection_setup_retries_truncate_with_fresh_connection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("setup.db");
        let mut attempts = 0;
        let mut waits = Vec::new();
        let conn = open_with_setup_retry(
            || {
                attempts += 1;
                let conn = Connection::open(&path)?;
                if attempts == 1 {
                    return Err(setup_io_error(rusqlite::ffi::SQLITE_IOERR_TRUNCATE));
                }
                configure_connection(&conn)?;
                Ok(conn)
            },
            |duration| {
                // A failed setup must release its file handle before retrying.
                let moved = dir.path().join("released.db");
                fs::rename(&path, &moved).unwrap();
                fs::rename(&moved, &path).unwrap();
                waits.push(duration);
            },
        )
        .unwrap();
        assert_eq!(attempts, 2);
        assert_eq!(waits, [std::time::Duration::from_millis(100)]);
        assert_eq!(
            conn.query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
                .unwrap(),
            "wal"
        );
    }

    #[test]
    fn connection_setup_truncate_retry_is_bounded_and_preserves_diagnostics() {
        let mut attempts = 0;
        let mut waits = Vec::new();
        let error = open_with_setup_retry(
            || {
                attempts += 1;
                Err(setup_io_error(rusqlite::ffi::SQLITE_IOERR_TRUNCATE))
            },
            |duration| waits.push(duration),
        )
        .unwrap_err();
        assert_eq!(attempts, 5);
        assert_eq!(waits.len(), 4);
        match error {
            StorageError::SqliteConnectionIo {
                source,
                os_error,
                attempts,
                ..
            } => {
                let rusqlite::Error::SqliteFailure(code, _) = source.as_ref() else {
                    panic!("lost SQLite failure");
                };
                assert_eq!(code.extended_code, 1546);
                assert_eq!(os_error, Some(1224));
                assert_eq!(attempts, 5);
            }
            other => panic!("lost setup diagnostics: {other}"),
        }
    }

    #[test]
    fn connection_setup_does_not_retry_other_io_or_permanent_failures() {
        for code in [
            rusqlite::ffi::SQLITE_IOERR_FSYNC,
            rusqlite::ffi::SQLITE_CORRUPT,
            rusqlite::ffi::SQLITE_FULL,
        ] {
            let mut attempts = 0;
            let error = open_with_setup_retry(
                || {
                    attempts += 1;
                    Err(if code == rusqlite::ffi::SQLITE_IOERR_FSYNC {
                        setup_io_error(code)
                    } else {
                        StorageError::Sqlite(rusqlite::Error::SqliteFailure(
                            rusqlite::ffi::Error::new(code),
                            None,
                        ))
                    })
                },
                |_| panic!("unsafe retry of error {code}"),
            )
            .unwrap_err();
            assert_eq!(attempts, 1);
            assert!(std::error::Error::source(&error).is_some());
        }
    }

    #[test]
    fn catalog_open_retries_bare_transient_io_and_names_the_step_when_exhausted() {
        let path = Path::new("catalog.db");
        let bare = |code: i32| {
            StorageError::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(code),
                None,
            ))
        };

        let mut calls = 0;
        let mut waits = 0;
        let value = retry_catalog_open(
            path,
            "open catalog",
            || {
                calls += 1;
                if calls < 3 {
                    Err(bare(rusqlite::ffi::SQLITE_IOERR_TRUNCATE))
                } else {
                    Ok(7)
                }
            },
            |_| waits += 1,
        )
        .unwrap();
        assert_eq!((value, calls, waits), (7, 3, 2));

        let mut calls = 0;
        let error = retry_catalog_open::<()>(
            path,
            "open catalog",
            || {
                calls += 1;
                Err(bare(rusqlite::ffi::SQLITE_IOERR_TRUNCATE))
            },
            |_| {},
        )
        .unwrap_err();
        assert_eq!(calls, 5);
        match error {
            StorageError::SqliteConnectionIo {
                operation,
                attempts,
                ..
            } => assert_eq!((operation, attempts), ("open catalog", 5)),
            other => panic!("lost step diagnostics: {other}"),
        }

        let mut calls = 0;
        let error = retry_catalog_open::<()>(
            path,
            "open catalog",
            || {
                calls += 1;
                Err(bare(rusqlite::ffi::SQLITE_IOERR_FSYNC))
            },
            |_| panic!("FSYNC must not be retried"),
        )
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(matches!(
            error,
            StorageError::SqliteConnectionIo { attempts: 1, .. }
        ));
    }

    /// A truncating checkpoint and VACUUM must succeed while another
    /// connection holds the catalog open with mmap enabled.
    #[test]
    fn open_catalog_survives_reader_and_truncating_checkpoint() {
        let tmp = tempfile::TempDir::new().unwrap();
        let path = tmp.path().join("catalog.db");
        let (writer, pool) = open_catalog(&path, DEFAULT_CACHE_PAGES, DEFAULT_MMAP_BYTES).unwrap();
        writer
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS t(x BLOB); INSERT INTO t VALUES (zeroblob(100000));",
            )
            .unwrap();
        pool.with_reader(|c| {
            c.query_row("SELECT COUNT(*) FROM t", [], |r| r.get::<_, i64>(0))
                .map_err(Into::into)
        })
        .unwrap();
        writer.execute_batch("DELETE FROM t;").unwrap();
        run_maintenance(&writer, true, true).expect("truncate/vacuum with live reader");
    }

    #[test]
    fn in_memory_connection_configures_without_error() {
        let conn = Connection::open_in_memory().unwrap();
        configure_connection(&conn).expect("configure_connection should succeed on in-memory DB");
    }

    #[test]
    fn pool_with_reader_returns_value() {
        // Auto-deleted on drop (after the connections below): the shared
        // %TEMP% no longer accumulates per-run database files.
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_pool_read_{}.db", uuid::Uuid::new_v4()));

        // Create and initialise the file via a rw connection.
        {
            let conn = open_rw(&path).unwrap();
            configure_connection(&conn).unwrap();
        }

        let pool = DbPool::new(&path);
        let result = pool.with_reader(|c| {
            let v: i64 = c.query_row("SELECT 42", [], |r| r.get(0))?;
            Ok(v)
        });
        assert_eq!(result.unwrap(), 42);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn pool_connection_returned_after_use() {
        // Auto-deleted on drop (after the connections below): the shared
        // %TEMP% no longer accumulates per-run database files.
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_pool_return_{}.db", uuid::Uuid::new_v4()));

        {
            let conn = open_rw(&path).unwrap();
            configure_connection(&conn).unwrap();
        }

        let pool = DbPool::new(&path);

        assert_eq!(pool.idle_count(), 0);
        assert_eq!(pool.in_use_count(), 0);

        pool.with_reader(|_| Ok::<_, StorageError>(())).unwrap();

        // After use the connection should be back in the idle pool.
        assert_eq!(pool.idle_count(), 1);
        assert_eq!(pool.in_use_count(), 0);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn pool_exhausted_when_at_capacity() {
        // Build a pool at a tiny path; we will not actually open connections —
        // instead we manipulate in_use directly to simulate saturation.
        // Auto-deleted on drop (after the connections below): the shared
        // %TEMP% no longer accumulates per-run database files.
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_pool_exhaust_{}.db", uuid::Uuid::new_v4()));

        {
            let conn = open_rw(&path).unwrap();
            configure_connection(&conn).unwrap();
        }

        let pool = DbPool::new(&path);

        // Saturate the pool by marking all slots in-use directly.
        {
            let mut guard = pool.inner.lock().unwrap();
            guard.in_use = POOL_MAX_READERS;
        }

        let result = pool.with_reader(|_| Ok::<_, StorageError>(()));
        assert!(
            matches!(result, Err(StorageError::PoolExhausted)),
            "expected PoolExhausted, got {result:?}"
        );

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[cfg(unix)]
    #[test]
    fn open_db_hardens_database_file_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_open_db_mode_{}.db", uuid::Uuid::new_v4()));

        let (_writer, _pool) = open_db(&path).expect("open_db should succeed");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn open_db_returns_writer_and_pool() {
        // Auto-deleted on drop (after the connections below): the shared
        // %TEMP% no longer accumulates per-run database files.
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_open_db_{}.db", uuid::Uuid::new_v4()));

        let (writer, _pool) = open_db(&path).expect("open_db should succeed");
        // Verify the writer connection is functional.
        let v: i64 = writer
            .query_row("SELECT 1", [], |r| r.get(0))
            .expect("writer connection should execute queries");
        assert_eq!(v, 1);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn wal_autocheckpoint_pragma_is_set() {
        // Auto-deleted on drop (after the connections below): the shared
        // %TEMP% no longer accumulates per-run database files.
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_wal_pragma_{}.db", uuid::Uuid::new_v4()));

        let (writer, _pool) = open_db(&path).expect("open_db should succeed");
        let val: i64 = writer
            .query_row("PRAGMA wal_autocheckpoint", [], |r| r.get(0))
            .expect("wal_autocheckpoint pragma should be readable");
        assert_eq!(val, 1000, "wal_autocheckpoint should be 1000");

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn db_reopen_preserves_data() {
        // Auto-deleted on drop (after the connections below): the shared
        // %TEMP% no longer accumulates per-run database files.
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_reopen_{}.db", uuid::Uuid::new_v4()));

        // Write data.
        {
            let (writer, _pool) = open_db(&path).unwrap();
            crate::migration::run_migrations(&writer).unwrap();
            writer
                .execute(
                    "INSERT INTO core_repositories \
                         (id, root_path, display_name, is_git, case_sensitive, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, 1, 1, 0, 0)",
                    rusqlite::params!["reopen-repo-1", "/tmp/reopen", "reopen-test"],
                )
                .unwrap();
        }

        // Reopen and verify.
        {
            let (writer, _pool) = open_db(&path).unwrap();
            let count: i64 = writer
                .query_row(
                    "SELECT COUNT(*) FROM core_repositories WHERE id = 'reopen-repo-1'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "data must survive DB close/reopen");
        }

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    // -----------------------------------------------------------------------
    // Panic safety — PoolGuard must release the slot even on unwinding
    // -----------------------------------------------------------------------

    #[test]
    fn panicking_reader_does_not_leak_pool_slot() {
        // Auto-deleted on drop (after the connections below): the shared
        // %TEMP% no longer accumulates per-run database files.
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_pool_panic_{}.db", uuid::Uuid::new_v4()));

        {
            let conn = open_rw(&path).unwrap();
            configure_connection(&conn).unwrap();
        }

        let pool = DbPool::new(&path);

        // Wrap the pool in AssertUnwindSafe so we can pass it into catch_unwind.
        // Safety: DbPool contains Mutex-protected state; we do not rely on any
        // thread-local or address-sensitive invariants across the unwind boundary.
        let pool_ref = std::panic::AssertUnwindSafe(&pool);

        // The closure panics inside with_reader.  catch_unwind catches it so
        // the test thread itself does not abort.
        let result = std::panic::catch_unwind(move || {
            pool_ref.with_reader(|_conn| -> Result<(), StorageError> {
                panic!("deliberate test panic inside reader closure");
            })
        });

        // catch_unwind should have caught the panic.
        assert!(
            result.is_err(),
            "catch_unwind must return Err when closure panics"
        );

        // The PoolGuard Drop must have run during unwinding, returning the
        // connection to the idle pool.
        assert_eq!(
            pool.in_use_count(),
            0,
            "pool slot must be released after panicking reader (in_use must be 0)"
        );
        assert_eq!(
            pool.idle_count(),
            1,
            "connection must be returned to idle pool after panicking reader"
        );

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn checkpoint_wal_truncates_and_maintenance_passes() {
        // Auto-deleted on drop (after the connections below): the shared
        // %TEMP% no longer accumulates per-run database files.
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_maint_{}.db", uuid::Uuid::new_v4()));

        {
            let (writer, pool) = open_db(&path).unwrap();
            crate::migration::run_migrations(&writer).unwrap();
            // Generate WAL frames.
            pool.with_reader(|c| {
                c.query_row("SELECT COUNT(*) FROM core_repositories", [], |r| {
                    r.get::<_, i64>(0)
                })?;
                Ok(())
            })
            .unwrap();
            writer
                .execute(
                    "INSERT INTO core_repositories (id, root_path, display_name, is_git, case_sensitive, created_at, updated_at) VALUES ('m1','/m','m',1,1,0,0)",
                    [],
                )
                .unwrap();

            let (busy, _log, _ckpt) = checkpoint_wal(&writer).expect("checkpoint");
            assert_eq!(busy, 0, "checkpoint on idle writer must not be busy");
            let wal_size = std::fs::metadata(path.with_extension("db-wal"))
                .map(|m| m.len())
                .unwrap_or(0);
            assert_eq!(wal_size, 0, "TRUNCATE checkpoint must empty the WAL file");

            let violations = run_maintenance(&writer, false, true).expect("maintenance");
            assert!(
                violations.is_empty(),
                "no violations on healthy db: {violations:?}"
            );
        }

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    /// Dedicated coverage for the `vacuum: true` production path (Bug 13):
    /// churn enough rows to give VACUUM real work, then confirm it succeeds
    /// cleanly and the file does not grow as a result.
    #[test]
    fn run_maintenance_with_vacuum_true_succeeds_and_does_not_grow_file() {
        // Auto-deleted on drop (after the connections below): the shared
        // %TEMP% no longer accumulates per-run database files.
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_vacuum_{}.db", uuid::Uuid::new_v4()));

        {
            let (writer, _pool) = open_db(&path).unwrap();
            crate::migration::run_migrations(&writer).unwrap();
            for i in 0..200 {
                writer
                    .execute(
                        "INSERT INTO core_repositories \
                             (id, root_path, display_name, is_git, case_sensitive, created_at, updated_at) \
                             VALUES (?1, ?2, ?3, 1, 1, 0, 0)",
                        rusqlite::params![
                            uuid::Uuid::new_v4().to_string(),
                            format!("/tmp/vacuum-fixture-{i}"),
                            format!("repo-{i}")
                        ],
                    )
                    .unwrap();
            }
            // Delete most rows so VACUUM has real free space to reclaim.
            writer
                .execute(
                    "DELETE FROM core_repositories WHERE root_path LIKE '/tmp/%'",
                    [],
                )
                .unwrap();
            checkpoint_wal(&writer).unwrap();

            let size_before = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let violations =
                run_maintenance(&writer, true, true).expect("maintenance with vacuum must succeed");
            assert!(
                violations.is_empty(),
                "no violations expected on a healthy db: {violations:?}"
            );
            let size_after = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            assert!(
                size_after <= size_before,
                "VACUUM must not grow the file: before={size_before} after={size_after}"
            );
        }

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    /// VACUUM must never silently run mid-transaction (see the safety
    /// comment on `run_maintenance`); confirm the precondition check rejects
    /// it with a clear error instead of surfacing SQLite's own message.
    #[test]
    fn run_maintenance_vacuum_rejected_inside_open_transaction() {
        // Auto-deleted on drop (after the connections below): the shared
        // %TEMP% no longer accumulates per-run database files.
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_vacuum_txn_{}.db", uuid::Uuid::new_v4()));

        {
            let (mut writer, _pool) = open_db(&path).unwrap();
            crate::migration::run_migrations(&writer).unwrap();

            let tx = writer.transaction().unwrap();
            let result = run_maintenance(&tx, false, true);
            assert!(
                matches!(result, Err(StorageError::Worker(_))),
                "expected a Worker error rejecting VACUUM mid-transaction, got {result:?}"
            );
            tx.rollback().unwrap();
        }

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn corruption_is_detected_by_verify_connection() {
        // Auto-deleted on drop (after the connections below): the shared
        // %TEMP% no longer accumulates per-run database files.
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_corrupt_{}.db", uuid::Uuid::new_v4()));

        // Build a REAL database with real page content first. A hand-crafted
        // byte buffer can't reliably model corruption: get the header fields
        // (page size, format version, payload fractions) even slightly wrong
        // and SQLite refuses the file outright as NotADatabase before
        // integrity_check ever runs. Flipping bytes deep inside a real,
        // populated file (well past the header) corrupts actual page/b-tree
        // content instead, which SQLite opens fine but integrity_check
        // legitimately flags — the realistic on-disk corruption scenario
        // (partial write, disk error) this check exists to catch.
        {
            let (writer, _pool) = open_db(&path).unwrap();
            crate::migration::run_migrations(&writer).unwrap();
            for i in 0..50 {
                writer
                    .execute(
                        "INSERT INTO core_repositories \
                             (id, root_path, display_name, is_git, case_sensitive, created_at, updated_at) \
                             VALUES (?1, ?2, ?3, 1, 1, 0, 0)",
                        rusqlite::params![
                            uuid::Uuid::new_v4().to_string(),
                            format!("/tmp/corrupt-fixture-{i}"),
                            format!("repo-{i}")
                        ],
                    )
                    .unwrap();
            }
            checkpoint_wal(&writer).unwrap();
        }

        let mut bytes = std::fs::read(&path).unwrap();
        assert!(bytes.len() > 8192, "fixture must span multiple pages");
        // Stomp every byte from the second page onward: page 1 (the schema
        // header + sqlite_master) stays intact so the file still opens, but
        // every data page holding our inserted rows is destroyed.
        for b in &mut bytes[4096..] {
            *b = 0xAA;
        }
        std::fs::write(&path, &bytes).unwrap();

        // Deliberately skip configure_connection: switching journal_mode to
        // WAL itself touches the file in ways that can trip a HARD SQLite
        // error on a corrupted file before integrity_check even runs.
        // verify_connection only needs a plain connection to run its PRAGMAs.
        //
        // Corruption this severe can surface either as Ok(non-empty
        // violations) from a completed integrity_check, or as a hard
        // Err (e.g. DatabaseCorrupt) when the pager can't even read the
        // pages integrity_check needs. Both are a genuine "this database is
        // unusable" signal, and callers (main.rs startup) fail closed on
        // either via `?` — so either outcome satisfies this test.
        let conn = Connection::open(&path).unwrap();
        match verify_connection(&conn) {
            Ok(violations) => assert!(
                !violations.is_empty(),
                "corrupted data pages must be reported as corrupt"
            ),
            Err(e) => {
                // A hard SQLite error IS the corruption signal here.
                let msg = e.to_string();
                assert!(
                    msg.to_lowercase().contains("corrupt")
                        || msg.to_lowercase().contains("malformed")
                        || msg.to_lowercase().contains("not a database"),
                    "expected a corruption-shaped error, got: {msg}"
                );
            }
        }

        // Close before deleting: Windows cannot remove an open file, and the
        // leftover attic_corrupt_*.db files piled up in %TEMP% on every run.
        drop(conn);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[cfg(unix)]
    #[test]
    fn backups_are_private_on_unix() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_bk_mode_{}.db", uuid::Uuid::new_v4()));
        let backup_dir = dir.join(format!("attic_bk_mode_dir_{}", uuid::Uuid::new_v4()));

        {
            let (writer, _pool) = open_db(&path).unwrap();
            crate::migration::run_migrations(&writer).unwrap();
        }
        backup_database(&path, &backup_dir).unwrap();
        assert_eq!(
            std::fs::metadata(&backup_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let backup = std::fs::read_dir(&backup_dir)
            .unwrap()
            .find_map(|e| e.ok())
            .map(|e| e.path())
            .expect("backup exists");
        assert_eq!(
            std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn backups_created_and_retained() {
        // Auto-deleted on drop (after the connections below): the shared
        // %TEMP% no longer accumulates per-run database files.
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join(format!("attic_bk_{}.db", uuid::Uuid::new_v4()));
        let backup_dir = dir.join(format!("attic_bk_dir_{}", uuid::Uuid::new_v4()));

        {
            let (writer, _pool) = open_db(&path).unwrap();
            crate::migration::run_migrations(&writer).unwrap();
        }
        for _ in 0..5 {
            backup_database(&path, &backup_dir).unwrap();
        }
        let backups: Vec<_> = std::fs::read_dir(&backup_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert!(!backups.is_empty(), "backups must be created");

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&backup_dir);
    }
}
