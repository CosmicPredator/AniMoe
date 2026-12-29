//! The Library's offline filter: a pure predicate over a collection already
//! fetched.
//!
//! Filtering makes no request. The list query filters server-side only by
//! status, notes, dates, sort and chunks, and the library already holds
//! status. Every filter here reads fields the list fetch returns, so changing
//! one never touches the network.
//!
//! Combination: values inside one group are OR-ed (any selected genre
//! matches), groups are AND-ed, and an empty group constrains nothing. A score
//! bound excludes entries without a score.

use std::collections::BTreeSet;

use anilist::model::list::{MediaListEntry, Score};
use anilist::model::media::MediaKind;

pub use anilist::model::media::{MediaFormat, MediaSeason, MediaStatus};

/// The formats the filter offers, in the order the popover lists them.
pub const FORMATS: [MediaFormat; 7] = [
    MediaFormat::Tv,
    MediaFormat::TvShort,
    MediaFormat::Movie,
    MediaFormat::Special,
    MediaFormat::Ova,
    MediaFormat::Ona,
    MediaFormat::Music,
];

/// The seasons the filter offers, in calendar order.
pub const SEASONS: [MediaSeason; 4] = [
    MediaSeason::Winter,
    MediaSeason::Spring,
    MediaSeason::Summer,
    MediaSeason::Fall,
];

/// The media's own release statuses the filter offers, in the order the
/// popover lists them.
pub const MEDIA_STATUSES: [MediaStatus; 5] = [
    MediaStatus::Finished,
    MediaStatus::Releasing,
    MediaStatus::NotYetReleased,
    MediaStatus::Cancelled,
    MediaStatus::Hiatus,
];

/// The countries of origin the filter offers, as AniList's ISO 3166-1
/// alpha-2 codes, in the order the popover lists them.
pub const COUNTRIES: [&str; 4] = ["JP", "KR", "CN", "TW"];

/// How far one step moves a score bound, in raw 0–100 points.
pub const SCORE_STEP: u32 = 10;

/// Progress state of an entry, from its progress against its episode or
/// chapter count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressState {
    NotStarted,
    InProgress,
    Completed,
}

impl ProgressState {
    pub const ALL: [ProgressState; 3] = [
        ProgressState::NotStarted,
        ProgressState::InProgress,
        ProgressState::Completed,
    ];

    /// The state an entry is in. Completed needs a known length the progress
    /// has reached, so a title without a length is never completed.
    pub fn of(entry: &MediaListEntry) -> Self {
        let total = entry
            .media
            .as_ref()
            .and_then(|media| match entry.kind {
                MediaKind::Anime => media.episodes,
                MediaKind::Manga => media.chapters,
            })
            .filter(|total| *total > 0);
        if total.is_some_and(|total| entry.progress >= total) {
            ProgressState::Completed
        } else if entry.progress == 0 {
            ProgressState::NotStarted
        } else {
            ProgressState::InProgress
        }
    }
}

/// A yes/no flag that may also be left unconstrained.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flag {
    #[default]
    Any,
    On,
    Off,
}

impl Flag {
    fn admits(self, value: bool) -> bool {
        match self {
            Flag::Any => true,
            Flag::On => value,
            Flag::Off => !value,
        }
    }
}

/// The offline filter the Library applies over its entries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryFilter {
    pub formats: Vec<MediaFormat>,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub statuses: Vec<MediaStatus>,
    /// AniList country codes, as [`COUNTRIES`] spells them.
    pub countries: Vec<String>,
    pub seasons: Vec<MediaSeason>,
    /// Inclusive lower bound on the season year, or `None` for any year.
    pub year_min: Option<i32>,
    /// Inclusive upper bound on the season year, or `None` for any year.
    pub year_max: Option<i32>,
    pub custom_lists: Vec<String>,
    pub progress: Vec<ProgressState>,
    /// Inclusive lower bound on the raw 0–100 score.
    pub score_min: Option<u32>,
    /// Inclusive upper bound on the raw 0–100 score.
    pub score_max: Option<u32>,
    pub private: Flag,
    pub hidden: Flag,
}

impl LibraryFilter {
    /// How many criteria are set: each selected value, each range bound, and
    /// each flag that is not `Any`. Zero means the filter shows everything.
    pub fn active_count(&self) -> usize {
        self.formats.len()
            + self.genres.len()
            + self.tags.len()
            + self.statuses.len()
            + self.countries.len()
            + self.seasons.len()
            + usize::from(self.year_min.is_some())
            + usize::from(self.year_max.is_some())
            + self.custom_lists.len()
            + self.progress.len()
            + usize::from(self.score_min.is_some())
            + usize::from(self.score_max.is_some())
            + usize::from(self.private != Flag::Any)
            + usize::from(self.hidden != Flag::Any)
    }

    /// Whether `entry` passes every group of the filter.
    pub fn matches(&self, entry: &MediaListEntry) -> bool {
        let media = entry.media.as_ref();
        let genres_match = self.genres.is_empty()
            || media
                .is_some_and(|media| self.genres.iter().any(|genre| media.genres.contains(genre)));
        let tags_match = self.tags.is_empty()
            || media.is_some_and(|media| {
                self.tags
                    .iter()
                    .any(|tag| media.tags.iter().any(|known| known.name == *tag))
            });
        let lists_match = self.custom_lists.is_empty()
            || entry
                .custom_lists
                .iter()
                .any(|list| list.enabled && self.custom_lists.contains(&list.name));
        let year_matches = (self.year_min.is_none() && self.year_max.is_none())
            || media
                .and_then(|media| media.season_year)
                .is_some_and(|year| {
                    self.year_min.is_none_or(|min| year >= min)
                        && self.year_max.is_none_or(|max| year <= max)
                });
        admits(&self.formats, media.and_then(|media| media.format))
            && admits(&self.statuses, media.and_then(|media| media.status))
            && admits(
                &self.countries,
                media.and_then(|media| media.country_of_origin.clone()),
            )
            && admits(&self.seasons, media.and_then(|media| media.season))
            && year_matches
            && genres_match
            && tags_match
            && lists_match
            && (self.progress.is_empty() || self.progress.contains(&ProgressState::of(entry)))
            && self.score_admits(entry.score)
            && self.private.admits(entry.private)
            && self.hidden.admits(entry.hidden_from_status_lists)
    }

    fn score_admits(&self, score: Option<Score>) -> bool {
        if self.score_min.is_none() && self.score_max.is_none() {
            return true;
        }
        let Some(Score(raw)) = score else {
            return false;
        };
        self.score_min.is_none_or(|min| raw >= min as f32)
            && self.score_max.is_none_or(|max| raw <= max as f32)
    }
}

/// Whether an entry's media titles match a search query: trimmed,
/// case-insensitive substring against the romaji, native, english and
/// user-preferred titles and every synonym. An empty or whitespace-only query
/// matches every entry.
pub fn matches_search(query: &str, entry: &MediaListEntry) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    let Some(media) = entry.media.as_ref() else {
        return false;
    };
    let title = &media.title;
    [
        title.romaji.as_deref(),
        title.english.as_deref(),
        title.native.as_deref(),
        title.user_preferred.as_deref(),
    ]
    .into_iter()
    .flatten()
    .chain(media.synonyms.iter().map(String::as_str))
    .any(|candidate| candidate.to_lowercase().contains(&needle))
}

/// Whether a group admits `value`: an empty group admits everything, and a
/// missing value is admitted by none.
fn admits<T: PartialEq>(selected: &[T], value: Option<T>) -> bool {
    selected.is_empty() || value.is_some_and(|value| selected.contains(&value))
}

/// Adds `value` to a selection, or removes it when it is already there.
pub fn toggle_in<T: PartialEq>(selection: &mut Vec<T>, value: T) {
    match selection.iter().position(|chosen| *chosen == value) {
        Some(index) => {
            selection.remove(index);
        }
        None => selection.push(value),
    }
}

/// The minimum bound one step up or down. `None` means any score, and the
/// minimum rises from it to 0.
pub fn step_score_min(current: Option<u32>, up: bool) -> Option<u32> {
    match (current, up) {
        (None, true) => Some(0),
        (None, false) | (Some(0), false) => None,
        (Some(value), true) => Some((value + SCORE_STEP).min(100)),
        (Some(value), false) => Some(value.saturating_sub(SCORE_STEP)),
    }
}

/// The maximum bound one step up or down. `None` means any score, and the
/// maximum falls to 100 from it.
pub fn step_score_max(current: Option<u32>, up: bool) -> Option<u32> {
    match (current, up) {
        (None, true) | (Some(100), true) => None,
        (None, false) => Some(100),
        (Some(value), true) => Some((value + SCORE_STEP).min(100)),
        (Some(value), false) => Some(value.saturating_sub(SCORE_STEP)),
    }
}

/// The choices a collection offers the filter: its genres and tags, its season
/// years, and the viewer's custom lists as AniList orders them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FilterOptions {
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    /// Newest first.
    pub years: Vec<i32>,
    pub custom_lists: Vec<String>,
}

impl FilterOptions {
    pub fn of(entries: &[MediaListEntry], custom_lists: Vec<String>) -> Self {
        let mut genres = BTreeSet::new();
        let mut tags = BTreeSet::new();
        let mut years = BTreeSet::new();
        for media in entries.iter().filter_map(|entry| entry.media.as_ref()) {
            genres.extend(media.genres.iter().cloned());
            tags.extend(media.tags.iter().map(|tag| tag.name.clone()));
            years.extend(media.season_year);
        }
        Self {
            genres: genres.into_iter().collect(),
            tags: tags.into_iter().collect(),
            years: years.into_iter().rev().collect(),
            custom_lists,
        }
    }
}
