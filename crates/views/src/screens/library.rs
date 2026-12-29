//! The Library screen: the signed-in user's anime or manga collection
//! as a status-tabbed page with a cover grid and a sortable table, an editor for
//! one list entry, and the honest loading/failed/empty states around them.
//!
//! The screen holds no collection data of its own: it reads everything through
//! the [`Library`] entity of the kind it shows — one per media kind, swapped by
//! `show` — drives edits through [`EntryEdit`], and mirrors only presentation
//! state (the open tab, the open editor). Saves are the library's business;
//! the screen only toasts a failure the library reports.

mod editor;

use std::cmp::Ordering;
use std::rc::Rc;

use gpui::FocusHandle;
use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, Focusable, FontWeight, Global, IntoElement,
    Pixels, Point, Render, ScrollEvent, ScrollHandle, SharedString, WeakEntity, Window, div, px,
    relative,
};
use input::{LIBRARY_CONTEXT, NextLibraryStatus, PreviousLibraryStatus, ToggleLibraryView};
use router::{Destination, LibraryTab, MediaKind, navigate};
use state::{
    EntryEdit, Library, LibraryEvent, LibraryFilter, LibrarySort, LibraryState, LibraryViewMode,
    MediaId, MediaListEntry, MediaListStatus, Network, Session, SortOrder,
};
use ui::{
    ActiveTheme as _, Artwork, Button, Cell, Checkbox, ColumnSpec, DatePicker, Deck, Field, Form,
    IconButton, Input, LEADING, Label, Menu, MenuItem, MiddleScrolling as _, Modal, ModalFocus,
    Notice, Picker, Popovers, Popup, Scrollbar, Scroller, Sort, Sorting, Switch, TabBar,
    TableDelegate, TableEvent, TableSource, TableState, Text, Vacancy, Viewport, Width, rank,
    table, tabular,
};

use crate::chrome::{Chrome, ToastStack, toasts::ToastRequest};
use crate::shared::context_menu;
use crate::shared::media_card::{self, MediaCard};
use crate::shared::status::Status;
use crate::shells::shell_context;

use super::library_filter;

use editor::Editing;

/// How wide the library search field may grow before the controls follow it.
const SEARCH_WIDTH: Pixels = px(400.);

// ---------------------------------------------------------------------------
// Vocabulary the wire types need from the view side
// ---------------------------------------------------------------------------

/// The library's wire filter for a tab.
fn filter_of(tab: LibraryTab) -> MediaListStatus {
    match tab {
        LibraryTab::Current => MediaListStatus::Current,
        LibraryTab::Planning => MediaListStatus::Planning,
        LibraryTab::Completed => MediaListStatus::Completed,
        LibraryTab::Paused => MediaListStatus::Paused,
        LibraryTab::Dropped => MediaListStatus::Dropped,
        LibraryTab::Repeating => MediaListStatus::Repeating,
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

/// The display title of an entry's media, or `None` without media fields,
/// titled in the account's chosen language.
fn title_of(entry: &MediaListEntry, cx: &App) -> Option<String> {
    let media = entry.media.as_ref()?;
    state::display_title(&media.title, state::title_language(cx))
}

/// The cover address of an entry's media, best size first.
fn cover_of(entry: &MediaListEntry) -> Option<SharedString> {
    let cover = &entry.media.as_ref()?.cover_image;
    cover
        .extra_large
        .as_deref()
        .or(cover.large.as_deref())
        .or(cover.medium.as_deref())
        .map(SharedString::from)
}

/// The length the progress counts against for a kind.
fn total_of(entry: &MediaListEntry, kind: MediaKind) -> Option<u32> {
    let media = entry.media.as_ref()?;
    match kind {
        MediaKind::Anime => media.episodes,
        MediaKind::Manga => media.chapters,
    }
}

/// Maps a wire order to the table's order vocabulary.
fn ui_order(order: SortOrder) -> Sort {
    match order {
        SortOrder::Ascending => Sort::Ascending,
        SortOrder::Descending => Sort::Descending,
    }
}

/// Maps a table order to a wire order.
fn state_order(order: Sort) -> SortOrder {
    match order {
        Sort::Ascending => SortOrder::Ascending,
        Sort::Descending => SortOrder::Descending,
    }
}

/// The state-side kind a router kind names: the two enums mirror each other,
/// and the state's libraries are keyed by its own. Shared with the Explore
/// screen.
pub(crate) fn state_kind(kind: MediaKind) -> state::MediaKind {
    match kind {
        MediaKind::Anime => state::MediaKind::Anime,
        MediaKind::Manga => state::MediaKind::Manga,
    }
}

// ---------------------------------------------------------------------------
// The table source
// ---------------------------------------------------------------------------

/// The columns of the library table, in head order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Cover,
    Title,
    Progress,
    Score,
    Updated,
}

/// The column widths the plan fixes, named once here so the resolve step's own
/// chrome arithmetic stays in `ui`.
const PROGRESS_WIDTH: Pixels = px(110.);
const SCORE_WIDTH: Pixels = px(64.);
const UPDATED_WIDTH: Pixels = px(112.);

/// The columns of the library table, in head order: the tab is the status, so
/// the table never repeats it as a column.
const LIBRARY_COLUMNS: [ColumnSpec<Column>; 5] = [
    ColumnSpec::artwork(Column::Cover),
    ColumnSpec {
        key: "title",
        header: "Title",
        width: Width::Fill(0.55),
        ..ColumnSpec::filling(Column::Title)
    },
    ColumnSpec {
        key: "progress",
        header: "Progress",
        align: gpui::TextAlign::Right,
        width: Width::Fixed(PROGRESS_WIDTH),
        rank: rank::USEFUL,
        ..ColumnSpec::filling(Column::Progress)
    },
    ColumnSpec {
        key: "score",
        header: "Score",
        align: gpui::TextAlign::Right,
        width: Width::Fixed(SCORE_WIDTH),
        rank: rank::USEFUL,
        ..ColumnSpec::filling(Column::Score)
    },
    ColumnSpec {
        key: "updated",
        header: "Updated",
        width: Width::Fixed(UPDATED_WIDTH),
        rank: rank::SPARE,
        optional: true,
        folds: true,
        ..ColumnSpec::filling(Column::Updated)
    },
];

/// The library's sort column for a table field; the cover and title sort by title.
fn sort_of(field: Column) -> LibrarySort {
    match field {
        Column::Updated => LibrarySort::Updated,
        Column::Progress => LibrarySort::Progress,
        Column::Score => LibrarySort::Score,
        Column::Cover | Column::Title => LibrarySort::Title,
    }
}

/// Feeds the library table from the [`Library`] entity. The source names the
/// tab's filter; the view rebuilds the table whenever the library changes.
struct LibrarySource {
    library: Entity<Library>,
    kind: MediaKind,
    status: MediaListStatus,
    toasts: Entity<ToastStack>,
}

impl LibrarySource {
    /// The entry a source row shows, or `None` out of range.
    fn entry<'a>(&self, row: usize, cx: &'a App) -> Option<&'a MediaListEntry> {
        self.library.read(cx).shown_entry_at(Some(self.status), row)
    }

    /// The title text of a row, for the title cell and the row's name.
    fn title(&self, row: usize, cx: &App) -> SharedString {
        self.entry(row, cx)
            .and_then(|entry| title_of(entry, cx))
            .map(SharedString::from)
            .unwrap_or_else(|| "Unknown".into())
    }
}

impl TableSource for LibrarySource {
    type Field = Column;

    fn columns(&self) -> &'static [ColumnSpec<Column>] {
        &LIBRARY_COLUMNS
    }

    fn rows(&self, cx: &App) -> usize {
        self.library.read(cx).shown_len(Some(self.status))
    }

    fn is_loading(&self, cx: &App) -> bool {
        self.library.read(cx).is_loading()
    }

    fn picking(&self) -> bool {
        true
    }

    fn cell(&self, cell: Cell<Column>, cx: &mut App) -> AnyElement {
        let Some(entry) = self.entry(cell.row, cx) else {
            return cell.frame().into_any_element();
        };
        match cell.field {
            Column::Cover => {
                let theme = *cx.theme();
                cell.middle()
                    .child(
                        Artwork::new(cover_of(entry))
                            .id(("library-cover", cell.row))
                            .size(cell.width.min(theme.metrics.table_thumb))
                            .corner_radius(theme.radius)
                            .fallback(icons::path(match self.kind {
                                MediaKind::Anime => "icons/tv.svg",
                                MediaKind::Manga => "icons/library-big.svg",
                            })),
                    )
                    .into_any_element()
            }
            Column::Title => cell
                .frame()
                .child(div().min_w_0().child(self.title(cell.row, cx)))
                .into_any_element(),
            Column::Progress => {
                let theme = *cx.theme();
                let pad = theme.metrics.pad;
                let total = total_of(entry, self.kind);
                let known = total.filter(|total| *total > 0);
                let complete = known.is_some_and(|total| entry.progress >= total);
                let said: SharedString = match known {
                    Some(total) => SharedString::from(format!("{} / {}", entry.progress, total)),
                    None => SharedString::from(entry.progress.to_string()),
                };
                let library = self.library.clone();
                let kind = self.kind;
                let media_id = entry.media_id;
                let on_step: media_card::Step = Rc::new(move |_, _, cx| {
                    cx.stop_propagation();
                    library.update(cx, |library, cx| {
                        let Some(entry) = library.entry(media_id) else {
                            return;
                        };
                        let progress = entry.progress;
                        let score = entry.score;
                        let total = total_of(entry, kind).filter(|total| *total > 0);
                        let next = match total {
                            Some(total) => (progress + 1).min(total),
                            None => progress + 1,
                        };
                        if next == progress {
                            return;
                        }
                        let edit = EntryEdit {
                            progress: Some(next),
                            score,
                            ..Default::default()
                        };
                        library.save_entry(media_id, edit, cx);
                    });
                });
                let step = media_card::step_control(
                    ("library-progress-step", cell.row),
                    &theme,
                    complete,
                    Some(on_step),
                );
                cell.middle()
                    .justify_end()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(pad / 2.)
                            .min_w_0()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_features(tabular())
                                    .child(said),
                            )
                            .when_some(step, |row, step| row.child(step)),
                    )
                    .into_any_element()
            }
            Column::Score => {
                let said = entry
                    .score
                    .map(|score| {
                        SharedString::from(state::score_label(state::score_format(cx), score))
                    })
                    .unwrap_or_else(|| SharedString::from("—"));
                cell.frame().child(said).into_any_element()
            }
            Column::Updated => cell
                .frame()
                .child(updated_label(entry.server_updated_at))
                .into_any_element(),
        }
    }

    fn compare(&self, field: Column, a: usize, b: usize, cx: &App) -> Ordering {
        let library = self.library.read(cx);
        match (
            library.shown_entry_at(Some(self.status), a),
            library.shown_entry_at(Some(self.status), b),
        ) {
            (Some(a), Some(b)) => state::compare(sort_of(field), SortOrder::Ascending, a, b),
            // A row out of range keeps its index order, like the default.
            _ => a.cmp(&b),
        }
    }

    fn name(&self, row: usize, cx: &App) -> Option<SharedString> {
        Some(self.title(row, cx))
    }

    /// The menu of the one row a right click picked. A selection of several rows
    /// has no single entry to act on, so it opens none.
    fn context_menu(&self, rows: &[usize], _visible: &[Column], cx: &App) -> Option<Menu> {
        let [row] = rows else {
            return None;
        };
        let entry = self.entry(*row, cx)?;
        Some(context_menu::library_menu(
            entry,
            self.title(*row, cx),
            self.toasts.clone(),
        ))
    }
}

/// How long ago an entry was last touched, in words. Older than a day reads as
/// its month and year, which is all the 112 px column promises.
fn updated_label(updated: Option<u64>) -> SharedString {
    let Some(updated) = updated else {
        return SharedString::from("—");
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default();
    let elapsed = now.saturating_sub(updated);
    if elapsed < 60 {
        return "Just now".into();
    }
    if elapsed < 3_600 {
        let count = ((elapsed / 60) as i64).max(2);
        return SharedString::from(format!("{count} minutes ago"));
    }
    if elapsed < 86_400 {
        let hours = elapsed / 3_600;
        return SharedString::from(format!("{hours}h 0m"));
    }

    // Howard Hinnant's civil_from_days, so a plain unix stamp reads as a date
    // without dragging a date library into the views crate.
    let days = (updated / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 {
        era * 400 + yoe + 1
    } else {
        era * 400 + yoe
    };

    SharedString::from(format!("{} {year}", month_name(month)))
}

/// The short English month name, `Jan` through `Dec`.
fn month_name(month: i64) -> &'static str {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    MONTHS[(month as usize).clamp(1, 12) - 1]
}

// ---------------------------------------------------------------------------
// The editor
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// The screen
// ---------------------------------------------------------------------------

/// The gap between grid cards, in both columns and rows: two steps of the page
/// padding so cards read apart without breaking the deck's rhythm.
fn grid_gap(pad: Pixels) -> Pixels {
    pad * 2.
}

/// How wide the content column is: the page, less the side padding the chrome
/// asks for, kept at a sane minimum for narrow windows.
fn content_width(window: &mut Window, cx: &App) -> Pixels {
    let theme = *cx.theme();
    (Chrome::page(window, cx) - theme.metrics.inset * 2.).max(theme.metrics.poster * 2.)
}

/// The screen the shell holds, reachable by the harness through
/// [`LibraryView::global`].
struct Registered(Entity<LibraryView>);

impl Global for Registered {}

/// The Library screen for one media kind. The shell builds it once; the router
/// lands on it for every `Destination::Library`, and `show` swaps the screen
/// onto the kind's own library entity.
pub struct LibraryView {
    library: Entity<Library>,
    toasts: Entity<ToastStack>,
    kind: MediaKind,
    /// The status tab the page shows, kept in step with the destination.
    tab: LibraryTab,
    popovers: Popovers,
    grid_bar: Entity<Scrollbar>,
    table_bar: Entity<Scrollbar>,
    /// The library search field; its text follows the active kind's query.
    search: Entity<Input>,
    table: Entity<TableState<LibrarySource>>,
    editing: Option<Editing>,
    editor_focus: ModalFocus,
    /// The filter the open filter dialog edits. It reaches the library only on Apply.
    filter_draft: Option<LibraryFilter>,
    filter_focus: ModalFocus,
    /// The card whose context menu is open, and where the right click put it.
    card_menu: Option<(MediaId, Point<Pixels>)>,
    focus: FocusHandle,
}

impl Focusable for LibraryView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl LibraryView {
    /// Builds the screen over the running app's anime library, registering it
    /// as the crate's one library screen so the shell and the harness reach it.
    pub fn new(toasts: Entity<ToastStack>, cx: &mut Context<Self>) -> Self {
        let library = Library::for_kind(cx, state::MediaKind::Anime);
        let kind = MediaKind::Anime;
        let me = cx.entity_id();
        let grid_bar = cx.new(|_| Scrollbar::new(ScrollHandle::new()).watching(me));
        let table_bar = cx.new(|_| Scrollbar::new(ScrollHandle::new()).watching(me));
        let search = cx.new(|cx| {
            Input::new("Search library", cx)
                .name("Search")
                .icon(icons::path("icons/search.svg"))
                .clearable()
                .compact()
        });

        let tab = LibraryTab::Current;
        let source = LibrarySource {
            library: library.clone(),
            kind,
            status: filter_of(tab),
            toasts: toasts.clone(),
        };
        let initial_width = cx.theme().metrics.page;
        let initial_sort = library.read(cx).order();
        let delegate = TableDelegate::new(source, initial_width, cx).with_sort(
            Column::Updated,
            ui_order(initial_sort),
            cx,
        );
        let table = cx.new(|cx| TableState::new(delegate, cx).follow(&table_bar, cx));

        // Both kinds' libraries drive the page: the one on screen is
        // `self.library`, swapped by `show`, and a notification from either
        // re-syncs the table against it. A save failure is toasted whichever
        // kind's library raised it — a save opened on one page can still be
        // in flight when the listener navigates to the other.
        for library in [
            Library::for_kind(cx, state::MediaKind::Anime),
            Library::for_kind(cx, state::MediaKind::Manga),
        ] {
            cx.observe(&library, |this, _, cx| {
                this.sync_table(cx);
                this.sync_search_input(cx);
                cx.notify();
            })
            .detach();
            cx.subscribe(&library, |this, _, event: &LibraryEvent, cx| match event {
                LibraryEvent::Saved { .. } => {}
                LibraryEvent::SaveFailed { id, reason } => {
                    let reason = reason.clone();
                    this.toasts.update(cx, |stack, cx| {
                        stack.push(
                            ToastRequest::new("The change did not save")
                                .detail(reason)
                                .icon(icons::path("icons/circle-alert.svg"))
                                .tint(cx.theme().status_error),
                            cx,
                        );
                    });
                    log::warn!(
                        "the library editor reported a failed save for media {}",
                        id.get()
                    );
                }
            })
            .detach();
        }
        // Typing in the search field writes its text into the active kind's
        // library, whose notification re-lays out the table and grid. Programmatic
        // text changes (a kind swap, a cleared query) leave the two equal and stop
        // here instead of looping.
        cx.observe(&search, |this, input, cx| {
            let text = input.read(cx).text().to_owned();
            if this.library.read(cx).search() != text {
                this.library
                    .update(cx, |library, cx| library.set_search(text, cx));
            }
        })
        .detach();
        // The offline banner follows the whole app's connectivity.
        let network = Network::global(cx);
        cx.observe(&network, |_, _, cx| cx.notify()).detach();
        // The score format and the title language come from the signed-in
        // viewer; an account-options save notifies the session, and the
        // page re-renders its cells with the new preference.
        let session = Session::global(cx);
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        // The page margins the chrome publishes move the grid's column count.
        let chrome = Chrome::entity(cx);
        cx.observe(&chrome, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&table, |this, _, event: &TableEvent, cx| match event {
            TableEvent::Activated(display) | TableEvent::DoubleClicked(display) => {
                if let Some(media) = this.media_at_row(*display, cx) {
                    this.begin_edit(media, cx);
                }
            }
            TableEvent::SortChanged => this.sync_sort_from_table(cx),
            _ => {}
        })
        .detach();

        cx.set_global(Registered(cx.entity()));
        Self {
            library,
            toasts,
            kind,
            tab,
            popovers: Popovers::default(),
            grid_bar,
            table_bar,
            search,
            table,
            editing: None,
            editor_focus: ModalFocus::new(cx),
            filter_draft: None,
            filter_focus: ModalFocus::new(cx),
            card_menu: None,
            focus: cx.focus_handle(),
        }
    }

    /// The library screen the shell built.
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<Registered>().0.clone()
    }

    /// The toast stack the screen reports through, for the harness.
    pub fn toasts(&self) -> &Entity<ToastStack> {
        &self.toasts
    }

    /// Whether the entry editor holds an entry open.
    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    /// The progress field of the open editor, for the harness.
    pub fn editing_progress(&self) -> Option<Entity<Input>> {
        self.editing
            .as_ref()
            .map(|editing| editing.progress.clone())
    }

    /// The sort the table currently shows, as the library names it. The two
    /// follow each other through `sync_table` and the header clicks.
    pub fn table_sorting(&self, cx: &App) -> Option<(LibrarySort, SortOrder)> {
        let sorting = self.table.read(cx).delegate().sorting()?;
        Some((
            LibrarySort::from_column(&sorting.column)?,
            state_order(sorting.order),
        ))
    }

    /// The wire filter of the tab on screen.
    fn status_filter(&self) -> MediaListStatus {
        filter_of(self.tab)
    }

    /// The media id of the table's displayed row, or `None` out of range.
    fn media_at_row(&self, display: usize, cx: &App) -> Option<MediaId> {
        let row = self.table.read(cx).delegate().row(display);
        self.library
            .read(cx)
            .shown_entry_at(Some(self.status_filter()), row)
            .map(|entry| entry.media_id)
    }

    // ------------------------------------------------------------ routing

    /// Shows `destination`: the kind's identity and the tab it names. A
    /// different kind swaps the screen onto that kind's library entity — the
    /// observers already watch both — re-lays the table out from it, and
    /// returns the scroll to the top like a fresh page. A tab change lays the
    /// table out again for its new filter and columns.
    pub fn show(&mut self, destination: &Destination, cx: &mut Context<Self>) {
        let Destination::Library(kind, tab) = destination else {
            return;
        };
        let library = Library::for_kind(cx, state_kind(*kind));
        let fresh = library != self.library;
        self.kind = *kind;
        self.library = library;
        self.sync_search_input(cx);
        if self.tab != *tab || fresh {
            self.tab = *tab;
            self.sync_table(cx);
        }
        if fresh {
            // A different kind is a first landing on its page: neither the
            // grid nor the table keeps the scroll the other page stood at.
            self.grid_bar.update(cx, |bar, _| bar.place(Pixels::ZERO));
            self.table_bar.update(cx, |bar, _| bar.place(Pixels::ZERO));
        }
        cx.notify();
    }

    /// Closes the editor without saving, for navigation away from the page.
    /// No window reaches here, so the modal's saved focus is dropped rather
    /// than restored.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.card_menu = None;
        if self.editing.take().is_some() {
            self.editor_focus.clear();
            cx.notify();
        }
        if self.filter_draft.take().is_some() {
            self.filter_focus.clear();
            cx.notify();
        }
    }

    // ------------------------------------------------------------ menus

    /// Opens the context menu of the card for `media_id`, where its right click
    /// put it.
    pub fn open_card_menu(&mut self, media_id: MediaId, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.card_menu = Some((media_id, at));
        cx.notify();
    }

    /// The open card's context menu as a popup over the page, or `None` when no
    /// card's menu is open or its entry has left the library.
    fn card_menu_popup(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (media_id, at) = self.card_menu?;
        let library = self.library.read(cx);
        let entry = library.entry(media_id)?;
        let title = title_of(entry, cx)
            .map(SharedString::from)
            .unwrap_or_else(|| "Unknown".into());
        let menu = context_menu::library_menu(entry, title, self.toasts.clone());
        Some(
            Popup::new(at, menu)
                .on_close(cx.listener(|this, _, _, cx| {
                    this.card_menu = None;
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    // ------------------------------------------------------------ editing

    /// Opens the editor for the entry of `media_id`, without touching the
    /// focus — for callers that have no window, such as the table's own
    /// events. The modal takes the focus as it first renders.
    pub fn begin_edit(&mut self, media_id: MediaId, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return;
        }
        let Some(entry) = self.library.read(cx).entry(media_id).cloned() else {
            return;
        };
        let list_names = self.library.read(cx).custom_list_names(cx);
        self.editing = Some(Editing::new(
            media_id,
            &entry,
            self.kind,
            list_names,
            &self.popovers,
            cx,
        ));
        cx.notify();
    }

    /// Opens the editor for the entry of `media_id` and takes the focus for it
    /// at once — for the grid's card clicks, which carry the window.
    pub fn edit_entry(&mut self, media_id: MediaId, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_none() {
            self.begin_edit(media_id, cx);
            self.editor_focus.enter(window, cx);
        }
    }

    /// Commits the open editor: reads the drafts, closes the editor, and hands
    /// the edit to the library, which applies it optimistically and reverts it
    /// if the save fails. The first field that does not read marks itself
    /// invalid and stops the commit; a fixed field is unmarked on the next try.
    pub fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.as_ref() else {
            return;
        };
        let media_id = editing.media_id;
        for input in editing.inputs() {
            input.update(cx, |input, cx| input.set_invalid(false, cx));
        }
        let edit = match editing.draft(cx) {
            Ok(edit) => edit,
            Err(input) => {
                input.update(cx, |input, cx| input.set_invalid(true, cx));
                return;
            }
        };

        self.editor_focus.release(window, cx);
        self.editing = None;
        cx.notify();
        self.library
            .update(cx, |library, cx| library.save_entry(media_id, edit, cx));
    }

    /// Applies `change` to the open editor's drafts and redraws the modal.
    fn edit_draft(&mut self, change: impl FnOnce(&mut Editing), cx: &mut Context<Self>) {
        if let Some(editing) = self.editing.as_mut() {
            change(editing);
        }
        cx.notify();
    }

    /// Empties the start date, or the finish date when `finished` is set.
    fn clear_date(&mut self, finished: bool, cx: &mut Context<Self>) {
        if let Some(editing) = self.editing.as_ref() {
            let dates = match finished {
                true => &editing.finished,
                false => &editing.started,
            };
            dates.update(cx, |picker, cx| picker.clear(cx));
        }
        cx.notify();
    }

    /// Closes the editor without saving, handing the focus back after the
    /// frame — for Escape, the backdrop and the Cancel answer.
    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            self.editor_focus.leave(window, cx);
            cx.notify();
        }
    }

    // ------------------------------------------------------------ filtering

    /// Opens the filter dialog over a draft of the library's filter. Nothing
    /// reaches the library until Apply.
    pub fn open_filter(&mut self, cx: &mut Context<Self>) {
        if self.filter_draft.is_none() {
            self.filter_draft = Some(self.library.read(cx).filter().clone());
            cx.notify();
        }
    }

    /// The filter dialog while its draft is open, built from the draft and the
    /// choices the loaded collection offers.
    fn filter_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Modal> {
        let draft = self.filter_draft.clone()?;
        self.filter_focus.enter(window, cx);
        let options = self.library.read(cx).filter_options(cx);
        Some(library_filter::dialog(
            &draft,
            &options,
            self.filter_focus.handle(),
            &self.popovers,
            cx,
        ))
    }

    /// Applies `change` to the filter draft and redraws the dialog.
    pub fn edit_filter(&mut self, change: impl Fn(&mut LibraryFilter), cx: &mut Context<Self>) {
        if let Some(draft) = self.filter_draft.as_mut() {
            change(draft);
        }
        cx.notify();
    }

    /// Discards the filter draft, handing the focus back after the frame: for
    /// Cancel, Escape and the backdrop.
    pub(super) fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_draft.take().is_some() {
            self.filter_focus.leave(window, cx);
            cx.notify();
        }
    }

    /// Commits the filter draft to the library, which re-lays the page out from
    /// the entries it already holds, then closes the dialog.
    pub fn apply_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.filter_draft.take() else {
            return;
        };
        self.library
            .update(cx, |library, cx| library.set_filter(draft, cx));
        self.filter_focus.leave(window, cx);
        cx.notify();
    }

    /// Steps the progress field by one entry, clamped to what is known.
    fn step_progress(&mut self, step: i32, cx: &mut Context<Self>) {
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
    fn step_volumes(&mut self, step: i32, cx: &mut Context<Self>) {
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

    // ------------------------------------------------------------ actions

    /// Walks one tab over, wrapping at the ends, and lands there through the
    /// router so the history records it like a click on the sub-nav does.
    fn step_tab(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = LibraryTab::ALL.len();
        let index = LibraryTab::ALL
            .iter()
            .position(|tab| *tab == self.tab)
            .unwrap_or(0) as isize;
        let next = (index + step).rem_euclid(count as isize) as usize;
        let tab = LibraryTab::ALL[next];
        if self.tab != tab {
            navigate(Destination::Library(self.kind, tab), cx);
        }
    }

    /// Switches between the grid and the table. Going to the table takes the
    /// focus there, so the row keys keep working after the switch.
    fn toggle_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.library.read(cx).view() {
            LibraryViewMode::Grid => LibraryViewMode::Table,
            LibraryViewMode::Table => LibraryViewMode::Grid,
        };
        self.library
            .update(cx, |library, cx| library.set_view(next, cx));
        if next == LibraryViewMode::Table {
            let table = self.table.read(cx).focus_handle(cx);
            window.focus(&table, cx);
        }
        cx.notify();
    }

    // ------------------------------------------------------- table syncing

    /// Keeps the search field showing the active kind's query: a kind swap
    /// shows that library's own stored search, and a query cleared elsewhere
    /// empties the field. Equal text is left untouched, so the field's observer
    /// never bounces the write back.
    fn sync_search_input(&self, cx: &mut Context<Self>) {
        let wanted = self.library.read(cx).search().to_owned();
        if self.search.read(cx).text() != wanted.as_str() {
            self.search
                .update(cx, |input, cx| input.set_text(wanted, cx));
        }
    }

    /// Lays the table out again after the library moved: the tab's filter, the
    /// row count and the sort the library holds, pushed into the table only
    /// when they differ, so a header click never loops back into the library.
    /// A kind swap re-points the source at that kind's entity first.
    fn sync_table(&mut self, cx: &mut Context<Self>) {
        let status = self.status_filter();
        let library = self.library.clone();
        let kind = self.kind;
        let sorting = {
            let library = self.library.read(cx);
            Sorting {
                column: library.sort().column().to_owned(),
                order: ui_order(library.order()),
            }
        };
        self.table.update(cx, |table, cx| {
            let source = table.delegate_mut().source_mut();
            source.library = library;
            source.kind = kind;
            source.status = status;
            if table.delegate().sorting().as_ref() != Some(&sorting) {
                table.delegate_mut().set_sorting(Some(sorting), cx);
            }
            table.rebuild(cx);
        });
    }

    /// Maps a header click back into the library's sort. An unsorted table
    /// leaves the library's sort alone; it comes back on the next data change.
    fn sync_sort_from_table(&mut self, cx: &mut Context<Self>) {
        let Some(sorting) = self.table.read(cx).delegate().sorting() else {
            return;
        };
        let Some(sort) = LibrarySort::from_column(&sorting.column) else {
            return;
        };
        self.library.update(cx, |library, cx| {
            library.set_sorting(sort, state_order(sorting.order), cx)
        });
    }

    /// Keeps the table's viewport and width current with the region it sits in.
    fn sync_table_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let top = self.table_bar.read(cx).offset();
        let viewport = Viewport::measured(top, self.table_bar.read(cx).viewport(), window);
        let width = content_width(window, cx);
        self.table.update(cx, |table, cx| {
            table.set_viewport(viewport);
            table.delegate_mut().set_width(width, cx);
        });
    }

    // ------------------------------------------------------------ pieces

    /// The page header: the kind's title as a display heading over a second
    /// row of controls, with the search field leftmost and the status, filter,
    /// sort, reload and view controls trailing to its end.
    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let (sort, view_mode, loading) = {
            let library = self.library.read(cx);
            (library.sort(), library.view(), library.is_loading())
        };
        let status = self.status_filter();

        let title = match self.kind {
            MediaKind::Anime => "Anime Library",
            MediaKind::Manga => "Manga Library",
        };
        let status_label = format!(
            "{} · {}",
            self.tab.name_on(self.kind),
            self.library.read(cx).count(status)
        );
        let status_menu = {
            let current = self.tab;
            let kind = self.kind;
            let library = self.library.read(cx);
            let items = LibraryTab::ALL.into_iter().enumerate().map(|(index, tab)| {
                let count = library.count(filter_of(tab));
                let name = tab.name_on(kind);
                let label = format!("{name} · {count}");
                MenuItem::new(("library-status", index), label)
                    .checked(tab == current)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        navigate(Destination::Library(kind, tab), cx);
                    }))
            });
            Picker::new("library-status", &self.popovers, status_label)
                .name("Library")
                .items(items)
        };
        let sort_menu = {
            let current = sort;
            Picker::new("library-sort", &self.popovers, current.name())
                .name("Sort")
                .items(
                    LibrarySort::CHOICES
                        .into_iter()
                        .enumerate()
                        .map(|(index, option)| {
                            let said = option.name();
                            MenuItem::new(("library-sort", index), said)
                                .checked(option == current)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.library
                                        .update(cx, |library, cx| library.set_sort(option, cx));
                                }))
                        }),
                )
        };
        let view_bar = TabBar::new("library-view-mode")
            .h(theme.metrics.control_small)
            .p_0()
            .border_0()
            .items([
                Button::new(("library-view-mode", 0usize))
                    .icon(icons::path("icons/layout-grid.svg"))
                    .small()
                    .ghost()
                    .selected(view_mode == LibraryViewMode::Grid)
                    .tooltip("Grid")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.library.update(cx, |library, cx| {
                            library.set_view(LibraryViewMode::Grid, cx)
                        });
                    })),
                Button::new(("library-view-mode", 1usize))
                    .icon(icons::path("icons/list.svg"))
                    .small()
                    .ghost()
                    .selected(view_mode == LibraryViewMode::Table)
                    .tooltip("List")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.library.update(cx, |library, cx| {
                            library.set_view(LibraryViewMode::Table, cx)
                        });
                    })),
            ]);
        let reload = Button::new("library-reload")
            .small()
            .outline()
            .icon(icons::path("icons/refresh-cw.svg"))
            .label("Reload")
            .name("Reload")
            .disabled(loading)
            .on_click(cx.listener(|this, _, _, cx| {
                this.library.update(cx, |library, cx| library.load(cx));
            }));

        let filter_control = library_filter::control(
            &self.library,
            cx.listener(|this, _: &ClickEvent, _, cx| this.open_filter(cx)),
            cx,
        );

        let actions = div()
            .flex()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(theme.metrics.pad * 1.5)
            .child(status_menu)
            .child(filter_control)
            .child(sort_menu)
            .child(reload)
            .child(view_bar);

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .min_w_0()
            .gap(theme.metrics.pad * 2.)
            .child(
                Label::new(title)
                    .heading("library-title", 1)
                    .text_size(theme.text(Text::Display))
                    .line_height(relative(LEADING))
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0()
                    .truncate(),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.metrics.pad * 2.)
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .max_w(SEARCH_WIDTH)
                            .min_w(theme.metrics.control * 7.)
                            .child(self.search.clone()),
                    )
                    // The search stays left; the actions ride the row's end.
                    .child(div().flex_1())
                    .child(actions),
            )
            // The gap every page keeps under its header.
            .child(div().h(theme.metrics.pad * 3.))
            .into_any_element()
    }

    /// The cover grid: a centred deck of poster-tall rows, as many cards to a
    /// row as the content width fits, through a scrolling region with fade bands.
    fn grid(&self, content_w: Pixels, row_h: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let poster = theme.metrics.poster;
        let gap = grid_gap(theme.metrics.pad);
        let columns = (((content_w + gap) / (poster + gap)).floor().max(1.)) as usize;
        let grid_w = poster * columns as f32 + gap * columns.saturating_sub(1) as f32;
        let filter = self.status_filter();
        let count = self.library.read(cx).shown_len(Some(filter));
        let rows = count.div_ceil(columns);
        let library = self.library.clone();
        let kind = self.kind;
        let weak: WeakEntity<LibraryView> = cx.entity().downgrade();

        let deck = Deck::new("library-grid")
            .w(grid_w)
            .rows((0..rows).map(|_| row_h))
            .gap(gap)
            .hold_items((0..rows).map(|row| row * columns))
            .draw(move |row, _window, cx| {
                let start = row * columns;
                let end = (start + columns).min(count);
                div()
                    .flex()
                    .flex_none()
                    .w_full()
                    .gap(gap)
                    .children((start..end).map(|index| {
                        let entry = library.read(cx).shown_entry_at(Some(filter), index);
                        let mut card = MediaCard::new(
                            ("library-card", index),
                            kind,
                            entry
                                .and_then(|entry| title_of(entry, cx))
                                .map(SharedString::from)
                                .unwrap_or_else(|| "Unknown".into()),
                        )
                        .width(poster)
                        .cover(entry.and_then(cover_of))
                        .progress(
                            entry.map_or(0, |entry| entry.progress),
                            entry.and_then(|entry| total_of(entry, kind)),
                        );
                        if let (Some(entry), Some(view)) = (entry, weak.upgrade()) {
                            let media_id = entry.media_id;
                            let step = weak.clone();
                            let menu = weak.clone();
                            card = card
                                .on_open(move |_, window, cx| {
                                    view.update(cx, |view, cx| {
                                        view.edit_entry(media_id, window, cx)
                                    });
                                })
                                .on_step(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let Some(view) = step.upgrade() else {
                                        return;
                                    };
                                    view.update(cx, |view, cx| {
                                        let (progress, total, score) = {
                                            let library = view.library.read(cx);
                                            let Some(entry) = library.entry(media_id) else {
                                                return;
                                            };
                                            (
                                                entry.progress,
                                                total_of(entry, kind).filter(|total| *total > 0),
                                                entry.score,
                                            )
                                        };
                                        let next = match total {
                                            Some(total) => (progress + 1).min(total),
                                            None => progress + 1,
                                        };
                                        if next == progress {
                                            return;
                                        }
                                        let edit = EntryEdit {
                                            progress: Some(next),
                                            score,
                                            ..Default::default()
                                        };
                                        view.library.update(cx, |library, cx| {
                                            library.save_entry(media_id, edit, cx)
                                        });
                                    });
                                })
                                .on_menu(move |event, _, cx| {
                                    let Some(view) = menu.upgrade() else {
                                        return;
                                    };
                                    view.update(cx, |view, cx| {
                                        view.open_card_menu(media_id, event.position, cx)
                                    });
                                });
                        }
                        card
                    }))
                    .into_any_element()
            });

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                Scroller::new("library-grid-region", &self.grid_bar)
                    .h_full()
                    .hold()
                    .fade_scrolled(theme.metrics.inset)
                    .fade_remaining(theme.metrics.inset)
                    .child(div().flex().w_full().child(deck)),
            )
            .into_any_element()
    }

    /// The table: a fixed-height region the table fills, its head pinning to
    /// the top and its scrollbar floating at the edge.
    fn table_region(&self, cx: &Context<Self>) -> AnyElement {
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .middle_scroll(&self.table_bar)
            .child(
                div()
                    .id("library-table-region")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(self.table_bar.read(cx).scroll())
                    .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                        this.table_bar
                            .update(cx, |bar, bar_cx| bar.heard(event, window, bar_cx));
                        cx.notify();
                    }))
                    .child(table(&self.table)),
            )
            .child(self.table_bar.clone())
            .into_any_element()
    }

    /// Skeleton cards for a grid still loading, laid out like the grid will be.
    fn grid_skeleton(&self, content_w: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let poster = theme.metrics.poster;
        let gap = grid_gap(theme.metrics.pad);
        let columns = (((content_w + gap) / (poster + gap)).floor().max(1.)) as usize;
        let grid_w = poster * columns as f32 + gap * columns.saturating_sub(1) as f32;
        let kind = self.kind;
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .flex()
                    .content_start()
                    .flex_wrap()
                    .w(grid_w)
                    .gap(gap)
                    .children((0..columns * 3).map(|index| {
                        MediaCard::new(("library-card-loading", index), kind, "")
                            .width(poster)
                            .loading()
                    })),
            )
            .into_any_element()
    }

    /// The vacancy a tab shows with nothing in it: what it is, and the way to
    /// something worth planning.
    fn empty(&self, _cx: &Context<Self>) -> AnyElement {
        let kind = self.kind;
        let name = self.tab.name_on(kind);
        let kind_name = kind.name();
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(
                Vacancy::new(format!("{name} is empty"))
                    .detail(format!("Titles you add to {name} will appear here."))
                    .icon(icons::path(match kind {
                        MediaKind::Anime => "icons/tv.svg",
                        MediaKind::Manga => "icons/library-big.svg",
                    }))
                    .spoken("library-vacancy")
                    .action(
                        Button::new("library-explore")
                            .secondary()
                            .label(format!("Explore {kind_name}"))
                            .on_click(move |_, _, cx| {
                                navigate(Destination::Discover(kind), cx);
                            }),
                    ),
            )
            .into_any_element()
    }

    /// The vacancy a failed load shows, with the reason and a retry.
    fn failure(&self, reason: &str, _cx: &Context<Self>) -> AnyElement {
        let library = self.library.clone();
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(
                Vacancy::new("The library did not load")
                    .detail(reason)
                    .icon(icons::path("icons/wifi-off.svg"))
                    .spoken("library-failed-vacancy")
                    .action(
                        Button::new("library-retry")
                            .secondary()
                            .label("Try again")
                            .on_click(move |_, _, cx| {
                                library.update(cx, |library, cx| library.retry(cx));
                            }),
                    ),
            )
            .into_any_element()
    }

    /// The offline banner, over a ready page whose data may be stale.
    fn offline(&self) -> AnyElement {
        Notice::new(
            "Connection lost",
            "Showing cached content until the connection returns.",
        )
        .icon(icons::path("icons/wifi-off.svg"))
        .spoken("library-offline")
        .into_any_element()
    }

    /// The entry editor as a modal: the status picker, then a form of the
    /// stepped progress, score and repeat fields, the start and finish dates,
    /// the custom lists and the two toggles, with Cancel and Save. Enter
    /// commits and Escape cancels through the modal's form context; Tab walks
    /// the form's fields in order.
    fn editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Modal {
        self.editor_focus.enter(window, cx);
        let Some(editing) = self.editing.as_ref() else {
            // The editor is drawn only while it is open; this cannot run, but
            // it keeps the borrow checker honest about the path.
            return Modal::new("library-editor", SharedString::default());
        };
        let title = editing.title.clone();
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

        let dismiss = cx.listener(|this, _: &ClickEvent, window, cx| {
            this.close_editor(window, cx);
        });
        let clear_started = cx.listener(|this, _: &ClickEvent, _, cx| this.clear_date(false, cx));
        let clear_finished = cx.listener(|this, _: &ClickEvent, _, cx| this.clear_date(true, cx));
        let save = cx.listener(|this, _: &ClickEvent, window, cx| this.commit(window, cx));
        let step_down = cx.listener(|this, _, _, cx| this.step_progress(-1, cx));
        let step_up = cx.listener(|this, _, _, cx| this.step_progress(1, cx));
        let volume_down = cx.listener(|this, _, _, cx| this.step_volumes(-1, cx));
        let volume_up = cx.listener(|this, _, _, cx| this.step_volumes(1, cx));
        // The progress field counts episodes for anime and chapters for manga,
        // which is what the wire's `progress` holds for each kind.
        let progress_label = match self.kind {
            MediaKind::Anime => "Progress",
            MediaKind::Manga => "Chapters",
        };

        let status_items: Vec<MenuItem> = Status::ALL
            .into_iter()
            .enumerate()
            .map(|(index, status)| {
                let said = status.name_on(self.kind);
                let wire = wire_status(status);
                MenuItem::new(("library-editor-status", index), said)
                    .checked(status == current)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(editing) = this.editing.as_mut() {
                            editing.status = wire;
                        }
                        cx.notify();
                    }))
            })
            .collect();
        let status_picker = Picker::plain(
            "library-editor-status",
            &self.popovers,
            current.name_on(self.kind),
        )
        .items(status_items);

        let theme = *cx.theme();
        // The clamps are re-evaluated from the field's CURRENT text every
        // render, so typing "0" disables the minus at once — not only after
        // a step pressed the clamp.
        let current = editing
            .progress
            .read(cx)
            .text()
            .trim()
            .parse::<u32>()
            .unwrap_or(0);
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
        let volume_steps = editing.volumes.as_ref().map(|volumes| {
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
                    .grid_cols(2)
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
                                this.edit_draft(
                                    |editing| {
                                        if let Some(list) = editing.lists.get_mut(index) {
                                            list.checked = !list.checked;
                                        }
                                    },
                                    cx,
                                )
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
                    this.edit_draft(|editing| editing.private = !editing.private, cx)
                }),
                cx,
            ))
            .child(toggle_row(
                "library-editor-hidden",
                "Hidden from status lists",
                hidden,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.edit_draft(|editing| editing.hidden = !editing.hidden, cx)
                }),
                cx,
            ));

        Modal::new("library-editor", format!("Edit {title}"))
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
            .focus(self.editor_focus.handle())
            .on_dismiss(cx.listener(|this, _: &(), window, cx| this.close_editor(window, cx)))
            .on_submit(cx.listener(|this, _: &(), window, cx| this.commit(window, cx)))
    }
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

impl Render for LibraryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let content_w = content_width(window, cx);
        let row_h = media_card::tile_height(theme.metrics.poster, window, cx);
        self.sync_table_layout(window, cx);

        let (state, view_mode) = {
            let library = self.library.read(cx);
            (library.state().clone(), library.view())
        };

        let body = match &state {
            LibraryState::Failed(reason) => self.failure(reason, cx),
            _ => {
                let ready = matches!(state, LibraryState::Ready);
                let status = Some(self.status_filter());
                let total = self.library.read(cx).len(status);
                let shown = self.library.read(cx).shown_len(status);
                if ready && total == 0 {
                    self.empty(cx)
                } else if ready && shown == 0 {
                    library_filter::no_matches(
                        &self.library,
                        self.tab.name_on(self.kind).into(),
                        cx,
                    )
                } else {
                    match view_mode {
                        LibraryViewMode::Grid => match ready {
                            true => self.grid(content_w, row_h, cx),
                            false => self.grid_skeleton(content_w, cx),
                        },
                        LibraryViewMode::Table => self.table_region(cx),
                    }
                }
            }
        };
        let offline = Network::lost(cx) && matches!(state, LibraryState::Ready);
        let editor = self.editing.is_some().then(|| self.editor(window, cx));
        let filter = self.filter_dialog(window, cx);
        let card_menu = self.card_menu_popup(cx);

        let sides = Chrome::sides(theme.metrics.inset, window, cx);
        div()
            .id("library-screen")
            .role(Role::Main)
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .h_full()
            .min_h_0()
            .min_w_0()
            .text_color(theme.foreground)
            .key_context(shell_context(LIBRARY_CONTEXT))
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NextLibraryStatus, _, cx| this.step_tab(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousLibraryStatus, _, cx| this.step_tab(-1, cx)))
            .on_action(
                cx.listener(|this, _: &ToggleLibraryView, window, cx| this.toggle_view(window, cx)),
            )
            .pl(sides.left)
            .pr(sides.right)
            .pt(theme.metrics.inset * 1.25)
            .pb(theme.metrics.inset * 1.5)
            .child(self.header(cx))
            .when(offline, |page| page.child(self.offline()))
            .child(body)
            .children(editor)
            .children(filter)
            .children(card_menu)
    }
}
