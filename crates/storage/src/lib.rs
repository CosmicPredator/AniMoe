//! SQLite persistence for AniMoe (GPUI-free, `anilist`-free).
//!
//! Two database files per `docs/database-schema.md` §1:
//!
//! - `state.sqlite` — **authoritative user data** (list entries, custom lists,
//!   mutation queue, accounts metadata, `app_state` kv), written immediately on
//!   user intent. See [`StateStore`].
//! - `cache.sqlite` — **reconstructible data** (media, list pages, airing,
//!   notifications, activity, viewer), rewritten after every successful load
//!   with last-load-wins semantics. See [`CacheStore`].
//!
//! Row types ([`rows`]) are primitives and opaque JSON strings only; the
//! `anilist` ↔ `storage` bridge lives in the `state` crate, so this crate never
//! imports `anilist` (forbidden-dependency matrix).
//!
//! Corrupt files never brick startup silently: [`Database::open_in`] probes
//! each store and, on a corrupt database, renames the file to
//! `<name>.corrupt-<unixts>` (evidence kept, never deleted) — `cache.sqlite`
//! is recreated in the same open, `state.sqlite` preserves the failure so
//! user data is never wiped by a broken file.
//!
//! All SQL is synchronous here; callers run it on `spawn_blocking` so the UI
//! thread never touches SQL.

#![forbid(unsafe_code)]

pub mod cache;
pub mod pool;
pub mod rows;
pub mod schema;
pub mod state;

pub use cache::CacheStore;
pub use pool::{Lease, POOL_CAPACITY, Pool};
pub use rows::{
    AccountRow, ActivityRow, AiringRow, ListEntryRow, MediaPageRow, MediaRow, MutationRow,
    NotificationRow, ViewerRow,
};
pub use state::StateStore;

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Both database files, opened and schema-applied.
#[derive(Clone)]
pub struct Database {
    state: StateStore,
    cache: CacheStore,
}

impl Database {
    /// Opens the two stores at explicit paths, creating parent directories and
    /// applying the schema on first use.
    pub fn open(state_path: &Path, cache_path: &Path) -> anyhow::Result<Self> {
        let state = StateStore::open(state_path)?;
        let cache = CacheStore::open(cache_path)?;
        // Open both files eagerly so directory/schema/connection-policy
        // failures surface here, not on the first query.
        state.pool().warm_up()?;
        cache.pool().warm_up()?;
        Ok(Self { state, cache })
    }

    /// Opens `dir/state.sqlite` and `dir/cache.sqlite`.
    ///
    /// Recovery on a corrupt file (`docs` startup-robustness rule KI-04): a
    /// corrupt store fails the first open with `SQLITE_NOTADB` /
    /// `SQLITE_CORRUPT` from the connection-policy and schema batches. Here,
    /// before the failure propagates:
    ///
    /// - `cache.sqlite` (documented reconstructible — rewritten after every
    ///   successful load): the corrupt file is renamed to
    ///   `cache.sqlite.corrupt-<unixts>` — **never deleted silently** — and
    ///   its `-wal`/`-shm`/`-journal` sidecars go with it, then the open is
    ///   retried once on the fresh file. A retry failure propagates.
    /// - `state.sqlite` (authoritative user data): the corrupt file is
    ///   likewise renamed to `state.sqlite.corrupt-<unixts>` (evidence is
    ///   preserved; the next start opens a fresh state database), but the
    ///   error still propagates and startup still fails. Silently wiping
    ///   user data would be worse than a failed launch.
    pub fn open_in(dir: &Path) -> anyhow::Result<Self> {
        let state_path = dir.join("state.sqlite");
        let cache_path = dir.join("cache.sqlite");

        if let Err(error) = probe(&state_path, schema::STATE_SCHEMA) {
            let kept = quarantine(&state_path);
            return Err(error.context(format!(
                "state.sqlite failed to open; the corrupt file was preserved \
                 at {} and the next start opens a fresh state database \
                 (user data was NOT deleted)",
                kept.display()
            )));
        }
        if let Err(first) = probe(&cache_path, schema::CACHE_SCHEMA) {
            let kept = quarantine(&cache_path);
            // The cache is reconstructible; retry once on the fresh file.
            if let Err(retry) = probe(&cache_path, schema::CACHE_SCHEMA) {
                return Err(retry.context(format!(
                    "cache.sqlite failed to open even after the corrupt file \
                     was preserved at {} (the first failure was: {first:#}); \
                     remove the .corrupt-* file and any access-blocker, then \
                     start again",
                    kept.display()
                )));
            }
            tracing::warn!(
                preserved = %kept.display(),
                "cache.sqlite was corrupt and has been recreated"
            );
        }
        Self::open(&state_path, &cache_path)
    }

    /// The authoritative-data store (`state.sqlite`).
    pub fn state(&self) -> &StateStore {
        &self.state
    }

    /// The reconstructible-data store (`cache.sqlite`).
    pub fn cache(&self) -> &CacheStore {
        &self.cache
    }

    /// Checkpoints both write-ahead logs (`PRAGMA wal_checkpoint(TRUNCATE)`);
    /// called at shutdown after flushing debounced writes
    /// (`docs/database-schema.md` §9).
    pub fn checkpoint(&self) -> anyhow::Result<()> {
        self.state.pool().checkpoint()?;
        self.cache.pool().checkpoint()?;
        Ok(())
    }

    /// Total idle pooled connections across both stores (at most
    /// [`POOL_CAPACITY`] per store).
    pub fn idle_connections(&self) -> usize {
        self.state.pool().idle_count() + self.cache.pool().idle_count()
    }
}

/// Opens one connection against `path` with `schema_sql`, applying the full
/// connection policy — the exact work a real store's first connection does,
/// so a corrupt file fails here instead of inside a constructed store.
fn probe(path: &Path, schema_sql: &str) -> anyhow::Result<()> {
    pool::Pool::new(path, schema_sql).warm_up()
}

/// Moves a corrupt database file aside: renames it to
/// `<name>.corrupt-<unixts>` (bumping a suffix if that name exists, so
/// earlier evidence is never overwritten) and removes its `-wal`, `-shm` and
/// `-journal` sidecars, so the next open starts from a fresh file while the
/// corrupt bytes stay on disk as evidence. Returns the preserved path, or
/// the original path when the rename itself failed. Best-effort throughout:
/// every step logs its own failure instead of masking the corruption error.
fn quarantine(path: &Path) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default();
    let mut kept = path.with_extension(format!("sqlite.corrupt-{stamp}"));
    let mut bump = 0u32;
    while kept.exists() {
        bump += 1;
        kept = path.with_extension(format!("sqlite.corrupt-{stamp}-{bump}"));
    }
    if let Err(error) = std::fs::rename(path, &kept) {
        tracing::error!(
            path = %path.display(),
            %error,
            "could not move the corrupt database file aside; it was left in place"
        );
        return path.to_path_buf();
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = path.with_file_name(format!("{name}{suffix}"));
        if let Err(error) = std::fs::remove_file(&sidecar)
            && error.kind() != ErrorKind::NotFound
        {
            tracing::warn!(
                sidecar = %sidecar.display(),
                %error,
                "could not remove the corrupt database's sidecar file"
            );
        }
    }
    kept
}
