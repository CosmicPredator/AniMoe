//! Primitive row types exchanged with the stores.
//!
//! Every field is an integer, float, bool, or `String`/`Option<String>`. JSON
//! payloads (`title_json`, `payload_json`, `custom_lists_json`, …) are opaque
//! text here — encoding/decoding lives in the `anilist` codecs and is bridged
//! by `state`, never by `storage` (forbidden-dependency matrix).

/// One cached `Media` in `cache.sqlite#media`.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaRow {
    /// AniList media id.
    pub media_id: i64,
    /// `'anime'` or `'manga'` (enforced by the DDL check).
    pub kind: String,
    /// romaji/english/native canonical JSON.
    pub title_json: String,
    /// Full media serde JSON (forward-compat payload).
    pub payload_json: String,
    /// Which fragments populated this row; guards partial rows.
    pub fields_hash: i64,
    /// Unix seconds; the last-load-wins key.
    pub saved_at: i64,
    /// TTL cutoff, unix seconds.
    pub expires_at: i64,
}

/// One cached list page in `cache.sqlite#media_pages`.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaPageRow {
    /// Canonical hash of kind + sort + filters + page.
    pub cache_key: String,
    /// JSON array of media ids in display order (ordering is data).
    pub media_ids: String,
    /// Server-reported page count, when known.
    pub total_pages: Option<i64>,
    /// Unix seconds; the last-load-wins key.
    pub saved_at: i64,
    /// TTL cutoff, unix seconds.
    pub expires_at: i64,
}

/// One cached viewer profile in `cache.sqlite#viewer_cache`.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerRow {
    /// AniList user id.
    pub user_id: i64,
    /// Full viewer serde JSON (forward-compat payload).
    pub payload_json: String,
    /// Unix seconds; the last-load-wins key.
    pub saved_at: i64,
}

/// One cached next-episode airing row in `cache.sqlite#airing`.
#[derive(Clone, Debug, PartialEq)]
pub struct AiringRow {
    pub media_id: i64,
    pub episode: i64,
    /// Unix seconds.
    pub airing_at: i64,
    /// Seconds until airing, as served.
    pub countdown: Option<i64>,
    /// Unix seconds when this row was fetched.
    pub fetched_at: i64,
}

/// One cached notification in `cache.sqlite#notifications_cache`.
#[derive(Clone, Debug, PartialEq)]
pub struct NotificationRow {
    pub notification_id: i64,
    /// Notification type name as served.
    pub kind: String,
    /// Full notification serde JSON (forward-compat payload).
    pub payload_json: String,
    /// Local mirror of read state; never derived from the wire.
    pub read_at: Option<i64>,
    /// Unix seconds when this row was stored.
    pub saved_at: i64,
}

/// One cached activity item in `cache.sqlite#activity_cache`.
#[derive(Clone, Debug, PartialEq)]
pub struct ActivityRow {
    pub activity_id: i64,
    /// Full activity serde JSON (forward-compat payload).
    pub payload_json: String,
    /// Unix seconds when this row was stored.
    pub saved_at: i64,
}

/// One authoritative list entry in `state.sqlite#list_entries`.
#[derive(Clone, Debug, PartialEq)]
pub struct ListEntryRow {
    pub user_id: i64,
    /// AniList entry id; `None` until the server assigns one.
    pub entry_id: Option<i64>,
    pub media_id: i64,
    /// `'anime'` or `'manga'` (enforced by the DDL check).
    pub kind: String,
    /// API wire name (`CURRENT`, `PLANNING`, …).
    pub status: String,
    pub progress: i64,
    pub progress_volumes: Option<i64>,
    /// Raw 0–100 score as served; distinct from `0`.
    pub score: Option<f64>,
    pub repeat_count: i64,
    pub notes: Option<String>,
    /// FuzzyDate stored as given (`YYYYMMDD` text).
    pub started_at: Option<String>,
    /// FuzzyDate stored as given (`YYYYMMDD` text); wire `completedAt`.
    pub finished_at: Option<String>,
    pub private: bool,
    /// JSON array of custom list names the entry belongs to.
    pub custom_lists_json: Option<String>,
    /// Server `updatedAt` — the reconciliation key.
    pub server_updated_at: Option<i64>,
    /// Unix seconds of the last local edit.
    pub local_updated_at: i64,
    /// Pending-push flag.
    pub dirty: bool,
}

/// One queued offline mutation in `state.sqlite#mutation_queue`.
#[derive(Clone, Debug, PartialEq)]
pub struct MutationRow {
    /// Queue sequence number; `None` when the row has not been inserted yet.
    pub seq: Option<i64>,
    /// `save` | `delete` | `toggle_read`.
    pub op: String,
    pub media_id: Option<i64>,
    /// `'anime'` or `'manga'`, when applicable.
    pub kind: Option<String>,
    /// Full mutation serde JSON produced by `state`/`anilist` codecs.
    pub payload_json: String,
    /// Unix seconds when the mutation was queued.
    pub created_at: i64,
    /// Delivery attempts so far.
    pub attempts: i64,
}

/// One account metadata row in `state.sqlite#accounts` (tokens live in the OS
/// keyring; this is metadata only).
#[derive(Clone, Debug, PartialEq)]
pub struct AccountRow {
    pub user_id: i64,
    pub name: String,
    /// Per-account preferences JSON.
    pub options_json: String,
    /// Unix seconds of last use.
    pub last_used_at: i64,
}
