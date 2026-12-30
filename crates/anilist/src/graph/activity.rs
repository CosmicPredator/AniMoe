//! Wire structs for `Page.activities` (`ActivityUnion`).
//!
//! The union is tagged on `__typename`; unknown members degrade to
//! `Unknown` without failing the page.

use serde::Deserialize;

use super::media::WireMedia;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireActivityPage {
    #[serde(rename = "Page", default)]
    pub page: Option<WireActivityPageBlock>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireActivityPageBlock {
    #[serde(default)]
    pub page_info: Option<super::media::WirePageInfo>,
    #[serde(default)]
    pub activities: Option<Vec<WireActivity>>,
}

#[derive(Debug, Clone, Deserialize)]
// Variant names are already the wire `__typename` values (PascalCase); the
// container rename would lowercase them and break tag matching. The union
// variants mirror the verified selections verbatim, so the size difference
// is expected.
#[serde(tag = "__typename")]
#[allow(clippy::large_enum_variant)]
pub(crate) enum WireActivity {
    #[serde(rename_all = "camelCase")]
    TextActivity {
        #[serde(default)]
        id: Option<i64>,
        #[serde(rename = "type", default)]
        kind: Option<String>,
        #[serde(default)]
        user: Option<WireUserSummary>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        created_at: Option<i64>,
        #[serde(default)]
        reply_count: Option<i64>,
        #[serde(default)]
        like_count: Option<i64>,
        #[serde(default)]
        is_liked: Option<bool>,
        #[serde(default)]
        is_pinned: Option<bool>,
        #[serde(default)]
        is_locked: Option<bool>,
        #[serde(default)]
        is_subscribed: Option<bool>,
        #[serde(default)]
        site_url: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    ListActivity {
        #[serde(default)]
        id: Option<i64>,
        #[serde(rename = "type", default)]
        kind: Option<String>,
        #[serde(default)]
        user: Option<WireUserSummary>,
        #[serde(default)]
        status: Option<String>,
        #[serde(default)]
        progress: Option<String>,
        #[serde(default)]
        media: Option<WireMedia>,
        #[serde(default)]
        created_at: Option<i64>,
        #[serde(default)]
        reply_count: Option<i64>,
        #[serde(default)]
        like_count: Option<i64>,
        #[serde(default)]
        is_liked: Option<bool>,
        #[serde(default)]
        is_pinned: Option<bool>,
        #[serde(default)]
        is_locked: Option<bool>,
        #[serde(default)]
        is_subscribed: Option<bool>,
        #[serde(default)]
        site_url: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    MessageActivity {
        #[serde(default)]
        id: Option<i64>,
        #[serde(rename = "type", default)]
        kind: Option<String>,
        #[serde(default)]
        recipient_id: Option<i64>,
        #[serde(default)]
        messenger_id: Option<i64>,
        #[serde(default)]
        message: Option<String>,
        #[serde(default)]
        is_private: Option<bool>,
        #[serde(default)]
        messenger: Option<WireUserSummary>,
        #[serde(default)]
        recipient: Option<WireUserSummary>,
        #[serde(default)]
        created_at: Option<i64>,
        #[serde(default)]
        reply_count: Option<i64>,
        #[serde(default)]
        like_count: Option<i64>,
        #[serde(default)]
        is_liked: Option<bool>,
        #[serde(default)]
        is_pinned: Option<bool>,
        #[serde(default)]
        is_locked: Option<bool>,
        #[serde(default)]
        is_subscribed: Option<bool>,
        #[serde(default)]
        site_url: Option<String>,
    },
    /// Unknown `__typename`; `#[serde(other)]` requires a unit variant.
    #[serde(other)]
    Unknown,
}

/// Minimal user reference embedded in activities.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUserSummary {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub avatar: Option<WireSummaryAvatar>,
    /// Selected by user search; omitted in activity author references.
    #[serde(default)]
    pub banner_image: Option<String>,
    #[serde(default)]
    pub site_url: Option<String>,
    #[serde(default)]
    pub is_following: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireSummaryAvatar {
    #[serde(default)]
    pub large: Option<String>,
    #[serde(default)]
    pub medium: Option<String>,
}

/// `SaveTextActivity` response (id only; the posted text is echoed locally).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireSaveTextActivityResponse {
    #[serde(rename = "SaveTextActivity", default)]
    pub save_text_activity: Option<WireSavedTextActivity>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireSavedTextActivity {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub created_at: Option<i64>,
}

/// `DeleteActivity` response.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireActivityDeletedResponse {
    #[serde(rename = "DeleteActivity", default)]
    pub delete_activity: Option<WireDeleted>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireDeleted {
    #[serde(default)]
    pub deleted: Option<bool>,
}

/// `ToggleLike` response: the likers of the model after the toggle — an
/// always-parseable echo (an absent list is a server anomaly, an error).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireToggleLikeResponse {
    #[serde(rename = "ToggleLike", default)]
    pub toggle_like: Option<Vec<WireUserSummary>>,
}
