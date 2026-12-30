//! User and viewer models.
//!
//! Score format comes from `mediaListOptions.scoreFormat` — the API does not
//! put it on `options`. Statistics use the non-deprecated `statistics`
//! (`UserStatisticTypes`) object; `User.stats` is deprecated and unused.

use crate::model::ids::{StaffId, UserId};
use crate::model::list::MediaListStatus;
use crate::model::media::{Media, MediaFormat, StaffName};
use crate::model::people::{CharacterSummary, StaffSummary};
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

/// One genre bucket of a user's statistics (`UserGenreStatistic`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GenreStat {
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub mean_score: f32,
}

/// One tag bucket of a user's statistics (`UserTagStatistic`).
///
/// The wire `tag` is a `MediaTag` object; the model flattens the fields the
/// profile shows (`tag_id` and the tag name in `tag`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TagStat {
    #[serde(default)]
    pub tag_id: Option<u32>,
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub mean_score: f32,
}

/// One voice-actor bucket of a user's statistics (`UserVoiceActorStatistic`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VoiceActorStat {
    #[serde(default)]
    pub voice_actor_id: Option<StaffId>,
    #[serde(default)]
    pub voice_actor_name: StaffName,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub mean_score: f32,
}

/// One studio bucket of a user's statistics (`UserStudioStatistic`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StudioStat {
    #[serde(default)]
    pub studio_id: Option<u32>,
    #[serde(default)]
    pub studio_name: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub mean_score: f32,
}

/// One staff bucket of a user's statistics (`UserStaffStatistic`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StaffStat {
    #[serde(default)]
    pub staff_id: Option<StaffId>,
    #[serde(default)]
    pub staff_name: StaffName,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub mean_score: f32,
}

/// One format bucket of a user's statistics (`UserFormatStatistic`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FormatStat {
    #[serde(default)]
    pub format: MediaFormat,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub mean_score: f32,
}

/// One score bucket of a user's statistics (`UserScoreStatistic`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScoreStat {
    #[serde(default)]
    pub score: Option<u8>,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub mean_score: f32,
}

/// One release-year bucket of a user's statistics
/// (`UserReleaseYearStatistic`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReleaseYearStat {
    #[serde(default)]
    pub release_year: Option<i32>,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub mean_score: f32,
}

/// One start-year bucket of a user's statistics (`UserStartYearStatistic`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StartYearStat {
    #[serde(default)]
    pub start_year: Option<i32>,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub mean_score: f32,
}

/// One length bucket of a user's statistics (`UserLengthStatistic`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LengthStat {
    #[serde(default)]
    pub length: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub mean_score: f32,
}

/// Aggregate statistics for one media kind (wire `UserStatistics`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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
    /// The per-genre breakdown, in the wire's order.
    #[serde(default)]
    pub genres: Vec<GenreStat>,
    /// The per-tag breakdown; flattened from `MediaTag` objects.
    #[serde(default)]
    pub tags: Vec<TagStat>,
    /// The most-watched voice actors.
    #[serde(default)]
    pub voice_actors: Vec<VoiceActorStat>,
    /// The most-watched studios.
    #[serde(default)]
    pub studios: Vec<StudioStat>,
    /// The most-credited staff.
    #[serde(default)]
    pub staff: Vec<StaffStat>,
    /// The format breakdown (TV, movie, ...).
    #[serde(default)]
    pub formats: Vec<FormatStat>,
    /// The score distribution.
    #[serde(default)]
    pub scores: Vec<ScoreStat>,
    /// The release-year breakdown.
    #[serde(default)]
    pub release_years: Vec<ReleaseYearStat>,
    /// The start-year breakdown.
    #[serde(default)]
    pub start_years: Vec<StartYearStat>,
    /// The length breakdown (e.g. "1", "7-16").
    #[serde(default)]
    pub lengths: Vec<LengthStat>,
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
    /// Favourite characters, up to 25 (only the full `User` query selects
    /// them; older cached payloads and the `Viewer` query default to empty).
    #[serde(default)]
    pub favourite_characters: Vec<CharacterSummary>,
    /// Favourite staff, up to 25 (same selection caveat as above).
    #[serde(default)]
    pub favourite_staff: Vec<StaffSummary>,
    /// Whether the signed-in viewer follows this user; `None` when the
    /// selection omitted it (the viewer's own) or nobody is signed in.
    pub is_following: Option<bool>,
    /// Whether this user follows the signed-in viewer.
    pub is_follower: Option<bool>,
    pub site_url: String,
    pub unread_notification_count: Option<u32>,
    /// Donation tier (`0` when not a donator), optional on lighter queries.
    #[serde(default)]
    pub donator_tier: Option<u32>,
    /// Custom donation badge text, optional.
    #[serde(default)]
    pub donator_badge: Option<String>,
    /// Unix seconds the account was created (absent for pre-2020 accounts).
    #[serde(default)]
    pub created_at: Option<u64>,
    /// Unix seconds the profile was last updated.
    #[serde(default)]
    pub updated_at: Option<u64>,
}

/// The signed-in viewer: profile plus preferences.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Viewer {
    pub user: User,
    pub options: ViewerOptions,
}
