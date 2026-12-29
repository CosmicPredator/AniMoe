//! Wire structs for notifications.
//!
//! Notification objects have **no** `read` field. The union is flattened
//! into one header struct: the per-type selections above (`user`, `media`,
//! `episode`, `deletedMediaTitle`) land on the same fields, and a member
//! that does not select them simply leaves them `None` (serde defaults).

use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireNotificationPage {
    #[serde(rename = "Page", default)]
    pub page: Option<WireNotificationPageBlock>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireNotificationPageBlock {
    #[serde(default)]
    pub page_info: Option<super::media::WirePageInfo>,
    #[serde(default)]
    pub notifications: Option<Vec<WireNotificationHeader>>,
}

/// The acting user a notification carries: their id, name and large avatar,
/// as `User` is selected on the types that have one.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireNotificationUser {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub avatar: Option<WireNotificationAvatar>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireNotificationAvatar {
    #[serde(default)]
    pub large: Option<String>,
}

/// The media a notification carries, selected for its preferred title and
/// its medium cover, which the feed rows show in their leading slot.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireNotificationMedia {
    #[serde(default)]
    pub title: Option<super::media::WireTitle>,
    #[serde(default)]
    pub cover_image: Option<super::media::WireCoverImage>,
}

/// The notification selection, flattened. `type` carries the
/// `NotificationType` literal; airing/submission kinds use `contexts` while
/// others use `context`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireNotificationHeader {
    #[serde(rename = "__typename", default)]
    pub type_name: Option<String>,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub created_at: Option<i64>,
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub contexts: Option<Vec<String>>,
    /// The acting user, on the types that carry one.
    #[serde(default)]
    pub user: Option<WireNotificationUser>,
    /// The associated media, on the types that carry one.
    #[serde(default)]
    pub media: Option<WireNotificationMedia>,
    /// The episode that aired, AIRING only.
    #[serde(default)]
    pub episode: Option<i64>,
    /// The deleted work's title, MEDIA_DELETION only (the media object is
    /// gone, so the API carries the bare title).
    #[serde(default)]
    pub deleted_media_title: Option<String>,
}
