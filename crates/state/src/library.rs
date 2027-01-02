//! The Library entity: a signed-in user's collection as reactive state.
//!
//! Layering:
//! - [`LibraryData`] is pure: it flattens a [`MediaListCollection`] into one
//!   deduplicated entry list with per-status index buckets.
//! - [`EntryEdit`] and [`compare`] are the gpui-free edit and ordering
//!   vocabulary the views use; both are unit-tested directly.
//! - [`Library`] is the entity: it subscribes to the [`Session`] and the
//!   [`Network`], loads the collection through [`Io::load`], and applies
//!   entry edits optimistically with a revert on failure — single-flight
//!   per entry. Saves never touch storage: the library is network state;
//!   an offline save queue is a later phase's concern.
//!
//! The anilist domain types re-exported here are the only domain types a
//! view needs to name.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anilist::error::ApiError;
use anilist::model::ids::UserId;
use anilist::model::list::CustomListRef;
use anilist::model::media::Media;
use anilist::{ListOps, UserRef};
use gpui::{App, Context, Entity, EventEmitter, Task};
use tracing as log;

use crate::AniListApp;
use crate::io::Io;
use crate::library_filter::{FilterOptions, LibraryFilter, matches_search};
use crate::network::{Network, Reconnected};
use crate::session::{Session, SessionEvent};

// The domain vocabulary a view may name. Everything else below is library
// state, not domain. Some of these are only named by views (and by the
// tests below), so the re-export itself can read as unused to the compiler.
#[allow(unused_imports)]
pub use anilist::model::date::FuzzyDate;
#[allow(unused_imports)]
pub use anilist::model::ids::{ListEntryId, MediaId};
#[allow(unused_imports)]
pub use anilist::model::list::{
    EntryMutation, EntryTarget, ListEntryMedia, MediaListCollection, MediaListEntry,
    MediaListStatus, Patch, Score,
};
pub use anilist::model::media::MediaKind;

// ---------------------------------------------------------------------------
// Ordering and presentation vocabulary
// ---------------------------------------------------------------------------

/// Sort column of the library.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LibrarySort {
    /// Server update time (wire `updatedAt`).
    Updated,
    /// Display title, case-folded.
    Title,
    /// Raw 0–100 score.
    Score,
    /// Episode/chapter progress.
    Progress,
    /// When the entry was first added (wire `createdAt`).
    Added,
    /// When the user started the entry (wire `startedAt`).
    StartDate,
    /// When the user finished the entry (wire `completedAt`).
    CompletedDate,
    /// The media's release date (wire `startDate`).
    ReleaseDate,
    /// The media's weighted average score (wire `averageScore`).
    WeightedScore,
    /// How many users list the media (wire `popularity`).
    Popularity,
}

impl LibrarySort {
    /// Every sort column the table shows a header for.
    pub const ALL: [LibrarySort; 4] = [
        LibrarySort::Updated,
        LibrarySort::Title,
        LibrarySort::Score,
        LibrarySort::Progress,
    ];

    /// Every sort the header picker offers, in the order it lists them.
    pub const CHOICES: [LibrarySort; 10] = [
        LibrarySort::Title,
        LibrarySort::Score,
        LibrarySort::Progress,
        LibrarySort::Updated,
        LibrarySort::Added,
        LibrarySort::StartDate,
        LibrarySort::CompletedDate,
        LibrarySort::ReleaseDate,
        LibrarySort::WeightedScore,
        LibrarySort::Popularity,
    ];

    /// The stable column key a table header carries.
    pub fn column(self) -> &'static str {
        match self {
            LibrarySort::Updated => "updated",
            LibrarySort::Title => "title",
            LibrarySort::Score => "score",
            LibrarySort::Progress => "progress",
            LibrarySort::Added => "added",
            LibrarySort::StartDate => "start-date",
            LibrarySort::CompletedDate => "completed-date",
            LibrarySort::ReleaseDate => "release-date",
            LibrarySort::WeightedScore => "weighted-score",
            LibrarySort::Popularity => "popularity",
        }
    }

    /// The sort's name in the header picker.
    pub fn name(self) -> &'static str {
        match self {
            LibrarySort::Title => "Title",
            LibrarySort::Score => "Score",
            LibrarySort::Progress => "Progress",
            LibrarySort::Updated => "Last updated",
            LibrarySort::Added => "Last added",
            LibrarySort::StartDate => "Start date",
            LibrarySort::CompletedDate => "Completed date",
            LibrarySort::ReleaseDate => "Release date",
            LibrarySort::WeightedScore => "Weighted score",
            LibrarySort::Popularity => "Popularity",
        }
    }

    /// The column for a stable key; `None` for anything else.
    pub fn from_column(column: &str) -> Option<Self> {
        match column {
            "updated" => Some(LibrarySort::Updated),
            "title" => Some(LibrarySort::Title),
            "score" => Some(LibrarySort::Score),
            "progress" => Some(LibrarySort::Progress),
            "added" => Some(LibrarySort::Added),
            "start-date" => Some(LibrarySort::StartDate),
            "completed-date" => Some(LibrarySort::CompletedDate),
            "release-date" => Some(LibrarySort::ReleaseDate),
            "weighted-score" => Some(LibrarySort::WeightedScore),
            "popularity" => Some(LibrarySort::Popularity),
            _ => None,
        }
    }

    /// The direction this column naturally sorts in.
    pub fn default_order(self) -> SortOrder {
        match self {
            LibrarySort::Title => SortOrder::Ascending,
            _ => SortOrder::Descending,
        }
    }
}

/// Sort direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SortOrder {
    Ascending,
    Descending,
}

impl SortOrder {
    /// The opposite direction.
    pub fn flip(self) -> Self {
        match self {
            SortOrder::Ascending => SortOrder::Descending,
            SortOrder::Descending => SortOrder::Ascending,
        }
    }
}

/// How the library presents its entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LibraryViewMode {
    /// Cover cards.
    #[default]
    Grid,
    /// Compact rows in a table.
    Table,
}

/// Load lifecycle of the library. There is no signed-out variant: a library
/// with no session simply stays `Loading` until a `SignedIn` event arrives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryState {
    /// A load is under way — or none ever started because nobody signed in.
    Loading,
    /// The collection is loaded.
    Ready,
    /// The last load failed for this reason. Data from an earlier
    /// successful load, if any, stays available for rendering.
    Failed(String),
}

/// Orders two entries under `sort`/`order`.
///
/// Missing values (no title, no score, never updated, an unknown date) always
/// sort last in both directions; ties break by title, then by media id, so the
/// order is total and stable across reloads.
pub fn compare(
    sort: LibrarySort,
    order: SortOrder,
    a: &MediaListEntry,
    b: &MediaListEntry,
) -> Ordering {
    let primary = match sort {
        LibrarySort::Updated => missing_last(a.server_updated_at, b.server_updated_at, order),
        LibrarySort::Title => folded_title(a, b, order),
        LibrarySort::Score => missing_last(
            a.score.map(|score| score.0),
            b.score.map(|score| score.0),
            order,
        ),
        LibrarySort::Progress => missing_last(Some(a.progress), Some(b.progress), order),
        LibrarySort::Added => missing_last(a.created_at, b.created_at, order),
        LibrarySort::StartDate => {
            missing_last(date_key(a.started_at), date_key(b.started_at), order)
        }
        LibrarySort::CompletedDate => {
            missing_last(date_key(a.finished_at), date_key(b.finished_at), order)
        }
        LibrarySort::ReleaseDate => missing_last(
            a.media
                .as_ref()
                .and_then(|media| date_key(media.start_date)),
            b.media
                .as_ref()
                .and_then(|media| date_key(media.start_date)),
            order,
        ),
        LibrarySort::WeightedScore => missing_last(
            a.media.as_ref().and_then(|media| media.average_score),
            b.media.as_ref().and_then(|media| media.average_score),
            order,
        ),
        LibrarySort::Popularity => missing_last(
            a.media.as_ref().and_then(|media| media.popularity),
            b.media.as_ref().and_then(|media| media.popularity),
            order,
        ),
    };
    primary
        .then_with(|| folded_title(a, b, order))
        .then_with(|| missing_last(Some(a.media_id), Some(b.media_id), order))
}

/// A date as a plain triple the ordering helpers can compare; unknown parts
/// sort before known ones within a year, which keeps partial dates together.
fn date_key(date: Option<FuzzyDate>) -> Option<(i32, i32, i32)> {
    date.map(|date| {
        (
            date.year.unwrap_or_default(),
            i32::from(date.month.unwrap_or_default()),
            i32::from(date.day.unwrap_or_default()),
        )
    })
}

/// Orders the case-folded display titles of two entries.
fn folded_title(a: &MediaListEntry, b: &MediaListEntry, order: SortOrder) -> Ordering {
    let title = |entry: &MediaListEntry| {
        entry
            .media
            .as_ref()
            .and_then(|media| media.display_title())
            .map(str::to_lowercase)
    };
    missing_last(title(a), title(b), order)
}

/// Orders optional keys: present values compare in `order`, missing ones
/// sort last regardless of direction.
fn missing_last<T: PartialOrd>(a: Option<T>, b: Option<T>, order: SortOrder) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => match order {
            SortOrder::Ascending => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
            SortOrder::Descending => b.partial_cmp(&a).unwrap_or(Ordering::Equal),
        },
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

// ---------------------------------------------------------------------------
// Entry editing
// ---------------------------------------------------------------------------

/// A draft edit of one list entry. `None` means the field keeps the base
/// entry's value; `score: None` after a change means "unscored" and saves
/// as a clear — `Score(0)` is a valid score and saves as a set.
///
/// The [`Patch`] fields hold the draft value of a field: `Set` the value the
/// draft asks for, `Clear` an emptied nullable field, `Unchanged` a field the
/// draft leaves alone. [`EntryEdit::of`] seeds them from the entry, so only
/// the parts that differ from the base reach the mutation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntryEdit {
    pub status: Option<MediaListStatus>,
    pub progress: Option<u32>,
    /// The chapter-through-volume position, manga only; `None` means the
    /// field keeps the base entry's value.
    pub progress_volumes: Patch<u32>,
    pub score: Option<Score>,
    pub repeat: Patch<u32>,
    pub notes: Patch<String>,
    pub private: Patch<bool>,
    pub hidden_from_status_lists: Patch<bool>,
    /// The full set of enabled custom list names the entry should carry.
    pub custom_lists: Patch<Vec<String>>,
    pub started_at: Patch<FuzzyDate>,
    pub finished_at: Patch<FuzzyDate>,
}

impl EntryEdit {
    /// Seeds the draft from the entry being edited, so an untouched field
    /// compares equal to its base and only real changes mutate.
    pub fn of(entry: &MediaListEntry) -> Self {
        Self {
            status: Some(entry.status),
            progress: Some(entry.progress),
            progress_volumes: patch_of(entry.progress_volumes),
            score: entry.score,
            repeat: Patch::Set(entry.repeat_count),
            notes: patch_of(entry.notes.clone()),
            private: Patch::Set(entry.private),
            hidden_from_status_lists: Patch::Set(entry.hidden_from_status_lists),
            custom_lists: Patch::Set(enabled_names(entry)),
            started_at: patch_of(entry.started_at),
            finished_at: patch_of(entry.finished_at),
        }
    }

    /// Whether any field of the draft differs from `base`.
    pub fn changed_from(&self, base: &MediaListEntry) -> bool {
        self.changes(base) != EntryMutation::create(base.media_id)
    }

    /// The save mutation for `base`: an `Update` by the base's entry id
    /// carrying only the changed fields. `None` when nothing changed or the
    /// entry has no server id yet (never saved).
    pub fn mutation(&self, base: &MediaListEntry) -> Option<EntryMutation> {
        let id = base.id?;
        let mut mutation = self.changes(base);
        if mutation == EntryMutation::create(base.media_id) {
            return None;
        }
        mutation.target = EntryTarget::Update { id };
        Some(mutation)
    }

    /// The create mutation for a new entry built from `base` (an entry with
    /// `id: None`): a `New` target carrying the draft's status always — AniList
    /// creates an entry explicitly with `mediaId` and typically `status` — plus
    /// every other field that differs from the baseline. Unlike [`Self::mutation`]
    /// this never answers `None`: saving an untouched new entry still adds it
    /// to the list.
    pub fn create_mutation(&self, base: &MediaListEntry) -> EntryMutation {
        let mut mutation = self.changes(base);
        mutation.status = Some(self.status.unwrap_or(base.status));
        mutation
    }

    /// The changed fields of the draft against `base`, as a mutation whose
    /// target is still the create placeholder. Equal to the create default
    /// when nothing changed.
    fn changes(&self, base: &MediaListEntry) -> EntryMutation {
        let mut mutation = EntryMutation::create(base.media_id);
        mutation.status = self.status.filter(|status| *status != base.status);
        mutation.progress = self.progress.filter(|progress| *progress != base.progress);
        mutation.progress_volumes = match self.progress_volumes {
            Patch::Set(volumes) if Some(volumes) != base.progress_volumes => Patch::Set(volumes),
            Patch::Clear if base.progress_volumes.is_some() => Patch::Clear,
            _ => Patch::Unchanged,
        };
        if self.score != base.score {
            mutation.score = match self.score {
                Some(score) => Patch::Set(score),
                None => Patch::Clear,
            };
        }
        mutation.repeat = match self.repeat {
            Patch::Set(repeat) if repeat != base.repeat_count => Some(repeat),
            _ => None,
        };
        let notes = match &self.notes {
            Patch::Set(text) if text.is_empty() => Patch::Clear,
            other => other.clone(),
        };
        mutation.notes = changed_patch(&notes, base.notes.as_ref().filter(|text| !text.is_empty()));
        mutation.private = changed_patch(&self.private, Some(&base.private));
        mutation.hidden_from_status_lists = changed_patch(
            &self.hidden_from_status_lists,
            Some(&base.hidden_from_status_lists),
        );
        mutation.custom_lists = match &self.custom_lists {
            Patch::Set(names) if same_names(names, &enabled_names(base)) => Patch::Unchanged,
            other => other.clone(),
        };
        mutation.started_at = changed_date(&self.started_at, base.started_at);
        mutation.completed_at = changed_date(&self.finished_at, base.finished_at);
        mutation
    }

    /// Writes the draft onto `entry` and stamps it dirty. This is the
    /// optimistic half of a save; a failed save is reverted from the
    /// captured base entry.
    pub fn apply(&self, entry: &mut MediaListEntry) {
        if let Some(status) = self.status {
            entry.status = status;
        }
        if let Some(progress) = self.progress {
            entry.progress = progress;
        }
        write_patch(&mut entry.progress_volumes, &self.progress_volumes);
        entry.score = self.score;
        if let Patch::Set(repeat) = self.repeat {
            entry.repeat_count = repeat;
        }
        match &self.notes {
            Patch::Set(text) => entry.notes = Some(text.clone()).filter(|text| !text.is_empty()),
            Patch::Clear => entry.notes = None,
            Patch::Unchanged => {}
        }
        if let Patch::Set(private) = self.private {
            entry.private = private;
        }
        if let Patch::Set(hidden) = self.hidden_from_status_lists {
            entry.hidden_from_status_lists = hidden;
        }
        if let Patch::Set(names) = &self.custom_lists {
            apply_custom_lists(&mut entry.custom_lists, names);
        }
        write_patch(&mut entry.started_at, &self.started_at);
        write_patch(&mut entry.finished_at, &self.finished_at);
        entry.local_updated_at = crate::io::unix_now();
    }
}

/// A patch that sets `value`, or clears the field when there is none.
fn patch_of<T>(value: Option<T>) -> Patch<T> {
    match value {
        Some(value) => Patch::Set(value),
        None => Patch::Clear,
    }
}

/// The patch a draft field makes against `base`: `Unchanged` when the draft
/// already holds the base value.
fn changed_patch<T: Clone + PartialEq>(draft: &Patch<T>, base: Option<&T>) -> Patch<T> {
    match draft {
        Patch::Unchanged => Patch::Unchanged,
        Patch::Set(value) if base == Some(value) => Patch::Unchanged,
        Patch::Set(value) => Patch::Set(value.clone()),
        Patch::Clear if base.is_none() => Patch::Unchanged,
        Patch::Clear => Patch::Clear,
    }
}

/// [`changed_patch`] for a date, where a date with no parts counts as none.
fn changed_date(draft: &Patch<FuzzyDate>, base: Option<FuzzyDate>) -> Patch<FuzzyDate> {
    let draft = match draft {
        Patch::Set(date) if !dated(date) => Patch::Clear,
        other => other.clone(),
    };
    changed_patch(&draft, base.filter(dated).as_ref())
}

/// Whether a date has at least one part.
fn dated(date: &FuzzyDate) -> bool {
    date.year.is_some() || date.month.is_some() || date.day.is_some()
}

/// The names of the entry's enabled custom lists.
fn enabled_names(entry: &MediaListEntry) -> Vec<String> {
    entry
        .custom_lists
        .iter()
        .filter(|list| list.enabled)
        .map(|list| list.name.clone())
        .collect()
}

/// Whether two name lists hold the same names, in any order.
fn same_names(a: &[String], b: &[String]) -> bool {
    let mut a: Vec<&str> = a.iter().map(String::as_str).collect();
    let mut b: Vec<&str> = b.iter().map(String::as_str).collect();
    a.sort_unstable();
    b.sort_unstable();
    a == b
}

/// Writes a patch onto an optional field: `Set` fills it, `Clear` empties it.
fn write_patch<T: Clone>(slot: &mut Option<T>, patch: &Patch<T>) {
    match patch {
        Patch::Unchanged => {}
        Patch::Clear => *slot = None,
        Patch::Set(value) => *slot = Some(value.clone()),
    }
}

/// Brings the entry's custom lists to `names`: the named lists are enabled,
/// the rest of the entry's lists are disabled, and unknown names are added.
fn apply_custom_lists(lists: &mut Vec<CustomListRef>, names: &[String]) {
    for list in lists.iter_mut() {
        list.enabled = names.contains(&list.name);
    }
    for name in names {
        if !lists.iter().any(|list| list.name == *name) {
            lists.push(CustomListRef {
                name: name.clone(),
                enabled: true,
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Derived data
// ---------------------------------------------------------------------------

/// One list in the library page: an AniList status list or one of the
/// viewer's custom lists.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LibraryList {
    Status(MediaListStatus),
    Custom(String),
}

/// A collection flattened into one deduplicated entry list plus per-status
/// and per-custom-list index buckets. Pure data: derivable from a wire
/// collection on any thread, and gpui-free to test.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryData {
    entries: Vec<MediaListEntry>,
    by_status: HashMap<MediaListStatus, Vec<usize>>,
    /// Entries on each custom list, keyed by list name.
    by_custom: HashMap<String, Vec<usize>>,
    /// Custom list names seen in the collection, in first-seen order.
    custom_lists: Vec<String>,
    /// The offline filter the shown buckets were built under.
    filter: LibraryFilter,
    /// The search query the shown buckets were built under; empty for none.
    search: String,
    /// The `by_status` buckets narrowed to the entries the filter and search admit.
    shown_by_status: HashMap<MediaListStatus, Vec<usize>>,
    /// The `by_custom` buckets narrowed to the entries the filter and search admit.
    shown_by_custom: HashMap<String, Vec<usize>>,
    /// Every entry the filter and search admit, whatever its status.
    shown_all: Vec<usize>,
}

/// The deduplication key of an entry: the server id when it has one, the
/// media id otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DedupeKey {
    Id(ListEntryId),
    Media(MediaId),
}

impl LibraryData {
    /// Flattens a collection: status lists first (split-completed duplicates
    /// collapse into the status list), then any entries that exist only in a
    /// custom list, deduplicated by entry id — or media id for entries the
    /// server has not numbered yet. Custom list membership is merged from the
    /// custom-list groups onto those canonical entries so filtering and the
    /// custom-list tabs read one consistent entry. `Unknown`-status entries
    /// live in the All bucket only.
    ///
    /// The derivation itself is unsorted; the [`Library`] entity applies its
    /// presentation sort right after a load (and after every mutation), so
    /// the accessors a view reads are always in the entity's sort.
    pub fn from_collection(collection: MediaListCollection) -> Self {
        let mut entries: Vec<MediaListEntry> = Vec::new();
        let mut seen: HashMap<DedupeKey, usize> = HashMap::new();
        let mut custom_lists: Vec<String> = Vec::new();
        let key_of = |entry: &MediaListEntry| match entry.id {
            Some(id) => DedupeKey::Id(id),
            None => DedupeKey::Media(entry.media_id),
        };
        for list in &collection.lists {
            if list.is_custom_list {
                continue;
            }
            for entry in &list.entries {
                let key = key_of(entry);
                if let std::collections::hash_map::Entry::Vacant(slot) = seen.entry(key) {
                    slot.insert(entries.len());
                    entries.push(entry.clone());
                }
            }
        }
        for list in &collection.lists {
            if !list.is_custom_list {
                continue;
            }
            let name = list
                .name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty());
            if let Some(name) = name
                && !custom_lists.iter().any(|known| known == name)
            {
                custom_lists.push(name.to_owned());
            }
            for entry in &list.entries {
                let key = key_of(entry);
                let index = match seen.get(&key) {
                    Some(index) => *index,
                    None => {
                        let index = entries.len();
                        seen.insert(key, index);
                        entries.push(entry.clone());
                        index
                    }
                };
                let Some(name) = name else {
                    continue;
                };
                let lists = &mut entries[index].custom_lists;
                match lists.iter_mut().find(|list| list.name == name) {
                    Some(list) => list.enabled = true,
                    None => lists.push(CustomListRef {
                        name: name.to_owned(),
                        enabled: true,
                    }),
                }
            }
        }
        for entry in &entries {
            for list in &entry.custom_lists {
                if !list.name.is_empty() && !custom_lists.iter().any(|known| known == &list.name) {
                    custom_lists.push(list.name.clone());
                }
            }
        }
        let mut data = Self {
            entries,
            custom_lists,
            ..Self::default()
        };
        data.reindex();
        data
    }

    /// Re-places `entries` under `sort`/`order` and rebuilds the status
    /// buckets, so every accessor — the grid's `entry_at` included — reads in
    /// the entity's current sort rather than collection insertion order. The
    /// [`Library`] entity calls this on a load, on `set_sort`/`set_sorting`,
    /// and after every data mutation (optimistic apply, revert, merge).
    pub fn apply_sort(&mut self, sort: LibrarySort, order: SortOrder) {
        self.entries.sort_by(|a, b| compare(sort, order, a, b));
        self.reindex();
    }

    /// Rebuilds the status buckets, and the filtered ones beside them, from the
    /// entries. Called after every change that can move an entry between
    /// statuses or change what the filter admits.
    fn reindex(&mut self) {
        self.by_status = HashMap::new();
        self.by_custom = HashMap::new();
        self.shown_by_status = HashMap::new();
        self.shown_by_custom = HashMap::new();
        self.shown_all = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            let shown = self.filter.matches(entry) && matches_search(&self.search, entry);
            if entry.status != MediaListStatus::Unknown {
                self.by_status.entry(entry.status).or_default().push(index);
                if shown {
                    self.shown_by_status
                        .entry(entry.status)
                        .or_default()
                        .push(index);
                }
            }
            for list in entry.custom_lists.iter().filter(|list| list.enabled) {
                self.by_custom
                    .entry(list.name.clone())
                    .or_default()
                    .push(index);
                if shown {
                    self.shown_by_custom
                        .entry(list.name.clone())
                        .or_default()
                        .push(index);
                }
            }
            if shown {
                self.shown_all.push(index);
            }
        }
    }

    /// Sets the offline filter the shown accessors read through.
    pub fn set_filter(&mut self, filter: LibraryFilter) {
        self.filter = filter;
        self.reindex();
    }

    /// Sets the search query the shown accessors read through.
    pub fn set_search(&mut self, query: String) {
        self.search = query;
        self.reindex();
    }

    /// The entries, in the entity's sort.
    pub fn entries(&self) -> &[MediaListEntry] {
        &self.entries
    }

    /// How many entries a filter shows: a status count, or every entry.
    pub fn len(&self, status: Option<MediaListStatus>) -> usize {
        match status {
            Some(status) => self.by_status.get(&status).map_or(0, Vec::len),
            None => self.entries.len(),
        }
    }

    /// How many entries the offline filter admits under a status, or in all.
    pub fn shown_len(&self, status: Option<MediaListStatus>) -> usize {
        match status {
            Some(status) => self.shown_by_status.get(&status).map_or(0, Vec::len),
            None => self.shown_all.len(),
        }
    }

    /// The entry at `index` of a shown bucket, or `None` out of range.
    pub fn shown_entry_at(
        &self,
        status: Option<MediaListStatus>,
        index: usize,
    ) -> Option<&MediaListEntry> {
        let slot = match status {
            Some(status) => *self.shown_by_status.get(&status)?.get(index)?,
            None => *self.shown_all.get(index)?,
        };
        self.entries.get(slot)
    }

    /// The entry at `index` of a filter's bucket, or `None` out of range.
    pub fn entry_at(
        &self,
        status: Option<MediaListStatus>,
        index: usize,
    ) -> Option<&MediaListEntry> {
        match status {
            Some(status) => self
                .by_status
                .get(&status)
                .and_then(|bucket| bucket.get(index))
                .and_then(|&entry| self.entries.get(entry)),
            None => self.entries.get(index),
        }
    }

    /// How many entries one list bucket holds, filtered or unfiltered.
    fn bucket(&self, list: &LibraryList) -> Option<&Vec<usize>> {
        match list {
            LibraryList::Status(status) if *status != MediaListStatus::Unknown => {
                self.by_status.get(status)
            }
            LibraryList::Status(_) => None,
            LibraryList::Custom(name) => self.by_custom.get(name),
        }
    }

    fn shown_bucket(&self, list: &LibraryList) -> Option<&Vec<usize>> {
        match list {
            LibraryList::Status(status) if *status != MediaListStatus::Unknown => {
                self.shown_by_status.get(status)
            }
            LibraryList::Status(_) => None,
            LibraryList::Custom(name) => self.shown_by_custom.get(name),
        }
    }

    /// How many entries a status or custom list holds.
    pub fn len_in(&self, list: &LibraryList) -> usize {
        self.bucket(list).map_or(0, Vec::len)
    }

    /// How many filtered entries a status or custom list shows.
    pub fn shown_len_in(&self, list: &LibraryList) -> usize {
        self.shown_bucket(list).map_or(0, Vec::len)
    }

    /// The entry at `index` of a status or custom list bucket, or `None`.
    pub fn entry_at_in(&self, list: &LibraryList, index: usize) -> Option<&MediaListEntry> {
        let slot = *self.bucket(list)?.get(index)?;
        self.entries.get(slot)
    }

    /// The shown entry at `index` of a status or custom list bucket, or `None`.
    pub fn shown_entry_at_in(&self, list: &LibraryList, index: usize) -> Option<&MediaListEntry> {
        let slot = *self.shown_bucket(list)?.get(index)?;
        self.entries.get(slot)
    }

    /// Custom list names seen in the collection, in first-seen order.
    pub fn custom_list_names(&self) -> &[String] {
        &self.custom_lists
    }

    /// The entry for one media item, whatever its status.
    pub fn entry(&self, media_id: MediaId) -> Option<&MediaListEntry> {
        self.entries.iter().find(|entry| entry.media_id == media_id)
    }

    fn entry_mut(&mut self, media_id: MediaId) -> Option<&mut MediaListEntry> {
        self.entries
            .iter_mut()
            .find(|entry| entry.media_id == media_id)
    }

    /// Adds a newly created entry (replacing any existing one for the same
    /// media) before the entity re-sorts and reindexes. The buckets are rebuilt
    /// by [`Self::apply_sort`].
    fn insert_entry(&mut self, entry: MediaListEntry) {
        match self.entry_mut(entry.media_id) {
            Some(existing) => *existing = entry,
            None => self.entries.push(entry),
        }
    }

    /// Removes the entry for `media_id`, for a create that failed to land.
    /// Answers whether one was removed.
    fn remove_entry(&mut self, media_id: MediaId) -> bool {
        let Some(index) = self
            .entries
            .iter()
            .position(|entry| entry.media_id == media_id)
        else {
            return false;
        };
        self.entries.remove(index);
        true
    }
}

// ---------------------------------------------------------------------------
// Events and failures
// ---------------------------------------------------------------------------

/// A save that could not land; the library reverted to the pre-edit entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveFailure {
    /// The media id of the entry whose save failed.
    pub id: MediaId,
    pub reason: String,
}

/// What the library tells its subscribers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryEvent {
    /// A save landed; `id` is the entry's media id.
    Saved { id: MediaId },
    /// A save failed; the entry was reverted to its pre-edit state.
    SaveFailed { id: MediaId, reason: String },
}

// ---------------------------------------------------------------------------
// The entity
// ---------------------------------------------------------------------------

/// The signed-in user's collection for one media kind.
pub struct Library {
    io: Io,
    api: Arc<anilist::AniList>,
    session: Entity<Session>,
    kind: MediaKind,
    state: LibraryState,
    data: Option<LibraryData>,
    sort: LibrarySort,
    order: SortOrder,
    view: LibraryViewMode,
    /// The offline filter; kept across loads and reloads, like the sort.
    filter: LibraryFilter,
    /// The in-memory search query; kept across loads, reloads and filter changes.
    search: String,
    /// Bumped on every load and clear so a late reply from a superseded
    /// call never applies.
    generation: u64,
    /// The collection load; replacing it cancels the previous one.
    task: Option<Task<()>>,
    /// One in-flight save task per entry, keyed by media id. A finished
    /// task stays until the next save for the same entry replaces it — a
    /// task is never dropped from inside its own apply.
    save_tasks: HashMap<MediaId, Task<()>>,
    /// Entries with a save in flight (single-flight per entry).
    pending: HashSet<MediaId>,
    last_failure: Option<SaveFailure>,
}

impl EventEmitter<LibraryEvent> for Library {}

/// Chunks one collection load may follow: 40 chunks of 500 entries is 20,000
/// entries. A server that keeps answering `hasNextChunk` past this fails the
/// load instead of looping or returning a partial list.
const COLLECTION_MAX_CHUNKS: u32 = 40;

/// Loads every chunk of a user's collection in order and merges them into one
/// collection. A chunk answering `hasNextChunk: false` ends the load; a list
/// that runs past [`COLLECTION_MAX_CHUNKS`] is an error, never a partial list.
/// Fetches the rest of a collection, optionally starting from the first
/// chunk the combined startup request already delivered.
pub(crate) async fn fetch_collection_from(
    api: &anilist::AniList,
    user: UserRef,
    kind: MediaKind,
    first: Option<MediaListCollection>,
) -> Result<MediaListCollection, ApiError> {
    let (mut merged, start_chunk) = match first {
        Some(first) if !first.has_next_chunk => return Ok(first),
        Some(first) => (first, 2),
        None => (
            MediaListCollection {
                lists: Vec::new(),
                has_next_chunk: false,
            },
            1,
        ),
    };
    for chunk in start_chunk..=COLLECTION_MAX_CHUNKS {
        let page = api.collection_chunk(user.clone(), kind, chunk).await?;
        merge_chunk(&mut merged.lists, page.lists);
        if !page.has_next_chunk {
            merged.has_next_chunk = false;
            return Ok(merged);
        }
    }
    Err(ApiError::Parse(format!(
        "collection continues past {COLLECTION_MAX_CHUNKS} chunks"
    )))
}

/// Folds one chunk's groups into the merged ones. A group matches a merged
/// group when its name, custom-list flag, split flag and status all match; its
/// entries then join that group in chunk order.
fn merge_chunk(
    lists: &mut Vec<anilist::model::list::MediaList>,
    chunk: Vec<anilist::model::list::MediaList>,
) {
    for group in chunk {
        match lists.iter_mut().find(|list| same_group(list, &group)) {
            Some(merged) => merged.entries.extend(group.entries),
            None => lists.push(group),
        }
    }
}

fn same_group(a: &anilist::model::list::MediaList, b: &anilist::model::list::MediaList) -> bool {
    a.name == b.name
        && a.is_custom_list == b.is_custom_list
        && a.is_split_completed_list == b.is_split_completed_list
        && a.status == b.status
}

impl Library {
    /// Builds the library for one media kind and wires its subscriptions:
    /// session events drive load and teardown, and a reconnect retries a
    /// failed load.
    pub fn new(
        io: Io,
        api: Arc<anilist::AniList>,
        session: Entity<Session>,
        network: Entity<Network>,
        kind: MediaKind,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            io,
            api,
            session: session.clone(),
            kind,
            state: LibraryState::Loading,
            data: None,
            sort: LibrarySort::Updated,
            order: LibrarySort::Updated.default_order(),
            view: LibraryViewMode::default(),
            filter: LibraryFilter::default(),
            search: String::new(),
            generation: 0,
            task: None,
            save_tasks: HashMap::new(),
            pending: HashSet::new(),
            last_failure: None,
        };
        cx.subscribe(&session, |this, _, event: &SessionEvent, cx| match event {
            SessionEvent::SignedIn => this.load(cx),
            SessionEvent::SignedOut | SessionEvent::AuthFailed { .. } | SessionEvent::Expired => {
                this.clear(cx)
            }
            SessionEvent::ExpiringSoon { .. } | SessionEvent::RestoreFailed { .. } => {}
        })
        .detach();
        cx.subscribe(&network, |this, _, _: &Reconnected, cx| {
            // Only a failed library recovers on its own; a loading or ready
            // one has nothing to retry.
            if matches!(this.state, LibraryState::Failed(_)) {
                this.load(cx);
            }
        })
        .detach();
        // A library built against an already signed-in session loads at
        // once instead of waiting for a `SignedIn` event that never comes.
        if session.read(cx).viewer().is_some() {
            this.load(cx);
        }
        this
    }

    /// The anime library entity of the running app. The harnesses read the
    /// seeded collection through it; views pick a kind with
    /// [`Self::for_kind`].
    pub fn global(cx: &App) -> Entity<Self> {
        Self::for_kind(cx, MediaKind::Anime)
    }

    /// The library entity of `kind`, one of the two the app holds.
    pub fn for_kind(cx: &App, kind: MediaKind) -> Entity<Self> {
        let app = AniListApp::global(cx);
        match kind {
            MediaKind::Anime => app.anime.clone(),
            MediaKind::Manga => app.manga.clone(),
        }
    }

    // -------------------------------------------------------------- status

    pub fn state(&self) -> &LibraryState {
        &self.state
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.state, LibraryState::Loading)
    }

    /// Why the last load failed, if it did.
    pub fn error(&self) -> Option<&str> {
        match &self.state {
            LibraryState::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    // ---------------------------------------------------------------- load

    /// Loads the signed-in user's collection. Without a viewer the library
    /// stays `Loading` and waits for the session's `SignedIn` event.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.state = LibraryState::Loading;
        cx.notify();
        let Some(viewer) = self.session.read(cx).viewer() else {
            return;
        };
        let user = UserRef::Name(viewer.user.name.clone());
        let prefetched = self.session.read(cx).take_prefetched_collection(self.kind);
        self.generation += 1;
        let generation = self.generation;
        let api = self.api.clone();
        let kind = self.kind;
        self.task = Some(self.io.load(
            // The typed `ApiError` is carried through the task so the apply
            // step can hand it to `crate::blamed` for the network verdict.
            async move {
                Ok::<Result<MediaListCollection, ApiError>, anyhow::Error>(
                    fetch_collection_from(&api, user, kind, prefetched).await,
                )
            },
            move |this, result, cx| this.apply_load(generation, result, cx),
            cx,
        ));
    }

    /// Reloads after a failure. A no-op while the library is not `Failed`.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, LibraryState::Failed(_)) {
            self.load(cx);
        }
    }

    /// Sign-out teardown: cancels every in-flight load and save and drops
    /// the data. Presentation state (sort, order, view) is kept.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.generation += 1; // every in-flight reply is stale from now on
        self.task = None;
        // Dropping the tasks cancels their saves; their applies can no
        // longer run against cleared state.
        self.save_tasks = HashMap::new();
        self.pending.clear();
        self.last_failure = None;
        self.data = None;
        self.state = LibraryState::Loading;
        cx.notify();
    }

    fn apply_load(
        &mut self,
        generation: u64,
        result: anyhow::Result<Result<MediaListCollection, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        // A superseded load (a newer one started, or the session signed
        // out) is stale; drop it without touching state.
        if generation != self.generation {
            return;
        }
        // A task that died (cancelled or panicked) reads as a parse
        // failure; stale generations were handled above.
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(collection) => {
                let mut data = LibraryData::from_collection(collection);
                data.set_filter(self.filter.clone());
                data.set_search(self.search.clone());
                self.data = Some(data);
                self.re_sort();
                self.state = LibraryState::Ready;
                Network::reached(cx);
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.state = LibraryState::Failed(reason);
            }
        }
        cx.notify();
    }

    // ---------------------------------------------------------------- data

    /// How many entries a filter shows: a status count, or (`None`) every
    /// entry.
    pub fn len(&self, status: Option<MediaListStatus>) -> usize {
        self.data.as_ref().map_or(0, |data| data.len(status))
    }

    /// How many entries carry `status` right now.
    pub fn count(&self, status: MediaListStatus) -> usize {
        self.len(Some(status))
    }

    /// How many entries the library holds in total.
    pub fn count_all(&self) -> usize {
        self.len(None)
    }

    /// The entry at `index` of a filter's bucket, or `None` out of range.
    pub fn entry_at(
        &self,
        status: Option<MediaListStatus>,
        index: usize,
    ) -> Option<&MediaListEntry> {
        self.data.as_ref()?.entry_at(status, index)
    }

    /// The entry for one media item, whatever its status.
    pub fn entry(&self, media_id: MediaId) -> Option<&MediaListEntry> {
        self.data.as_ref()?.entry(media_id)
    }

    /// How many entries the offline filter admits under a status, or in all.
    /// The status counts (`len`, `count`) stay unfiltered.
    pub fn shown_len(&self, status: Option<MediaListStatus>) -> usize {
        self.data.as_ref().map_or(0, |data| data.shown_len(status))
    }

    /// The entry at `index` of a shown bucket, or `None` out of range.
    pub fn shown_entry_at(
        &self,
        status: Option<MediaListStatus>,
        index: usize,
    ) -> Option<&MediaListEntry> {
        self.data.as_ref()?.shown_entry_at(status, index)
    }

    /// How many entries a status or custom list bucket holds, unfiltered.
    pub fn len_in(&self, list: &LibraryList) -> usize {
        self.data.as_ref().map_or(0, |data| data.len_in(list))
    }

    /// How many entries a status or custom list bucket holds, unfiltered.
    pub fn count_in(&self, list: &LibraryList) -> usize {
        self.len_in(list)
    }

    /// The entry at `index` of a status or custom list bucket.
    pub fn entry_at_in(&self, list: &LibraryList, index: usize) -> Option<&MediaListEntry> {
        self.data.as_ref()?.entry_at_in(list, index)
    }

    /// How many filtered entries a status or custom list bucket shows.
    pub fn shown_len_in(&self, list: &LibraryList) -> usize {
        self.data.as_ref().map_or(0, |data| data.shown_len_in(list))
    }

    /// The shown entry at `index` of a status or custom list bucket.
    pub fn shown_entry_at_in(&self, list: &LibraryList, index: usize) -> Option<&MediaListEntry> {
        self.data.as_ref()?.shown_entry_at_in(list, index)
    }

    /// The offline filter in force.
    pub fn filter(&self) -> &LibraryFilter {
        &self.filter
    }

    /// Sets the offline filter. Nothing is fetched: the shown entries are
    /// recomputed from the collection already loaded.
    pub fn set_filter(&mut self, filter: LibraryFilter, cx: &mut Context<Self>) {
        if self.filter == filter {
            return;
        }
        if let Some(data) = self.data.as_mut() {
            data.set_filter(filter.clone());
        }
        self.filter = filter;
        cx.notify();
    }

    /// The search query over the titles and synonyms of the loaded entries.
    pub fn search(&self) -> &str {
        &self.search
    }

    /// Sets the search query. Nothing is fetched: the shown entries are
    /// recomputed from the collection already loaded, with the filter still in
    /// force.
    pub fn set_search(&mut self, query: String, cx: &mut Context<Self>) {
        if self.search == query {
            return;
        }
        if let Some(data) = self.data.as_mut() {
            data.set_search(query.clone());
        }
        self.search = query;
        cx.notify();
    }

    /// The choices the loaded collection and the viewer offer the filter.
    pub fn filter_options(&self, cx: &App) -> FilterOptions {
        let entries = self.data.as_ref().map_or(&[][..], |data| data.entries());
        FilterOptions::of(entries, self.custom_list_names(cx))
    }

    /// The names of the viewer's custom lists for this library's kind, in the
    /// order AniList lists them. Empty while no viewer is signed in.
    pub fn custom_list_names(&self, cx: &App) -> Vec<String> {
        let mut names = match self.session.read(cx).viewer() {
            Some(viewer) => match self.kind {
                MediaKind::Anime => viewer.options.anime_custom_lists.clone(),
                MediaKind::Manga => viewer.options.manga_custom_lists.clone(),
            },
            None => Vec::new(),
        };
        if let Some(data) = self.data.as_ref() {
            for name in data.custom_list_names() {
                if !names.iter().any(|known| known == name) {
                    names.push(name.clone());
                }
            }
        }
        names
    }

    // ------------------------------------------------------ presentation

    pub fn sort(&self) -> LibrarySort {
        self.sort
    }

    pub fn order(&self) -> SortOrder {
        self.order
    }

    pub fn view(&self) -> LibraryViewMode {
        self.view
    }

    /// Re-sorts the loaded data under the presentation sort. A no-op while
    /// nothing is loaded.
    fn re_sort(&mut self) {
        if let Some(data) = self.data.as_mut() {
            data.apply_sort(self.sort, self.order);
        }
    }

    /// Sets the sort column. Re-selecting the current column flips its
    /// direction (the header-click behaviour); a new column starts at its
    /// default direction.
    pub fn set_sort(&mut self, sort: LibrarySort, cx: &mut Context<Self>) {
        if self.sort == sort {
            self.order = self.order.flip();
        } else {
            self.sort = sort;
            self.order = sort.default_order();
        }
        self.re_sort();
        cx.notify();
    }

    /// Sets the sort column and direction explicitly.
    pub fn set_sorting(&mut self, sort: LibrarySort, order: SortOrder, cx: &mut Context<Self>) {
        if self.sort != sort || self.order != order {
            self.sort = sort;
            self.order = order;
            self.re_sort();
            cx.notify();
        }
    }

    pub fn set_view(&mut self, view: LibraryViewMode, cx: &mut Context<Self>) {
        if self.view != view {
            self.view = view;
            cx.notify();
        }
    }

    // -------------------------------------------------------------- saving

    /// The baseline entry for a media the viewer has not added yet: no server
    /// id, the signed-in viewer's id when known, status `Planning` (the
    /// least-committal default, and the one the create mutation sends
    /// explicitly), empty fields, and local timestamps. Its display fields
    /// come from the media so the optimistic entry renders and filters at
    /// once.
    pub fn new_entry_baseline(&self, media: &Media, cx: &App) -> MediaListEntry {
        let now = crate::io::unix_now();
        let user_id = self
            .session
            .read(cx)
            .viewer()
            .map(|viewer| viewer.user.id)
            .unwrap_or(UserId(0));
        MediaListEntry {
            id: None,
            user_id,
            media_id: media.id,
            kind: media.kind,
            status: MediaListStatus::Planning,
            progress: 0,
            progress_volumes: None,
            score: None,
            repeat_count: 0,
            notes: None,
            started_at: None,
            finished_at: None,
            private: false,
            hidden_from_status_lists: false,
            custom_lists: Vec::new(),
            server_updated_at: None,
            created_at: Some(now),
            local_updated_at: now,
            media: Some(ListEntryMedia::from_media(media)),
        }
    }

    /// Saves a new list entry for `media`: inserts the optimistic entry, sends
    /// a create mutation, and on failure removes it again (restoring the
    /// pre-create collection) while raising [`LibraryEvent::SaveFailed`]. On
    /// success the saved response is merged over the optimistic entry, keeping
    /// its local media display fields. Single-flight per media, generation
    /// guarded, like [`Self::save_entry`].
    pub fn save_new_entry(&mut self, media: &Media, edit: EntryEdit, cx: &mut Context<Self>) {
        let media_id = media.id;
        if self.pending.contains(&media_id) {
            return;
        }
        let Some(data) = self.data.as_ref() else {
            return;
        };
        if data.entry(media_id).is_some() {
            return;
        }
        let base = self.new_entry_baseline(media, cx);
        let mutation = edit.create_mutation(&base);
        let mut entry = base;
        edit.apply(&mut entry);
        entry.created_at = Some(crate::io::unix_now());
        let Some(data) = self.data.as_mut() else {
            return;
        };
        data.insert_entry(entry);
        data.apply_sort(self.sort, self.order);
        self.pending.insert(media_id);
        cx.notify();

        let generation = self.generation;
        let api = self.api.clone();
        let io = self.io.clone();
        let task = io.load(
            async move {
                Ok::<Result<MediaListEntry, ApiError>, anyhow::Error>(
                    api.save_entry(mutation).await,
                )
            },
            move |this, result, cx| this.apply_save(media_id, generation, None, result, cx),
            cx,
        );
        self.save_tasks.insert(media_id, task);
    }

    /// Saves an edit for the entry of `media_id`: applies it optimistically,
    /// sends the mutation, and reverts to the captured entry on failure.
    /// Single-flight per entry — a save while one is pending is ignored.
    pub fn save_entry(&mut self, media_id: MediaId, edit: EntryEdit, cx: &mut Context<Self>) {
        if self.pending.contains(&media_id) {
            return;
        }
        let Some(data) = self.data.as_mut() else {
            return;
        };
        let Some(entry) = data.entry_mut(media_id) else {
            return;
        };
        if !edit.changed_from(entry) {
            return;
        }
        let Some(mutation) = edit.mutation(entry) else {
            return;
        };
        let base = entry.clone();
        edit.apply(entry);
        data.apply_sort(self.sort, self.order);
        self.pending.insert(media_id);
        cx.notify();

        let generation = self.generation;
        let api = self.api.clone();
        let io = self.io.clone();
        let task = io.load(
            async move {
                Ok::<Result<MediaListEntry, ApiError>, anyhow::Error>(
                    api.save_entry(mutation).await,
                )
            },
            move |this, result, cx| this.apply_save(media_id, generation, Some(base), result, cx),
            cx,
        );
        self.save_tasks.insert(media_id, task);
    }

    /// Whether a save for `media_id` is in flight.
    pub fn saving(&self, media_id: MediaId) -> bool {
        self.pending.contains(&media_id)
    }

    /// Why the last save failed, if it did.
    pub fn last_failure(&self) -> Option<&SaveFailure> {
        self.last_failure.as_ref()
    }

    /// Clears the recorded save failure (e.g. once the UI explained it).
    pub fn clear_failure(&mut self, cx: &mut Context<Self>) {
        if self.last_failure.take().is_some() {
            cx.notify();
        }
    }

    fn apply_save(
        &mut self,
        media_id: MediaId,
        generation: u64,
        base: Option<MediaListEntry>,
        result: anyhow::Result<Result<MediaListEntry, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        // The session ended or a reload started while the save was in
        // flight: the optimistic entry is gone with the data, so there is
        // nothing to revert and no event to raise. `clear` already tore the
        // pending state down.
        if generation != self.generation {
            return;
        }
        // The finished task stays in `save_tasks` until the next save for
        // the same entry replaces it — never dropped inside its own apply.
        self.pending.remove(&media_id);
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(saved) => {
                Network::reached(cx);
                self.merge_saved(saved);
                self.last_failure = None;
                cx.emit(LibraryEvent::Saved { id: media_id });
            }
            Err(error) => {
                if let Some(data) = self.data.as_mut() {
                    match base {
                        Some(base) => {
                            if let Some(entry) = data.entry_mut(media_id) {
                                *entry = base;
                            }
                        }
                        None => {
                            // A failed create leaves no entry behind.
                            data.remove_entry(media_id);
                        }
                    }
                    data.apply_sort(self.sort, self.order);
                }
                let reason = error.to_string();
                log::warn!(%reason, media = media_id.get(), "saving a list entry failed");
                self.last_failure = Some(SaveFailure {
                    id: media_id,
                    reason: reason.clone(),
                });
                cx.emit(LibraryEvent::SaveFailed {
                    id: media_id,
                    reason,
                });
            }
        }
        cx.notify();
    }

    /// Folds a saved entry into the data. The save response selects
    /// `media { id type }` only, so its display fields are absent — the
    /// local entry's media (title, cover, lengths) is kept.
    fn merge_saved(&mut self, saved: MediaListEntry) {
        let Some(data) = self.data.as_mut() else {
            return;
        };
        let Some(entry) = data.entry_mut(saved.media_id) else {
            return;
        };
        let local_media = entry.media.take();
        let local_updated_at = entry.local_updated_at;
        *entry = saved;
        if entry.media.is_none() {
            entry.media = local_media;
        }
        entry.local_updated_at = local_updated_at;
        data.apply_sort(self.sort, self.order);
    }
}

// ---------------------------------------------------------------------------
// Tests (gpui-free: derivation, ordering, edit vocabulary)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use anilist::model::ids::UserId;
    use anilist::model::media::MediaTitle;

    /// A sample entry with the fields the tests look at.
    fn entry(
        id: Option<u32>,
        media_id: u32,
        status: MediaListStatus,
        score: Option<Score>,
        progress: u32,
        title: Option<&str>,
        updated: Option<u64>,
    ) -> MediaListEntry {
        MediaListEntry {
            id: id.map(ListEntryId),
            user_id: UserId(1),
            media_id: MediaId(media_id),
            kind: MediaKind::Anime,
            status,
            progress,
            progress_volumes: None,
            score,
            repeat_count: 0,
            notes: None,
            started_at: None,
            finished_at: None,
            private: false,
            hidden_from_status_lists: false,
            custom_lists: vec![],
            server_updated_at: updated,
            created_at: None,
            local_updated_at: 0,
            media: title.map(|title| ListEntryMedia {
                title: MediaTitle {
                    romaji: Some(title.to_owned()),
                    ..MediaTitle::default()
                },
                ..ListEntryMedia::default()
            }),
        }
    }

    /// A collection from `(custom, split, status, entries)` groups.
    fn collection(
        lists: Vec<(bool, bool, Option<MediaListStatus>, Vec<MediaListEntry>)>,
    ) -> MediaListCollection {
        MediaListCollection {
            lists: lists
                .into_iter()
                .map(
                    |(is_custom_list, is_split_completed_list, status, entries)| {
                        anilist::model::list::MediaList {
                            name: None,
                            is_custom_list,
                            is_split_completed_list,
                            status,
                            entries,
                        }
                    },
                )
                .collect(),
            has_next_chunk: false,
        }
    }

    // -------------------------------------------------------------- compare

    #[test]
    fn compare_orders_updates_descending_and_keeps_missing_last() {
        let recent = entry(
            Some(1),
            10,
            MediaListStatus::Current,
            None,
            0,
            None,
            Some(300),
        );
        let older = entry(
            Some(2),
            11,
            MediaListStatus::Current,
            None,
            0,
            None,
            Some(100),
        );
        let never = entry(Some(3), 12, MediaListStatus::Current, None, 0, None, None);
        // Newest first when descending; oldest first when ascending.
        assert_eq!(
            compare(LibrarySort::Updated, SortOrder::Descending, &recent, &older),
            Ordering::Less
        );
        assert_eq!(
            compare(LibrarySort::Updated, SortOrder::Ascending, &older, &recent),
            Ordering::Less
        );
        // A missing value sorts last in BOTH directions.
        assert_eq!(
            compare(LibrarySort::Updated, SortOrder::Descending, &older, &never),
            Ordering::Less
        );
        assert_eq!(
            compare(LibrarySort::Updated, SortOrder::Ascending, &never, &older),
            Ordering::Greater
        );
    }

    #[test]
    fn compare_orders_scores_and_distinguishes_zero_from_missing() {
        let zero = entry(
            Some(1),
            10,
            MediaListStatus::Current,
            Some(Score(0.0)),
            0,
            None,
            None,
        );
        let high = entry(
            Some(2),
            11,
            MediaListStatus::Current,
            Some(Score(95.0)),
            0,
            None,
            None,
        );
        let none = entry(Some(3), 12, MediaListStatus::Current, None, 0, None, None);
        assert_eq!(
            compare(LibrarySort::Score, SortOrder::Descending, &high, &zero),
            Ordering::Less
        );
        assert_eq!(
            compare(LibrarySort::Score, SortOrder::Ascending, &zero, &high),
            Ordering::Less
        );
        // `Score(0)` is a value; `None` is missing and sorts last.
        assert_eq!(
            compare(LibrarySort::Score, SortOrder::Descending, &zero, &none),
            Ordering::Less
        );
        assert_eq!(
            compare(LibrarySort::Score, SortOrder::Ascending, &none, &zero),
            Ordering::Greater
        );
    }

    #[test]
    fn compare_orders_progress() {
        let ahead = entry(Some(1), 10, MediaListStatus::Current, None, 12, None, None);
        let behind = entry(Some(2), 11, MediaListStatus::Current, None, 3, None, None);
        assert_eq!(
            compare(
                LibrarySort::Progress,
                SortOrder::Descending,
                &ahead,
                &behind
            ),
            Ordering::Less
        );
        assert_eq!(
            compare(LibrarySort::Progress, SortOrder::Ascending, &behind, &ahead),
            Ordering::Less
        );
    }

    #[test]
    fn compare_folds_titles_and_sorts_missing_last() {
        let folded = entry(
            Some(1),
            10,
            MediaListStatus::Current,
            None,
            0,
            Some("one piece"),
            None,
        );
        let other = entry(
            Some(2),
            11,
            MediaListStatus::Current,
            None,
            0,
            Some("ONE PIECE"),
            None,
        );
        let plain = entry(Some(3), 12, MediaListStatus::Current, None, 0, None, None);
        // Case-folded: equal titles fall through to the media id tie-break.
        assert_eq!(
            compare(LibrarySort::Title, SortOrder::Ascending, &folded, &other),
            Ordering::Less
        );
        assert_eq!(
            compare(LibrarySort::Title, SortOrder::Descending, &other, &folded),
            Ordering::Less
        );
        // An entry without media has no title and sorts last.
        assert_eq!(
            compare(LibrarySort::Title, SortOrder::Ascending, &folded, &plain),
            Ordering::Less
        );
        assert_eq!(
            compare(LibrarySort::Title, SortOrder::Descending, &plain, &folded),
            Ordering::Greater
        );
    }

    #[test]
    fn compare_tie_breaks_by_title_then_media_id() {
        // Equal update times: the title decides.
        let b = entry(
            Some(1),
            10,
            MediaListStatus::Current,
            None,
            0,
            Some("B"),
            Some(100),
        );
        let a = entry(
            Some(2),
            11,
            MediaListStatus::Current,
            None,
            0,
            Some("A"),
            Some(100),
        );
        assert_eq!(
            compare(LibrarySort::Updated, SortOrder::Descending, &a, &b),
            // Equal update times: the title decides, following the order —
            // descending, so "B" comes first.
            Ordering::Greater
        );
        // Equal titles: the media id decides (following the order).
        let first = entry(
            Some(1),
            10,
            MediaListStatus::Current,
            None,
            0,
            Some("Same"),
            None,
        );
        let second = entry(
            Some(2),
            11,
            MediaListStatus::Current,
            None,
            0,
            Some("Same"),
            None,
        );
        assert_eq!(
            compare(LibrarySort::Title, SortOrder::Ascending, &first, &second),
            Ordering::Less
        );
        assert_eq!(
            compare(LibrarySort::Title, SortOrder::Descending, &first, &second),
            Ordering::Greater
        );
    }

    // ------------------------------------------------------ from_collection

    #[test]
    fn from_collection_dedupes_and_buckets() {
        let current = entry(Some(1), 10, MediaListStatus::Current, None, 0, None, None);
        let watching = entry(Some(2), 11, MediaListStatus::Current, None, 0, None, None);
        let watching_lookup = watching.clone();
        let done = entry(Some(3), 12, MediaListStatus::Completed, None, 0, None, None);
        let rewatched = entry(Some(4), 13, MediaListStatus::Completed, None, 0, None, None);
        let planned = entry(Some(5), 14, MediaListStatus::Planning, None, 0, None, None);
        let unknown = entry(Some(6), 15, MediaListStatus::Unknown, None, 0, None, None);

        let data = LibraryData::from_collection(collection(vec![
            (
                false,
                false,
                Some(MediaListStatus::Current),
                vec![current, watching],
            ),
            // A custom list duplicating an entry: not double-counted.
            (
                true,
                false,
                None,
                vec![entry(
                    Some(1),
                    10,
                    MediaListStatus::Completed,
                    None,
                    9,
                    None,
                    None,
                )],
            ),
            (
                false,
                false,
                Some(MediaListStatus::Completed),
                vec![done, rewatched],
            ),
            // A split-completed group duplicating a completed entry: the
            // same server id, so counted once.
            (
                false,
                true,
                Some(MediaListStatus::Completed),
                vec![entry(
                    Some(3),
                    12,
                    MediaListStatus::Completed,
                    None,
                    0,
                    None,
                    None,
                )],
            ),
            (false, false, Some(MediaListStatus::Planning), vec![planned]),
            (false, false, None, vec![unknown]),
        ]));

        assert_eq!(data.len(None), 6);
        assert_eq!(data.len(Some(MediaListStatus::Current)), 2);
        assert_eq!(data.len(Some(MediaListStatus::Completed)), 2);
        assert_eq!(data.len(Some(MediaListStatus::Planning)), 1);
        assert_eq!(data.len(Some(MediaListStatus::Paused)), 0);
        // Unknown stays in All only: no bucket, no count.
        assert_eq!(data.len(Some(MediaListStatus::Unknown)), 0);
        assert!(data.entry_at(Some(MediaListStatus::Unknown), 0).is_none());
        // The first occurrence wins the dedupe: the status-list entry.
        let first_current = data
            .entry_at(Some(MediaListStatus::Current), 0)
            .expect("bucket");
        assert_eq!(first_current.progress, 0);
        assert_eq!(data.entry(MediaId(11)), Some(&watching_lookup));
        assert_eq!(data.entry_at(Some(MediaListStatus::Current), 2), None);
    }

    #[test]
    fn from_collection_dedupes_unsaved_entries_by_media_id() {
        let unsaved = entry(None, 20, MediaListStatus::Planning, None, 0, None, None);
        let other = entry(None, 21, MediaListStatus::Planning, None, 0, None, None);
        let data = LibraryData::from_collection(collection(vec![
            (
                false,
                false,
                Some(MediaListStatus::Planning),
                vec![unsaved.clone()],
            ),
            // Same media, no entry id yet: still one entry.
            (
                false,
                false,
                Some(MediaListStatus::Planning),
                vec![unsaved, other],
            ),
        ]));
        assert_eq!(data.len(None), 2);
        assert_eq!(data.len(Some(MediaListStatus::Planning)), 2);
        assert_eq!(
            data.entry(MediaId(20)).map(|e| e.media_id),
            Some(MediaId(20))
        );
    }

    // ------------------------------------------------------------ apply_sort

    /// The display title an entry shows, or `<no title>`, for ordering
    /// assertions.
    fn title_at(data: &LibraryData, status: Option<MediaListStatus>, index: usize) -> String {
        data.entry_at(status, index)
            .and_then(|entry| entry.media.as_ref())
            .and_then(|media| media.display_title())
            .map(str::to_owned)
            .unwrap_or_else(|| "<no title>".to_owned())
    }

    /// `set_sort`/`set_sorting` route through `apply_sort`, so the entry
    /// accessors the grid reads are in the entity's sort, not collection
    /// insertion order — including within a status bucket.
    #[test]
    fn apply_sort_places_entries_and_buckets_under_the_sort() {
        let pear = entry(
            Some(1),
            10,
            MediaListStatus::Current,
            None,
            0,
            Some("pear"),
            Some(300),
        );
        let apple = entry(
            Some(2),
            11,
            MediaListStatus::Current,
            None,
            0,
            Some("apple"),
            Some(100),
        );
        let banana = entry(
            Some(3),
            12,
            MediaListStatus::Completed,
            None,
            0,
            Some("banana"),
            Some(200),
        );
        let mut data = LibraryData::from_collection(collection(vec![
            (
                false,
                false,
                Some(MediaListStatus::Current),
                vec![pear, apple],
            ),
            (false, false, Some(MediaListStatus::Completed), vec![banana]),
        ]));
        // Collection order first: the flat list keeps insertion order.
        assert_eq!(title_at(&data, None, 0), "pear");

        // The entity's Title/Ascending sort: alphabetically first leads, in
        // the flat list and inside every status bucket.
        data.apply_sort(LibrarySort::Title, SortOrder::Ascending);
        assert_eq!(title_at(&data, None, 0), "apple");
        assert_eq!(title_at(&data, None, 1), "banana");
        assert_eq!(title_at(&data, None, 2), "pear");
        assert_eq!(title_at(&data, Some(MediaListStatus::Current), 0), "apple");
        assert_eq!(title_at(&data, Some(MediaListStatus::Current), 1), "pear");
        assert_eq!(
            title_at(&data, Some(MediaListStatus::Completed), 0),
            "banana"
        );
        assert_eq!(data.len(Some(MediaListStatus::Current)), 2);
    }

    /// What `save_entry` → `apply_save` does under the Updated sort: a landed
    /// save merges a bumped server stamp and re-sorting moves the entry to
    /// the front; a failed save restores the base entry and re-sorting puts
    /// it back where it was.
    #[test]
    fn a_re_sort_reflects_a_bumped_stamp_and_its_revert() {
        let edited = entry(
            Some(1),
            10,
            MediaListStatus::Current,
            None,
            5,
            Some("edited"),
            Some(100),
        );
        let newer = entry(
            Some(2),
            11,
            MediaListStatus::Current,
            None,
            6,
            Some("newer"),
            Some(200),
        );
        let base = edited.clone();
        let mut data = LibraryData::from_collection(collection(vec![(
            false,
            false,
            Some(MediaListStatus::Current),
            vec![edited, newer],
        )]));
        data.apply_sort(LibrarySort::Updated, SortOrder::Descending);
        assert_eq!(
            data.entry_at(None, 0).map(|e| e.media_id),
            Some(MediaId(11)),
            "the more recently updated entry leads"
        );

        // The accepted save: the response's bumped `updatedAt` lands, then
        // the re-sort.
        let mut saved = base.clone();
        saved.server_updated_at = Some(300);
        if let Some(slot) = data.entry_mut(MediaId(10)) {
            *slot = saved;
        }
        data.apply_sort(LibrarySort::Updated, SortOrder::Descending);
        assert_eq!(
            data.entry_at(None, 0).map(|e| e.media_id),
            Some(MediaId(10)),
            "the saved entry's new stamp moves it to the front"
        );

        // The refused save: the base entry is restored, then the re-sort.
        if let Some(slot) = data.entry_mut(MediaId(10)) {
            *slot = base;
        }
        data.apply_sort(LibrarySort::Updated, SortOrder::Descending);
        assert_eq!(
            data.entry_at(None, 0).map(|e| e.media_id),
            Some(MediaId(11)),
            "the revert restores the old position"
        );
        assert_eq!(
            data.entry_at(None, 1).map(|e| e.media_id),
            Some(MediaId(10))
        );
    }

    // ------------------------------------------------------------ EntryEdit

    fn base() -> MediaListEntry {
        entry(
            Some(9),
            10,
            MediaListStatus::Current,
            Some(Score(80.0)),
            5,
            None,
            None,
        )
    }

    #[test]
    fn entry_edit_without_changes_makes_no_mutation() {
        let base = base();
        let edit = EntryEdit::of(&base);
        assert!(!edit.changed_from(&base));
        assert_eq!(edit.mutation(&base), None);
    }

    #[test]
    fn entry_edit_sends_only_the_changed_fields() {
        let base = base();
        let mut edit = EntryEdit::of(&base);
        edit.progress = Some(6);
        let mutation = edit.mutation(&base).expect("mutation");
        assert_eq!(mutation.target, EntryTarget::Update { id: ListEntryId(9) });
        assert_eq!(mutation.progress, Some(6));
        assert_eq!(mutation.status, None, "an untouched status is not sent");
        assert_eq!(mutation.score, Patch::Unchanged);
        assert_eq!(mutation.repeat, None);
        assert_eq!(mutation.progress_volumes, Patch::Unchanged);
        assert_eq!(mutation.notes, Patch::Unchanged);
    }

    #[test]
    fn entry_edit_maps_score_to_clear_or_set() {
        let base = base();
        // A cleared score saves as a Clear.
        let mut edit = EntryEdit::of(&base);
        edit.score = None;
        let mutation = edit.mutation(&base).expect("mutation");
        assert_eq!(mutation.score, Patch::Clear);
        // A zero score is a Set, not a missing value.
        let mut edit = EntryEdit::of(&base);
        edit.score = Some(Score(0.0));
        let mutation = edit.mutation(&base).expect("mutation");
        assert_eq!(mutation.score, Patch::Set(Score(0.0)));
        // And a status change rides along when both changed.
        let mut edit = EntryEdit::of(&base);
        edit.status = Some(MediaListStatus::Completed);
        edit.progress = Some(28);
        let mutation = edit.mutation(&base).expect("mutation");
        assert_eq!(mutation.status, Some(MediaListStatus::Completed));
        assert_eq!(mutation.progress, Some(28));
        assert_eq!(mutation.score, Patch::Unchanged);
    }

    #[test]
    fn entry_edit_without_a_server_id_has_no_mutation() {
        let mut base = base();
        base.id = None;
        let mut edit = EntryEdit::of(&base);
        edit.progress = Some(6);
        assert!(edit.changed_from(&base));
        assert_eq!(edit.mutation(&base), None);
    }

    #[test]
    fn entry_edit_apply_writes_the_draft_onto_the_entry() {
        let mut base = base();
        let stamp = base.local_updated_at;
        let mut edit = EntryEdit::of(&base);
        edit.status = Some(MediaListStatus::Dropped);
        edit.score = None;
        edit.apply(&mut base);
        assert_eq!(base.status, MediaListStatus::Dropped);
        assert_eq!(base.score, None);
        assert_eq!(base.progress, 5, "an untouched progress is kept");
        assert!(base.local_updated_at >= stamp);
    }
}
