//! Wire structs for `MediaListCollection`, `SaveMediaListEntry` and
//! `DeleteMediaListEntry`.

use serde::Deserialize;

use super::media::WireMedia;
use super::scalar::WireFuzzyDate;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCollectionResponse {
    #[serde(rename = "MediaListCollection", default)]
    pub media_list_collection: Option<WireCollection>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCollection {
    #[serde(default)]
    pub has_next_chunk: Option<bool>,
    #[serde(default)]
    pub lists: Option<Vec<WireListGroup>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireListGroup {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub is_custom_list: Option<bool>,
    #[serde(default)]
    pub is_split_completed_list: Option<bool>,
    #[serde(default)]
    pub status: Option<WireListStatus>,
    #[serde(default)]
    pub entries: Option<Vec<WireListEntry>>,
}

/// A `MediaList` entry. `id` is nullable before the first save; `customLists`
/// is `Json` (parsed leniently by the scalar helper).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireListEntry {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub user_id: Option<i64>,
    #[serde(default)]
    pub media_id: Option<i64>,
    #[serde(default)]
    pub status: Option<WireListStatus>,
    /// `score(format: POINT_100)`; nullable, and `0` is a valid score.
    #[serde(default)]
    pub score: Option<f64>,
    #[serde(default)]
    pub progress: Option<i64>,
    #[serde(default)]
    pub progress_volumes: Option<i64>,
    #[serde(default)]
    pub repeat: Option<i64>,
    #[serde(default)]
    pub private: Option<bool>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub hidden_from_status_lists: Option<bool>,
    #[serde(default)]
    pub custom_lists: Option<serde_json::Value>,
    #[serde(default)]
    pub started_at: Option<WireFuzzyDate>,
    #[serde(default)]
    pub completed_at: Option<WireFuzzyDate>,
    #[serde(default)]
    pub updated_at: Option<i64>,
    #[serde(default)]
    pub created_at: Option<i64>,
    #[serde(default)]
    pub media: Option<WireMedia>,
}

/// Wire `MediaListStatus` with catch-all.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum WireListStatus {
    Current,
    Planning,
    Completed,
    Dropped,
    Paused,
    Repeating,
    #[serde(other)]
    Unknown,
}

/// `SaveMediaListEntry` response.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireSaveEntryResponse {
    #[serde(rename = "SaveMediaListEntry", default)]
    pub save_media_list_entry: Option<WireListEntry>,
}

/// Wire `Deleted { deleted }`; `deleted` is nullable, so absent/false both
/// mean the deletion did not happen. Shared with the activity delete
/// mutation, which returns the same object.
pub(crate) use crate::graph::activity::WireDeleted;

/// `DeleteMediaListEntry` response wrapper.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireDeleteEntryResponse {
    #[serde(rename = "DeleteMediaListEntry", default)]
    pub delete_media_list_entry: Option<WireDeleted>,
}
