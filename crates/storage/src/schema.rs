//! Schema DDL for the two SQLite files.
//!
//! The constants below are copied **verbatim** from `docs/database-schema.md`
//! §2 (`cache.sqlite`) and §3 (`state.sqlite`). Any schema change must happen in
//! the design doc first so both stay in sync.
//!
//! There is no versioned migration framework: `CREATE TABLE IF NOT EXISTS` is
//! applied on every open (see `docs/database-schema.md` §7), and
//! [`ensure_column`] provides the ad-hoc fixup for rare column additions.

/// DDL applied to every connection opened against `cache.sqlite`:
/// reconstructible data (media rows, list-page cache, airing schedule,
/// notifications, activity, viewer).
pub const CACHE_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS media (
  media_id     INTEGER PRIMARY KEY,          -- AniList id
  kind         TEXT NOT NULL CHECK (kind IN ('anime','manga')),
  title_json   TEXT NOT NULL,                -- romaji/english/native canonical JSON
  payload_json TEXT NOT NULL,                -- full model::Media serde JSON (forward-compat)
  fields_hash  INTEGER NOT NULL,             -- which fragments populated it; guards partial rows
  saved_at     INTEGER NOT NULL,             -- unix seconds; last-load-wins key
  expires_at   INTEGER NOT NULL              -- TTL per §5
);
CREATE INDEX IF NOT EXISTS media_expiry    ON media(expires_at);
CREATE INDEX IF NOT EXISTS media_kind_saved ON media(kind, saved_at DESC);

CREATE TABLE IF NOT EXISTS media_pages (        -- list-page cache: discover/trending/seasonal
  cache_key   TEXT PRIMARY KEY,               -- canonical hash: kind+sort+filters+page
  media_ids   TEXT NOT NULL,                  -- JSON array in order (ordering is data!)
  total_pages INTEGER,
  saved_at    INTEGER NOT NULL, expires_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS airing (
  media_id    INTEGER NOT NULL,
  episode     INTEGER NOT NULL,
  airing_at   INTEGER NOT NULL,               -- unix seconds
  countdown   INTEGER,                        -- seconds until airing (as served)
  fetched_at  INTEGER NOT NULL,
  PRIMARY KEY (media_id, episode)
);
CREATE INDEX IF NOT EXISTS airing_by_time ON airing(airing_at);

CREATE TABLE IF NOT EXISTS notifications_cache (
  notification_id INTEGER PRIMARY KEY,
  kind            TEXT NOT NULL,
  payload_json    TEXT NOT NULL,
  read_at         INTEGER,                    -- local mirror of read state
  saved_at        INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS activity_cache (
  activity_id  INTEGER PRIMARY KEY,
  payload_json TEXT NOT NULL,
  saved_at     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS viewer_cache (
  user_id      INTEGER PRIMARY KEY,
  payload_json TEXT NOT NULL,
  saved_at     INTEGER NOT NULL
);
";

/// DDL applied to every connection opened against `state.sqlite`:
/// authoritative user data (list entries, custom lists, mutation queue,
/// accounts metadata, app_state key/value store).
pub const STATE_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS app_state (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL                        -- JSON
);

CREATE TABLE IF NOT EXISTS accounts (        -- metadata only; tokens live in the OS keyring
  user_id       INTEGER PRIMARY KEY,
  name          TEXT NOT NULL,
  options_json  TEXT NOT NULL,               -- per-account preferences
  last_used_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS list_entries (    -- authoritative mirror of the user's lists
  user_id           INTEGER NOT NULL,
  entry_id          INTEGER,                 -- AniList entry id (NULL until server assigns)
  media_id          INTEGER NOT NULL,
  kind              TEXT NOT NULL,
  status            TEXT NOT NULL,
  progress          INTEGER NOT NULL DEFAULT 0,
  progress_volumes  INTEGER,
  score             REAL,                    -- raw 0–100 as served
  repeat_count      INTEGER NOT NULL DEFAULT 0,
  notes             TEXT,
  started_at        TEXT, finished_at TEXT,  -- FuzzyDate stored as given
  private           INTEGER NOT NULL DEFAULT 0,
  custom_lists_json TEXT,
  server_updated_at INTEGER,                 -- server updatedAt — reconciliation key
  local_updated_at  INTEGER NOT NULL,
  dirty             INTEGER NOT NULL DEFAULT 0,  -- pending push flag
  PRIMARY KEY (user_id, media_id, kind)
);
CREATE INDEX IF NOT EXISTS entries_by_status
  ON list_entries(user_id, kind, status, score DESC);
CREATE INDEX IF NOT EXISTS entries_dirty
  ON list_entries(user_id, dirty) WHERE dirty = 1;

CREATE TABLE IF NOT EXISTS custom_lists (
  user_id  INTEGER NOT NULL,
  list_id  INTEGER NOT NULL,
  name     TEXT NOT NULL,
  kind     TEXT NOT NULL,
  sort     INTEGER NOT NULL,
  PRIMARY KEY (user_id, list_id)
);

CREATE TABLE IF NOT EXISTS mutation_queue (
  seq          INTEGER PRIMARY KEY AUTOINCREMENT,
  op           TEXT NOT NULL,                -- save | delete | toggle_read
  media_id     INTEGER, kind TEXT,
  payload_json TEXT NOT NULL,
  created_at   INTEGER NOT NULL,
  attempts     INTEGER NOT NULL DEFAULT 0
);
";

/// Adds `table.column` with the type/constraint definition `decl` (without the
/// column name) when the column is missing. Returns `true` when the column was
/// added.
///
/// This is the ad-hoc fixup helper prescribed by `docs/database-schema.md` §7
/// ("apply-if-missing schema + ad-hoc fixups"). It is unused by the Phase 1
/// tables (which are created fresh from the constants above) and exists so
/// later phases never need a migration framework.
pub fn ensure_column(
    conn: &rusqlite::Connection,
    table: &str,
    column: &str,
    decl: &str,
) -> anyhow::Result<bool> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
        rusqlite::params![table, column],
        |row| row.get(0),
    )?;
    if exists > 0 {
        return Ok(false);
    }
    conn.execute_batch(&format!(
        "ALTER TABLE {table} ADD COLUMN \"{column}\" {decl};"
    ))?;
    Ok(true)
}
