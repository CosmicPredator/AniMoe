//! Pooled SQLite connections with the Sonora-verified policy from
//! `docs/database-schema.md` §6.
//!
//! - Cap of [`Pool::CAPACITY`] (4) idle connections; checkout pops an idle
//!   connection or opens a new one, and dropping a [`Lease`] returns it to the
//!   pool when under the cap (otherwise the connection is closed).
//! - First connection per file: create parent dirs → `journal_mode=WAL` with a
//!   graceful fallback to a rollback journal + full syncs → apply schema →
//!   `synchronous=NORMAL`, `journal_size_limit=16 MiB`, `temp_store=MEMORY`,
//!   `cache_size=-8 MiB`, `busy_timeout=5 s`.
//!
//! `storage` is synchronous; callers (the `state` crate) run all SQL on
//! `spawn_blocking` so the UI thread never touches SQL.

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::Connection;

/// Maximum number of idle connections kept alive per store.
pub const POOL_CAPACITY: usize = 4;

/// A store's connection pool.
#[derive(Clone)]
pub struct Pool {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    schema_sql: String,
    cap: usize,
    idle: Mutex<Vec<Connection>>,
}

impl Pool {
    /// Creates a pool for the database file at `path`, applying `schema_sql`
    /// (`CREATE TABLE IF NOT EXISTS` DDL) to every new connection.
    pub fn new(path: impl Into<PathBuf>, schema_sql: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Inner {
                path: path.into(),
                schema_sql: schema_sql.into(),
                cap: POOL_CAPACITY,
                idle: Mutex::new(Vec::new()),
            }),
        }
    }

    /// Number of connections currently sitting idle in the pool.
    pub fn idle_count(&self) -> usize {
        self.inner
            .idle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Takes a connection out of the pool, opening a fresh one if none is idle.
    /// The returned [`Lease`] returns the connection on drop while the pool is
    /// under capacity.
    pub fn checkout(&self) -> anyhow::Result<Lease> {
        let mut idle = self
            .inner
            .idle
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(conn) = idle.pop() {
            return Ok(Lease {
                conn: Some(conn),
                pool: Arc::clone(&self.inner),
            });
        }
        drop(idle);
        let conn = open_connection(&self.inner.path, &self.inner.schema_sql)?;
        Ok(Lease {
            conn: Some(conn),
            pool: Arc::clone(&self.inner),
        })
    }

    /// Checkpoints the write-ahead log (`PRAGMA wal_checkpoint(TRUNCATE)`).
    /// Harmless on a database running a rollback journal.
    pub fn checkpoint(&self) -> anyhow::Result<()> {
        let lease = self.checkout()?;
        lease.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    /// Opens one connection now (creating directories, applying the schema and
    /// the connection policy) so failures surface at startup instead of on the
    /// first use. The connection returns to the idle pool.
    pub fn warm_up(&self) -> anyhow::Result<()> {
        self.checkout().map(|_lease| ())
    }
}

/// A checked-out pooled connection. Returns itself to the pool on drop while
/// the pool is under [`POOL_CAPACITY`]; otherwise the connection is closed.
pub struct Lease {
    conn: Option<Connection>,
    pool: Arc<Inner>,
}

impl Deref for Lease {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.conn.as_ref().expect("leased connection present")
    }
}

impl DerefMut for Lease {
    fn deref_mut(&mut self) -> &mut Connection {
        self.conn.as_mut().expect("leased connection present")
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            let mut idle = self
                .pool
                .idle
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if idle.len() < self.pool.cap {
                idle.push(conn);
            }
        }
    }
}

/// Opens one connection with the full connection policy.
fn open_connection(path: &Path, schema_sql: &str) -> anyhow::Result<Connection> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(path)?;
    // Set first so concurrent first-time schema applies queue instead of
    // failing with SQLITE_BUSY.
    conn.busy_timeout(Duration::from_secs(5))?;

    // WAL, with graceful fallback to a rollback journal + full syncs when the
    // filesystem does not support shared memory (e.g. some network mounts).
    let wal = wal_enabled(&conn);
    if wal {
        conn.execute_batch("PRAGMA synchronous = 1;")?; // NORMAL
    } else {
        tracing::warn!(
            path = %path.display(),
            "WAL mode unavailable; using rollback journal with full syncs"
        );
        conn.execute_batch("PRAGMA journal_mode = DELETE; PRAGMA synchronous = 2;")?; // FULL
    }

    conn.execute_batch(schema_sql)?;

    conn.execute_batch(concat!(
        "PRAGMA journal_size_limit = 16777216;", // 16 MiB WAL cap
        "PRAGMA temp_store = 2;",                // MEMORY
        "PRAGMA cache_size = -8192;",            // 8 MiB page cache (KiB units)
    ))?;
    Ok(conn)
}

/// Reports whether `PRAGMA journal_mode = WAL` took effect on `conn`.
fn wal_enabled(conn: &Connection) -> bool {
    let applied = conn.execute_batch("PRAGMA journal_mode = WAL;").is_ok();
    if !applied {
        return false;
    }
    conn.query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
        .map(|mode| mode.eq_ignore_ascii_case("wal"))
        .unwrap_or(false)
}
