//! The shared list-entry editor: the modal's draft fields, its validation, and
//! the modal markup both the Library screen and the Media Details screen open
//! over their page. The screens own one [`EntryEditorState`] and implement
//! [`EntryEditorHost`] for the save path; the modal itself lives here.
//!
//! The drafts are the inputs one list entry is edited through, how they read
//! back as an [`EntryEdit`], and the validation a commit runs first. For a new
//! entry the baseline is a `MediaListEntry` with `id: None` and display fields
//! built from the details page's media; saving it takes the host's create path.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, FontWeight, IntoElement,
    SharedString, Window, div,
};
use router::MediaKind;
use state::{EntryEdit, FuzzyDate, Media, MediaId, MediaListEntry, MediaListStatus, Patch, Score};
use ui::{
    ActiveTheme as _, Button, Checkbox, Date, DatePicker, Field, Form, IconButton, Input, Label,
    MenuItem, Modal, ModalFocus, Picker, Popovers, Switch, Text, TextArea,
};

use crate::shared::status::Status;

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

/// The display title of an entry's media, or `None` without media fields,
/// titled in the account's chosen language.
pub(crate) fn title_of(entry: &MediaListEntry, cx: &App) -> Option<String> {
    let media = entry.media.as_ref()?;
    state::display_title(&media.title, state::title_language(cx))
}

/// The length the progress counts against for a kind.
pub(crate) fn total_of(entry: &MediaListEntry, kind: MediaKind) -> Option<u32> {
    let media = entry.media.as_ref()?;
    match kind {
        MediaKind::Anime => media.episodes,
        MediaKind::Manga => media.chapters,
    }
}

/// The view-side status a wire status names, or `None` for the unknown one.
fn view_status(status: MediaListStatus) -> Option<Status> {
    Some(match status {
        MediaListStatus::Current => Status::Current,
        MediaListStatus::Planning => Status::Planning,
        MediaListStatus::Completed => Status::Completed,
        MediaListStatus::Paused => Status::Paused,
        MediaListStatus::Dropped => Status::Dropped,
        MediaListStatus::Repeating => Status::Repeating,
        MediaListStatus::Unknown => return None,
    })
}

/// The wire status a view-side status stands for.
fn wire_status(status: Status) -> MediaListStatus {
    match status {
        Status::Current => MediaListStatus::Current,
        Status::Planning => MediaListStatus::Planning,
        Status::Completed => MediaListStatus::Completed,
        Status::Paused => MediaListStatus::Paused,
        Status::Dropped => MediaListStatus::Dropped,
        Status::Repeating => MediaListStatus::Repeating,
    }
}

/// One custom list the editor offers, and whether the entry is on it.
struct ListChoice {
    name: String,
    checked: bool,
}

/// One list entry the editor holds open: its identity, the field states the
/// modal shows, and the lengths the progress and volume steps clamp against.
struct Editing {
    media_id: MediaId,
    title: SharedString,
    /// Whether this draft will create a new entry rather than update one.
    creating: bool,
    /// The status the picker shows, changed in place until the entry commits.
    status: MediaListStatus,
    /// The episode/chapter count the progress steps stop at, when known.
    total: Option<u32>,
    progress: Entity<Input>,
    /// The volumes draft, for a manga entry; an anime editor has none.
    volumes: Option<Entity<Input>>,
    /// The volume count the volumes steps stop at, when known.
    volumes_total: Option<u32>,
    score: Entity<Input>,
    repeat: Entity<Input>,
    started: Entity<DatePicker>,
    finished: Entity<DatePicker>,
    notes: Entity<TextArea>,
    private: bool,
    hidden: bool,
    lists: Vec<ListChoice>,
    /// Enabled custom lists the entry carries that the viewer no longer owns.
    /// They are not offered, so a save keeps them as they are.
    kept_lists: Vec<String>,
}

impl Editing {
    /// Opens the drafts on `entry`. `list_names` are the viewer's custom lists,
    /// each pre-checked when the entry is on it. `creating` marks a baseline
    /// entry that will create a new list entry (`id: None`). The date pickers
    /// share `popovers` with the screen, so one open popover closes the others.
    fn new(
        media_id: MediaId,
        entry: &MediaListEntry,
        kind: MediaKind,
        list_names: Vec<String>,
        popovers: &Popovers,
        creating: bool,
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
            creating,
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
    fn inputs(&self) -> Vec<Entity<Input>> {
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
    fn draft(&self, cx: &App) -> Result<EntryEdit, Entity<Input>> {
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

/// The editor state one screen owns: the open draft, the media behind a create,
/// the popovers its pickers share, and the modal focus.
pub(crate) struct EntryEditorState {
    editing: Option<Editing>,
    /// The details media of an open create editor; `None` while editing an
    /// existing entry.
    new_media: Option<Media>,
    popovers: Popovers,
    focus: ModalFocus,
}

impl EntryEditorState {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            editing: None,
            new_media: None,
            popovers: Popovers::default(),
            focus: ModalFocus::new(cx),
        }
    }

    pub(crate) fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    pub(crate) fn editing_progress(&self) -> Option<Entity<Input>> {
        self.editing
            .as_ref()
            .map(|editing| editing.progress.clone())
    }

    pub(crate) fn editing_volumes(&self) -> Option<Entity<Input>> {
        self.editing
            .as_ref()
            .and_then(|editing| editing.volumes.clone())
    }

    pub(crate) fn editing_score(&self) -> Option<Entity<Input>> {
        self.editing.as_ref().map(|editing| editing.score.clone())
    }

    /// Opens an existing entry's editor.
    fn open_existing(
        &mut self,
        media_id: MediaId,
        entry: &MediaListEntry,
        kind: MediaKind,
        list_names: Vec<String>,
        cx: &mut App,
    ) {
        self.new_media = None;
        self.editing = Some(Editing::new(
            media_id,
            entry,
            kind,
            list_names,
            &self.popovers,
            false,
            cx,
        ));
    }

    /// Opens a new entry's editor over `media`'s baseline entry.
    fn open_create(
        &mut self,
        media: &Media,
        entry: &MediaListEntry,
        kind: MediaKind,
        list_names: Vec<String>,
        cx: &mut App,
    ) {
        self.new_media = Some(media.clone());
        self.editing = Some(Editing::new(
            entry.media_id,
            entry,
            kind,
            list_names,
            &self.popovers,
            true,
            cx,
        ));
    }

    /// Takes the modal's focus at once, for clicks that carry the window.
    pub(crate) fn enter_focus(&mut self, window: &mut Window, cx: &mut App) {
        self.focus.enter(window, cx);
    }

    /// Closes the editor without a window, dropping saved focus (navigation
    /// away). Answers whether an editor was open.
    pub(crate) fn dismiss(&mut self) -> bool {
        let had = self.editing.take().is_some();
        self.new_media = None;
        if had {
            self.focus.clear();
        }
        had
    }

    fn edit_draft(&mut self, change: impl FnOnce(&mut Editing)) {
        if let Some(editing) = self.editing.as_mut() {
            change(editing);
        }
    }

    /// Empties the start date, or the finish date when `finished` is set.
    fn clear_date(&mut self, finished: bool, cx: &mut App) {
        if let Some(editing) = self.editing.as_ref() {
            let dates = match finished {
                true => &editing.finished,
                false => &editing.started,
            };
            dates.update(cx, |picker, cx| picker.clear(cx));
        }
    }

    /// Steps the progress field by one entry, clamped to what is known.
    fn step_progress(&mut self, step: i32, cx: &mut App) {
        let Some(editing) = self.editing.as_ref() else {
            return;
        };
        let text = editing.progress.read(cx).text().trim().to_owned();
        let current = text.parse::<u32>().unwrap_or(0);
        let total = editing.total.unwrap_or(u32::MAX);
        let next = (current as i64 + step as i64).clamp(0, total as i64) as u32;
        editing
            .progress
            .update(cx, |input, cx| input.set_text(next.to_string(), cx));
    }

    /// Steps the volumes field by one volume, clamped to the media's known
    /// count. Manga entries only; an anime editor has no volumes field.
    fn step_volumes(&mut self, step: i32, cx: &mut App) {
        let Some(editing) = self.editing.as_ref() else {
            return;
        };
        let Some(volumes) = &editing.volumes else {
            return;
        };
        let text = volumes.read(cx).text().trim().to_owned();
        let current = text.parse::<u32>().unwrap_or(0);
        let total = editing.volumes_total.unwrap_or(u32::MAX);
        let next = (current as i64 + step as i64).clamp(0, total as i64) as u32;
        volumes.update(cx, |input, cx| input.set_text(next.to_string(), cx));
    }
}

/// What a screen using the shared editor provides: its editor state, the kind
/// on screen, and where a committed edit goes.
pub(crate) trait EntryEditorHost: Sized + 'static {
    fn editor_state(&self) -> &EntryEditorState;
    fn editor_state_mut(&mut self) -> &mut EntryEditorState;
    fn editor_kind(&self) -> MediaKind;
    /// Saves an edit to an existing entry.
    fn save_editor(&mut self, media_id: MediaId, edit: EntryEdit, cx: &mut Context<Self>);
    /// Saves a new entry for `media`.
    fn save_new_editor(&mut self, media: &Media, edit: EntryEdit, cx: &mut Context<Self>);
}

/// Opens the editor for an existing entry on the host screen.
pub(crate) fn open_existing<T: EntryEditorHost>(
    host: &mut T,
    media_id: MediaId,
    entry: &MediaListEntry,
    list_names: Vec<String>,
    cx: &mut Context<T>,
) {
    let kind = host.editor_kind();
    host.editor_state_mut()
        .open_existing(media_id, entry, kind, list_names, cx);
}

/// Opens the editor to create a new entry for `media` over its baseline entry.
pub(crate) fn open_create<T: EntryEditorHost>(
    host: &mut T,
    media: &Media,
    baseline: &MediaListEntry,
    list_names: Vec<String>,
    cx: &mut Context<T>,
) {
    let kind = host.editor_kind();
    host.editor_state_mut()
        .open_create(media, baseline, kind, list_names, cx);
}

/// Commits the open editor: reads the drafts, closes the editor, and hands
/// the edit to the screen's save path. The first field that does not read
/// marks itself invalid and stops the commit; a fixed field is unmarked on
/// the next try.
pub(crate) fn commit_editor<T: EntryEditorHost>(
    host: &mut T,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    let Some(media_id) = host
        .editor_state()
        .editing
        .as_ref()
        .map(|editing| editing.media_id)
    else {
        return;
    };
    let inputs = host
        .editor_state()
        .editing
        .as_ref()
        .map(Editing::inputs)
        .unwrap_or_default();
    for input in inputs {
        input.update(cx, |input, cx| input.set_invalid(false, cx));
    }
    let edit = {
        let Some(editing) = host.editor_state().editing.as_ref() else {
            return;
        };
        match editing.draft(cx) {
            Ok(edit) => edit,
            Err(input) => {
                input.update(cx, |input, cx| input.set_invalid(true, cx));
                return;
            }
        }
    };

    let new_media = {
        let state = host.editor_state_mut();
        state.focus.release(window, cx);
        state.editing = None;
        state.new_media.take()
    };
    cx.notify();
    match new_media {
        Some(media) => host.save_new_editor(&media, edit, cx),
        None => host.save_editor(media_id, edit, cx),
    }
}

/// Closes the editor without saving, handing the focus back after the frame —
/// for Escape, the backdrop and the Cancel answer.
pub(crate) fn close_editor<T: EntryEditorHost>(
    host: &mut T,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    let state = host.editor_state_mut();
    if state.editing.take().is_some() {
        state.new_media = None;
        state.focus.leave(window, cx);
        cx.notify();
    }
}

/// The entry editor as a modal: the status picker, then a form of the stepped
/// progress, score and repeat fields, the start and finish dates, the custom
/// lists and the two toggles, with Cancel and Save. Enter commits and Escape
/// cancels through the modal's form context; Tab walks the form's fields in
/// order. A create draft reads "Add {title}"; an edit reads "Edit {title}".
pub(crate) fn editor_modal<T: EntryEditorHost>(
    host: &mut T,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Modal {
    host.editor_state_mut().focus.enter(window, cx);
    let kind = host.editor_kind();
    let Some(editing) = host.editor_state().editing.as_ref() else {
        // The editor is drawn only while it is open; this cannot run, but
        // it keeps the borrow checker honest about the path.
        return Modal::new("library-editor", SharedString::default());
    };
    let title = editing.title.clone();
    let creating = editing.creating;
    let current = view_status(editing.status).unwrap_or(Status::Current);
    let progress = editing.progress.clone();
    let volumes = editing.volumes.clone();
    let score = editing.score.clone();
    let repeat = editing.repeat.clone();
    let started = editing.started.clone();
    let finished = editing.finished.clone();
    let notes = editing.notes.clone();
    let (private, hidden) = (editing.private, editing.hidden);
    let lists: Vec<(String, bool)> = editing
        .lists
        .iter()
        .map(|list| (list.name.clone(), list.checked))
        .collect();
    let focus: FocusHandle = host.editor_state().focus.handle().clone();

    let save = cx.listener(|this, _: &ClickEvent, window, cx| commit_editor(this, window, cx));
    let dismiss = cx.listener(|this, _: &ClickEvent, window, cx| close_editor(this, window, cx));
    let clear_started = cx.listener(|this, _: &ClickEvent, _, cx| {
        this.editor_state_mut().clear_date(false, cx);
        cx.notify();
    });
    let clear_finished = cx.listener(|this, _: &ClickEvent, _, cx| {
        this.editor_state_mut().clear_date(true, cx);
        cx.notify();
    });
    let step_down = cx.listener(|this, _, _, cx| {
        this.editor_state_mut().step_progress(-1, cx);
        cx.notify();
    });
    let step_up = cx.listener(|this, _, _, cx| {
        this.editor_state_mut().step_progress(1, cx);
        cx.notify();
    });
    let volume_down = cx.listener(|this, _, _, cx| {
        this.editor_state_mut().step_volumes(-1, cx);
        cx.notify();
    });
    let volume_up = cx.listener(|this, _, _, cx| {
        this.editor_state_mut().step_volumes(1, cx);
        cx.notify();
    });
    // The progress field counts episodes for anime and chapters for manga,
    // which is what the wire's `progress` holds for each kind.
    let progress_label = match kind {
        MediaKind::Anime => "Progress",
        MediaKind::Manga => "Chapters",
    };

    let status_items: Vec<MenuItem> = Status::ALL
        .into_iter()
        .enumerate()
        .map(|(index, status)| {
            let said = status.name_on(kind);
            let wire = wire_status(status);
            MenuItem::new(("library-editor-status", index), said)
                .checked(status == current)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.editor_state_mut()
                        .edit_draft(|editing| editing.status = wire);
                    cx.notify();
                }))
        })
        .collect();
    let status_picker = Picker::plain(
        "library-editor-status",
        &host.editor_state().popovers,
        current.name_on(kind),
    )
    .items(status_items);

    let theme = *cx.theme();
    // The clamps are re-evaluated from the field's CURRENT text every
    // render, so typing "0" disables the minus at once — not only after
    // a step pressed the clamp.
    let current = progress.read(cx).text().trim().parse::<u32>().unwrap_or(0);
    let steps = div()
        .flex()
        .flex_none()
        .gap(theme.metrics.pad / 4.)
        .child(
            IconButton::new("library-progress-down", icons::path("icons/minus.svg"))
                .small()
                .name("One less")
                .disabled(current == 0)
                .on_click(step_down),
        )
        .child(
            IconButton::new("library-progress-up", icons::path("icons/plus.svg"))
                .small()
                .name("One more")
                .disabled(editing.total.is_some_and(|total| current >= total))
                .on_click(step_up),
        );
    // The volumes stepper clamps the same way, against the manga's known
    // volume count, and stands only in a manga editor.
    let volume_steps = volumes.as_ref().map(|volumes| {
        let at = volumes.read(cx).text().trim().parse::<u32>().unwrap_or(0);
        div()
            .flex()
            .flex_none()
            .gap(theme.metrics.pad / 4.)
            .child(
                IconButton::new("library-volumes-down", icons::path("icons/minus.svg"))
                    .small()
                    .name("One less")
                    .disabled(at == 0)
                    .on_click(volume_down),
            )
            .child(
                IconButton::new("library-volumes-up", icons::path("icons/plus.svg"))
                    .small()
                    .name("One more")
                    .disabled(editing.volumes_total.is_some_and(|total| at >= total))
                    .on_click(volume_up),
            )
    });

    let form = Form::new("library-editor-form")
        .field(Field::new(&progress, cx).label(progress_label).end(steps));
    let form = match (&volumes, volume_steps) {
        (Some(volumes), Some(steps)) => {
            form.field(Field::new(volumes, cx).label("Volumes").end(steps))
        }
        _ => form,
    };
    let form = form
        .row([
            Field::new(&score, cx)
                .label("Score")
                .note(state::score_hint(state::score_format(cx))),
            Field::new(&repeat, cx).label("Repeat"),
        ])
        .child(
            div()
                .grid()
                .grid_cols(match ui::compact_app(cx) {
                    true => 1,
                    false => 2,
                })
                .gap(theme.metrics.pad)
                .child(date_column(
                    "Started",
                    clear_button("library-clear-started", clear_started),
                    started,
                    cx,
                ))
                .child(date_column(
                    "Finished",
                    clear_button("library-clear-finished", clear_finished),
                    finished,
                    cx,
                )),
        )
        .field(Field::new(&notes, cx).label("Notes"));
    let form = match lists.is_empty() {
        true => form,
        false => form.child(list_choices(
            lists
                .into_iter()
                .enumerate()
                .map(|(index, (name, checked))| {
                    Checkbox::new(("library-editor-list", index), checked)
                        .label(name)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.editor_state_mut().edit_draft(|editing| {
                                if let Some(list) = editing.lists.get_mut(index) {
                                    list.checked = !list.checked;
                                }
                            });
                            cx.notify();
                        }))
                })
                .collect(),
            cx,
        )),
    };
    let toggles = div()
        .flex()
        .flex_col()
        .gap(theme.metrics.pad)
        .child(toggle_row(
            "library-editor-private",
            "Private",
            private,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.editor_state_mut()
                    .edit_draft(|editing| editing.private = !editing.private);
                cx.notify();
            }),
            cx,
        ))
        .child(toggle_row(
            "library-editor-hidden",
            "Hidden from status lists",
            hidden,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.editor_state_mut()
                    .edit_draft(|editing| editing.hidden = !editing.hidden);
                cx.notify();
            }),
            cx,
        ));

    let action = match creating {
        true => "Add",
        false => "Edit",
    };
    Modal::new("library-editor", format!("{action} {title}"))
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme.metrics.pad)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Label::new("Status").text_size(theme.text(Text::Small))),
                )
                .child(div().flex_none().child(status_picker)),
        )
        .child(form.child(toggles))
        .action(
            Button::new("library-editor-cancel")
                .ghost()
                .label("Cancel")
                .on_click(dismiss),
        )
        .action(
            Button::new("library-editor-save")
                .primary()
                .label("Save")
                .on_click(save),
        )
        .close_button()
        .focus(&focus)
        .on_dismiss(cx.listener(|this, _: &(), window, cx| close_editor(this, window, cx)))
        .on_submit(cx.listener(|this, _: &(), window, cx| commit_editor(this, window, cx)))
}

/// A group heading in the editor, styled as a field's label, with `aside` at
/// the end of its line.
fn heading(label: impl Into<SharedString>, aside: impl IntoElement, cx: &App) -> AnyElement {
    let label = label.into();
    let theme = *cx.theme();
    let body = theme.text(Text::Body);
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .min_w_0()
                .text_size(body)
                .line_height(body)
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child(label),
        )
        .child(aside)
        .into_any_element()
}

/// One date of the editor's pair: its heading with `clear` at the end, and its picker under it.
/// The column may shrink below the picker's width, so the pair never overflows the modal.
fn date_column(
    label: impl Into<SharedString>,
    clear: IconButton,
    picker: Entity<DatePicker>,
    cx: &App,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .min_w_0()
        .child(heading(label, clear, cx))
        .child(picker)
        .into_any_element()
}

/// The button that empties a date, at the end of its heading.
fn clear_button(
    id: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> IconButton {
    IconButton::new(id, icons::path("icons/x.svg"))
        .small()
        .name("Clear")
        .on_click(on_click)
}

/// The viewer's custom lists, one checkbox each under their heading.
fn list_choices(choices: Vec<Checkbox>, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(heading("Custom lists", div(), cx))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(theme.metrics.pad)
                .children(choices),
        )
        .into_any_element()
}

/// A toggle in the editor: its label at the start of the row, its switch at
/// the end.
fn toggle_row(
    id: &'static str,
    label: impl Into<SharedString>,
    checked: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let label = label.into();
    let theme = *cx.theme();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .min_w_0()
                .text_size(theme.text(Text::Body))
                .text_color(theme.foreground)
                .child(label.clone()),
        )
        .child(Switch::new(id, checked).name(label).on_click(on_click))
        .into_any_element()
}
