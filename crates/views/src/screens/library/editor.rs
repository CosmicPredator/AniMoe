//! The entry editor's drafts: the inputs one list entry is edited through, how
//! they read back as an [`EntryEdit`], and the validation a commit runs first.
//! The modal, its focus and the save live in the screen; this module holds
//! only what the fields say.

use gpui::{App, AppContext as _, Entity, SharedString};
use router::MediaKind;
use state::{EntryEdit, FuzzyDate, MediaId, MediaListEntry, MediaListStatus, Patch, Score};
use ui::{Date, DatePicker, Input, Popovers, TextArea};

use super::{title_of, total_of};

/// The date a stored date reads as in the picker: the same parts, partial or not.
fn picker_date(date: Option<FuzzyDate>) -> Option<Date> {
    date.map(|date| Date {
        year: date.year,
        month: date.month,
        day: date.day,
    })
}

/// The date the picker holds, as the entry stores it.
fn stored_date(date: Option<Date>) -> Option<FuzzyDate> {
    date.map(|date| FuzzyDate {
        year: date.year,
        month: date.month,
        day: date.day,
    })
}

/// The patch a date draft makes: set when there is one, cleared when not.
fn date_patch(date: Option<FuzzyDate>) -> Patch<FuzzyDate> {
    match date {
        Some(date) => Patch::Set(date),
        None => Patch::Clear,
    }
}

/// The patch the notes draft makes: the text as typed, or cleared when it is blank. The state
/// layer sends it only when it differs from the entry's notes.
fn notes_patch(text: &str) -> Patch<String> {
    match text.trim().is_empty() {
        true => Patch::Clear,
        false => Patch::Set(text.to_owned()),
    }
}

/// A single-line input showing `text`, with `hint` as its placeholder.
fn text_input(hint: &'static str, text: String, cx: &mut App) -> Entity<Input> {
    cx.new(|cx| {
        let mut input = Input::new(hint, cx);
        input.set_text(text, cx);
        input
    })
}

/// One custom list the editor offers, and whether the entry is on it.
pub(super) struct ListChoice {
    pub(super) name: String,
    pub(super) checked: bool,
}

/// One list entry the editor holds open: its identity, the field states the
/// modal shows, and the lengths the progress and volume steps clamp against.
pub(super) struct Editing {
    pub(super) media_id: MediaId,
    pub(super) title: SharedString,
    /// The status the picker shows, changed in place until the entry commits.
    pub(super) status: MediaListStatus,
    /// The episode/chapter count the progress steps stop at, when known.
    pub(super) total: Option<u32>,
    pub(super) progress: Entity<Input>,
    /// The volumes draft, for a manga entry; an anime editor has none.
    pub(super) volumes: Option<Entity<Input>>,
    /// The volume count the volumes steps stop at, when known.
    pub(super) volumes_total: Option<u32>,
    pub(super) score: Entity<Input>,
    pub(super) repeat: Entity<Input>,
    pub(super) started: Entity<DatePicker>,
    pub(super) finished: Entity<DatePicker>,
    pub(super) notes: Entity<TextArea>,
    pub(super) private: bool,
    pub(super) hidden: bool,
    pub(super) lists: Vec<ListChoice>,
    /// Enabled custom lists the entry carries that the viewer no longer owns.
    /// They are not offered, so a save keeps them as they are.
    kept_lists: Vec<String>,
}

impl Editing {
    /// Opens the drafts on `entry`. `list_names` are the viewer's custom lists,
    /// each pre-checked when the entry is on it. The date pickers share
    /// `popovers` with the screen, so one open popover closes the others.
    pub(super) fn new(
        media_id: MediaId,
        entry: &MediaListEntry,
        kind: MediaKind,
        list_names: Vec<String>,
        popovers: &Popovers,
        cx: &mut App,
    ) -> Self {
        // The inputs carry the entry's current values as content, not as a
        // hint: an untouched field must commit as its base value.
        let progress = text_input("", entry.progress.to_string(), cx);
        // Manga only: the volumes the entry is through, and the media's
        // volume count the steps clamp against.
        let (volumes, volumes_total) = match kind {
            MediaKind::Manga => (
                Some(text_input(
                    "",
                    entry
                        .progress_volumes
                        .map(|volumes| volumes.to_string())
                        .unwrap_or_default(),
                    cx,
                )),
                entry.media.as_ref().and_then(|media| media.volumes),
            ),
            MediaKind::Anime => (None, None),
        };
        let score = text_input(
            "",
            entry
                .score
                .map(|score| state::score_label(state::score_format(cx), score))
                .unwrap_or_default(),
            cx,
        );
        let repeat = cx.new(|cx| {
            let mut input = Input::new(String::new(), cx).name("Repeat");
            input.set_text(entry.repeat_count.to_string(), cx);
            input
        });
        let on_list = |name: &str| {
            entry
                .custom_lists
                .iter()
                .any(|list| list.enabled && list.name == name)
        };
        let lists = list_names
            .iter()
            .map(|name| ListChoice {
                checked: on_list(name),
                name: name.clone(),
            })
            .collect();
        let notes = cx.new(|cx| {
            let mut area = TextArea::new(String::new(), cx).name("Notes");
            if let Some(text) = entry.notes.clone() {
                area.set_text(text, cx);
            }
            area
        });
        let kept_lists = entry
            .custom_lists
            .iter()
            .filter(|list| list.enabled && !list_names.contains(&list.name))
            .map(|list| list.name.clone())
            .collect();
        Self {
            media_id,
            title: title_of(entry, cx)
                .map(SharedString::from)
                .unwrap_or_else(|| "Unknown".into()),
            status: entry.status,
            total: total_of(entry, kind),
            progress,
            volumes,
            volumes_total,
            score,
            repeat,
            started: date_picker("library-editor-started", popovers, entry.started_at, cx),
            finished: date_picker("library-editor-finished", popovers, entry.finished_at, cx),
            notes,
            private: entry.private,
            hidden: entry.hidden_from_status_lists,
            lists,
            kept_lists,
        }
    }

    /// Every input the editor holds, for clearing their validation before a
    /// commit re-checks them.
    pub(super) fn inputs(&self) -> Vec<Entity<Input>> {
        self.volumes
            .iter()
            .cloned()
            .chain([
                self.progress.clone(),
                self.score.clone(),
                self.repeat.clone(),
            ])
            .collect()
    }

    /// The draft as an edit, or the first input whose text does not parse.
    /// Empty progress keeps the base value, empty score clears it, empty
    /// repeat is zero, an empty date clears it, and an empty volumes field
    /// clears the volume progress.
    pub(super) fn draft(&self, cx: &App) -> Result<EntryEdit, Entity<Input>> {
        let progress = self.progress_value(cx)?;
        let progress_volumes = self.volumes_value(cx)?;
        let score = self.score_value(cx)?;
        let repeat = self.repeat_value(cx)?;
        Ok(EntryEdit {
            status: Some(self.status),
            progress,
            progress_volumes,
            score,
            repeat: Patch::Set(repeat),
            notes: notes_patch(self.notes.read(cx).text()),
            private: Patch::Set(self.private),
            hidden_from_status_lists: Patch::Set(self.hidden),
            custom_lists: Patch::Set(self.list_names()),
            started_at: date_patch(stored_date(self.started.read(cx).value())),
            finished_at: date_patch(stored_date(self.finished.read(cx).value())),
        })
    }

    /// Progress: empty keeps the base value; anything else must parse and is
    /// clamped against the known length.
    fn progress_value(&self, cx: &App) -> Result<Option<u32>, Entity<Input>> {
        let text = self.progress.read(cx).text().trim();
        if text.is_empty() {
            return Ok(None);
        }
        text.parse::<u32>()
            .map(|value| Some(self.total.map_or(value, |total| value.min(total))))
            .map_err(|_| self.progress.clone())
    }

    /// Volumes: empty clears the volume progress; anything else must parse
    /// and is clamped against the known volume count. An anime editor has no
    /// volumes field, and leaves the entry's volumes alone.
    fn volumes_value(&self, cx: &App) -> Result<Patch<u32>, Entity<Input>> {
        let Some(volumes) = &self.volumes else {
            return Ok(Patch::Unchanged);
        };
        let text = volumes.read(cx).text().trim();
        if text.is_empty() {
            return Ok(Patch::Clear);
        }
        text.parse::<u32>()
            .map(|value| Patch::Set(self.volumes_total.map_or(value, |total| value.min(total))))
            .map_err(|_| volumes.clone())
    }

    /// Score: empty clears; anything else parses in the account's score
    /// format and stores as the raw 0–100 the library keeps.
    fn score_value(&self, cx: &App) -> Result<Option<Score>, Entity<Input>> {
        let text = self.score.read(cx).text().trim();
        match state::score_from_input(state::score_format(cx), text) {
            Some(score) => Ok(Some(score)),
            None if text.is_empty() => Ok(None),
            None => Err(self.score.clone()),
        }
    }

    /// Repeat: empty is zero; anything else must parse as a whole number.
    fn repeat_value(&self, cx: &App) -> Result<u32, Entity<Input>> {
        let text = self.repeat.read(cx).text().trim();
        if text.is_empty() {
            return Ok(0);
        }
        text.parse::<u32>().map_err(|_| self.repeat.clone())
    }

    /// The full set of enabled custom lists: the checked ones, then the kept.
    fn list_names(&self) -> Vec<String> {
        self.lists
            .iter()
            .filter(|list| list.checked)
            .map(|list| list.name.clone())
            .chain(self.kept_lists.iter().cloned())
            .collect()
    }
}

/// A date picker holding `date`, keyed `key` among the screen's popovers.
fn date_picker(
    key: &'static str,
    popovers: &Popovers,
    date: Option<FuzzyDate>,
    cx: &mut App,
) -> Entity<DatePicker> {
    let popovers = popovers.clone();
    cx.new(|_| DatePicker::new(key, popovers, picker_date(date)))
}
