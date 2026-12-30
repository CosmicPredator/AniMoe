//! Wire structs for `Media` and related connections.

use serde::Deserialize;

use super::list::WireListStatus;
use super::scalar::WireFuzzyDate;

/// GraphQL `Media` type, mirroring exact wire names. All fields are optional
/// so collection previews (which only select a subset) still parse.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireMedia {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(rename = "type")]
    #[serde(default)]
    pub kind: Option<WireMediaType>,
    #[serde(default)]
    pub format: Option<WireMediaFormat>,
    #[serde(default)]
    pub status: Option<WireMediaStatus>,
    #[serde(default)]
    pub title: Option<WireTitle>,
    #[serde(default)]
    pub cover_image: Option<WireCoverImage>,
    #[serde(default)]
    pub banner_image: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub genres: Option<Vec<String>>,
    #[serde(default)]
    pub season: Option<WireMediaSeason>,
    #[serde(default)]
    pub season_year: Option<i32>,
    #[serde(default)]
    pub start_date: Option<WireFuzzyDate>,
    #[serde(default)]
    pub end_date: Option<WireFuzzyDate>,
    #[serde(default)]
    pub episodes: Option<i64>,
    #[serde(default)]
    pub chapters: Option<i64>,
    #[serde(default)]
    pub volumes: Option<i64>,
    #[serde(default)]
    pub duration: Option<i64>,
    #[serde(default)]
    pub source: Option<WireMediaSource>,
    #[serde(default)]
    pub average_score: Option<i64>,
    #[serde(default)]
    pub mean_score: Option<i64>,
    #[serde(default)]
    pub popularity: Option<i64>,
    #[serde(default)]
    pub favourites: Option<i64>,
    #[serde(default)]
    pub country_of_origin: Option<String>,
    #[serde(default)]
    pub is_adult: Option<bool>,
    #[serde(default)]
    pub site_url: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<WireTag>>,
    #[serde(default)]
    pub studios: Option<WireStudioConnection>,
    #[serde(default)]
    pub next_airing_episode: Option<WireNextAiring>,
    #[serde(default)]
    pub trailer: Option<WireTrailer>,
    #[serde(default)]
    pub external_links: Option<Vec<WireExternalLink>>,
    #[serde(default)]
    pub synonyms: Option<Vec<String>>,
    #[serde(default)]
    pub reviews: Option<WireReviewConnection>,
    #[serde(default)]
    pub stats: Option<WireMediaStats>,
    #[serde(default)]
    pub relations: Option<WireMediaConnection>,
    #[serde(default)]
    pub characters: Option<WireCharacterConnection>,
    #[serde(default)]
    pub staff: Option<WireStaffConnection>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireTitle {
    #[serde(default)]
    pub romaji: Option<String>,
    #[serde(default)]
    pub english: Option<String>,
    #[serde(default)]
    pub native: Option<String>,
    #[serde(default)]
    pub user_preferred: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCoverImage {
    #[serde(default)]
    pub extra_large: Option<String>,
    #[serde(default)]
    pub large: Option<String>,
    #[serde(default)]
    pub medium: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireTag {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub rank: Option<i64>,
    #[serde(default)]
    pub is_general_spoiler: Option<bool>,
    #[serde(default)]
    pub is_media_spoiler: Option<bool>,
    #[serde(default)]
    pub is_adult: Option<bool>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum WireMediaType {
    Anime,
    Manga,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum WireMediaFormat {
    Tv,
    TvShort,
    Movie,
    Special,
    Ova,
    Ona,
    Music,
    Manga,
    Novel,
    OneShot,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum WireMediaStatus {
    Finished,
    Releasing,
    NotYetReleased,
    Cancelled,
    Hiatus,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum WireMediaSeason {
    Winter,
    Spring,
    Summer,
    Fall,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum WireMediaSource {
    Original,
    Manga,
    LightNovel,
    VisualNovel,
    VideoGame,
    Other,
    Novel,
    Doujinshi,
    Anime,
    WebNovel,
    LiveAction,
    Game,
    Comic,
    MultimediaProject,
    PictureBook,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum WireMediaRelation {
    Adaptation,
    Prequel,
    Sequel,
    Parent,
    SideStory,
    Character,
    Summary,
    Alternative,
    SpinOff,
    Other,
    Source,
    Compilation,
    Contains,
    SameUniverse,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum WireCharacterRole {
    Main,
    Supporting,
    Background,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStudioConnection {
    #[serde(default)]
    pub edges: Option<Vec<WireStudioEdge>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStudioEdge {
    #[serde(default)]
    pub is_main: Option<bool>,
    #[serde(default)]
    pub node: Option<WireStudioNode>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStudioNode {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireMediaConnection {
    #[serde(default)]
    pub edges: Option<Vec<WireMediaEdge>>,
    #[serde(default)]
    pub nodes: Option<Vec<WireMedia>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireMediaEdge {
    #[serde(default)]
    pub relation_type: Option<WireMediaRelation>,
    #[serde(default)]
    pub node: Option<WireMedia>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCharacterConnection {
    #[serde(default)]
    pub edges: Option<Vec<WireCharacterEdge>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCharacterEdge {
    #[serde(default)]
    pub role: Option<WireCharacterRole>,
    #[serde(default)]
    pub node: Option<WireCharacterNode>,
    /// The Japanese cast; the unaliased `voiceActors(language: JAPANESE)`.
    #[serde(default)]
    pub voice_actors: Option<Vec<WireStaffNode>>,
    /// The English dub cast; the aliased
    /// `englishVoiceActors: voiceActors(language: ENGLISH)`.
    #[serde(default)]
    pub english_voice_actors: Option<Vec<WireStaffNode>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCharacterNode {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<WireCharacterName>,
    #[serde(default)]
    pub image: Option<WireCharacterImage>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCharacterName {
    #[serde(default)]
    pub full: Option<String>,
    #[serde(default)]
    pub native: Option<String>,
    #[serde(default)]
    pub user_preferred: Option<String>,
    #[serde(default)]
    pub alternative: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCharacterImage {
    #[serde(default)]
    pub large: Option<String>,
    #[serde(default)]
    pub medium: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffConnection {
    #[serde(default)]
    pub edges: Option<Vec<WireStaffEdge>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffEdge {
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub node: Option<WireStaffNode>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffNode {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<WireStaffName>,
    #[serde(default)]
    pub image: Option<WireStaffImage>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffName {
    #[serde(default)]
    pub full: Option<String>,
    #[serde(default)]
    pub native: Option<String>,
    #[serde(default)]
    pub user_preferred: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffImage {
    #[serde(default)]
    pub large: Option<String>,
    #[serde(default)]
    pub medium: Option<String>,
}

/// Wire `AiringSchedule` for `Media.nextAiringEpisode`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireNextAiring {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub airing_at: Option<i64>,
    #[serde(default)]
    pub time_until_airing: Option<i64>,
    #[serde(default)]
    pub episode: Option<i64>,
    #[serde(default)]
    pub media_id: Option<i64>,
}

/// Wire `MediaTrailer` for `Media.trailer`; `id` is the host's video id.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireTrailer {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub site: Option<String>,
}

/// Wire `MediaExternalLink` for `Media.externalLinks`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireExternalLink {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub site: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

/// Wire `Review`, as selected by the details query and the review page's
/// `Review(id:)` query. `media` is selected only by the full review query.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireReview {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub score: Option<i64>,
    #[serde(default)]
    pub user: Option<super::activity::WireUserSummary>,
    #[serde(default)]
    pub media: Option<WireMedia>,
    #[serde(default)]
    pub created_at: Option<i64>,
    #[serde(default)]
    pub site_url: Option<String>,
}

/// `Review(id:) { ... }` response.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireReviewResponse {
    #[serde(rename = "Review", default)]
    pub review: Option<WireReview>,
}

/// Wire `ReviewConnection` for `Media.reviews` (nodes only).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireReviewConnection {
    #[serde(default)]
    pub nodes: Option<Vec<WireReview>>,
}

/// Wire `ScoreDistribution` for `Media.stats`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireScoreDistribution {
    #[serde(default)]
    pub score: Option<i64>,
    #[serde(default)]
    pub amount: Option<i64>,
}

/// Wire `StatusDistribution` for `Media.stats`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStatusDistribution {
    #[serde(default)]
    pub status: Option<WireListStatus>,
    #[serde(default)]
    pub amount: Option<i64>,
}

/// Wire `MediaStats` for `Media.stats`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireMediaStats {
    #[serde(default)]
    pub score_distribution: Option<Vec<WireScoreDistribution>>,
    #[serde(default)]
    pub status_distribution: Option<Vec<WireStatusDistribution>>,
}

/// Wire `PageInfo`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WirePageInfo {
    #[serde(default)]
    pub total: Option<i64>,
    #[serde(default)]
    pub per_page: Option<i64>,
    #[serde(default)]
    pub current_page: Option<i64>,
    #[serde(default)]
    pub last_page: Option<i64>,
    #[serde(default)]
    pub has_next_page: Option<bool>,
}

/// `Page { pageInfo, media }` block used by search/trending/popular/seasonal.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireMediaPage {
    #[serde(rename = "Page", default)]
    pub page: Option<WireMediaPageBlock>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireMediaPageBlock {
    #[serde(default)]
    pub page_info: Option<WirePageInfo>,
    #[serde(default)]
    pub media: Option<Vec<WireMedia>>,
}

/// `Media(id:)` detail response.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireMediaResponse {
    #[serde(rename = "Media", default)]
    pub media: Option<WireMedia>,
}

/// `query MediaTagCollection` response: the full tag catalogue.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireMediaTagCollection {
    #[serde(rename = "MediaTagCollection", default)]
    pub tags: Option<Vec<WireTag>>,
}

/// `Media(id:) { nextAiringEpisode { ... } }` response.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireAiringResponse {
    #[serde(rename = "Media", default)]
    pub media: Option<WireAiringMedia>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireAiringMedia {
    #[serde(default)]
    pub next_airing_episode: Option<WireNextAiring>,
}
