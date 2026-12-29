//! Storage test suite — the nine required cases from the Phase 1 plan §C.3,
//! plus the corrupt-database recovery tests, the last-load-wins coverage
//! for the airing/notification/activity cache tables, and the WAL
//! replay / quarantine-naming / checkpoint characterization tests.
//!
//! Each test gets an isolated `tempfile::tempdir()` pair of database files. No
//! `anilist` imports, no network, no global tracing subscriber.

use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use storage::{
    ActivityRow, AiringRow, Database, ListEntryRow, MediaPageRow, MediaRow, MutationRow,
    NotificationRow, POOL_CAPACITY, ViewerRow,
};

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_secs() as i64
}

fn open_db() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Database::open_in(dir.path()).expect("open_in");
    (dir, db)
}

fn media_row(media_id: i64, saved_at: i64, expires_at: i64, payload: &str) -> MediaRow {
    MediaRow {
        media_id,
        kind: "anime".into(),
        title_json: format!(r#"{{"romaji":"Title {payload}"}}"#),
        payload_json: payload.into(),
        fields_hash: 7,
        saved_at,
        expires_at,
    }
}

fn page_row(key: &str, saved_at: i64, expires_at: i64, media_ids: &str) -> MediaPageRow {
    MediaPageRow {
        cache_key: key.into(),
        media_ids: media_ids.into(),
        total_pages: Some(3),
        saved_at,
        expires_at,
    }
}

fn viewer_row(user_id: i64, saved_at: i64, payload: &str) -> ViewerRow {
    ViewerRow {
        user_id,
        payload_json: payload.into(),
        saved_at,
    }
}

fn entry_row(user_id: i64, media_id: i64) -> ListEntryRow {
    ListEntryRow {
        user_id,
        entry_id: None,
        media_id,
        kind: "anime".into(),
        status: "CURRENT".into(),
        progress: 2,
        progress_volumes: None,
        score: Some(65.0),
        repeat_count: 0,
        notes: Some("notes".into()),
        started_at: Some("20260101".into()),
        finished_at: None,
        private: false,
        custom_lists_json: Some(r#"["Watching"]"#.into()),
        server_updated_at: None,
        local_updated_at: unix_now(),
        dirty: false,
    }
}

fn mutation_row(op: &str, media_id: Option<i64>, payload: &str) -> MutationRow {
    MutationRow {
        seq: None,
        op: op.into(),
        media_id,
        kind: Some("anime".into()),
        payload_json: payload.into(),
        created_at: unix_now(),
        attempts: 0,
    }
}

/// Case 1 — `open_in` creates both databases with every table and index from
/// the schema doc, and the WAL setup (or its rollback-journal fallback) does
/// not fail.
#[test]
fn open_in_creates_both_stores_with_full_schema() {
    let (dir, db) = open_db();
    assert!(dir.path().join("state.sqlite").exists());
    assert!(dir.path().join("cache.sqlite").exists());

    let cache = Connection::open(dir.path().join("cache.sqlite")).expect("open cache");
    let state = Connection::open(dir.path().join("state.sqlite")).expect("open state");

    for (conn, expected) in [
        (
            &cache,
            &[
                "media",
                "media_pages",
                "airing",
                "notifications_cache",
                "activity_cache",
                "viewer_cache",
            ][..],
        ),
        (
            &state,
            &[
                "app_state",
                "accounts",
                "list_entries",
                "custom_lists",
                "mutation_queue",
            ][..],
        ),
    ] {
        let mut tables = tables_of(conn);
        tables.sort_unstable();
        let mut expected: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
        expected.sort_unstable();
        assert_eq!(tables, expected, "table set mismatch");
    }

    // Indexes: three in cache.sqlite (media_expiry, media_kind_saved,
    // airing_by_time), two in state.sqlite (entries_by_status, entries_dirty —
    // a partial index on dirty = 1).
    assert_eq!(
        indexes_of(&cache),
        vec!["airing_by_time", "media_expiry", "media_kind_saved"]
    );
    assert_eq!(
        indexes_of(&state),
        vec!["entries_by_status", "entries_dirty"]
    );

    // The WAL journal mode either took effect or gracefully fell back to a
    // rollback journal; both are acceptable, neither may fail the open.
    let journal = cache
        .query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
        .expect("journal_mode");
    assert!(
        journal == "wal" || journal == "delete",
        "journal: {journal}"
    );

    // Re-opening applies IF NOT EXISTS schema again without failing.
    drop(db);
    let reopened = Database::open_in(dir.path()).expect("reopen");
    drop(reopened);
    assert!(dir.path().join("state.sqlite").exists());
}

fn tables_of(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .expect("prepare")
        .query_map([], |row| row.get::<_, String>(0))
        .expect("query_map")
        .collect::<Result<Vec<_>, rusqlite::Error>>()
        .expect("collect")
}

fn indexes_of(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .expect("prepare")
        .query_map([], |row| row.get::<_, String>(0))
        .expect("query_map")
        .collect::<Result<Vec<_>, rusqlite::Error>>()
        .expect("collect")
}

/// Case 2 — `app_state` key/value round-trip.
#[test]
fn kv_get_set_delete_round_trip() {
    let (_dir, db) = open_db();
    let state = db.state();

    assert_eq!(state.kv_get("missing").expect("get"), None);
    state.kv_set("auth.active_user", "123").expect("set");
    assert_eq!(
        state.kv_get("auth.active_user").expect("get"),
        Some("123".to_string())
    );
    // Overwrite.
    state.kv_set("auth.active_user", "456").expect("set");
    assert_eq!(
        state.kv_get("auth.active_user").expect("get"),
        Some("456".to_string())
    );
    state.kv_delete("auth.active_user").expect("delete");
    assert_eq!(state.kv_get("auth.active_user").expect("get"), None);
    // Deleting a missing key is a no-op.
    state.kv_delete("auth.active_user").expect("delete");
}

/// Recovery — a corrupt `cache.sqlite` (junk bytes → `SQLITE_NOTADB`) does
/// not brick startup: `open_in` renames the corrupt file to
/// `cache.sqlite.corrupt-<unixts>` (never deletes it), drops its sidecars,
/// recreates the store and succeeds.
#[test]
fn corrupt_cache_is_quarantined_and_recreated() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("cache.sqlite"),
        b"this is not a database at all",
    )
    .expect("junk bytes");
    std::fs::write(dir.path().join("cache.sqlite-wal"), b"junk sidecar").expect("junk wal");

    let db = Database::open_in(dir.path()).expect("open_in must recover the cache store");
    // The store is usable right away.
    db.cache()
        .put_media(&media_row(1, 10, 999, "fresh"))
        .expect("put media into the recreated cache");

    // The corrupt bytes were preserved, not deleted.
    let kept = std::fs::read_dir(dir.path())
        .expect("read dir")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .find(|name| name.starts_with("cache.sqlite.corrupt-"))
        .expect("a corrupt-<ts> copy must exist");
    let preserved = std::fs::read(dir.path().join(&kept)).expect("read the preserved corrupt file");
    assert_eq!(preserved, b"this is not a database at all");
    // (The fresh open legitimately recreates its own `-wal`/`-shm` sidecars;
    // the corrupt file's sidecars were removed before that open.)
}

/// Recovery — a corrupt `state.sqlite` keeps failing the open (user data is
/// never wiped), but the corrupt file is preserved as
/// `state.sqlite.corrupt-<unixts>` so the next start begins fresh.
#[test]
fn corrupt_state_preserves_evidence_and_fails_the_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("state.sqlite"),
        b"scrambled pages, not sqlite",
    )
    .expect("junk bytes");

    let error = match Database::open_in(dir.path()) {
        Err(error) => error,
        Ok(_) => panic!("a corrupt state store must fail the open"),
    };
    let message = format!("{error:#}");
    assert!(message.contains("state.sqlite failed to open"), "{message}");
    assert!(message.contains("NOT deleted"), "{message}");
    let kept = std::fs::read_dir(dir.path())
        .expect("read dir")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .find(|name| name.starts_with("state.sqlite.corrupt-"))
        .expect("a corrupt-<ts> copy must exist");
    assert_eq!(
        std::fs::read(dir.path().join(&kept)).expect("read the preserved corrupt file"),
        b"scrambled pages, not sqlite"
    );

    // The next start opens a fresh state database (the corrupt file is aside).
    let db = Database::open_in(dir.path()).expect("open after quarantine");
    assert!(db.state().kv_get("anything").expect("kv_get").is_none());
}

/// Recovery — empty (0-byte) files are not corruption: both stores open
/// normally on them.
#[test]
fn empty_database_files_open_fine() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("state.sqlite"), b"").expect("empty state");
    std::fs::write(dir.path().join("cache.sqlite"), b"").expect("empty cache");
    let db = Database::open_in(dir.path()).expect("open_in");
    assert!(db.state().kv_get("anything").expect("kv_get").is_none());
}

/// Recovery — a junk `-wal` sidecar next to a valid `cache.sqlite` must not
/// wedge startup: the open either ignores the junk or recovers through the
/// quarantine path, and the store works afterwards.
#[test]
fn junk_wal_sidecar_alone_still_opens() {
    let dir = tempfile::tempdir().expect("tempdir");
    // Create a valid store first so the main file is well-formed.
    let db = Database::open_in(dir.path()).expect("open_in");
    db.checkpoint().expect("checkpoint");
    drop(db);
    std::fs::write(dir.path().join("cache.sqlite-wal"), b"junk wal bytes").expect("junk wal");

    let db = Database::open_in(dir.path()).expect("open_in with a junk wal sidecar");
    db.cache()
        .put_media(&media_row(2, 10, 999, "usable"))
        .expect("put media");
    let row = db.cache().get_media(2).expect("get").expect("present");
    assert_eq!(row.payload_json, "usable");
}

/// Recovery — WAL replay: committed writes survive a reopen without an
/// explicit checkpoint. The `Database` is leaked with `mem::forget` to
/// simulate an unclean exit (no `Drop` → connections never close → no
/// automatic checkpoint-on-close), so the reopened store must recover the
/// committed transactions from the write-ahead log itself.
#[test]
fn wal_replay_survives_unclean_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Database::open_in(dir.path()).expect("open_in");
    db.state().kv_set("auth.active_user", "42").expect("kv_set");
    db.cache()
        .put_media(&media_row(3, 10, 999, "wal"))
        .expect("put_media");
    // Unclean exit: the connections are dropped without ever running, so
    // the WAL holds the committed writes and is never checkpointed.
    std::mem::forget(db);

    let db = Database::open_in(dir.path()).expect("reopen over the live WAL");
    assert_eq!(
        db.state().kv_get("auth.active_user").expect("kv_get"),
        Some("42".to_string()),
        "committed state write replayed from the WAL"
    );
    assert_eq!(
        db.cache()
            .get_media(3)
            .expect("get")
            .expect("present")
            .payload_json,
        "wal",
        "committed cache write replayed from the WAL"
    );
}

/// Recovery — a second corruption of the same file quarantines under a
/// **distinct** name: when the second-suffix timestamp collides with the
/// first quarantine's, a bump suffix (`-1`, `-2`, …) is appended instead of
/// overwriting earlier evidence. Both preserved copies keep their exact
/// corrupt bytes.
#[test]
fn second_corruption_quarantines_under_a_distinct_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("cache.sqlite"), b"first corrupt payload").expect("junk bytes");

    let db = Database::open_in(dir.path()).expect("first open recovers the cache");
    drop(db);

    std::fs::write(dir.path().join("cache.sqlite"), b"second corrupt payload").expect("junk bytes");
    let db = Database::open_in(dir.path()).expect("second open recovers the cache");
    db.cache()
        .put_media(&media_row(5, 10, 999, "usable"))
        .expect("put media into the recreated cache");

    let kept: Vec<String> = std::fs::read_dir(dir.path())
        .expect("read dir")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("cache.sqlite.corrupt-"))
        .collect();
    assert_eq!(kept.len(), 2, "two quarantined copies, got {kept:?}");
    let mut sorted = kept;
    sorted.sort();
    assert_ne!(sorted[0], sorted[1], "distinct quarantine names");
    let contents: Vec<String> = sorted
        .iter()
        .map(|name| {
            String::from_utf8_lossy(&std::fs::read(dir.path().join(name)).expect("read"))
                .into_owned()
        })
        .collect();
    assert!(
        contents.contains(&"first corrupt payload".to_string()),
        "earlier evidence intact: {contents:?}"
    );
    assert!(
        contents.contains(&"second corrupt payload".to_string()),
        "latest evidence intact: {contents:?}"
    );
}

/// Recovery — the explicit `checkpoint` API succeeds and everything written
/// before it survives a clean reopen. When WAL mode is in effect the
/// checkpoint truncates the log to zero bytes.
#[test]
fn checkpoint_persists_data_across_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Database::open_in(dir.path()).expect("open_in");
    db.state().kv_set("kv.check", "survives").expect("kv_set");
    db.cache()
        .put_media(&media_row(4, 10, 999, "ckpt"))
        .expect("put media");
    db.checkpoint().expect("checkpoint");

    // If WAL mode took effect, wal_checkpoint(TRUNCATE) empties the log.
    let wal = dir.path().join("cache.sqlite-wal");
    if let Ok(metadata) = std::fs::metadata(&wal) {
        assert_eq!(metadata.len(), 0, "checkpoint truncates the WAL");
    }
    drop(db);

    let db = Database::open_in(dir.path()).expect("reopen after checkpoint");
    assert_eq!(
        db.state().kv_get("kv.check").expect("kv_get"),
        Some("survives".to_string())
    );
    assert_eq!(
        db.cache()
            .get_media(4)
            .expect("get")
            .expect("present")
            .payload_json,
        "ckpt"
    );
}

/// Case 3 — last-load-wins: a newer `saved_at` writes; an older `saved_at`
/// never overwrites a newer payload. Verified for `media`, `media_pages`, and
/// `viewer_cache`.
#[test]
fn put_media_last_load_wins() {
    let (_dir, db) = open_db();
    let cache = db.cache();

    // Newer write after an older one wins.
    cache
        .put_media(&media_row(1, 50, 999, "old"))
        .expect("put old");
    cache
        .put_media(&media_row(1, 200, 999, "new"))
        .expect("put new");
    let row = cache.get_media(1).expect("get").expect("present");
    assert_eq!(row.payload_json, "new");
    assert_eq!(row.saved_at, 200);

    // A slow stale answer must not clobber the newer payload.
    cache
        .put_media(&media_row(1, 100, 999, "stale"))
        .expect("put stale");
    let row = cache.get_media(1).expect("get").expect("present");
    assert_eq!(row.payload_json, "new");
    assert_eq!(row.saved_at, 200);

    // Same-timestamp writes are accepted (>= comparison).
    cache
        .put_media(&media_row(1, 200, 999, "equal"))
        .expect("put equal");
    assert_eq!(
        cache
            .get_media(1)
            .expect("get")
            .expect("present")
            .payload_json,
        "equal"
    );

    // media_pages: keyed by cache_key.
    cache
        .put_media_page(&page_row("k", 50, 999, "[1]"))
        .expect("put page old");
    cache
        .put_media_page(&page_row("k", 200, 999, "[2]"))
        .expect("put page new");
    let page = cache.get_media_page("k").expect("get").expect("present");
    assert_eq!(page.media_ids, "[2]");
    cache
        .put_media_page(&page_row("k", 100, 999, "[stale]"))
        .expect("put page stale");
    assert_eq!(
        cache
            .get_media_page("k")
            .expect("get")
            .expect("present")
            .media_ids,
        "[2]"
    );

    // viewer_cache: keyed by user_id.
    cache
        .put_viewer(&viewer_row(7, 50, "old"))
        .expect("put viewer old");
    cache
        .put_viewer(&viewer_row(7, 200, "new"))
        .expect("put viewer new");
    assert_eq!(
        cache
            .get_viewer(7)
            .expect("get")
            .expect("present")
            .payload_json,
        "new"
    );
    cache
        .put_viewer(&viewer_row(7, 100, "stale"))
        .expect("put viewer stale");
    assert_eq!(
        cache
            .get_viewer(7)
            .expect("get")
            .expect("present")
            .payload_json,
        "new"
    );
}

/// Case 3b — last-load-wins covers **every** cache table: a stale
/// `put_airing` / `put_notification` / `put_activity` (older stamp than the
/// stored row) must not clobber the newer payload.
#[test]
fn put_airing_notification_activity_last_load_wins() {
    let (_dir, db) = open_db();
    let cache = db.cache();

    // airing: keyed by (media_id, episode), compared on fetched_at.
    let airing = |airing_at: i64, fetched_at: i64, countdown: Option<i64>| AiringRow {
        media_id: 21,
        episode: 5,
        airing_at,
        countdown,
        fetched_at,
    };
    cache
        .put_airing(&airing(1_000, 200, Some(60)))
        .expect("put airing newer");
    // A slow stale answer must not clobber the newer schedule.
    cache
        .put_airing(&airing(500, 100, Some(30)))
        .expect("put airing stale");
    let row = &cache.get_airing(21).expect("get airing")[0];
    assert_eq!(row.airing_at, 1_000);
    assert_eq!(row.countdown, Some(60));
    assert_eq!(row.fetched_at, 200);
    // Same-timestamp writes are accepted (>= comparison).
    cache
        .put_airing(&airing(1_200, 200, Some(45)))
        .expect("put airing equal stamp");
    assert_eq!(
        cache.get_airing(21).expect("get airing")[0].airing_at,
        1_200
    );

    // notifications_cache: keyed by notification_id, compared on saved_at.
    let notification = |kind: &str, saved_at: i64| NotificationRow {
        notification_id: 5,
        kind: kind.into(),
        payload_json: format!(r#"{{"kind":"{kind}"}}"#),
        read_at: None,
        saved_at,
    };
    cache
        .put_notification(&notification("AIRING", 200))
        .expect("put notification newer");
    cache
        .put_notification(&notification("FOLLOW", 100))
        .expect("put notification stale");
    let row = cache.get_notifications().expect("get notifications")[0].clone();
    assert_eq!(row.kind, "AIRING");
    assert_eq!(row.saved_at, 200);

    // activity_cache: keyed by activity_id, compared on saved_at.
    let activity = |payload: &str, saved_at: i64| ActivityRow {
        activity_id: 9,
        payload_json: payload.into(),
        saved_at,
    };
    cache
        .put_activity(&activity("new", 200))
        .expect("put activity newer");
    cache
        .put_activity(&activity("stale", 100))
        .expect("put activity stale");
    let row = cache.get_activity(9).expect("get").expect("present");
    assert_eq!(row.payload_json, "new");
    assert_eq!(row.saved_at, 200);
}

/// Case 4 — `prune_expired` deletes expired `media` and `media_pages` rows
/// only, leaving fresh rows and expiry-less tables untouched.
#[test]
fn prune_expired_deletes_only_expired_rows() {
    let (_dir, db) = open_db();
    let cache = db.cache();

    cache
        .put_media(&media_row(1, 10, 100, "expired"))
        .expect("put expired media");
    cache
        .put_media(&media_row(2, 10, 200, "fresh"))
        .expect("put fresh media");
    cache
        .put_media_page(&page_row("expired", 10, 100, "[1]"))
        .expect("put expired page");
    cache
        .put_media_page(&page_row("fresh", 10, 200, "[2]"))
        .expect("put fresh page");
    // Expiry-less tables must survive pruning.
    cache
        .put_viewer(&viewer_row(7, 10, "v"))
        .expect("put viewer");
    cache
        .put_notification(&NotificationRow {
            notification_id: 5,
            kind: "AIRING".into(),
            payload_json: "{}".into(),
            read_at: None,
            saved_at: 10,
        })
        .expect("put notification");
    cache
        .put_activity(&ActivityRow {
            activity_id: 9,
            payload_json: "{}".into(),
            saved_at: 10,
        })
        .expect("put activity");

    // Rows with expires_at == now are still fresh (strict <).
    assert_eq!(cache.prune_expired(100).expect("prune"), 0);
    assert_eq!(cache.prune_expired(101).expect("prune"), 2);
    assert_eq!(cache.get_media(1).expect("get"), None);
    assert_eq!(cache.get_media_page("expired").expect("get"), None);
    assert!(cache.get_media(2).expect("get").is_some());
    assert!(cache.get_media_page("fresh").expect("get").is_some());
    assert!(cache.get_viewer(7).expect("get").is_some());
    assert_eq!(cache.get_notifications().expect("get").len(), 1);
    assert!(cache.get_activity(9).expect("get").is_some());
}

/// Case 5 — `save_entry_and_queue` writes the entry with `dirty = 1` and one
/// mutation-queue row in one transaction; `complete_mutation` clears dirty,
/// sets the entry id/server timestamp, and removes the queue row;
/// `bump_mutation` increments attempts.
#[test]
fn save_entry_and_queue_then_complete_round_trip() {
    let (_dir, db) = open_db();
    let state = db.state();

    let entry = entry_row(1, 10);
    let mutation = mutation_row("save", Some(10), r#"{"mediaId":10,"status":"CURRENT"}"#);
    state
        .save_entry_and_queue(&entry, &mutation)
        .expect("save_entry_and_queue");

    let mut entries = state.entries(1, "anime").expect("entries");
    assert_eq!(entries.len(), 1);
    let saved = entries.pop().expect("entry");
    assert!(saved.dirty, "optimistic write must be flagged dirty");
    assert!(saved.local_updated_at > 0);
    assert_eq!(saved.entry_id, None);
    assert_eq!(saved.status, "CURRENT");
    assert_eq!(saved.score, Some(65.0));
    assert_eq!(saved.custom_lists_json.as_deref(), Some(r#"["Watching"]"#));

    // Exactly one queued mutation, oldest-first.
    let queued = state
        .next_mutation()
        .expect("next_mutation")
        .expect("queued");
    assert_eq!(queued.op, "save");
    assert_eq!(queued.media_id, Some(10));
    assert_eq!(queued.attempts, 0);
    assert!(queued.seq.is_some());

    // Failed delivery bumps the attempt counter.
    state.bump_mutation(queued.seq.expect("seq")).expect("bump");
    let queued = state
        .next_mutation()
        .expect("next_mutation")
        .expect("queued");
    assert_eq!(queued.attempts, 1);

    // Server accepted the push: complete with the assigned entry id.
    let mut settled = saved;
    settled.entry_id = Some(777);
    settled.server_updated_at = Some(1_700_000_000);
    state
        .complete_mutation(queued.seq.expect("seq"), &settled)
        .expect("complete_mutation");

    assert!(state.next_mutation().expect("next_mutation").is_none());
    let entries = state.entries(1, "anime").expect("entries");
    assert_eq!(entries.len(), 1);
    let done = &entries[0];
    assert!(!done.dirty, "dirty flag must be cleared");
    assert_eq!(done.entry_id, Some(777));
    assert_eq!(done.server_updated_at, Some(1_700_000_000));
}

/// Case 6 — `delete_entry_and_queue` removes the local row and queues the
/// delete mutation carrying the entry id in its payload.
#[test]
fn delete_entry_and_queue_removes_row_and_enqueues() {
    let (_dir, db) = open_db();
    let state = db.state();

    let entry = entry_row(1, 10);
    state
        .save_entry_and_queue(&entry, &mutation_row("save", Some(10), "{}"))
        .expect("save");
    // Deliver the queued save first, so the queue is empty when the delete is
    // enqueued. The server assigned an id before the user deletes the entry.
    let mut with_id = entry;
    with_id.entry_id = Some(777);
    let save_seq = state
        .next_mutation()
        .expect("next_mutation")
        .expect("queued save")
        .seq
        .expect("seq");
    state
        .complete_mutation(save_seq, &with_id)
        .expect("complete save");
    assert!(state.next_mutation().expect("next_mutation").is_none());

    let mutation = mutation_row("delete", Some(10), r#"{"entryId":777}"#);
    state
        .delete_entry_and_queue(1, 10, "anime", &mutation)
        .expect("delete_entry_and_queue");

    assert!(
        state.entries(1, "anime").expect("entries").is_empty(),
        "local row must be removed"
    );
    let queued = state
        .next_mutation()
        .expect("next_mutation")
        .expect("queued");
    assert_eq!(queued.op, "delete");
    assert_eq!(queued.media_id, Some(10));
    assert_eq!(queued.kind.as_deref(), Some("anime"));
    let payload = queued.payload_json.clone();
    assert!(payload.contains("777"), "payload: {payload}");

    // Server accepted the deletion: drop the queue row, no entry to settle.
    state
        .delete_mutation(queued.seq.expect("seq"))
        .expect("delete_mutation");
    assert!(state.next_mutation().expect("next_mutation").is_none());
}

/// Case 7 — `clear_viewer_data` removes viewer, notification, and activity
/// cache rows (sign-out invalidation) and leaves media/page caches intact.
#[test]
fn clear_viewer_data_removes_session_scoped_rows() {
    let (_dir, db) = open_db();
    let cache = db.cache();

    cache
        .put_viewer(&viewer_row(1, 10, "viewer"))
        .expect("put viewer");
    cache
        .put_notification(&NotificationRow {
            notification_id: 2,
            kind: "AIRING".into(),
            payload_json: "{}".into(),
            read_at: None,
            saved_at: 10,
        })
        .expect("put notification");
    cache
        .put_activity(&ActivityRow {
            activity_id: 3,
            payload_json: "{}".into(),
            saved_at: 10,
        })
        .expect("put activity");
    cache
        .put_media(&media_row(4, 10, 999, "media"))
        .expect("put media");
    cache
        .put_media_page(&page_row("page", 10, 999, "[4]"))
        .expect("put page");

    cache.clear_viewer_data().expect("clear_viewer_data");

    assert!(cache.get_viewer(1).expect("get").is_none());
    assert!(cache.get_notifications().expect("get").is_empty());
    assert!(cache.get_activity(3).expect("get").is_none());
    // Not part of sign-out invalidation.
    assert!(cache.get_media(4).expect("get").is_some());
    assert!(cache.get_media_page("page").expect("get").is_some());
}

/// Case 8 — concurrent checkout/return of pooled connections across threads
/// does not corrupt data, and the idle pool respects the cap of 4 per store.
#[test]
fn pool_concurrency_keeps_data_intact_and_idle_cap() {
    let (_dir, db) = open_db();

    let handles: Vec<_> = (0..8)
        .map(|i| {
            let db = db.clone();
            std::thread::spawn(move || {
                db.state()
                    .kv_set(&format!("key{i}"), &format!("value{i}"))
                    .expect("kv_set");
                db.cache()
                    .put_media(&media_row(i, 10, 999, &format!("p{i}")))
                    .expect("put_media");
                db.state().next_mutation().expect("next_mutation");
            })
        })
        .collect();
    for handle in handles {
        handle.join().expect("thread join");
    }

    for i in 0..8 {
        assert_eq!(
            db.state().kv_get(&format!("key{i}")).expect("kv_get"),
            Some(format!("value{i}")),
            "state data corrupted"
        );
        assert_eq!(
            db.cache()
                .get_media(i)
                .expect("get_media")
                .expect("present")
                .payload_json,
            format!("p{i}"),
            "cache data corrupted"
        );
    }

    // Cap: at most 4 idle connections per store.
    assert!(db.state().pool().idle_count() <= POOL_CAPACITY);
    assert!(db.cache().pool().idle_count() <= POOL_CAPACITY);
    assert!(db.idle_connections() <= 2 * POOL_CAPACITY);
}

/// Case 9 — account metadata upsert/list/remove.
#[test]
fn accounts_upsert_list_remove() {
    let (_dir, db) = open_db();
    let state = db.state();

    assert!(state.accounts().expect("accounts").is_empty());

    state
        .upsert_account(1, "alice", r#"{"titleLanguage":"ROMAJI"}"#, 100)
        .expect("upsert");
    state.upsert_account(2, "bob", "{}", 200).expect("upsert");
    let accounts = state.accounts().expect("accounts");
    assert_eq!(accounts.len(), 2);
    // Most recently used first.
    assert_eq!(accounts[0].user_id, 2);
    assert_eq!(accounts[0].name, "bob");
    assert_eq!(accounts[1].user_id, 1);

    // Upsert overwrites an existing user id.
    state
        .upsert_account(1, "alice2", r#"{"v":2}"#, 300)
        .expect("upsert");
    let accounts = state.accounts().expect("accounts");
    assert_eq!(accounts.len(), 2);
    assert_eq!(accounts[0].user_id, 1);
    assert_eq!(accounts[0].name, "alice2");
    assert_eq!(accounts[0].last_used_at, 300);

    state.remove_account(1).expect("remove");
    let accounts = state.accounts().expect("accounts");
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].user_id, 2);
    state.remove_account(1).expect("remove missing is a no-op");
    assert_eq!(state.accounts().expect("accounts").len(), 1);
}
