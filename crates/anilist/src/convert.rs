//! Wire → model conversion.
//!
//! All functions are total: unknown enum values become `Unknown` catch-alls,
//! missing optional fields become defaults, and wire `Int`s are clamped into
//! unsigned ranges. `site_url` defaults to an empty string for collection
//! previews, which do not select it.

use tracing as log;

use crate::error::ApiError;
use crate::graph::activity::{
    WireActivity, WireActivityPage, WireActivityPageBlock, WireDeleted, WireSavedTextActivity,
    WireToggleLikeResponse, WireUserSummary,
};
use crate::graph::list::{WireCollection, WireListEntry, WireListStatus, WireSaveEntryResponse};
use crate::graph::media::{
    WireCharacterName, WireCoverImage, WireMedia, WireMediaPage, WireMediaPageBlock, WirePageInfo,
    WireStaffConnection, WireStaffName, WireTag,
};
use crate::graph::notify::{WireNotificationHeader, WireNotificationPage};
use crate::graph::people::{
    WireCharacter, WireCharacterPage, WireCharacterSummary, WireStaff, WireStaffPage,
    WireStaffSummary, WireUserPage,
};
use crate::graph::scalar::custom_lists_from_json;
use crate::graph::user::{
    WireFavourites, WireScoreFormat, WireTitleLanguage, WireUpdateUserResponse, WireUser,
    WireUserStatisticTypes, WireUserStatistics,
};
use crate::model::activity::Activity;
use crate::model::activity::ActivityLikeEcho;
use crate::model::activity::UserSummary;
use crate::model::airing::NextAiring;
use crate::model::ids::{ActivityId, CharacterId, MediaId, StaffId, UserId};
use crate::model::list::{
    ListEntryMedia, ListEntryTag, MediaList, MediaListCollection, MediaListEntry, MediaListStatus,
    Score,
};
use crate::model::media::{
    CharacterEdge, CharacterImage, CharacterName, CharacterRole, CoverImage, ExternalLink, Media,
    MediaEdge, MediaFormat, MediaKind, MediaRelation, MediaSeason, MediaSource, MediaStats,
    MediaStatus, MediaTag, MediaTitle, Review, ReviewFull, ReviewMedia, ScoreDistribution, Staff,
    StaffEdge, StaffImage, StaffName, StatusDistribution, Studio, Trailer,
};
use crate::model::notify::{Notification, NotificationKind, NotificationPayload};
use crate::model::paging::{Page, Paged};
use crate::model::people::{
    Character, CharacterMediaCredit, CharacterSummary, Staff as FullStaff, StaffCharacterCredit,
    StaffMediaCredit, StaffSummary,
};
use crate::model::user::{
    FormatStat, GenreStat, LengthStat, ReleaseYearStat, ScoreFormat, ScoreStat, StaffStat,
    StartYearStat, StatBlock, StatusCount, StudioStat, TagStat, User, UserAvatar, UserStatistics,
    UserTitleLanguage, Viewer, ViewerOptions, VoiceActorStat,
};

/// Clamps a wire `Int` into `u32` (negatives become 0).
fn u32_from_wire(value: Option<i64>) -> Option<u32> {
    value.and_then(|v| u32::try_from(v.max(0)).ok())
}

fn u64_from_wire(value: Option<i64>) -> Option<u64> {
    value.and_then(|v| u64::try_from(v.max(0)).ok())
}

/// Converts a media page block plus the requested [`Page`] into a [`Paged`].
pub(crate) fn paged_media(
    block: WireMediaPageBlock,
    request: Page,
) -> Result<Paged<Vec<Media>>, ApiError> {
    let items = block
        .media
        .unwrap_or_default()
        .into_iter()
        .map(media_from_wire)
        .collect();
    Ok(Paged {
        items,
        page: request.page,
        per_page: request.per_page,
        has_next: block
            .page_info
            .and_then(|info| info.has_next_page)
            .unwrap_or(false),
    })
}

/// Baseline conversion for any wire `Media`; partial selections (collection
/// previews) leave absent fields at defaults.
pub(crate) fn media_from_wire(wire: WireMedia) -> Media {
    Media {
        id: MediaId::from_wire(wire.id.unwrap_or(0)),
        kind: kind_from_wire(wire.kind),
        format: wire
            .format
            .map(format_from_wire)
            .unwrap_or(MediaFormat::Unknown),
        title: wire
            .title
            .map(|title| MediaTitle {
                romaji: title.romaji,
                english: title.english,
                native: title.native,
                user_preferred: title.user_preferred,
            })
            .unwrap_or_default(),
        cover_image: wire.cover_image.map(cover_from_wire).unwrap_or_default(),
        banner_image: wire.banner_image,
        description: wire.description,
        genres: wire.genres.unwrap_or_default(),
        tags: wire
            .tags
            .unwrap_or_default()
            .into_iter()
            .map(tag_from_wire)
            .collect(),
        studios: wire
            .studios
            .and_then(|studios| studios.edges)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|edge| {
                let node = edge.node?;
                Some(Studio {
                    id: MediaId::from_wire(node.id.unwrap_or(0)).get(),
                    name: node.name.unwrap_or_default(),
                    is_main: edge.is_main.unwrap_or(false),
                })
            })
            .collect(),
        season: wire.season.map(season_from_wire),
        season_year: wire.season_year,
        start_date: wire.start_date.map(|d| d.to_model()),
        end_date: wire.end_date.map(|d| d.to_model()),
        episodes: u32_from_wire(wire.episodes),
        chapters: u32_from_wire(wire.chapters),
        volumes: u32_from_wire(wire.volumes),
        duration: u32_from_wire(wire.duration),
        status: wire
            .status
            .map(media_status_from_wire)
            .unwrap_or(MediaStatus::Unknown),
        source: wire.source.map(|s| match s {
            crate::graph::media::WireMediaSource::Original => MediaSource::Original,
            crate::graph::media::WireMediaSource::Manga => MediaSource::Manga,
            crate::graph::media::WireMediaSource::LightNovel => MediaSource::LightNovel,
            crate::graph::media::WireMediaSource::VisualNovel => MediaSource::VisualNovel,
            crate::graph::media::WireMediaSource::VideoGame => MediaSource::VideoGame,
            crate::graph::media::WireMediaSource::Other => MediaSource::Other,
            crate::graph::media::WireMediaSource::Novel => MediaSource::Novel,
            crate::graph::media::WireMediaSource::Doujinshi => MediaSource::Doujinshi,
            crate::graph::media::WireMediaSource::Anime => MediaSource::Anime,
            crate::graph::media::WireMediaSource::WebNovel => MediaSource::WebNovel,
            crate::graph::media::WireMediaSource::LiveAction => MediaSource::LiveAction,
            crate::graph::media::WireMediaSource::Game => MediaSource::Game,
            crate::graph::media::WireMediaSource::Comic => MediaSource::Comic,
            crate::graph::media::WireMediaSource::MultimediaProject => {
                MediaSource::MultimediaProject
            }
            crate::graph::media::WireMediaSource::PictureBook => MediaSource::PictureBook,
            crate::graph::media::WireMediaSource::Unknown => MediaSource::Unknown,
        }),
        average_score: score_percent(wire.average_score),
        mean_score: score_percent(wire.mean_score),
        popularity: u32_from_wire(wire.popularity),
        favourites: u32_from_wire(wire.favourites),
        country_of_origin: wire.country_of_origin,
        is_adult: wire.is_adult.unwrap_or(false),
        site_url: wire.site_url.unwrap_or_default(),
        next_airing: wire.next_airing_episode.map(next_airing_from_wire),
        trailer: wire.trailer.map(trailer_from_wire),
        external_links: wire
            .external_links
            .unwrap_or_default()
            .into_iter()
            .filter_map(|link| {
                // A link without a site name or an address is not a link.
                let url = link.url.filter(|url| !url.is_empty())?;
                let site = link.site.filter(|site| !site.is_empty())?;
                Some(ExternalLink {
                    id: u32_from_wire(link.id),
                    site,
                    url: Some(url),
                })
            })
            .collect(),
        synonyms: wire
            .synonyms
            .unwrap_or_default()
            .into_iter()
            .filter(|synonym| !synonym.is_empty())
            .collect(),
        reviews: wire
            .reviews
            .and_then(|connection| connection.nodes)
            .unwrap_or_default()
            .into_iter()
            .map(|review| Review {
                id: u32_from_wire(review.id),
                summary: review.summary.filter(|summary| !summary.is_empty()),
                body: review.body,
                score: score_percent(review.score),
                user: review.user.map(user_summary_from_wire),
                created_at: u64_from_wire(review.created_at),
                site_url: review.site_url.filter(|url| !url.is_empty()),
            })
            .collect(),
        statistics: wire.stats.map(|stats| MediaStats {
            score_distribution: stats
                .score_distribution
                .unwrap_or_default()
                .into_iter()
                .map(|bucket| ScoreDistribution {
                    score: score_percent(bucket.score),
                    amount: u32_from_wire(bucket.amount),
                })
                .collect(),
            status_distribution: stats
                .status_distribution
                .unwrap_or_default()
                .into_iter()
                .map(|bucket| StatusDistribution {
                    status: bucket
                        .status
                        .map(list_status_from_wire)
                        .unwrap_or(MediaListStatus::Unknown),
                    amount: u32_from_wire(bucket.amount),
                })
                .collect(),
        }),
        relations: wire
            .relations
            .and_then(|conn| conn.edges)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|edge| {
                let node = edge.node?;
                Some(MediaEdge {
                    relation_type: edge
                        .relation_type
                        .map(relation_from_wire)
                        .unwrap_or(MediaRelation::Other),
                    node: Box::new(media_from_wire(node)),
                })
            })
            .collect(),
        characters: wire
            .characters
            .and_then(|conn| conn.edges)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|edge| {
                let node = edge.node?;
                Some(CharacterEdge {
                    role: edge
                        .role
                        .map(role_from_wire)
                        .unwrap_or(CharacterRole::Unknown),
                    character: crate::model::media::MediaCharacter {
                        id: MediaId::from_wire(node.id.unwrap_or(0)).get(),
                        name: node.name.map(character_name_from_wire).unwrap_or_default(),
                        image: node
                            .image
                            .map(|image| CharacterImage {
                                large: image.large,
                                medium: image.medium,
                            })
                            .unwrap_or_default(),
                    },
                    voice_actors: edge
                        .voice_actors
                        .unwrap_or_default()
                        .into_iter()
                        .map(staff_from_wire)
                        .collect(),
                    english_voice_actors: edge
                        .english_voice_actors
                        .unwrap_or_default()
                        .into_iter()
                        .map(staff_from_wire)
                        .collect(),
                })
            })
            .collect(),
        staff: staff_edges_from_wire(wire.staff),
    }
}

fn cover_from_wire(wire: WireCoverImage) -> CoverImage {
    CoverImage {
        extra_large: wire.extra_large,
        large: wire.large,
        medium: wire.medium,
        color: wire.color,
    }
}

fn tag_from_wire(wire: WireTag) -> MediaTag {
    MediaTag {
        id: MediaId::from_wire(wire.id.unwrap_or(0)).get(),
        name: wire.name.unwrap_or_default(),
        description: wire.description,
        category: wire.category,
        rank: u32_from_wire(wire.rank),
        is_general_spoiler: wire.is_general_spoiler.unwrap_or(false),
        is_media_spoiler: wire.is_media_spoiler.unwrap_or(false),
        is_adult: wire.is_adult.unwrap_or(false),
    }
}

/// Converts the `MediaTagCollection` catalogue response into tag models.
pub(crate) fn tag_collection_from_wire(
    wire: crate::graph::media::WireMediaTagCollection,
) -> Vec<MediaTag> {
    wire.tags
        .unwrap_or_default()
        .into_iter()
        .map(tag_from_wire)
        .collect()
}

fn format_from_wire(wire: crate::graph::media::WireMediaFormat) -> MediaFormat {
    match wire {
        crate::graph::media::WireMediaFormat::Tv => MediaFormat::Tv,
        crate::graph::media::WireMediaFormat::TvShort => MediaFormat::TvShort,
        crate::graph::media::WireMediaFormat::Movie => MediaFormat::Movie,
        crate::graph::media::WireMediaFormat::Special => MediaFormat::Special,
        crate::graph::media::WireMediaFormat::Ova => MediaFormat::Ova,
        crate::graph::media::WireMediaFormat::Ona => MediaFormat::Ona,
        crate::graph::media::WireMediaFormat::Music => MediaFormat::Music,
        crate::graph::media::WireMediaFormat::Manga => MediaFormat::Manga,
        crate::graph::media::WireMediaFormat::Novel => MediaFormat::Novel,
        crate::graph::media::WireMediaFormat::OneShot => MediaFormat::OneShot,
        crate::graph::media::WireMediaFormat::Unknown => MediaFormat::Unknown,
    }
}

/// Converts a media release status; `None` when the selection carried none.
fn media_status_from_wire(
    wire: crate::graph::media::WireMediaStatus,
) -> crate::model::media::MediaStatus {
    match wire {
        crate::graph::media::WireMediaStatus::Finished => MediaStatus::Finished,
        crate::graph::media::WireMediaStatus::Releasing => MediaStatus::Releasing,
        crate::graph::media::WireMediaStatus::NotYetReleased => MediaStatus::NotYetReleased,
        crate::graph::media::WireMediaStatus::Cancelled => MediaStatus::Cancelled,
        crate::graph::media::WireMediaStatus::Hiatus => MediaStatus::Hiatus,
        crate::graph::media::WireMediaStatus::Unknown => MediaStatus::Unknown,
    }
}

fn season_from_wire(wire: crate::graph::media::WireMediaSeason) -> MediaSeason {
    match wire {
        crate::graph::media::WireMediaSeason::Winter => MediaSeason::Winter,
        crate::graph::media::WireMediaSeason::Spring => MediaSeason::Spring,
        crate::graph::media::WireMediaSeason::Summer => MediaSeason::Summer,
        crate::graph::media::WireMediaSeason::Fall => MediaSeason::Fall,
        crate::graph::media::WireMediaSeason::Unknown => MediaSeason::Unknown,
    }
}

fn relation_from_wire(wire: crate::graph::media::WireMediaRelation) -> MediaRelation {
    match wire {
        crate::graph::media::WireMediaRelation::Adaptation => MediaRelation::Adaptation,
        crate::graph::media::WireMediaRelation::Prequel => MediaRelation::Prequel,
        crate::graph::media::WireMediaRelation::Sequel => MediaRelation::Sequel,
        crate::graph::media::WireMediaRelation::Parent => MediaRelation::Parent,
        crate::graph::media::WireMediaRelation::SideStory => MediaRelation::SideStory,
        crate::graph::media::WireMediaRelation::Character => MediaRelation::Character,
        crate::graph::media::WireMediaRelation::Summary => MediaRelation::Summary,
        crate::graph::media::WireMediaRelation::Alternative => MediaRelation::Alternative,
        crate::graph::media::WireMediaRelation::SpinOff => MediaRelation::SpinOff,
        crate::graph::media::WireMediaRelation::Other => MediaRelation::Other,
        crate::graph::media::WireMediaRelation::Source => MediaRelation::Source,
        crate::graph::media::WireMediaRelation::Compilation => MediaRelation::Compilation,
        crate::graph::media::WireMediaRelation::Contains => MediaRelation::Contains,
        crate::graph::media::WireMediaRelation::SameUniverse => MediaRelation::SameUniverse,
        crate::graph::media::WireMediaRelation::Unknown => MediaRelation::Unknown,
    }
}

fn role_from_wire(wire: crate::graph::media::WireCharacterRole) -> CharacterRole {
    match wire {
        crate::graph::media::WireCharacterRole::Main => CharacterRole::Main,
        crate::graph::media::WireCharacterRole::Supporting => CharacterRole::Supporting,
        crate::graph::media::WireCharacterRole::Background => CharacterRole::Background,
        crate::graph::media::WireCharacterRole::Unknown => CharacterRole::Unknown,
    }
}

fn staff_from_wire(wire: crate::graph::media::WireStaffNode) -> Staff {
    Staff {
        id: MediaId::from_wire(wire.id.unwrap_or(0)).get(),
        name: wire.name.map(staff_name_from_wire).unwrap_or_default(),
        image: wire
            .image
            .map(|image| StaffImage {
                large: image.large,
                medium: image.medium,
            })
            .unwrap_or_default(),
    }
}

fn character_name_from_wire(name: WireCharacterName) -> CharacterName {
    CharacterName {
        full: name.full,
        native: name.native,
        user_preferred: name.user_preferred,
        alternative: name.alternative.unwrap_or_default(),
    }
}

fn staff_name_from_wire(name: WireStaffName) -> StaffName {
    StaffName {
        full: name.full,
        native: name.native,
        user_preferred: name.user_preferred,
    }
}

fn optional_fuzzy_date_from_wire(
    wire: crate::graph::scalar::WireFuzzyDate,
) -> Option<crate::model::date::FuzzyDate> {
    let date = wire.to_model();
    (date.year.is_some() || date.month.is_some() || date.day.is_some()).then_some(date)
}

/// Converts a wire character card (search, favourites, staff credits).
pub(crate) fn character_summary_from_wire(wire: WireCharacterSummary) -> CharacterSummary {
    CharacterSummary {
        id: CharacterId::from_wire(wire.id.unwrap_or(0)),
        name: wire.name.map(character_name_from_wire).unwrap_or_default(),
        image: wire
            .image
            .map(|image| CharacterImage {
                large: image.large,
                medium: image.medium,
            })
            .unwrap_or_default(),
        favourites: u32_from_wire(wire.favourites),
        site_url: wire.site_url.unwrap_or_default(),
    }
}

/// Converts a wire staff card (search, favourites, voice actor credits).
pub(crate) fn staff_summary_from_wire(wire: WireStaffSummary) -> StaffSummary {
    StaffSummary {
        id: StaffId::from_wire(wire.id.unwrap_or(0)),
        name: wire.name.map(staff_name_from_wire).unwrap_or_default(),
        image: wire
            .image
            .map(|image| StaffImage {
                large: image.large,
                medium: image.medium,
            })
            .unwrap_or_default(),
        language_v2: wire.language_v2,
        primary_occupations: wire.primary_occupations.unwrap_or_default(),
        favourites: u32_from_wire(wire.favourites),
        site_url: wire.site_url.unwrap_or_default(),
    }
}

/// Converts a full `Character(id:)` response node.
pub(crate) fn character_from_wire(wire: WireCharacter) -> Character {
    Character {
        id: CharacterId::from_wire(wire.id.unwrap_or(0)),
        name: wire.name.map(character_name_from_wire).unwrap_or_default(),
        image: wire
            .image
            .map(|image| CharacterImage {
                large: image.large,
                medium: image.medium,
            })
            .unwrap_or_default(),
        description: wire.description,
        gender: wire.gender,
        date_of_birth: wire.date_of_birth.and_then(optional_fuzzy_date_from_wire),
        age: wire.age,
        blood_type: wire.blood_type,
        favourites: u32_from_wire(wire.favourites),
        site_url: wire.site_url.unwrap_or_default(),
        is_favourite: wire.is_favourite.unwrap_or(false),
        media: wire
            .media
            .and_then(|connection| connection.edges)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|edge| {
                let node = edge.node?;
                Some(CharacterMediaCredit {
                    character_role: edge.character_role.map(role_from_wire).unwrap_or_default(),
                    media: media_from_wire(node),
                    voice_actors: edge
                        .voice_actors
                        .unwrap_or_default()
                        .into_iter()
                        .map(staff_summary_from_wire)
                        .collect(),
                    english_voice_actors: edge
                        .english_voice_actors
                        .unwrap_or_default()
                        .into_iter()
                        .map(staff_summary_from_wire)
                        .collect(),
                })
            })
            .collect(),
    }
}

/// Converts a full `Staff(id:)` response node.
pub(crate) fn staff_detail_from_wire(wire: WireStaff) -> FullStaff {
    FullStaff {
        id: StaffId::from_wire(wire.id.unwrap_or(0)),
        name: wire.name.map(staff_name_from_wire).unwrap_or_default(),
        language_v2: wire.language_v2,
        image: wire
            .image
            .map(|image| StaffImage {
                large: image.large,
                medium: image.medium,
            })
            .unwrap_or_default(),
        description: wire.description,
        primary_occupations: wire.primary_occupations.unwrap_or_default(),
        gender: wire.gender,
        date_of_birth: wire.date_of_birth.and_then(optional_fuzzy_date_from_wire),
        date_of_death: wire.date_of_death.and_then(optional_fuzzy_date_from_wire),
        age: u32_from_wire(wire.age),
        years_active: wire
            .years_active
            .unwrap_or_default()
            .into_iter()
            .filter_map(|year| i32::try_from(year).ok())
            .collect(),
        home_town: wire.home_town,
        blood_type: wire.blood_type,
        favourites: u32_from_wire(wire.favourites),
        site_url: wire.site_url.unwrap_or_default(),
        is_favourite: wire.is_favourite.unwrap_or(false),
        staff_media: wire
            .staff_media
            .and_then(|connection| connection.edges)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|edge| {
                let node = edge.node?;
                Some(StaffMediaCredit {
                    staff_role: edge.staff_role,
                    media: media_from_wire(node),
                })
            })
            .collect(),
        character_credits: wire
            .characters
            .and_then(|connection| connection.edges)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|edge| {
                let node = edge.node?;
                Some(StaffCharacterCredit {
                    character_role: edge.role.map(role_from_wire).unwrap_or_default(),
                    character: character_summary_from_wire(node),
                })
            })
            .collect(),
    }
}

fn empty_page<T>(request: Page) -> Paged<Vec<T>> {
    Paged {
        items: Vec::new(),
        page: request.page,
        per_page: request.per_page,
        has_next: false,
    }
}

fn page_has_next(info: Option<WirePageInfo>) -> bool {
    info.and_then(|info| info.has_next_page).unwrap_or(false)
}

/// Converts a `Page.characters` search response.
pub(crate) fn character_page(
    wire: WireCharacterPage,
    request: Page,
) -> Result<Paged<Vec<CharacterSummary>>, ApiError> {
    let Some(block) = wire.page else {
        return Ok(empty_page(request));
    };
    Ok(Paged {
        items: block
            .characters
            .unwrap_or_default()
            .into_iter()
            .map(character_summary_from_wire)
            .collect(),
        page: request.page,
        per_page: request.per_page,
        has_next: page_has_next(block.page_info),
    })
}

/// Converts a `Page.staff` search response.
pub(crate) fn staff_page(
    wire: WireStaffPage,
    request: Page,
) -> Result<Paged<Vec<StaffSummary>>, ApiError> {
    let Some(block) = wire.page else {
        return Ok(empty_page(request));
    };
    Ok(Paged {
        items: block
            .staff
            .unwrap_or_default()
            .into_iter()
            .map(staff_summary_from_wire)
            .collect(),
        page: request.page,
        per_page: request.per_page,
        has_next: page_has_next(block.page_info),
    })
}

/// Converts a `Page.users` search response.
pub(crate) fn user_page(
    wire: WireUserPage,
    request: Page,
) -> Result<Paged<Vec<UserSummary>>, ApiError> {
    let Some(block) = wire.page else {
        return Ok(empty_page(request));
    };
    Ok(Paged {
        items: block
            .users
            .unwrap_or_default()
            .into_iter()
            .map(user_summary_from_wire)
            .collect(),
        page: request.page,
        per_page: request.per_page,
        has_next: page_has_next(block.page_info),
    })
}

fn staff_edges_from_wire(wire: Option<WireStaffConnection>) -> Vec<StaffEdge> {
    wire.and_then(|conn| conn.edges)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|edge| {
            let node = edge.node?;
            Some(StaffEdge {
                role: edge.role,
                staff: staff_from_wire(node),
            })
        })
        .collect()
}

/// Converts a wire trailer; empty strings read as absent.
fn trailer_from_wire(wire: crate::graph::media::WireTrailer) -> Trailer {
    let id = wire.id.filter(|id| !id.is_empty());
    let site = wire.site.filter(|site| !site.is_empty());
    Trailer { id, site }
}

pub(crate) fn next_airing_from_wire(wire: crate::graph::media::WireNextAiring) -> NextAiring {
    NextAiring {
        episode: u32_from_wire(wire.episode).unwrap_or(0),
        airing_at: u64_from_wire(wire.airing_at).unwrap_or(0),
        countdown_seconds: u64_from_wire(wire.time_until_airing).unwrap_or(0),
    }
}

/// AniList scores are 0–100 integers; clamps to the `u8` model range.
fn score_percent(value: Option<i64>) -> Option<u8> {
    value.map(|v| v.clamp(0, 100) as u8)
}

pub(crate) fn kind_from_wire(wire: Option<crate::graph::media::WireMediaType>) -> MediaKind {
    match wire {
        Some(crate::graph::media::WireMediaType::Manga) => MediaKind::Manga,
        // Missing or unknown type defaults to anime; `type` is always
        // selected by our queries, so this only guards hostile data.
        _ => MediaKind::Anime,
    }
}

/// Converts `Page { pageInfo, media }` responses, including `Page` with no
/// data (an empty page).
pub(crate) fn media_page(
    wire: WireMediaPage,
    request: Page,
) -> Result<Paged<Vec<Media>>, ApiError> {
    match wire.page {
        Some(block) => paged_media(block, request),
        None => Ok(Paged {
            items: Vec::new(),
            page: request.page,
            per_page: request.per_page,
            has_next: false,
        }),
    }
}

// ---------------------------------------------------------------------------
// Users
// ---------------------------------------------------------------------------

pub(crate) fn user_from_wire(wire: WireUser) -> User {
    let statistics = wire.statistics.map(statistics_from_wire);
    let (favourites, favourite_characters, favourite_staff) = wire
        .favourites
        .map(favourites_from_wire)
        .unwrap_or_default();
    User {
        id: UserId::from_wire(wire.id.unwrap_or(0)),
        name: wire.name.unwrap_or_default(),
        avatar: wire
            .avatar
            .map(|avatar| UserAvatar {
                large: avatar.large,
                medium: avatar.medium,
            })
            .unwrap_or_default(),
        banner_image: wire.banner_image,
        about: wire.about,
        statistics,
        favourites,
        favourite_characters,
        favourite_staff,
        is_following: wire.is_following,
        is_follower: wire.is_follower,
        site_url: wire.site_url.unwrap_or_default(),
        unread_notification_count: u32_from_wire(wire.unread_notification_count),
        donator_tier: u32_from_wire(wire.donator_tier),
        donator_badge: wire.donator_badge.filter(|badge| !badge.is_empty()),
        created_at: u64_from_wire(wire.created_at),
        updated_at: u64_from_wire(wire.updated_at),
    }
}

pub(crate) fn viewer_from_wire(wire: WireUser) -> Viewer {
    let mut options = wire
        .options
        .as_ref()
        .zip(wire.media_list_options.as_ref())
        .map(|(options, list_options)| ViewerOptions {
            title_language: options.title_language.map(title_language_from_wire),
            display_adult_content: options.display_adult_content,
            airing_notifications: options.airing_notifications,
            score_format: list_options.score_format.map(score_format_from_wire),
            row_order: list_options.row_order.clone(),
            profile_color: options.profile_color.clone(),
            staff_name_language: options.staff_name_language.clone(),
            restrict_messages_to_following: options.restrict_messages_to_following,
            timezone: options.timezone.clone(),
            ..ViewerOptions::default()
        })
        .unwrap_or_default();
    if let Some(list_options) = wire.media_list_options.as_ref() {
        options.anime_custom_lists = list_options
            .anime_list
            .as_ref()
            .and_then(|list| list.custom_lists.clone())
            .unwrap_or_default();
        options.manga_custom_lists = list_options
            .manga_list
            .as_ref()
            .and_then(|list| list.custom_lists.clone())
            .unwrap_or_default();
    }
    Viewer {
        user: user_from_wire(wire),
        options,
    }
}

fn title_language_from_wire(wire: WireTitleLanguage) -> UserTitleLanguage {
    match wire {
        WireTitleLanguage::Romaji => UserTitleLanguage::Romaji,
        WireTitleLanguage::English => UserTitleLanguage::English,
        WireTitleLanguage::Native => UserTitleLanguage::Native,
        WireTitleLanguage::RomajiStylised => UserTitleLanguage::RomajiStylised,
        WireTitleLanguage::EnglishStylised => UserTitleLanguage::EnglishStylised,
        WireTitleLanguage::NativeStylised => UserTitleLanguage::NativeStylised,
        WireTitleLanguage::Unknown => UserTitleLanguage::Unknown,
    }
}

fn score_format_from_wire(wire: WireScoreFormat) -> ScoreFormat {
    match wire {
        WireScoreFormat::Point100 => ScoreFormat::Point100,
        WireScoreFormat::Point10Decimal => ScoreFormat::Point10Decimal,
        WireScoreFormat::Point10 => ScoreFormat::Point10,
        WireScoreFormat::Point5 => ScoreFormat::Point5,
        WireScoreFormat::Point3 => ScoreFormat::Point3,
        WireScoreFormat::Unknown => ScoreFormat::Unknown,
    }
}

fn statistics_from_wire(wire: WireUserStatisticTypes) -> UserStatistics {
    UserStatistics {
        anime: wire.anime.map(stat_block_from_wire),
        manga: wire.manga.map(stat_block_from_wire),
    }
}

fn stat_block_from_wire(wire: WireUserStatistics) -> StatBlock {
    StatBlock {
        count: u32_from_wire(wire.count).unwrap_or(0),
        mean_score: wire.mean_score.unwrap_or(0.0) as f32,
        standard_deviation: wire.standard_deviation.unwrap_or(0.0) as f32,
        minutes_watched: u32_from_wire(wire.minutes_watched).unwrap_or(0),
        episodes_watched: u32_from_wire(wire.episodes_watched).unwrap_or(0),
        chapters_read: u32_from_wire(wire.chapters_read).unwrap_or(0),
        volumes_read: u32_from_wire(wire.volumes_read).unwrap_or(0),
        statuses: wire
            .statuses
            .unwrap_or_default()
            .into_iter()
            .filter_map(|entry| {
                Some(StatusCount {
                    status: entry.status.map(list_status_from_wire)?,
                    count: u32_from_wire(entry.count).unwrap_or(0),
                })
            })
            .collect(),
        genres: wire
            .genres
            .unwrap_or_default()
            .into_iter()
            .map(|entry| GenreStat {
                genre: entry.genre.unwrap_or_default(),
                count: u32_from_wire(entry.count).unwrap_or(0),
                mean_score: entry.mean_score.unwrap_or(0.0) as f32,
            })
            .collect(),
        tags: wire
            .tags
            .unwrap_or_default()
            .into_iter()
            .map(|entry| {
                let (tag_id, tag) = match entry.tag {
                    Some(tag) => (u32_from_wire(tag.id), tag.name.unwrap_or_default()),
                    None => (None, String::new()),
                };
                TagStat {
                    tag_id,
                    tag,
                    count: u32_from_wire(entry.count).unwrap_or(0),
                    mean_score: entry.mean_score.unwrap_or(0.0) as f32,
                }
            })
            .collect(),
        voice_actors: wire
            .voice_actors
            .unwrap_or_default()
            .into_iter()
            .map(|entry| {
                let (voice_actor_id, voice_actor_name) = match entry.voice_actor {
                    Some(staff) => (
                        staff.id.map(StaffId::from_wire),
                        staff.name.map(staff_name_from_wire).unwrap_or_default(),
                    ),
                    None => (None, StaffName::default()),
                };
                VoiceActorStat {
                    voice_actor_id,
                    voice_actor_name,
                    count: u32_from_wire(entry.count).unwrap_or(0),
                    mean_score: entry.mean_score.unwrap_or(0.0) as f32,
                }
            })
            .collect(),
        studios: wire
            .studios
            .unwrap_or_default()
            .into_iter()
            .map(|entry| {
                let (studio_id, studio_name) = match entry.studio {
                    Some(studio) => (u32_from_wire(studio.id), studio.name.unwrap_or_default()),
                    None => (None, String::new()),
                };
                StudioStat {
                    studio_id,
                    studio_name,
                    count: u32_from_wire(entry.count).unwrap_or(0),
                    mean_score: entry.mean_score.unwrap_or(0.0) as f32,
                }
            })
            .collect(),
        staff: wire
            .staff
            .unwrap_or_default()
            .into_iter()
            .map(|entry| {
                let (staff_id, staff_name) = match entry.staff {
                    Some(staff) => (
                        staff.id.map(StaffId::from_wire),
                        staff.name.map(staff_name_from_wire).unwrap_or_default(),
                    ),
                    None => (None, StaffName::default()),
                };
                StaffStat {
                    staff_id,
                    staff_name,
                    count: u32_from_wire(entry.count).unwrap_or(0),
                    mean_score: entry.mean_score.unwrap_or(0.0) as f32,
                }
            })
            .collect(),
        formats: wire
            .formats
            .unwrap_or_default()
            .into_iter()
            .map(|entry| FormatStat {
                format: entry.format.map(format_from_wire).unwrap_or_default(),
                count: u32_from_wire(entry.count).unwrap_or(0),
                mean_score: entry.mean_score.unwrap_or(0.0) as f32,
            })
            .collect(),
        scores: wire
            .scores
            .unwrap_or_default()
            .into_iter()
            .map(|entry| ScoreStat {
                score: score_percent(entry.score),
                count: u32_from_wire(entry.count).unwrap_or(0),
                mean_score: entry.mean_score.unwrap_or(0.0) as f32,
            })
            .collect(),
        release_years: wire
            .release_years
            .unwrap_or_default()
            .into_iter()
            .map(|entry| ReleaseYearStat {
                release_year: entry.release_year.and_then(|year| i32::try_from(year).ok()),
                count: u32_from_wire(entry.count).unwrap_or(0),
                mean_score: entry.mean_score.unwrap_or(0.0) as f32,
            })
            .collect(),
        start_years: wire
            .start_years
            .unwrap_or_default()
            .into_iter()
            .map(|entry| StartYearStat {
                start_year: entry.start_year.and_then(|year| i32::try_from(year).ok()),
                count: u32_from_wire(entry.count).unwrap_or(0),
                mean_score: entry.mean_score.unwrap_or(0.0) as f32,
            })
            .collect(),
        lengths: wire
            .lengths
            .unwrap_or_default()
            .into_iter()
            .map(|entry| LengthStat {
                length: entry.length.unwrap_or_default(),
                count: u32_from_wire(entry.count).unwrap_or(0),
                mean_score: entry.mean_score.unwrap_or(0.0) as f32,
            })
            .collect(),
    }
}

fn favourites_from_wire(
    wire: WireFavourites,
) -> (Vec<Media>, Vec<CharacterSummary>, Vec<StaffSummary>) {
    let mut media = Vec::new();
    for connection in [wire.anime, wire.manga].into_iter().flatten() {
        for node in connection.nodes.unwrap_or_default() {
            media.push(media_from_wire(node));
        }
    }
    let characters = wire
        .characters
        .and_then(|connection| connection.nodes)
        .unwrap_or_default()
        .into_iter()
        .map(character_summary_from_wire)
        .collect();
    let staff = wire
        .staff
        .and_then(|connection| connection.nodes)
        .unwrap_or_default()
        .into_iter()
        .map(staff_summary_from_wire)
        .collect();
    (media, characters, staff)
}

// ---------------------------------------------------------------------------
// Lists
// ---------------------------------------------------------------------------

pub(crate) fn collection_from_wire(wire: WireCollection, kind: MediaKind) -> MediaListCollection {
    let lists = wire
        .lists
        .unwrap_or_default()
        .into_iter()
        .map(|group| MediaList {
            name: group.name,
            is_custom_list: group.is_custom_list.unwrap_or(false),
            is_split_completed_list: group.is_split_completed_list.unwrap_or(false),
            status: group.status.map(list_status_from_wire),
            entries: group
                .entries
                .unwrap_or_default()
                .into_iter()
                .map(|entry| list_entry_from_wire(entry, kind))
                .collect(),
        })
        .collect();
    MediaListCollection {
        lists,
        has_next_chunk: wire.has_next_chunk.unwrap_or(false),
    }
}

pub(crate) fn list_status_from_wire(wire: WireListStatus) -> MediaListStatus {
    match wire {
        WireListStatus::Current => MediaListStatus::Current,
        WireListStatus::Planning => MediaListStatus::Planning,
        WireListStatus::Completed => MediaListStatus::Completed,
        WireListStatus::Dropped => MediaListStatus::Dropped,
        WireListStatus::Paused => MediaListStatus::Paused,
        WireListStatus::Repeating => MediaListStatus::Repeating,
        WireListStatus::Unknown => MediaListStatus::Unknown,
    }
}

/// Converts a wire list entry. `kind` falls back to the entry's own media
/// type, then to the requested kind, then anime.
pub(crate) fn list_entry_from_wire(wire: WireListEntry, hint: MediaKind) -> MediaListEntry {
    let kind = wire
        .media
        .as_ref()
        .map(|media| kind_from_wire(media.kind))
        .unwrap_or(hint);
    let server_updated_at =
        u64_from_wire(wire.updated_at).or_else(|| u64_from_wire(wire.created_at));
    MediaListEntry {
        id: wire
            .id
            .and_then(|id| u32::try_from(id.max(0)).ok())
            .map(crate::model::ids::ListEntryId),
        user_id: UserId::from_wire(wire.user_id.unwrap_or(0)),
        media_id: MediaId::from_wire(wire.media_id.unwrap_or(0)),
        kind,
        status: wire
            .status
            .map(list_status_from_wire)
            .unwrap_or(MediaListStatus::Unknown),
        progress: u32_from_wire(wire.progress).unwrap_or(0),
        progress_volumes: u32_from_wire(wire.progress_volumes),
        // 0 is a valid score and must stay distinct from null.
        score: wire.score.map(|value| Score(value as f32)),
        repeat_count: u32_from_wire(wire.repeat).unwrap_or(0),
        notes: wire.notes,
        started_at: wire.started_at.map(|d| d.to_model()),
        finished_at: wire.completed_at.map(|d| d.to_model()),
        private: wire.private.unwrap_or(false),
        hidden_from_status_lists: wire.hidden_from_status_lists.unwrap_or(false),
        custom_lists: custom_lists_from_json(wire.custom_lists.as_ref()),
        server_updated_at,
        created_at: u64_from_wire(wire.created_at),
        local_updated_at: server_updated_at.unwrap_or(0),
        media: wire.media.and_then(entry_media_from_wire),
    }
}

/// Extracts the display fields of a list entry's media. Returns `None` when
/// the wire selection carries no title, cover, length, filter or sort fields
/// at all (e.g. save responses with `media { id type }`), so the model stays
/// unambiguous.
fn entry_media_from_wire(media: WireMedia) -> Option<ListEntryMedia> {
    let title = media
        .title
        .map(|title| MediaTitle {
            romaji: title.romaji,
            english: title.english,
            native: title.native,
            user_preferred: title.user_preferred,
        })
        .unwrap_or_default();
    let synonyms = media.synonyms.unwrap_or_default();
    let cover_image = media.cover_image.map(cover_from_wire).unwrap_or_default();
    let episodes = u32_from_wire(media.episodes);
    let chapters = u32_from_wire(media.chapters);
    let volumes = u32_from_wire(media.volumes);
    let site_url = media.site_url.filter(|url| !url.is_empty());
    let format = media.format.map(format_from_wire);
    let genres = media.genres.unwrap_or_default();
    let tags: Vec<ListEntryTag> = media
        .tags
        .unwrap_or_default()
        .into_iter()
        .map(|tag| ListEntryTag {
            name: tag.name.unwrap_or_default(),
            category: tag.category,
            is_adult: tag.is_adult.unwrap_or(false),
        })
        .filter(|tag| !tag.name.is_empty())
        .collect();
    let status = media.status.map(media_status_from_wire);
    let country_of_origin = media.country_of_origin;
    let season = media.season.map(season_from_wire);
    let season_year = media.season_year;
    let start_date = media.start_date.map(|d| d.to_model());
    let average_score = score_percent(media.average_score);
    let popularity = u32_from_wire(media.popularity);
    let next_airing = media.next_airing_episode.map(next_airing_from_wire);
    let has_title = title.user_preferred.is_some()
        || title.romaji.is_some()
        || title.english.is_some()
        || title.native.is_some()
        || !synonyms.is_empty();
    let has_cover = cover_image.extra_large.is_some()
        || cover_image.large.is_some()
        || cover_image.medium.is_some()
        || cover_image.color.is_some();
    let has_filter_fields = format.is_some()
        || !genres.is_empty()
        || !tags.is_empty()
        || status.is_some()
        || country_of_origin.is_some()
        || season.is_some()
        || season_year.is_some()
        || start_date.is_some()
        || average_score.is_some()
        || popularity.is_some()
        || next_airing.is_some();
    if !has_title
        && !has_cover
        && episodes.is_none()
        && chapters.is_none()
        && volumes.is_none()
        && !has_filter_fields
    {
        return None;
    }
    Some(ListEntryMedia {
        title,
        synonyms,
        cover_image,
        episodes,
        chapters,
        volumes,
        site_url,
        format,
        genres,
        tags,
        status,
        country_of_origin,
        season,
        season_year,
        start_date,
        average_score,
        popularity,
        next_airing,
    })
}

/// Converts a save response; `None` entry means the server refused the save.
pub(crate) fn save_entry_response(
    wire: WireSaveEntryResponse,
    kind: MediaKind,
) -> Result<MediaListEntry, ApiError> {
    match wire.save_media_list_entry {
        Some(entry) => Ok(list_entry_from_wire(entry, kind)),
        None => Err(ApiError::Parse(
            "SaveMediaListEntry returned no entry".to_string(),
        )),
    }
}

// ---------------------------------------------------------------------------
// Activity
// ---------------------------------------------------------------------------

/// Reads a like echo back: the likers list of the model after the toggle.
/// The count is the list's length and the authenticated viewer's own state
/// is whether their id is in it — the caller threads the viewer in, since
/// the wire carries only ids and names. An absent list is a server anomaly
/// (the legacy mutation has no documented null case) and stays an honest
/// error, so the caller reverts and speaks.
pub(crate) fn like_echo(wire: WireToggleLikeResponse) -> Result<ActivityLikeEcho, ApiError> {
    let Some(likers) = wire.toggle_like else {
        log::debug!("activity: the ToggleLike echo carried no likers list");
        return Err(ApiError::Parse(
            "ToggleLike returned no likers list".to_string(),
        ));
    };
    Ok(ActivityLikeEcho {
        likers: likers
            .into_iter()
            .filter_map(|user| user.id.map(UserId::from_wire))
            .collect(),
    })
}

pub(crate) fn activity_page(
    wire: WireActivityPage,
    request: Page,
) -> Result<Paged<Vec<Activity>>, ApiError> {
    let block = wire.page.unwrap_or(WireActivityPageBlock {
        page_info: None,
        activities: None,
    });
    let items = block
        .activities
        .unwrap_or_default()
        .into_iter()
        .map(activity_from_wire)
        .collect();
    Ok(Paged {
        items,
        page: request.page,
        per_page: request.per_page,
        has_next: block
            .page_info
            .and_then(|info| info.has_next_page)
            .unwrap_or(false),
    })
}

pub(crate) fn activity_from_wire(wire: WireActivity) -> Activity {
    match wire {
        WireActivity::TextActivity {
            id,
            user,
            text,
            created_at,
            reply_count,
            like_count,
            is_liked,
            is_pinned,
            is_locked,
            is_subscribed,
            site_url,
            ..
        } => Activity::Text {
            id: ActivityId::from_wire(id.unwrap_or(0)),
            user: user.map(user_summary_from_wire),
            text: text.unwrap_or_default(),
            created_at: u64_from_wire(created_at).unwrap_or(0),
            reply_count: u32_from_wire(reply_count).unwrap_or(0),
            like_count: u32_from_wire(like_count).unwrap_or(0),
            is_liked: is_liked.unwrap_or(false),
            is_pinned: is_pinned.unwrap_or(false),
            is_locked: is_locked.unwrap_or(false),
            is_subscribed: is_subscribed.unwrap_or(false),
            site_url,
        },
        WireActivity::ListActivity {
            id,
            user,
            status,
            progress,
            media,
            created_at,
            reply_count,
            like_count,
            is_liked,
            is_pinned,
            is_locked,
            is_subscribed,
            site_url,
            ..
        } => Activity::List {
            id: ActivityId::from_wire(id.unwrap_or(0)),
            user: user.map(user_summary_from_wire),
            status,
            progress,
            media: media.map(media_from_wire),
            created_at: u64_from_wire(created_at).unwrap_or(0),
            reply_count: u32_from_wire(reply_count).unwrap_or(0),
            like_count: u32_from_wire(like_count).unwrap_or(0),
            is_liked: is_liked.unwrap_or(false),
            is_pinned: is_pinned.unwrap_or(false),
            is_locked: is_locked.unwrap_or(false),
            is_subscribed: is_subscribed.unwrap_or(false),
            site_url,
        },
        WireActivity::MessageActivity {
            id,
            messenger,
            recipient,
            message,
            is_private,
            created_at,
            reply_count,
            like_count,
            is_liked,
            is_pinned,
            is_locked,
            is_subscribed,
            site_url,
            ..
        } => Activity::Message {
            id: ActivityId::from_wire(id.unwrap_or(0)),
            messenger: messenger.map(user_summary_from_wire),
            recipient: recipient.map(user_summary_from_wire),
            message: message.unwrap_or_default(),
            is_private: is_private.unwrap_or(false),
            created_at: u64_from_wire(created_at).unwrap_or(0),
            reply_count: u32_from_wire(reply_count).unwrap_or(0),
            like_count: u32_from_wire(like_count).unwrap_or(0),
            is_liked: is_liked.unwrap_or(false),
            is_pinned: is_pinned.unwrap_or(false),
            is_locked: is_locked.unwrap_or(false),
            is_subscribed: is_subscribed.unwrap_or(false),
            site_url,
        },
        WireActivity::Unknown => Activity::Unknown,
    }
}

/// Converts one full `Review` answer into [`ReviewFull`]; partial media
/// selections degrade to defaults, exactly like [`media_from_wire`].
pub(crate) fn review_full_from_wire(
    wire: crate::graph::media::WireReview,
) -> crate::model::media::ReviewFull {
    ReviewFull {
        id: u32_from_wire(wire.id),
        summary: wire.summary.filter(|summary| !summary.is_empty()),
        body: wire.body,
        score: score_percent(wire.score),
        user: wire.user.map(user_summary_from_wire),
        media: wire.media.map(|wire| {
            let media = media_from_wire(wire);
            ReviewMedia {
                id: media.id,
                kind: media.kind,
                title: media.title,
                cover_image: media.cover_image,
            }
        }),
        created_at: u64_from_wire(wire.created_at),
        site_url: wire.site_url.filter(|url| !url.is_empty()),
    }
}

pub(crate) fn user_summary_from_wire(wire: WireUserSummary) -> crate::model::activity::UserSummary {
    crate::model::activity::UserSummary {
        id: UserId::from_wire(wire.id.unwrap_or(0)),
        name: wire.name.unwrap_or_default(),
        avatar: wire
            .avatar
            .map(|avatar| UserAvatar {
                large: avatar.large,
                medium: avatar.medium,
            })
            .unwrap_or_default(),
        banner_image: wire.banner_image,
        site_url: wire.site_url,
        is_following: wire.is_following,
    }
}

/// `SaveTextActivity` returns only `id`/`createdAt`; the text is echoed from
/// the request so the model is complete.
pub(crate) fn saved_text_activity(
    wire: WireSavedTextActivity,
    text: String,
) -> Result<Activity, ApiError> {
    match wire.id {
        Some(id) => Ok(Activity::Text {
            id: ActivityId::from_wire(id),
            user: None,
            text,
            created_at: u64_from_wire(wire.created_at).unwrap_or(0),
            reply_count: 0,
            like_count: 0,
            is_liked: false,
            is_pinned: false,
            is_locked: false,
            is_subscribed: false,
            site_url: None,
        }),
        None => Err(ApiError::Parse(
            "SaveTextActivity returned no activity".to_string(),
        )),
    }
}

/// Delete responses (`DeleteMediaListEntry`, `DeleteActivity`) must report
/// `deleted: true`; false/absent is an error.
pub(crate) fn require_deleted(wire: WireDeleted, what: &str) -> Result<(), ApiError> {
    if wire.deleted.unwrap_or(false) {
        Ok(())
    } else {
        Err(ApiError::Parse(format!("{what} did not confirm deletion")))
    }
}

/// Confirms an `UpdateUser` mutation landed: the echo carries the user's id.
pub(crate) fn require_updated_user(wire: WireUpdateUserResponse) -> Result<(), ApiError> {
    match wire.update_user.filter(|user| user.id.is_some()) {
        Some(_) => Ok(()),
        None => Err(ApiError::Parse(
            "UpdateUser did not confirm the change".to_string(),
        )),
    }
}

// ---------------------------------------------------------------------------
// Notifications
// ---------------------------------------------------------------------------

pub(crate) fn notification_page(
    wire: WireNotificationPage,
    request: Page,
) -> Result<Paged<Vec<Notification>>, ApiError> {
    let block = wire.page.unwrap_or_default();
    let items = block
        .notifications
        .unwrap_or_default()
        .into_iter()
        .map(notification_from_wire)
        .collect();
    Ok(Paged {
        items,
        page: request.page,
        per_page: request.per_page,
        has_next: block
            .page_info
            .and_then(|info| info.has_next_page)
            .unwrap_or(false),
    })
}

pub(crate) fn notification_from_wire(wire: WireNotificationHeader) -> Notification {
    let kind = wire
        .kind
        .as_deref()
        .map(NotificationKind::parse_wire)
        .or_else(|| wire.type_name.as_deref().map(NotificationKind::parse_wire))
        .unwrap_or(NotificationKind::Unknown);
    Notification {
        id: u64_from_wire(wire.id).unwrap_or(0),
        kind,
        created_at: u64_from_wire(wire.created_at),
        // Local only; never derived from the wire.
        read: false,
        context: match (wire.contexts, wire.context) {
            (Some(contexts), _) => contexts,
            (None, Some(context)) => vec![context],
            (None, None) => Vec::new(),
        },
        actor: wire.user.map(|user| UserSummary {
            id: UserId::from_wire(user.id.unwrap_or(0)),
            name: user.name.unwrap_or_default(),
            avatar: user
                .avatar
                .map(|avatar| crate::model::user::UserAvatar {
                    large: avatar.large,
                    medium: None,
                })
                .unwrap_or_default(),
            banner_image: None,
            site_url: None,
            is_following: None,
        }),
        // The deleted work's bare title counts as the media title: the
        // summary lines read the same, and MEDIA_DELETION carries no media
        // object to take one from.
        media_title: {
            let title = wire.media.as_ref().and_then(|media| media.title.as_ref());
            title
                .and_then(|title| {
                    title
                        .user_preferred
                        .as_ref()
                        .or(title.romaji.as_ref())
                        .or(title.english.as_ref())
                })
                .cloned()
                .or(wire.deleted_media_title)
        },
        media_cover: wire
            .media
            .as_ref()
            .and_then(|media| media.cover_image.as_ref())
            .and_then(|cover| cover.medium.clone()),
        episode: u32_from_wire(wire.episode),
        payload: NotificationPayload::Unknown,
    }
}

// ---------------------------------------------------------------------------
// Combined startup
// ---------------------------------------------------------------------------

/// Converts the combined startup response. The viewer is required (restore
/// cannot sign in without it); every other block degrades to `None` so the
/// owning store falls back to its individual query on a partial answer.
pub(crate) fn startup_bundle_from_wire(
    wire: crate::graph::startup::WireStartupResponse,
) -> Result<crate::ops::StartupBundle, ApiError> {
    let viewer = wire
        .viewer
        .map(viewer_from_wire)
        .ok_or(ApiError::NotFound)?;
    let anime = wire
        .anime_collection
        .map(|collection| collection_from_wire(collection, MediaKind::Anime));
    let manga = wire
        .manga_collection
        .map(|collection| collection_from_wire(collection, MediaKind::Manga));
    let trending_anime = wire
        .trending_anime
        .and_then(|block| paged_media(block, Page::new(1, 5)).ok())
        .map(|page| page.items);
    let trending_manga = wire
        .trending_manga
        .and_then(|block| paged_media(block, Page::new(1, 5)).ok())
        .map(|page| page.items);
    let notifications = wire.notifications.and_then(|block| {
        notification_page(
            crate::graph::notify::WireNotificationPage { page: Some(block) },
            Page::new(1, 20),
        )
        .ok()
    });
    let activity = wire.activity.and_then(|block| {
        activity_page(
            crate::graph::activity::WireActivityPage { page: Some(block) },
            Page::new(1, 20),
        )
        .ok()
    });
    Ok(crate::ops::StartupBundle {
        viewer,
        anime,
        manga,
        trending_anime,
        trending_manga,
        notifications,
        activity,
    })
}
