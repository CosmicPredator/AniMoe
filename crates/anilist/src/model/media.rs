//! Media domain models, mirroring the Phase 1 verified field selection.
//!
//! Every enum keeps an `Unknown` catch-all so new API values degrade instead
//! of failing conversion (architecture risk R10).

use crate::model::airing::NextAiring;
use crate::model::date::FuzzyDate;
use crate::model::ids::MediaId;
use serde::{Deserialize, Serialize};

/// Anime or manga discriminator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MediaKind {
    Anime,
    Manga,
}

impl MediaKind {
    /// GraphQL enum literal used in queries and variables.
    pub fn wire_name(self) -> &'static str {
        match self {
            MediaKind::Anime => "ANIME",
            MediaKind::Manga => "MANGA",
        }
    }
}

/// Release format. `Unknown` covers values added after this crate shipped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaFormat {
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
    #[default]
    Unknown,
}

/// Media airing/publication status.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaStatus {
    Finished,
    Releasing,
    NotYetReleased,
    Cancelled,
    Hiatus,
    Unknown,
}

/// Broadcast season.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaSeason {
    Winter,
    Spring,
    Summer,
    Fall,
    Unknown,
}

impl MediaSeason {
    /// GraphQL enum literal used in query variables.
    pub fn wire_name(self) -> &'static str {
        match self {
            MediaSeason::Winter => "WINTER",
            MediaSeason::Spring => "SPRING",
            MediaSeason::Summer => "SUMMER",
            MediaSeason::Fall => "FALL",
            MediaSeason::Unknown => "WINTER",
        }
    }
}

/// Adaptation source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaSource {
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
    Unknown,
}

/// Relation between two media entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaRelation {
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
    Unknown,
}

/// Character importance in a media entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CharacterRole {
    Main,
    Supporting,
    Background,
    #[default]
    Unknown,
}

/// Localized title fields.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaTitle {
    pub romaji: Option<String>,
    pub english: Option<String>,
    pub native: Option<String>,
    pub user_preferred: Option<String>,
}

/// Cover image variants.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CoverImage {
    pub extra_large: Option<String>,
    pub large: Option<String>,
    pub medium: Option<String>,
    pub color: Option<String>,
}

/// A media tag with spoiler flags.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaTag {
    pub id: u32,
    pub name: String,
    pub description: Option<String>,
    pub category: Option<String>,
    pub rank: Option<u32>,
    pub is_general_spoiler: bool,
    pub is_media_spoiler: bool,
    pub is_adult: bool,
}

/// A studio; `is_main` marks the primary animation studio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Studio {
    pub id: u32,
    pub name: String,
    pub is_main: bool,
}

/// Character name fields.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CharacterName {
    pub full: Option<String>,
    pub native: Option<String>,
    pub user_preferred: Option<String>,
    /// Alternative names (aliases), tolerant of a missing list.
    #[serde(default)]
    pub alternative: Vec<String>,
}

/// Character image variants.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CharacterImage {
    pub large: Option<String>,
    pub medium: Option<String>,
}

/// A character with name and image.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaCharacter {
    pub id: u32,
    pub name: CharacterName,
    pub image: CharacterImage,
}

/// Staff name fields.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StaffName {
    pub full: Option<String>,
    pub native: Option<String>,
    pub user_preferred: Option<String>,
}

/// Staff image variants.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StaffImage {
    pub large: Option<String>,
    pub medium: Option<String>,
}

/// A staff member with name and image.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Staff {
    pub id: u32,
    pub name: StaffName,
    pub image: StaffImage,
}

/// A related media edge (`relationType` + node).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaEdge {
    pub relation_type: MediaRelation,
    pub node: Box<Media>,
}

/// A trailer hosted by a video site (`MediaTrailer`). The `id` is the host's
/// own video id (a string on the wire, numeric on AniList data).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Trailer {
    pub id: Option<String>,
    pub site: Option<String>,
}

/// An external link to a site related to the media (`MediaExternalLink`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ExternalLink {
    pub id: Option<u32>,
    pub site: String,
    pub url: Option<String>,
}

/// A user review of the media (`Review`), as selected by the details query.
/// The `score` is AniList's own 0–100 review score.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub id: Option<u32>,
    pub summary: Option<String>,
    /// Raw body text (queried with `asHtml: false`); strip tags at render.
    pub body: Option<String>,
    /// 0–100.
    pub score: Option<u8>,
    pub user: Option<crate::model::activity::UserSummary>,
    /// Unix seconds.
    pub created_at: Option<u64>,
    pub site_url: Option<String>,
}

/// The media a full review belongs to, as selected on `Review.media`: just
/// enough for the review page's breadcrumb and its Open media action.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReviewMedia {
    pub id: MediaId,
    pub kind: MediaKind,
    pub title: MediaTitle,
    pub cover_image: CoverImage,
}

impl ReviewMedia {
    /// Display title honouring a preference order, falling back through
    /// user preferred → romaji → english → native.
    pub fn display_title(&self) -> Option<&str> {
        let title = &self.title;
        title
            .user_preferred
            .as_deref()
            .or(title.romaji.as_deref())
            .or(title.english.as_deref())
            .or(title.native.as_deref())
    }
}

/// One full review fetched through the `Review(id:)` query, behind the
/// review page. AniList's `Review` object carries no like count; `summary` is
/// the site's short title-like blurb and `body` is the full markdown text.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReviewFull {
    pub id: Option<u32>,
    pub summary: Option<String>,
    /// Raw body text (queried with `asHtml: false`); strip tags at render.
    pub body: Option<String>,
    /// 0–100.
    pub score: Option<u8>,
    pub user: Option<crate::model::activity::UserSummary>,
    pub media: Option<ReviewMedia>,
    /// Unix seconds.
    pub created_at: Option<u64>,
    pub site_url: Option<String>,
}

/// One score bucket of `Media.statistics.scoreDistribution` (0–100 steps).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScoreDistribution {
    /// 0–100, in steps of ten on AniList data.
    pub score: Option<u8>,
    pub amount: Option<u32>,
}

/// One status bucket of `Media.statistics.statusDistribution`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatusDistribution {
    pub status: crate::model::list::MediaListStatus,
    pub amount: Option<u32>,
}

/// The site-wide statistics block of a media (`MediaStats`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaStats {
    pub score_distribution: Vec<ScoreDistribution>,
    pub status_distribution: Vec<StatusDistribution>,
}

/// A character edge with role, character and voice actors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharacterEdge {
    pub role: CharacterRole,
    pub character: MediaCharacter,
    /// The Japanese cast, from `voiceActors(language: JAPANESE)`; the
    /// details page credits the first actor. Empty when none is listed.
    #[serde(default)]
    pub voice_actors: Vec<Staff>,
    /// The English dub cast, from
    /// `englishVoiceActors: voiceActors(language: ENGLISH)`; the details page
    /// credits the first actor. Empty when the character has no English VA.
    #[serde(default)]
    pub english_voice_actors: Vec<Staff>,
}

/// A staff edge; `role` is free text such as "Original Creator".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StaffEdge {
    pub role: Option<String>,
    pub staff: Staff,
}

/// A media entry with the fields selected by the `MediaCard` fragment and the
/// details query. List-collection previews only fill a subset; the remaining
/// fields fall back to defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub id: MediaId,
    pub kind: MediaKind,
    pub format: MediaFormat,
    pub title: MediaTitle,
    pub cover_image: CoverImage,
    pub banner_image: Option<String>,
    /// Pre-parsed HTML (queried with `asHtml: true`); sanitize at render time.
    pub description: Option<String>,
    pub genres: Vec<String>,
    pub tags: Vec<MediaTag>,
    pub studios: Vec<Studio>,
    pub season: Option<MediaSeason>,
    pub season_year: Option<i32>,
    pub start_date: Option<FuzzyDate>,
    pub end_date: Option<FuzzyDate>,
    pub episodes: Option<u32>,
    pub chapters: Option<u32>,
    pub volumes: Option<u32>,
    pub duration: Option<u32>,
    pub status: MediaStatus,
    pub source: Option<MediaSource>,
    /// 0–100 integer average score.
    pub average_score: Option<u8>,
    /// 0–100 integer mean score.
    pub mean_score: Option<u8>,
    pub popularity: Option<u32>,
    pub favourites: Option<u32>,
    /// ISO 3166-1 alpha-2 country code.
    pub country_of_origin: Option<String>,
    pub is_adult: bool,
    pub site_url: String,
    pub next_airing: Option<NextAiring>,
    /// The media's trailer, when one is hosted somewhere playable.
    pub trailer: Option<Trailer>,
    /// Links to related sites (streaming, social, encyclopedia); rows with an
    /// empty `url` are dropped at conversion.
    pub external_links: Vec<ExternalLink>,
    /// Alternative titles the community uses for this media.
    pub synonyms: Vec<String>,
    /// The newest user reviews, newest first.
    pub reviews: Vec<Review>,
    /// The site-wide score and status distributions, when the query asked.
    pub statistics: Option<MediaStats>,
    pub relations: Vec<MediaEdge>,
    pub characters: Vec<CharacterEdge>,
    pub staff: Vec<StaffEdge>,
}

impl Media {
    /// Display title honouring a preference order, falling back through
    /// user preferred → romaji → english → native.
    pub fn display_title(&self) -> Option<&str> {
        let title = &self.title;
        title
            .user_preferred
            .as_deref()
            .or(title.romaji.as_deref())
            .or(title.english.as_deref())
            .or(title.native.as_deref())
    }
}
