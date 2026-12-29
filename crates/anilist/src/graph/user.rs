//! Wire structs for `User`/`Viewer`.

use serde::Deserialize;

use crate::graph::media::{WireMedia, WirePageInfo};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUserResponse {
    #[serde(rename = "Viewer", default)]
    pub viewer: Option<WireUser>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUserProfileResponse {
    #[serde(rename = "User", default)]
    pub user: Option<WireUser>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUser {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub avatar: Option<WireUserAvatar>,
    #[serde(default)]
    pub banner_image: Option<String>,
    #[serde(default)]
    pub about: Option<String>,
    #[serde(default)]
    pub site_url: Option<String>,
    /// Whether the signed-in viewer follows this user; the `Viewer` selection
    /// omits it, so it stays `None` there.
    #[serde(default)]
    pub is_following: Option<bool>,
    /// Whether this user follows the signed-in viewer.
    #[serde(default)]
    pub is_follower: Option<bool>,
    #[serde(default)]
    pub unread_notification_count: Option<i64>,
    #[serde(default)]
    pub options: Option<WireUserOptions>,
    #[serde(default)]
    pub media_list_options: Option<WireMediaListOptions>,
    #[serde(default)]
    pub statistics: Option<WireUserStatisticTypes>,
    #[serde(default)]
    pub favourites: Option<WireFavourites>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUserAvatar {
    #[serde(default)]
    pub large: Option<String>,
    #[serde(default)]
    pub medium: Option<String>,
}

/// Wire echo of an `UpdateUser` mutation.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUpdateUserResponse {
    #[serde(rename = "UpdateUser", default)]
    pub update_user: Option<WireUpdatedUser>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUpdatedUser {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub options: Option<WireUserOptions>,
    #[serde(default)]
    pub media_list_options: Option<WireMediaListOptions>,
}

/// Wire `UserOptions`. Note: the score format is **not** here; it lives on
/// `mediaListOptions.scoreFormat`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUserOptions {
    #[serde(default)]
    pub title_language: Option<WireTitleLanguage>,
    #[serde(default)]
    pub display_adult_content: Option<bool>,
    #[serde(default)]
    pub airing_notifications: Option<bool>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub profile_color: Option<String>,
    #[serde(default)]
    pub staff_name_language: Option<String>,
    #[serde(default)]
    pub restrict_messages_to_following: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireMediaListOptions {
    #[serde(default)]
    pub score_format: Option<WireScoreFormat>,
    #[serde(default)]
    pub row_order: Option<String>,
    #[serde(default)]
    pub anime_list: Option<WireListTypeOptions>,
    #[serde(default)]
    pub manga_list: Option<WireListTypeOptions>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireListTypeOptions {
    #[serde(default)]
    pub custom_lists: Option<Vec<String>>,
    #[serde(default)]
    pub advanced_scoring: Option<Vec<String>>,
    #[serde(default)]
    pub advanced_scoring_enabled: Option<bool>,
    #[serde(default)]
    pub section_order: Option<Vec<String>>,
    #[serde(default)]
    pub split_completed_section_by_format: Option<bool>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum WireTitleLanguage {
    Romaji,
    English,
    Native,
    RomajiStylised,
    EnglishStylised,
    NativeStylised,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub(crate) enum WireScoreFormat {
    #[serde(rename = "POINT_100")]
    Point100,
    #[serde(rename = "POINT_10_DECIMAL")]
    Point10Decimal,
    #[serde(rename = "POINT_10")]
    Point10,
    #[serde(rename = "POINT_5")]
    Point5,
    #[serde(rename = "POINT_3")]
    Point3,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUserStatisticTypes {
    #[serde(default)]
    pub anime: Option<WireUserStatistics>,
    #[serde(default)]
    pub manga: Option<WireUserStatistics>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUserStatistics {
    #[serde(default)]
    pub count: Option<i64>,
    #[serde(default)]
    pub mean_score: Option<f64>,
    #[serde(default)]
    pub standard_deviation: Option<f64>,
    #[serde(default)]
    pub minutes_watched: Option<i64>,
    #[serde(default)]
    pub episodes_watched: Option<i64>,
    #[serde(default)]
    pub chapters_read: Option<i64>,
    #[serde(default)]
    pub volumes_read: Option<i64>,
    /// The per-status entry counts the profile page shows. The `Viewer`
    /// selection omits it.
    #[serde(default)]
    pub statuses: Option<Vec<WireUserStatusStatistic>>,
}

/// Wire `UserStatusStatistic`: one list status's entry count.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUserStatusStatistic {
    #[serde(default)]
    pub status: Option<crate::graph::list::WireListStatus>,
    #[serde(default)]
    pub count: Option<i64>,
}

/// `ToggleFollow` response.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireFollowResponse {
    #[serde(default)]
    pub toggle_follow: Option<WireFollowed>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireFollowed {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub is_following: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireFavourites {
    #[serde(default)]
    pub anime: Option<WireFavouriteConnection>,
    #[serde(default)]
    pub manga: Option<WireFavouriteConnection>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireFavouriteConnection {
    #[serde(default)]
    pub nodes: Option<Vec<WireMedia>>,
    #[serde(default)]
    pub page_info: Option<WirePageInfo>,
}
