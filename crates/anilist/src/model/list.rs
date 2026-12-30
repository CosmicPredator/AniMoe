//! User list (collection) models plus the mutation patch vocabulary.
//!
//! Scores are stored raw (0–100, `POINT_100` representation); `Score(0)` is
//! valid and distinct from `None` (unscored). `MediaListEntry.id` is
//! `Option` because the server assigns it on first save.

use crate::model::airing::NextAiring;
use crate::model::date::FuzzyDate;
use crate::model::ids::{ListEntryId, MediaId, UserId};
use crate::model::media::{
    CoverImage, Media, MediaFormat, MediaKind, MediaSeason, MediaStatus, MediaTitle,
};
use serde::{Deserialize, Serialize};

/// Watch/read status of a list entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MediaListStatus {
    Current,
    Planning,
    Completed,
    Dropped,
    Paused,
    Repeating,
    Unknown,
}

impl MediaListStatus {
    /// GraphQL enum literal used in query variables and mutations.
    pub fn wire_name(self) -> &'static str {
        match self {
            MediaListStatus::Current => "CURRENT",
            MediaListStatus::Planning => "PLANNING",
            MediaListStatus::Completed => "COMPLETED",
            MediaListStatus::Dropped => "DROPPED",
            MediaListStatus::Paused => "PAUSED",
            MediaListStatus::Repeating => "REPEATING",
            MediaListStatus::Unknown => "CURRENT",
        }
    }
}

/// Raw score in the 0–100 `POINT_100` representation.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct Score(pub f32);

/// A named custom list with the user's enabled flag.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomListRef {
    pub name: String,
    pub enabled: bool,
}

/// Patch semantics for nullable entry fields:
/// `Unchanged` omits the variable, `Clear` sends JSON `null`, `Set` sends the
/// value.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Patch<T> {
    #[default]
    Unchanged,
    Clear,
    Set(T),
}

/// Whether a save creates a new entry (by media) or updates one (by entry id).
#[derive(Clone, Debug, PartialEq)]
pub enum EntryTarget {
    New { media_id: MediaId },
    Update { id: ListEntryId },
}

/// A save mutation request. Fields default to `Unchanged`/`None`; the client
/// only sends what changed. Custom lists are sent only when the user edited
/// them, because AniList does not document replace-vs-merge semantics.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryMutation {
    pub target: EntryTarget,
    pub status: Option<MediaListStatus>,
    pub progress: Option<u32>,
    pub progress_volumes: Patch<u32>,
    pub score: Patch<Score>,
    pub repeat: Option<u32>,
    pub private: Patch<bool>,
    pub notes: Patch<String>,
    pub custom_lists: Patch<Vec<String>>,
    pub hidden_from_status_lists: Patch<bool>,
    pub started_at: Patch<FuzzyDate>,
    pub completed_at: Patch<FuzzyDate>,
}

impl EntryMutation {
    /// A new-entry mutation for `media_id` with everything else unchanged.
    pub fn create(media_id: MediaId) -> Self {
        Self {
            target: EntryTarget::New { media_id },
            status: None,
            progress: None,
            progress_volumes: Patch::Unchanged,
            score: Patch::Unchanged,
            repeat: None,
            private: Patch::Unchanged,
            notes: Patch::Unchanged,
            custom_lists: Patch::Unchanged,
            hidden_from_status_lists: Patch::Unchanged,
            started_at: Patch::Unchanged,
            completed_at: Patch::Unchanged,
        }
    }

    /// An update mutation for an existing entry id.
    pub fn update(id: ListEntryId) -> Self {
        Self {
            target: EntryTarget::Update { id },
            ..Self::create(MediaId(0))
        }
    }
}

/// A user's entry for one media item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaListEntry {
    /// Server-assigned; `None` before the first save.
    pub id: Option<ListEntryId>,
    pub user_id: UserId,
    pub media_id: MediaId,
    pub kind: MediaKind,
    pub status: MediaListStatus,
    pub progress: u32,
    pub progress_volumes: Option<u32>,
    /// Raw 0–100 score; `None` is distinct from `Some(Score(0.0))`.
    pub score: Option<Score>,
    pub repeat_count: u32,
    pub notes: Option<String>,
    pub started_at: Option<FuzzyDate>,
    /// Wire field `completedAt`.
    pub finished_at: Option<FuzzyDate>,
    pub private: bool,
    /// Wire field `hiddenFromStatusLists`: the entry only shows under custom lists.
    #[serde(default)]
    pub hidden_from_status_lists: bool,
    pub custom_lists: Vec<CustomListRef>,
    /// Wire field `updatedAt`.
    pub server_updated_at: Option<u64>,
    /// Wire field `createdAt`, when the entry was first added to the list.
    /// Defaults to `None` for entries written before the field was kept.
    #[serde(default)]
    pub created_at: Option<u64>,
    /// Local dirty-tracking timestamp (unix seconds).
    pub local_updated_at: u64,
    /// Display fields of the related media (title, cover, length). `None` when
    /// the response selected no usable media fields, e.g. save responses with
    /// `media { id type }` only.
    #[serde(default)]
    pub media: Option<ListEntryMedia>,
}

/// A media tag as the list entries carry it: its name, what group it belongs
/// to and whether AniList marks it adult. Adult tags are kept, not hidden —
/// the filter lists everything the collection shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ListEntryTag {
    pub name: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub is_adult: bool,
}

/// Display fields for a list entry's media, selected by the collection query
/// for the Library cards. Present only when the wire response actually carries
/// title, cover or length fields; otherwise `MediaListEntry::media` is `None`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ListEntryMedia {
    pub title: MediaTitle,
    /// Wire `synonyms`: other titles the media is known by. Empty when the
    /// selection carried none, and defaulted for entries cached before the
    /// collection query asked for it.
    #[serde(default)]
    pub synonyms: Vec<String>,
    pub cover_image: CoverImage,
    pub episodes: Option<u32>,
    pub chapters: Option<u32>,
    pub volumes: Option<u32>,
    /// The media's page on the AniList website (wire `siteUrl`). Defaults to
    /// `None` for cached entries written before the field was selected.
    #[serde(default)]
    pub site_url: Option<String>,
    /// Wire `format`; `None` when the selection carried none.
    #[serde(default)]
    pub format: Option<MediaFormat>,
    /// Wire `genres`; empty when the selection carried none.
    #[serde(default)]
    pub genres: Vec<String>,
    /// Wire `tags` as names with their category and adult flag; empty when the
    /// selection carried none.
    #[serde(default)]
    pub tags: Vec<ListEntryTag>,
    /// Wire `status`, the media's own release status; `None` when the
    /// selection carried none.
    #[serde(default)]
    pub status: Option<MediaStatus>,
    /// Wire `countryOfOrigin`, an ISO 3166-1 alpha-2 code; `None` when the
    /// selection carried none.
    #[serde(default)]
    pub country_of_origin: Option<String>,
    /// Wire `season`.
    #[serde(default)]
    pub season: Option<MediaSeason>,
    /// Wire `seasonYear`.
    #[serde(default)]
    pub season_year: Option<i32>,
    /// Wire `startDate`, the release date. Defaults to `None` for cached
    /// entries written before the field was selected.
    #[serde(default)]
    pub start_date: Option<FuzzyDate>,
    /// Wire `averageScore`, the 0–100 weighted average score.
    #[serde(default)]
    pub average_score: Option<u8>,
    /// Wire `popularity`, how many users list the media.
    #[serde(default)]
    pub popularity: Option<u32>,
    /// Wire `nextAiringEpisode`, the upcoming episode of a releasing anime.
    /// Defaults to `None` for cached entries written before the field was
    /// selected, and stays `None` for finished or unknown schedules.
    #[serde(default)]
    pub next_airing: Option<NextAiring>,
}

impl ListEntryMedia {
    /// Display fields for a newly added entry, taken from a full details
    /// [`Media`]. Mirrors the fields the collection query selects, so an
    /// optimistic entry renders and filters like a loaded one until the save
    /// response lands.
    pub fn from_media(media: &Media) -> Self {
        Self {
            title: media.title.clone(),
            synonyms: media.synonyms.clone(),
            cover_image: media.cover_image.clone(),
            episodes: media.episodes,
            chapters: media.chapters,
            volumes: media.volumes,
            site_url: (!media.site_url.is_empty()).then(|| media.site_url.clone()),
            format: Some(media.format),
            genres: media.genres.clone(),
            tags: media
                .tags
                .iter()
                .filter(|tag| !tag.name.is_empty())
                .map(|tag| ListEntryTag {
                    name: tag.name.clone(),
                    category: tag.category.clone(),
                    is_adult: tag.is_adult,
                })
                .collect(),
            status: Some(media.status),
            country_of_origin: media.country_of_origin.clone(),
            season: media.season,
            season_year: media.season_year,
            start_date: media.start_date,
            average_score: media.average_score,
            popularity: media.popularity,
            next_airing: media.next_airing.clone(),
        }
    }

    /// Display title honouring a preference order, matching
    /// [`crate::model::media::Media::display_title`]: user preferred → romaji
    /// → english → native.
    pub fn display_title(&self) -> Option<&str> {
        let title = &self.title;
        title
            .user_preferred
            .as_deref()
            .or(title.romaji.as_deref())
            .or(title.english.as_deref())
            .or(title.native.as_deref())
    }

    /// Best available cover URL: extraLarge → large → medium.
    pub fn cover_url(&self) -> Option<&str> {
        self.cover_image
            .extra_large
            .as_deref()
            .or(self.cover_image.large.as_deref())
            .or(self.cover_image.medium.as_deref())
    }
}

/// A named group of list entries (status list or custom list).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaList {
    pub name: Option<String>,
    pub is_custom_list: bool,
    pub is_split_completed_list: bool,
    pub status: Option<MediaListStatus>,
    pub entries: Vec<MediaListEntry>,
}

/// A user's full collection for one media kind. Custom lists are always
/// included; users may hide entries from default status lists.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaListCollection {
    pub lists: Vec<MediaList>,
    pub has_next_chunk: bool,
}
