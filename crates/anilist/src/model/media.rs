//! Media domain models, mirroring the Phase 1 verified field selection.
//!
//! Every enum keeps an `Unknown` catch-all so new API values degrade instead
//! of failing conversion (architecture risk R10).

use crate::model::airing::NextAiring;
use crate::model::date::{FuzzyDate, FuzzyDateInt};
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

impl MediaFormat {
    /// Every format AniList offers a filter for, in the dialog's order.
    pub const ALL: [Self; 10] = [
        Self::Tv,
        Self::TvShort,
        Self::Movie,
        Self::Special,
        Self::Ova,
        Self::Ona,
        Self::Music,
        Self::Manga,
        Self::Novel,
        Self::OneShot,
    ];

    /// GraphQL enum literal used in query variables.
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Tv => "TV",
            Self::TvShort => "TV_SHORT",
            Self::Movie => "MOVIE",
            Self::Special => "SPECIAL",
            Self::Ova => "OVA",
            Self::Ona => "ONA",
            Self::Music => "MUSIC",
            Self::Manga => "MANGA",
            Self::Novel => "NOVEL",
            Self::OneShot => "ONE_SHOT",
            Self::Unknown => "UNKNOWN",
        }
    }

    /// The short label the filter dialog shows.
    pub fn name(self) -> &'static str {
        match self {
            Self::Tv => "TV",
            Self::TvShort => "TV Short",
            Self::Movie => "Movie",
            Self::Special => "Special",
            Self::Ova => "OVA",
            Self::Ona => "ONA",
            Self::Music => "Music",
            Self::Manga => "Manga",
            Self::Novel => "Novel",
            Self::OneShot => "One-shot",
            Self::Unknown => "Unknown",
        }
    }
}

/// Media airing/publication status.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MediaStatus {
    Finished,
    Releasing,
    NotYetReleased,
    Cancelled,
    Hiatus,
    Unknown,
}

impl MediaStatus {
    /// Every status AniList offers a filter for, in the dialog's order.
    pub const ALL: [Self; 5] = [
        Self::Finished,
        Self::Releasing,
        Self::NotYetReleased,
        Self::Cancelled,
        Self::Hiatus,
    ];

    /// GraphQL enum literal used in query variables.
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Finished => "FINISHED",
            Self::Releasing => "RELEASING",
            Self::NotYetReleased => "NOT_YET_RELEASED",
            Self::Cancelled => "CANCELLED",
            Self::Hiatus => "HIATUS",
            Self::Unknown => "UNKNOWN",
        }
    }

    /// The label the filter dialog shows.
    pub fn name(self) -> &'static str {
        match self {
            Self::Finished => "Finished",
            Self::Releasing => "Releasing",
            Self::NotYetReleased => "Not yet released",
            Self::Cancelled => "Cancelled",
            Self::Hiatus => "Hiatus",
            Self::Unknown => "Unknown",
        }
    }
}

/// Broadcast season.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MediaSeason {
    Winter,
    Spring,
    Summer,
    Fall,
    Unknown,
}

impl MediaSeason {
    /// Every season AniList offers a filter for, in calendar order.
    pub const ALL: [Self; 4] = [Self::Winter, Self::Spring, Self::Summer, Self::Fall];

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

    /// The label the filter dialog shows.
    pub fn name(self) -> &'static str {
        match self {
            Self::Winter => "Winter",
            Self::Spring => "Spring",
            Self::Summer => "Summer",
            Self::Fall => "Fall",
            Self::Unknown => "Unknown",
        }
    }
}

/// Adaptation source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

impl MediaSource {
    /// Every source AniList offers a filter for, in the dialog's order.
    pub const ALL: [Self; 15] = [
        Self::Original,
        Self::Manga,
        Self::LightNovel,
        Self::VisualNovel,
        Self::VideoGame,
        Self::Novel,
        Self::Doujinshi,
        Self::Anime,
        Self::WebNovel,
        Self::LiveAction,
        Self::Game,
        Self::Comic,
        Self::MultimediaProject,
        Self::PictureBook,
        Self::Other,
    ];

    /// GraphQL enum literal used in query variables.
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Original => "ORIGINAL",
            Self::Manga => "MANGA",
            Self::LightNovel => "LIGHT_NOVEL",
            Self::VisualNovel => "VISUAL_NOVEL",
            Self::VideoGame => "VIDEO_GAME",
            Self::Other => "OTHER",
            Self::Novel => "NOVEL",
            Self::Doujinshi => "DOUJINSHI",
            Self::Anime => "ANIME",
            Self::WebNovel => "WEB_NOVEL",
            Self::LiveAction => "LIVE_ACTION",
            Self::Game => "GAME",
            Self::Comic => "COMIC",
            Self::MultimediaProject => "MULTIMEDIA_PROJECT",
            Self::PictureBook => "PICTURE_BOOK",
            Self::Unknown => "OTHER",
        }
    }

    /// The label the filter dialog shows.
    pub fn name(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Manga => "Manga",
            Self::LightNovel => "Light novel",
            Self::VisualNovel => "Visual novel",
            Self::VideoGame => "Video game",
            Self::Other => "Other",
            Self::Novel => "Novel",
            Self::Doujinshi => "Doujinshi",
            Self::Anime => "Anime",
            Self::WebNovel => "Web novel",
            Self::LiveAction => "Live action",
            Self::Game => "Game",
            Self::Comic => "Comic",
            Self::MultimediaProject => "Multimedia project",
            Self::PictureBook => "Picture book",
            Self::Unknown => "Unknown",
        }
    }
}

/// AniList's `MediaSort` ordering values. The explore filter offers the
/// common orderings through [`MediaSort::ALL`]; every wire literal the API
/// documents stays reachable through the variant, so advanced queries can
/// ask for any of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MediaSort {
    Id,
    IdDesc,
    TitleRomaji,
    TitleEnglish,
    TitleNative,
    StartDate,
    StartDateDesc,
    EndDateDesc,
    ScoreDesc,
    PopularityDesc,
    TrendingDesc,
    EpisodesDesc,
    DurationDesc,
    ChaptersDesc,
    VolumesDesc,
    FavouritesDesc,
    SearchMatch,
}

impl MediaSort {
    /// The orderings the advanced filter dialog offers, most useful first.
    pub const ALL: [Self; 17] = [
        Self::SearchMatch,
        Self::PopularityDesc,
        Self::TrendingDesc,
        Self::ScoreDesc,
        Self::FavouritesDesc,
        Self::StartDateDesc,
        Self::StartDate,
        Self::EndDateDesc,
        Self::EpisodesDesc,
        Self::DurationDesc,
        Self::ChaptersDesc,
        Self::VolumesDesc,
        Self::TitleRomaji,
        Self::TitleEnglish,
        Self::TitleNative,
        Self::Id,
        Self::IdDesc,
    ];

    /// GraphQL enum literal used in query variables.
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Id => "ID",
            Self::IdDesc => "ID_DESC",
            Self::TitleRomaji => "TITLE_ROMAJI",
            Self::TitleEnglish => "TITLE_ENGLISH",
            Self::TitleNative => "TITLE_NATIVE",
            Self::StartDate => "START_DATE",
            Self::StartDateDesc => "START_DATE_DESC",
            Self::EndDateDesc => "END_DATE_DESC",
            Self::ScoreDesc => "SCORE_DESC",
            Self::PopularityDesc => "POPULARITY_DESC",
            Self::TrendingDesc => "TRENDING_DESC",
            Self::EpisodesDesc => "EPISODES_DESC",
            Self::DurationDesc => "DURATION_DESC",
            Self::ChaptersDesc => "CHAPTERS_DESC",
            Self::VolumesDesc => "VOLUMES_DESC",
            Self::FavouritesDesc => "FAVOURITES_DESC",
            Self::SearchMatch => "SEARCH_MATCH",
        }
    }

    /// The label the filter dialog shows.
    pub fn name(self) -> &'static str {
        match self {
            Self::Id => "ID (oldest first)",
            Self::IdDesc => "ID (newest first)",
            Self::TitleRomaji => "Title (romaji)",
            Self::TitleEnglish => "Title (English)",
            Self::TitleNative => "Title (native)",
            Self::StartDate => "Oldest",
            Self::StartDateDesc => "Newest",
            Self::EndDateDesc => "Recently completed",
            Self::ScoreDesc => "Highest rated",
            Self::PopularityDesc => "Most popular",
            Self::TrendingDesc => "Trending",
            Self::EpisodesDesc => "Most episodes",
            Self::DurationDesc => "Longest",
            Self::ChaptersDesc => "Most chapters",
            Self::VolumesDesc => "Most volumes",
            Self::FavouritesDesc => "Most favourited",
            Self::SearchMatch => "Best match",
        }
    }
}

/// ISO 3166-1 alpha-2 country codes AniList accepts in
/// `countryOfOrigin_in`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CountryCode {
    Japan,
    SouthKorea,
    China,
    Taiwan,
}

impl CountryCode {
    /// Every country the advanced filter offers, in the dialog's order.
    pub const ALL: [Self; 4] = [Self::Japan, Self::SouthKorea, Self::China, Self::Taiwan];

    /// The wire value AniList expects.
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Japan => "JP",
            Self::SouthKorea => "KR",
            Self::China => "CN",
            Self::Taiwan => "TW",
        }
    }

    /// The label the filter dialog shows.
    pub fn name(self) -> &'static str {
        match self {
            Self::Japan => "Japan",
            Self::SouthKorea => "South Korea",
            Self::China => "China",
            Self::Taiwan => "Taiwan",
        }
    }
}

/// The genre names AniList's media entries carry, in the filter's order.
pub const MEDIA_GENRES: [&str; 18] = [
    "Action",
    "Adventure",
    "Comedy",
    "Drama",
    "Ecchi",
    "Fantasy",
    "Horror",
    "Mahou Shoujo",
    "Mecha",
    "Music",
    "Mystery",
    "Psychological",
    "Romance",
    "Sci-Fi",
    "Slice of Life",
    "Sports",
    "Supernatural",
    "Thriller",
];

/// The filters an advanced AniList `Page.media` search may apply. Every
/// field is optional or has an empty default, so an empty filter constrains
/// nothing and its variable is omitted from the request.
///
/// Values inside a list are OR-ed by AniList (`format_in`, `genre_in`, …);
/// included and excluded groups are separate arguments and leave the lists
/// alone when empty. The `*_min`/`*_max` pairs map to AniList's
/// `*_greater`/`*_lesser` arguments; dates are 8-digit `YYYYMMDD`
/// [`FuzzyDateInt`] values.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaSearchFilters {
    pub sort: Option<MediaSort>,
    pub formats: Vec<MediaFormat>,
    pub statuses: Vec<MediaStatus>,
    pub season: Option<MediaSeason>,
    pub season_year: Option<i32>,
    pub start_date_greater: Option<FuzzyDateInt>,
    pub start_date_lesser: Option<FuzzyDateInt>,
    pub end_date_greater: Option<FuzzyDateInt>,
    pub end_date_lesser: Option<FuzzyDateInt>,
    pub genres: Vec<String>,
    pub excluded_genres: Vec<String>,
    pub tags: Vec<String>,
    pub excluded_tags: Vec<String>,
    /// 0–100; requires at least one tag in `tags`/`excluded_tags` on AniList.
    pub minimum_tag_rank: Option<u32>,
    pub tag_categories: Vec<String>,
    pub countries: Vec<CountryCode>,
    pub sources: Vec<MediaSource>,
    pub episodes_min: Option<u32>,
    pub episodes_max: Option<u32>,
    pub duration_min: Option<u32>,
    pub duration_max: Option<u32>,
    pub chapters_min: Option<u32>,
    pub chapters_max: Option<u32>,
    pub volumes_min: Option<u32>,
    pub volumes_max: Option<u32>,
    /// 0–100 average score bound.
    pub average_score_min: Option<u32>,
    pub average_score_max: Option<u32>,
    /// 0–100 weighted score bound.
    pub weighted_score_min: Option<u32>,
    pub weighted_score_max: Option<u32>,
    pub popularity_min: Option<u32>,
    pub popularity_max: Option<u32>,
    pub is_adult: Option<bool>,
    pub is_licensed: Option<bool>,
    pub on_list: Option<bool>,
}

impl MediaSearchFilters {
    /// How many criteria are set: each selected value, each range bound and
    /// each tri-state that is not `None`. Zero means no filter is active.
    pub fn active_count(&self) -> usize {
        self.formats.len()
            + self.statuses.len()
            + self.genres.len()
            + self.excluded_genres.len()
            + self.tags.len()
            + self.excluded_tags.len()
            + self.tag_categories.len()
            + self.countries.len()
            + self.sources.len()
            + usize::from(self.sort.is_some())
            + usize::from(self.season.is_some())
            + usize::from(self.season_year.is_some())
            + usize::from(self.start_date_greater.is_some())
            + usize::from(self.start_date_lesser.is_some())
            + usize::from(self.end_date_greater.is_some())
            + usize::from(self.end_date_lesser.is_some())
            + usize::from(self.minimum_tag_rank.is_some())
            + usize::from(self.episodes_min.is_some())
            + usize::from(self.episodes_max.is_some())
            + usize::from(self.duration_min.is_some())
            + usize::from(self.duration_max.is_some())
            + usize::from(self.chapters_min.is_some())
            + usize::from(self.chapters_max.is_some())
            + usize::from(self.volumes_min.is_some())
            + usize::from(self.volumes_max.is_some())
            + usize::from(self.average_score_min.is_some())
            + usize::from(self.average_score_max.is_some())
            + usize::from(self.weighted_score_min.is_some())
            + usize::from(self.weighted_score_max.is_some())
            + usize::from(self.popularity_min.is_some())
            + usize::from(self.popularity_max.is_some())
            + usize::from(self.is_adult.is_some())
            + usize::from(self.is_licensed.is_some())
            + usize::from(self.on_list.is_some())
    }

    /// Whether no criterion is set.
    pub fn is_empty(&self) -> bool {
        self.active_count() == 0
    }

    /// The sort sent for this filter: the chosen one, or the natural default
    /// — `SEARCH_MATCH` when a query is present, else `POPULARITY_DESC`.
    pub fn effective_sort(&self, has_text_query: bool) -> MediaSort {
        self.sort.unwrap_or(match has_text_query {
            true => MediaSort::SearchMatch,
            false => MediaSort::PopularityDesc,
        })
    }
}

/// One advanced media search: optional text, optional media kind and the
/// [`MediaSearchFilters`] to apply.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaAdvancedQuery {
    pub text: String,
    pub kind: Option<MediaKind>,
    pub filters: MediaSearchFilters,
}

impl MediaAdvancedQuery {
    /// Builds the query from its parts.
    pub fn new(
        text: impl Into<String>,
        kind: Option<MediaKind>,
        filters: MediaSearchFilters,
    ) -> Self {
        Self {
            text: text.into(),
            kind,
            filters,
        }
    }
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
