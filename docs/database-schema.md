# AniMoe — Database Schema

Status: **Design — awaiting approval.** SQLite persistence for the `storage` crate (GPUI-free).
Parent document: `docs/architecture.md`. Connection-policy numbers and the two-file store
split follow the patterns studied in the Sonora reference (`sonora-core/crates/storage/src/lib.rs:22-316`,
`cache.rs:22-243`).

---

## 1. Store split (two database files)

| File | Job | Written when |
|---|---|---|
| `state.sqlite` | **Authoritative user data**: list entries, custom lists, mutation queue, accounts metadata, app_state kv | immediately on user intent (optimistic writes) |
| `cache.sqlite` | **Reconstructible data**: media pages/details, viewer, airing schedule, notifications, activity | after every successful load |

Rationale (reference distinction): keeps user-authoritative data out of "delete the cache
to fix the app" flows, and lets the settings/preferences file stay for deliberate preferences
only (`settings.toml` per AGENTS.md stack; reference `settings.rs:1-6` rule: *"Everything the app
changes on its own while running … goes in state.sqlite"*).

## 2. `cache.sqlite`

```sql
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
```

**Last-load-wins writes are mandatory** for every table: a `write_newer(requested_at, row)`
compare (reference `cache.rs:39-140`) so a slow stale answer can never overwrite a newer
one — critical for the detail screen where a user opens media A then media B in quick succession.

## 3. `state.sqlite`

```sql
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
```

## 4. Mutation queue & reconciliation (offline list edits)

`Library::save_entry` flow:
1. Apply the optimistic update to the entity + `cx.notify()`.
2. In **one transaction**: write `list_entries` (dirty=1, `local_updated_at=now`) and push to
   `mutation_queue`.
3. Background `Sync` daemon drains the queue oldest-first through the rate limiter; on success
   delete the queue row, clear `dirty`, set `server_updated_at`.
4. On failure: leave queued, retry with backoff (max 5 attempts → `Outcome::Failed` toast with
   Retry action).
5. On `Network::Reconnected`: drain; conflicts resolved **server-last-wins** comparing
   `server_updated_at`, with a diff toast when the server version differs from what the user
   last saw. *(Prompt-on-conflict remains an open question — architecture.md §15.8.)*

## 5. Cache TTLs (invalidate by age *and* by event)

| Data | TTL | Event invalidation |
|---|---|---|
| Static media metadata (title, cover, synopsis, genres) | 7 days | — |
| Media stats/scores/popularity | 24 h | — |
| Media details (full) | 24 h | `MediaDetail::open` revalidates stale-while-revalidate |
| Trending/seasonal/discover pages | 30 min | served stale instantly while refreshing (SWR) |
| Search results | none on disk | in-memory 30 s only |
| Viewer / profile | 12 h / 6 h | sign-in / account switch |
| Airing "next episode" | 10 min | any watched airing passing → recompute |
| Full season grid | 6 h | — |
| Notifications | 60 s min interval | mark-read |
| Activity feed | 2 min min interval | — |
| List entries (cached copy) | none | wholesale-invalidate on any successful mutation; `Library` entity is authoritative |

**Invalidation events** (entity-level, beyond TTLs): sign-out clears viewer/notifications/
activity rows; `Network::Reconnected` triggers subscribed screens to reload (reference
`root.rs:294-297`); library page caches bump on mutation success.

## 6. Connection policy (reference numbers, `storage/src/lib.rs:133-316`)

- Pooled connections, cap 4 idle; on drop the connection sheds its page cache and returns to the
  pool.
- First connection: create dirs → **WAL** (graceful fallback to rollback journal + full syncs)
  → apply schema → `synchronous=NORMAL`, `journal_size_limit=16 MiB`, `temp_store=MEMORY`,
  `cache_size=-8MiB`, `busy_timeout=5s`.
- All SQLite work on `io.spawn_blocking` (8 blocking threads); the UI thread never touches SQL.

## 7. Migrations

**Apply-if-missing schema + ad-hoc fixups, not a versioned migration framework** — the reference
approach (`cache.rs:229-243` detects a missing column, adds it, drops rows for rescan).
`CREATE TABLE IF NOT EXISTS` on every open; procedural fixups for the rare column additions;
cross-launch compatibility maintained by "read what the last release wrote" convention plus the
`payload_json` columns (schema drift in new API fields never requires a migration).

## 8. Image cache is NOT SQLite

Poster/banner bytes stay a **directory file cache inside the GPUI HTTP shim** following
the reference `DiskCache` (`http.rs:262-436`): one file per SHA-256(url), 128 MiB cap, hourly sweep,
LRU-touch. SQLite is the wrong tool for opaque blobs; the shim's `shareable()` gate guarantees
GraphQL POSTs never land in it.

## 9. Maintenance

- Cache pruning: on launch + every 6 h — `DELETE FROM … WHERE expires_at < now` on cache.sqlite
  (spawn_blocking); the image cache sweeps hourly inside the shim.
- Payload growth (synopses/tags) bounded by the prune cadence; `fields_hash` prevents
  partial-detail rows from masquerading as complete.
- Shutdown: `cx.on_app_quit` flushes debounced writes + WAL checkpoint (reference
  `settings.rs:3383-3396`).
