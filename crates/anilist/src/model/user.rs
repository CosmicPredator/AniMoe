//! User and viewer models.
//!
//! Score format comes from `mediaListOptions.scoreFormat` — the API does not
//! put it on `options`. Statistics use the non-deprecated `statistics`
//! (`UserStatisticTypes`) object; `User.stats` is deprecated and unused.

use crate::model::ids::UserId;
use crate::model::list::MediaListStatus;
use crate::model::media::Media;
use serde::{Deserialize, Serialize};

/// Title display language preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UserTitleLanguage {
    Romaji,
    English,
    Native,
    RomajiStylised,
    EnglishStylised,
    NativeStylised,
    Unknown,
}

impl UserTitleLanguage {
    /// The GraphQL literal the wire carries for this preference.
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Romaji => "ROMAJI",
            Self::English => "ENGLISH",
            Self::Native => "NATIVE",
            Self::RomajiStylised => "ROMAJI_STYLISED",
            Self::EnglishStylised => "ENGLISH_STYLISED",
            Self::NativeStylised => "NATIVE_STYLISED",
            // An unknown wire value cannot be written back; Romaji is the
            // API's own default display language.
            Self::Unknown => "ROMAJI",
        }
    }
}

/// List score display format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScoreFormat {
    Point100,
    Point10Decimal,
    Point10,
    Point5,
    Point3,
    Unknown,
}

impl ScoreFormat {
    /// The GraphQL literal the wire carries for this format.
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Point100 => "POINT_100",
            Self::Point10Decimal => "POINT_10_DECIMAL",
            Self::Point10 => "POINT_10",
            Self::Point5 => "POINT_5",
            Self::Point3 => "POINT_3",
            // An unknown wire value cannot be written back; the 100-point
            // scale is the API's own default.
            Self::Unknown => "POINT_100",
        }
    }
}

/// Avatar image variants.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UserAvatar {
    pub large: Option<String>,
    pub medium: Option<String>,
}

/// One list status's entry count (wire `UserStatusStatistic`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusCount {
    pub status: MediaListStatus,
    pub count: u32,
}

/// Aggregate statistics for one media kind (wire `UserStatistics`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatBlock {
    pub count: u32,
    pub mean_score: f32,
    pub standard_deviation: f32,
    pub minutes_watched: u32,
    pub episodes_watched: u32,
    pub chapters_read: u32,
    pub volumes_read: u32,
    /// The per-status entry counts, in the wire's order; unknown statuses
    /// are dropped.
    #[serde(default)]
    pub statuses: Vec<StatusCount>,
}

/// Per-kind statistics; `anime`/`manga` may be absent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UserStatistics {
    pub anime: Option<StatBlock>,
    pub manga: Option<StatBlock>,
}

/// Viewer preferences merged from `options` and `mediaListOptions`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewerOptions {
    pub title_language: Option<UserTitleLanguage>,
    pub display_adult_content: Option<bool>,
    pub airing_notifications: Option<bool>,
    /// From `mediaListOptions.scoreFormat`, not `options`.
    pub score_format: Option<ScoreFormat>,
    /// From `mediaListOptions.rowOrder`.
    pub row_order: Option<String>,
    pub profile_color: Option<String>,
    pub staff_name_language: Option<String>,
    pub restrict_messages_to_following: Option<bool>,
    /// The user's timezone offset (`-?HH:MM`), from `options.timezone`.
    #[serde(default)]
    pub timezone: Option<String>,
    /// Names of the viewer's anime custom lists, from `mediaListOptions.animeList`.
    #[serde(default)]
    pub anime_custom_lists: Vec<String>,
    /// Names of the viewer's manga custom lists, from `mediaListOptions.mangaList`.
    #[serde(default)]
    pub manga_custom_lists: Vec<String>,
}

/// One AniList account option the Accounts pane saves. A `None` leaves the
/// option unchanged, so only the changed fields travel — the `UpdateUser`
/// mutation takes the options as flat arguments (verified on
/// docs.anilist.co).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UserOptionsPatch {
    pub title_language: Option<UserTitleLanguage>,
    pub display_adult_content: Option<bool>,
    pub airing_notifications: Option<bool>,
    pub timezone: Option<String>,
    pub score_format: Option<ScoreFormat>,
}

/// A user profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub id: UserId,
    pub name: String,
    pub avatar: UserAvatar,
    pub banner_image: Option<String>,
    /// Markdown (queried with `asHtml: false`).
    pub about: Option<String>,
    /// Wire `UserStatisticTypes`.
    pub statistics: Option<UserStatistics>,
    /// Favourite media, up to 25 per kind.
    pub favourites: Vec<Media>,
    /// Whether the signed-in viewer follows this user; `None` when the
    /// selection omitted it (the viewer's own) or nobody is signed in.
    pub is_following: Option<bool>,
    /// Whether this user follows the signed-in viewer.
    pub is_follower: Option<bool>,
    pub site_url: String,
    pub unread_notification_count: Option<u32>,
}

/// The signed-in viewer: profile plus preferences.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Viewer {
    pub user: User,
    pub options: ViewerOptions,
}
