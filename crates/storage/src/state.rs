//! `StateStore` — access to `state.sqlite`: authoritative user data written
//! immediately on user intent.
//!
//! Library edits pair the authoritative `list_entries` row with a
//! `mutation_queue` push **in one transaction** (`docs/database-schema.md` §4):
//! `save_entry_and_queue` / `delete_entry_and_queue` apply optimistically with
//! `dirty = 1`, and `complete_mutation` clears the flag, records the
//! server-assigned entry id and `server_updated_at`, and removes the queue row.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

use crate::pool::Pool;
use crate::rows::{AccountRow, ListEntryRow, MutationRow};
use crate::schema;

/// Store for `state.sqlite`.
#[derive(Clone)]
pub struct StateStore {
    pool: Pool,
}

impl StateStore {
    pub(crate) fn open(path: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            pool: Pool::new(path, schema::STATE_SCHEMA),
        })
    }

    /// The underlying connection pool.
    pub fn pool(&self) -> &Pool {
        &self.pool
    }

    // ---------------------------------------------------------------- kv ----

    /// Reads the `app_state` value for `key` (opaque JSON text).
    pub fn kv_get(&self, key: &str) -> anyhow::Result<Option<String>> {
        let lease = self.pool.checkout()?;
        lease
            .query_row(
                "SELECT value FROM app_state WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    /// Writes the `app_state` value for `key`.
    pub fn kv_set(&self, key: &str, value: &str) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute(
            "INSERT INTO app_state (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Deletes the `app_state` row for `key`, if any.
    pub fn kv_delete(&self, key: &str) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute("DELETE FROM app_state WHERE key = ?1", params![key])?;
        Ok(())
    }

    // -------------------------------------------------- library edits -------

    /// One transaction: upserts the entry as a pending push (`dirty = 1`,
    /// `local_updated_at = now`) and enqueues the mutation
    /// (`docs/database-schema.md` §4 step 2).
    pub fn save_entry_and_queue(
        &self,
        entry: &ListEntryRow,
        mutation: &MutationRow,
    ) -> anyhow::Result<()> {
        let mut lease = self.pool.checkout()?;
        let tx = lease.transaction()?;
        let mut stamped = entry.clone();
        stamped.dirty = true;
        stamped.local_updated_at = unix_now();
        upsert_entry(&tx, &stamped)?;
        insert_mutation(&tx, mutation)?;
        tx.commit()?;
        Ok(())
    }

    /// One transaction: deletes the local entry row and enqueues the delete
    /// mutation; `mutation.payload_json` carries the entry id for the server.
    pub fn delete_entry_and_queue(
        &self,
        user_id: i64,
        media_id: i64,
        kind: &str,
        mutation: &MutationRow,
    ) -> anyhow::Result<()> {
        let mut lease = self.pool.checkout()?;
        let tx = lease.transaction()?;
        tx.execute(
            "DELETE FROM list_entries WHERE user_id = ?1 AND media_id = ?2 AND kind = ?3",
            params![user_id, media_id, kind],
        )?;
        insert_mutation(&tx, mutation)?;
        tx.commit()?;
        Ok(())
    }

    /// One transaction: removes the queue row and records the server outcome —
    /// `dirty = 0` plus the entry id and `server_updated_at` from `entry`
    /// (`docs/database-schema.md` §4 step 3).
    pub fn complete_mutation(&self, seq: i64, entry: &ListEntryRow) -> anyhow::Result<()> {
        let mut lease = self.pool.checkout()?;
        let tx = lease.transaction()?;
        tx.execute("DELETE FROM mutation_queue WHERE seq = ?1", params![seq])?;
        let mut settled = entry.clone();
        settled.dirty = false;
        upsert_entry(&tx, &settled)?;
        tx.commit()?;
        Ok(())
    }

    /// All list entries for one user and media kind, ordered by media id.
    pub fn entries(&self, user_id: i64, kind: &str) -> anyhow::Result<Vec<ListEntryRow>> {
        let lease = self.pool.checkout()?;
        let mut stmt = lease.prepare(
            "SELECT user_id, entry_id, media_id, kind, status, progress, progress_volumes,
                    score, repeat_count, notes, started_at, finished_at, private,
                    custom_lists_json, server_updated_at, local_updated_at, dirty
             FROM list_entries WHERE user_id = ?1 AND kind = ?2 ORDER BY media_id",
        )?;
        let rows = stmt
            .query_map(params![user_id, kind], map_entry_row)?
            .collect::<Result<Vec<_>, rusqlite::Error>>()?;
        Ok(rows)
    }

    // -------------------------------------------------- mutation queue ------

    /// Oldest queued mutation, or `None` when the queue is empty.
    pub fn next_mutation(&self) -> anyhow::Result<Option<MutationRow>> {
        let lease = self.pool.checkout()?;
        lease
            .query_row(
                "SELECT seq, op, media_id, kind, payload_json, created_at, attempts
                 FROM mutation_queue ORDER BY seq LIMIT 1",
                [],
                map_mutation_row,
            )
            .optional()
            .map_err(Into::into)
    }

    /// Records one failed delivery attempt on the queued mutation.
    pub fn bump_mutation(&self, seq: i64) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute(
            "UPDATE mutation_queue SET attempts = attempts + 1 WHERE seq = ?1",
            params![seq],
        )?;
        Ok(())
    }

    /// Removes the queued mutation after successful delivery (or manual discard).
    pub fn delete_mutation(&self, seq: i64) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute("DELETE FROM mutation_queue WHERE seq = ?1", params![seq])?;
        Ok(())
    }

    // ------------------------------------------------------- accounts -------

    /// Upserts account metadata (tokens live in the OS keyring, not here).
    pub fn upsert_account(
        &self,
        user_id: i64,
        name: &str,
        options_json: &str,
        last_used_at: i64,
    ) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute(
            "INSERT INTO accounts (user_id, name, options_json, last_used_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(user_id) DO UPDATE SET
                 name = excluded.name,
                 options_json = excluded.options_json,
                 last_used_at = excluded.last_used_at",
            params![user_id, name, options_json, last_used_at],
        )?;
        Ok(())
    }

    /// All account metadata rows, most recently used first.
    pub fn accounts(&self) -> anyhow::Result<Vec<AccountRow>> {
        let lease = self.pool.checkout()?;
        let mut stmt = lease.prepare(
            "SELECT user_id, name, options_json, last_used_at
             FROM accounts ORDER BY last_used_at DESC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(AccountRow {
                    user_id: row.get(0)?,
                    name: row.get(1)?,
                    options_json: row.get(2)?,
                    last_used_at: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, rusqlite::Error>>()?;
        Ok(rows)
    }

    /// Removes the account metadata row, if any.
    pub fn remove_account(&self, user_id: i64) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute("DELETE FROM accounts WHERE user_id = ?1", params![user_id])?;
        Ok(())
    }
}

/// Full-column upsert of a list entry keyed by `(user_id, media_id, kind)`.
fn upsert_entry(conn: &Connection, entry: &ListEntryRow) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO list_entries
             (user_id, entry_id, media_id, kind, status, progress, progress_volumes,
              score, repeat_count, notes, started_at, finished_at, private,
              custom_lists_json, server_updated_at, local_updated_at, dirty)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
         ON CONFLICT(user_id, media_id, kind) DO UPDATE SET
             entry_id = excluded.entry_id,
             status = excluded.status,
             progress = excluded.progress,
             progress_volumes = excluded.progress_volumes,
             score = excluded.score,
             repeat_count = excluded.repeat_count,
             notes = excluded.notes,
             started_at = excluded.started_at,
             finished_at = excluded.finished_at,
             private = excluded.private,
             custom_lists_json = excluded.custom_lists_json,
             server_updated_at = excluded.server_updated_at,
             local_updated_at = excluded.local_updated_at,
             dirty = excluded.dirty",
        params![
            entry.user_id,
            entry.entry_id,
            entry.media_id,
            entry.kind,
            entry.status,
            entry.progress,
            entry.progress_volumes,
            entry.score,
            entry.repeat_count,
            entry.notes,
            entry.started_at,
            entry.finished_at,
            entry.private,
            entry.custom_lists_json,
            entry.server_updated_at,
            entry.local_updated_at,
            entry.dirty,
        ],
    )?;
    Ok(())
}

/// Inserts a mutation into the queue; the `seq` column is auto-assigned.
fn insert_mutation(conn: &Connection, mutation: &MutationRow) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO mutation_queue
             (op, media_id, kind, payload_json, created_at, attempts)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            mutation.op,
            mutation.media_id,
            mutation.kind,
            mutation.payload_json,
            mutation.created_at,
            mutation.attempts,
        ],
    )?;
    Ok(())
}

fn map_entry_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ListEntryRow> {
    Ok(ListEntryRow {
        user_id: row.get(0)?,
        entry_id: row.get(1)?,
        media_id: row.get(2)?,
        kind: row.get(3)?,
        status: row.get(4)?,
        progress: row.get(5)?,
        progress_volumes: row.get(6)?,
        score: row.get(7)?,
        repeat_count: row.get(8)?,
        notes: row.get(9)?,
        started_at: row.get(10)?,
        finished_at: row.get(11)?,
        private: row.get(12)?,
        custom_lists_json: row.get(13)?,
        server_updated_at: row.get(14)?,
        local_updated_at: row.get(15)?,
        dirty: row.get(16)?,
    })
}

fn map_mutation_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MutationRow> {
    Ok(MutationRow {
        seq: Some(row.get(0)?),
        op: row.get(1)?,
        media_id: row.get(2)?,
        kind: row.get(3)?,
        payload_json: row.get(4)?,
        created_at: row.get(5)?,
        attempts: row.get(6)?,
    })
}

/// Current time as unix seconds.
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
