//! The Explore screen: AniList's browse shelves for anime and manga beside an
//! in-page search across anime, manga, characters, staff and users, all on
//! one page.
//!
//! The header carries the category switch — Anime | Manga | Characters | Staff
//! | Users — and a compact search field backed by the [`ExploreSearch`]
//! store. With an empty query the Anime/Manga categories show their browse
//! shelves, one lazy [`ExploreShelf`] per bucket (Trending Now, All-Time
//! Popular, Upcoming Next Season / Upcoming, Top Rated), fetched when the page
//! shows and retried per shelf; the Categories for people show a prompt to
//! search by name and fetch nothing. A non-empty query replaces the body with
//! that category's search results: media cards or people cards, with loading
//! skeletons, an honest failure and retry, an empty vacancy, and a Load more
//! tail while AniList reports another page.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, FocusHandle, Focusable, FontWeight,
    Global, IntoElement, Pixels, Render, ScrollHandle, SharedString, Window, div, relative,
};
use router::{Destination, MediaKind, navigate};
use state::{
    ExploreKind, ExploreSearch, ExploreShelf, FuzzyDateInt, Media, MediaSearchFilters, SearchState,
    Shelf, ShelfState,
};
use ui::{
    ActiveTheme as _, Button, Checkbox, DatePicker, Input, LEADING, Label, Modal, ModalFocus,
    Popovers, Scrollbar, Scroller, TabBar, Text, Vacancy,
};

use crate::chrome::Chrome;
use crate::screens::home::{cover_of, eyebrow_of, router_kind, section_frame};
use crate::screens::library::state_kind;
use crate::screens::search::people;
use crate::shared::media_card::MediaCard;

use super::explore_filter;

/// How many cards a shelf lays out, the home shelf's count.
const SHELF_SHOWN: usize = 10;
/// How many skeleton cards a search result grid lays out.
const RESULT_SKELETON: usize = 12;
/// The glyph a failed load stands in with.
const LOST_ICON: &str = "icons/wifi-off.svg";
/// The glyph an empty or prompting search stands in with.
const SEARCH_ICON: &str = "icons/search.svg";

/// An Explore page: both kinds' shelves at the ready, the category and query
/// read from the shared [`ExploreSearch`] store, and every shelf fetched only
/// when its page shows.
pub struct ExploreView {
    /// The in-page search store: its kind is the active category and its query
    /// is the field's text.
    search: Entity<ExploreSearch>,
    /// The compact search field. Its text follows the store's query.
    input: Entity<Input>,
    /// The two kinds' shelves, each kind's four in `Shelf::ALL` order.
    shelves: [[Entity<ExploreShelf>; 4]; 2],
    bar: Entity<Scrollbar>,
    /// The popover group shared by the filter dialog's pickers and date
    /// pickers, so one open menu closes the others.
    popovers: Popovers,
    /// The filter the open advanced filter dialog edits. It reaches the
    /// search store only on Apply.
    filter_draft: Option<MediaSearchFilters>,
    filter_focus: ModalFocus,
    /// The four air-date pickers, in
    /// `[start from, start to, end from, end to]` order, kept in step with
    /// the draft's FuzzyDateInt bounds.
    dates: [Entity<DatePicker>; 4],
    focus: FocusHandle,
}

/// The crate's one Explore screen, reachable through [`ExploreView::global`].
struct Registered(Entity<ExploreView>);

impl Global for Registered {}

impl Focusable for ExploreView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ExploreView {
    /// Builds the screen over the shelf and search stores, registering it as
    /// the crate's one Explore screen.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let me = cx.entity_id();
        let bar = cx.new(|_| Scrollbar::new(ScrollHandle::new()).watching(me));
        let shelves = [MediaKind::Anime, MediaKind::Manga].map(|kind| {
            Shelf::ALL.map(|which| {
                let shelf = ExploreShelf::global(cx, state_kind(kind), which);
                cx.observe(&shelf, |_, _, cx| cx.notify()).detach();
                shelf
            })
        });
        let search = ExploreSearch::global(cx);
        let initial_query = search.read(cx).query().to_owned();
        let input = cx.new(|cx| {
            Input::new("Search anime, manga, and people", cx)
                .name("Search")
                .icon(icons::path(SEARCH_ICON))
                .clearable()
        });
        if !initial_query.is_empty() {
            input.update(cx, |input, cx| input.set_text(initial_query, cx));
        }

        // Typing in the field hands its text to the search store, whose own
        // load follows the page like every other store.
        cx.observe(&input, |this, input, cx| {
            let text = input.read(cx).text().to_owned();
            if this.search.read(cx).query() != text.trim() {
                this.search
                    .update(cx, |store, cx| store.set_query(&text, cx));
            }
            this.ensure_browsing(cx);
            cx.notify();
        })
        .detach();
        // The store drives the page: a query changed elsewhere lands in the
        // field, a category change may bring the browse shelves back, and a
        // result landing repaints the page.
        cx.observe(&search, |this, _, cx| {
            this.sync_input(cx);
            this.ensure_browsing(cx);
            cx.notify();
        })
        .detach();
        // The page margins the chrome publishes move this page, so it
        // repaints when they do.
        let chrome = Chrome::entity(cx);
        cx.observe(&chrome, |_, _, cx| cx.notify()).detach();

        let popovers = Popovers::default();
        let date_keys = [
            "explore-filter-start-from",
            "explore-filter-start-to",
            "explore-filter-end-from",
            "explore-filter-end-to",
        ];
        let dates = date_keys.map(|key| {
            let popovers = popovers.clone();
            cx.new(|_| DatePicker::new(key, popovers, None))
        });
        // Picking a date in any of the four pickers writes its FuzzyDateInt
        // straight into the open draft; the sync below keeps the pickers in
        // step when the draft changes another way (Clear all, reopening).
        for (index, picker) in dates.iter().enumerate() {
            cx.observe(picker, move |this, picker, cx| {
                let value = explore_filter::date_to_int(picker.read(cx).value());
                let already = this
                    .filter_draft
                    .as_ref()
                    .is_some_and(|draft| date_field(draft, index) == value);
                if !already {
                    this.edit_filter(move |draft| set_date_field(draft, index, value), cx);
                }
            })
            .detach();
        }

        cx.set_global(Registered(cx.entity()));
        Self {
            search,
            input,
            shelves,
            bar,
            popovers,
            filter_draft: None,
            filter_focus: ModalFocus::new(cx),
            dates,
            focus: cx.focus_handle(),
        }
    }

    /// The Explore screen of the running app.
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<Registered>().0.clone()
    }

    // ------------------------------------------------------------ filtering

    /// Opens the advanced filter dialog over a draft of the store's filters.
    /// The live tag catalogue is asked for lazily here (cached thereafter);
    /// nothing reaches the search store until Apply.
    pub fn open_filter(&mut self, cx: &mut Context<Self>) {
        if self.filter_draft.is_none() {
            self.filter_draft = Some(self.search.read(cx).filters().clone());
            self.sync_filter_dates(cx);
        }
        self.search.update(cx, |store, cx| store.ensure_tags(cx));
        cx.notify();
    }

    /// The advanced filter dialog while its draft is open, built from the
    /// draft, the tag collection and the screen's date pickers.
    fn filter_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Modal> {
        let draft = self.filter_draft.clone()?;
        self.filter_focus.enter(window, cx);
        let (tags, tags_loading, tags_failed) = {
            let store = self.search.read(cx);
            (
                store.tag_collection().to_vec(),
                store.tags_loading(),
                store.tags_failed(),
            )
        };
        Some(explore_filter::dialog(
            &draft,
            &tags,
            tags_loading,
            tags_failed,
            &self.dates,
            self.filter_focus.handle(),
            &self.popovers,
            cx,
        ))
    }

    /// Applies `change` to the filter draft, syncs the date pickers and
    /// redraws the dialog.
    pub fn edit_filter(
        &mut self,
        change: impl Fn(&mut MediaSearchFilters),
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.filter_draft.as_mut() {
            change(draft);
        }
        self.sync_filter_dates(cx);
        cx.notify();
    }

    /// Keeps the four date pickers showing the draft's FuzzyDateInt bounds.
    fn sync_filter_dates(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.filter_draft.as_ref() else {
            return;
        };
        let wanted = [
            draft.start_date_greater,
            draft.start_date_lesser,
            draft.end_date_greater,
            draft.end_date_lesser,
        ];
        for (index, value) in wanted.into_iter().enumerate() {
            let current = explore_filter::date_to_int(self.dates[index].read(cx).value());
            if current != value {
                let date = explore_filter::int_to_date(value);
                self.dates[index].update(cx, |picker, cx| picker.set_value(date, cx));
            }
        }
    }

    /// Discards the filter draft, handing the focus back after the frame: for
    /// Cancel, Escape and the backdrop.
    pub fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_draft.take().is_some() {
            self.popovers.close();
            self.filter_focus.leave(window, cx);
            cx.notify();
        }
    }

    /// Commits the filter draft to the search store, which reloads the active
    /// media category from page 1 (or returns to its shelves when the query is
    /// empty and no filters remain), then closes the dialog.
    pub fn apply_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.filter_draft.take() else {
            return;
        };
        self.popovers.close();
        self.search
            .update(cx, |store, cx| store.set_filters(draft, cx));
        self.filter_focus.leave(window, cx);
        cx.notify();
    }

    /// Discards an open filter draft and any popover when navigation leaves
    /// the page, without moving focus: the dialog never reopens on return.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.popovers.close();
        if self.filter_draft.take().is_some() {
            self.filter_focus.clear();
            cx.notify();
        }
    }

    /// Shows the page for `destination`'s kind: the category switch moves,
    /// the search store refetches a live query for that category, and an empty
    /// query brings up that kind's shelves, fetching them if they have nothing
    /// to show yet (a loaded shelf is kept, so revisits cost no request).
    pub fn show(&mut self, destination: &Destination, cx: &mut Context<Self>) {
        let Destination::Discover(kind) = destination else {
            return;
        };
        let kind = match kind {
            MediaKind::Anime => ExploreKind::Anime,
            MediaKind::Manga => ExploreKind::Manga,
        };
        self.search.update(cx, |store, cx| store.set_kind(kind, cx));
        self.sync_input(cx);
        self.ensure_browsing(cx);
        cx.notify();
    }

    /// Keeps the field showing the store's query: a query cleared or set
    /// elsewhere lands in the field, while equal text is left untouched so
    /// neither observer bounces a write back.
    fn sync_input(&self, cx: &mut Context<Self>) {
        let wanted = self.search.read(cx).query().to_owned();
        let current = self.input.read(cx).text().trim().to_owned();
        if current != wanted {
            self.input
                .update(cx, |input, cx| input.set_text(wanted, cx));
        }
    }

    /// Fetches the active media kind's shelves when the page is browsing
    /// (the store is not searching: an empty query with no active media
    /// filters for Anime/Manga, or the people prompt). People categories,
    /// live queries, active filters and birthday-only results leave the
    /// shelves alone.
    fn ensure_browsing(&self, cx: &mut Context<Self>) {
        let kind = self.search.read(cx).kind();
        if self.search.read(cx).is_searching() {
            return;
        }
        let Some(media_kind) = kind.media_kind() else {
            return;
        };
        let media_kind = router_kind(media_kind);
        for shelf in &self.shelves[kind_index(media_kind)] {
            shelf.update(cx, |shelf, cx| shelf.ensure(cx));
        }
    }

    // ------------------------------------------------------- page pieces

    /// The page header, in the library's typography: the display title alone
    /// on its row, then the category tabs and the compact search field on the
    /// row below.
    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let chosen = self.search.read(cx).kind();
        let birthday = self.search.read(cx).is_birthday();
        let search = self.search.clone();
        let shelves = self.shelves.clone();
        let switch = TabBar::segmented(
            "explore-kind",
            ExploreKind::ALL
                .into_iter()
                .map(|kind| (kind, kind.label())),
            chosen,
            move |picked, _, cx| {
                search.update(cx, |store, cx| store.set_kind(*picked, cx));
                if let Some(media_kind) = picked.media_kind() {
                    let media_kind = router_kind(media_kind);
                    let destination = Destination::Discover(media_kind);
                    if router::trail(cx).read(cx).current() != destination {
                        navigate(destination, cx);
                    }
                    if !search.read(cx).is_searching() {
                        for shelf in &shelves[kind_index(media_kind)] {
                            shelf.update(cx, |shelf, cx| shelf.ensure(cx));
                        }
                    }
                }
            },
        )
        .name("Explore category")
        // Match the search field's standard height (36 px): the small segment
        // buttons plus symmetric padding and the border.
        .p(theme.metrics.pad / 2.);
        let filter_control = explore_filter::control(
            &self.search,
            cx.listener(|this, _: &ClickEvent, _, cx| this.open_filter(cx)),
            cx,
        );
        let search_entity = self.search.clone();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .min_w_0()
            .gap(theme.metrics.pad * 2.)
            .child(
                Label::new("Explore")
                    .heading("explore-title", 1)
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
                    .w_full()
                    .min_w_0()
                    .gap(theme.metrics.pad * 2.)
                    .child(div().flex().flex_none().child(switch))
                    // The controls ride the row's right edge; the flexible
                    // gap absorbs the room the switcher leaves, and the
                    // search field stays rightmost.
                    .child(div().flex_1())
                    .when(
                        matches!(chosen, ExploreKind::Characters | ExploreKind::Staff),
                        |row| {
                            row.child(
                                div().flex().flex_none().child(
                                    Checkbox::new("explore-birthday", birthday)
                                        .label("Birthday today")
                                        .name("Birthday today")
                                        .on_click(move |_, _, cx| {
                                            search_entity.update(cx, |store, cx| {
                                                let next = !store.is_birthday();
                                                store.set_birthday(next, cx);
                                            });
                                        }),
                                ),
                            )
                        },
                    )
                    .when(chosen.media_kind().is_some(), |row| {
                        row.child(div().flex().flex_none().child(filter_control))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .max_w(theme.metrics.control * 12.)
                            .min_w(theme.metrics.control * 7.)
                            .min_w_0()
                            .child(self.input.clone()),
                    ),
            )
            .into_any_element()
    }

    /// The body when the query is empty: the browse shelves for anime and
    /// manga, or a prompt to search by name for the people categories.
    fn browsing(&self, kind: ExploreKind, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        match kind.media_kind() {
            Some(media_kind) => {
                let media_kind = router_kind(media_kind);
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(theme.metrics.inset)
                    .child(self.shelf(Shelf::Trending, media_kind, cx))
                    .child(self.shelf(Shelf::Popular, media_kind, cx))
                    .child(self.shelf(Shelf::Upcoming, media_kind, cx))
                    .child(self.shelf(Shelf::TopRated, media_kind, cx))
                    .into_any_element()
            }
            None => people_prompt(kind),
        }
    }

    /// The body when a query is in force: the active category's results,
    /// honest through loading, failure, empty and Load more.
    fn search_results(&self, query: &str, kind: ExploreKind, cx: &App) -> AnyElement {
        let theme = *cx.theme();
        let poster = theme.metrics.poster;
        let store = self.search.read(cx);
        match store.state() {
            SearchState::Loading => results_skeleton(kind, poster, cx),
            SearchState::Failed(reason) if active_empty(store, kind) => {
                results_failure(reason, self.search.clone(), true, store.is_appending(), cx)
            }
            SearchState::Failed(reason) => {
                let failed =
                    results_failure(reason, self.search.clone(), false, store.is_appending(), cx);
                let grid = active_grid(store, kind, poster, cx);
                stack(vec![grid, failed], cx)
            }
            SearchState::Ready if active_empty(store, kind) => {
                let filters_active = store.active_filter_count() > 0;
                let birthday = store.is_birthday();
                let noun = kind_noun(kind);
                let title: SharedString = match (query.is_empty(), kind) {
                    (true, ExploreKind::Anime | ExploreKind::Manga) if filters_active => {
                        format!("No {noun} match these filters.").into()
                    }
                    (true, ExploreKind::Characters | ExploreKind::Staff) if birthday => {
                        format!("No {noun} with a birthday today.").into()
                    }
                    (false, ExploreKind::Characters | ExploreKind::Staff) if birthday => {
                        format!("No {noun} for '{query}' with a birthday today.").into()
                    }
                    (false, ExploreKind::Anime | ExploreKind::Manga) if filters_active => {
                        format!("No {noun} for '{query}' with these filters.").into()
                    }
                    (true, _) => format!("No {noun} found.").into(),
                    (false, _) => format!("No {noun} for '{query}'.").into(),
                };
                let mut vacancy = Vacancy::new(title)
                    .compact()
                    .icon(icons::path(SEARCH_ICON))
                    .spoken("explore-search-empty");
                if query.is_empty() && filters_active && kind.media_kind().is_some() {
                    let search = self.search.clone();
                    vacancy = vacancy.action(
                        Button::new("explore-search-clear-filters")
                            .secondary()
                            .label("Clear filters")
                            .on_click(move |_, _, cx| {
                                search.update(cx, |store, cx| store.clear_filters(cx));
                            }),
                    );
                }
                vacancy.into_any_element()
            }
            SearchState::Ready => {
                let mut parts = vec![active_grid(store, kind, poster, cx)];
                if let Some(tail) = results_tail(self.search.clone(), cx) {
                    parts.push(tail);
                }
                stack(parts, cx)
            }
        }
    }

    /// One shelf: its lazy store's state drawn as the section body — the
    /// skeleton while loading, the reason and a retry where a load failed,
    /// and the cards once it is ready, or the honest vacancy when the bucket
    /// came back empty.
    fn shelf(&self, which: Shelf, kind: MediaKind, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let poster = theme.metrics.poster;
        let shelf = self.shelves[kind_index(kind)][which.index()].clone();
        let store = shelf.read(cx);
        let body = match store.state() {
            ShelfState::Loading => shelf_skeleton(poster, cx),
            ShelfState::Failed(reason) => {
                let reason = reason.clone();
                let retry = shelf.clone();
                Vacancy::new("Could not load.")
                    .compact()
                    .detail(reason)
                    .icon(icons::path(LOST_ICON))
                    .spoken(spoken_id(which, "lost"))
                    .action(
                        Button::new(spoken_id(which, "retry"))
                            .secondary()
                            .label("Try again")
                            .on_click(move |_, _, cx| {
                                retry.update(cx, |shelf, cx| shelf.retry(cx));
                            }),
                    )
                    .into_any_element()
            }
            ShelfState::Ready => {
                let cards: Vec<AnyElement> = store
                    .items()
                    .iter()
                    .take(SHELF_SHOWN)
                    .enumerate()
                    .map(|(index, media)| {
                        explore_card(media, (section_id(which), index), poster).into_any_element()
                    })
                    .collect();
                if cards.is_empty() {
                    Vacancy::new(empty_line(which, kind))
                        .compact()
                        .spoken(spoken_id(which, "empty"))
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_wrap()
                        .w_full()
                        .gap_x(theme.metrics.pad * 2.)
                        .gap_y(theme.metrics.pad)
                        .children(cards)
                        .into_any_element()
                }
            }
        };
        section_frame(shelf_title(which, kind), section_id(which), body, cx)
    }
}

impl Render for ExploreView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The search store fetches a live query's page whenever the page is on
        // view; an empty or answered query costs nothing.
        self.search.update(cx, |store, cx| store.ensure(cx));

        let theme = *cx.theme();
        let pad = theme.metrics.inset;
        let content_w = (Chrome::page(window, cx) - pad * 2.).max(theme.metrics.poster * 2.);
        let (kind, query, searching) = {
            let store = self.search.read(cx);
            (store.kind(), store.query().to_owned(), store.is_searching())
        };
        let body = if searching {
            self.search_results(&query, kind, cx)
        } else {
            self.browsing(kind, cx)
        };
        let filter = self.filter_dialog(window, cx);

        div()
            .id("explore-screen")
            .role(Role::Main)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .h_full()
            .text_color(theme.foreground)
            .track_focus(&self.focus)
            .child(
                Scroller::new("explore-scroll", &self.bar)
                    .h_full()
                    .hold()
                    .fade_scrolled(theme.metrics.inset)
                    .fade_remaining(theme.metrics.inset)
                    .child(
                        div().flex().w_full().justify_center().child(
                            div()
                                .w(content_w)
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .pt(theme.metrics.inset * 1.25)
                                .pb(theme.metrics.inset * 1.5)
                                .gap(theme.metrics.inset)
                                .child(self.header(cx))
                                .child(body),
                        ),
                    ),
            )
            .children(filter)
            .into_any_element()
    }
}

// ---------------------------------------------------------------------------
// The filter draft's date helpers
// ---------------------------------------------------------------------------

/// One of the draft's four FuzzyDateInt bounds by picker index:
/// `[start greater, start lesser, end greater, end lesser]`.
fn date_field(draft: &MediaSearchFilters, index: usize) -> Option<FuzzyDateInt> {
    match index {
        0 => draft.start_date_greater,
        1 => draft.start_date_lesser,
        2 => draft.end_date_greater,
        3 => draft.end_date_lesser,
        _ => None,
    }
}

/// Writes one of the draft's four FuzzyDateInt bounds by picker index.
fn set_date_field(draft: &mut MediaSearchFilters, index: usize, value: Option<FuzzyDateInt>) {
    match index {
        0 => draft.start_date_greater = value,
        1 => draft.start_date_lesser = value,
        2 => draft.end_date_greater = value,
        3 => draft.end_date_lesser = value,
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// The search results' vocabulary
// ---------------------------------------------------------------------------

/// Whether the active category's result slice is empty.
fn active_empty(store: &ExploreSearch, kind: ExploreKind) -> bool {
    match kind {
        ExploreKind::Anime | ExploreKind::Manga => store.media().is_empty(),
        ExploreKind::Characters => store.characters().is_empty(),
        ExploreKind::Staff => store.staff().is_empty(),
        ExploreKind::Users => store.users().is_empty(),
    }
}

/// The English noun an empty result vacancy names for `kind`.
fn kind_noun(kind: ExploreKind) -> &'static str {
    match kind {
        ExploreKind::Anime => "anime",
        ExploreKind::Manga => "manga",
        ExploreKind::Characters => "characters",
        ExploreKind::Staff => "staff",
        ExploreKind::Users => "users",
    }
}

/// The prompt a people category shows while its query is empty.
fn people_prompt(kind: ExploreKind) -> AnyElement {
    let (label, detail, spoken) = match kind {
        ExploreKind::Characters => (
            "Search for characters by name.",
            "Type in the search field above to find characters on AniList.",
            "explore-characters-prompt",
        ),
        ExploreKind::Staff => (
            "Search for staff by name.",
            "Type in the search field above to find staff members on AniList.",
            "explore-staff-prompt",
        ),
        ExploreKind::Users => (
            "Search for users by name.",
            "Type in the search field above to find users on AniList.",
            "explore-users-prompt",
        ),
        ExploreKind::Anime | ExploreKind::Manga => return div().into_any_element(),
    };
    Vacancy::new(label)
        .compact()
        .detail(detail)
        .icon(icons::path(SEARCH_ICON))
        .spoken(spoken)
        .into_any_element()
}

/// A column of search-result pieces under the header.
fn stack(parts: Vec<AnyElement>, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(theme.metrics.inset)
        .children(parts)
        .into_any_element()
}

/// The active category's results as a grid of media or people cards.
fn active_grid(store: &ExploreSearch, kind: ExploreKind, poster: Pixels, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let wrap = div()
        .flex()
        .flex_wrap()
        .w_full()
        .gap_x(theme.metrics.pad * 2.)
        .gap_y(theme.metrics.pad);
    match kind {
        ExploreKind::Anime | ExploreKind::Manga => wrap
            .children(store.media().iter().enumerate().map(|(index, media)| {
                explore_card(media, ("explore-results", index), poster).into_any_element()
            }))
            .into_any_element(),
        ExploreKind::Characters => {
            people::character_grid(store.characters(), "explore-characters-card", poster, cx)
        }
        ExploreKind::Staff => people::staff_grid(store.staff(), "explore-staff-card", poster, cx),
        ExploreKind::Users => people::user_grid(store.users(), "explore-users-card", poster, cx),
    }
}

/// The loading shape for the active category: media poster skeletons or
/// people-shaped tiles.
fn results_skeleton(kind: ExploreKind, poster: Pixels, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    match kind {
        ExploreKind::Anime | ExploreKind::Manga => {
            let media_kind = match kind {
                ExploreKind::Anime => MediaKind::Anime,
                _ => MediaKind::Manga,
            };
            div()
                .flex()
                .flex_wrap()
                .w_full()
                .gap_x(theme.metrics.pad * 2.)
                .gap_y(theme.metrics.pad)
                .children((0..RESULT_SKELETON).map(|index| {
                    MediaCard::new(("explore-results-loading", index), media_kind, "")
                        .width(poster)
                        .loading()
                }))
                .into_any_element()
        }
        ExploreKind::Characters => {
            people::skeleton_grid("explore-characters-loading", RESULT_SKELETON, poster, cx)
        }
        ExploreKind::Staff => {
            people::skeleton_grid("explore-staff-loading", RESULT_SKELETON, poster, cx)
        }
        ExploreKind::Users => {
            people::skeleton_grid("explore-users-loading", RESULT_SKELETON, poster, cx)
        }
    }
}

/// The failed-search vacancy: the reason and a retry that reloads the first
/// page (or retries the failed tail behind loaded results).
fn results_failure(
    reason: &str,
    search: Entity<ExploreSearch>,
    empty: bool,
    appending: bool,
    cx: &App,
) -> AnyElement {
    let _ = cx;
    Vacancy::new("Search did not load")
        .compact()
        .detail(reason.to_owned())
        .icon(icons::path(LOST_ICON))
        .spoken("explore-search-lost")
        .action(
            Button::new("explore-search-retry")
                .secondary()
                .label(match appending {
                    true => "Loading…",
                    false => "Try again",
                })
                .disabled(appending)
                .on_click(move |_, _, cx| {
                    search.update(cx, |store, cx| match empty {
                        true => store.retry(cx),
                        false => store.load_more(cx),
                    });
                }),
        )
        .into_any_element()
}

/// The Load more tail, while AniList reports a next page for the active kind.
fn results_tail(search: Entity<ExploreSearch>, cx: &App) -> Option<AnyElement> {
    if !search.read(cx).has_next() {
        return None;
    }
    let appending = search.read(cx).is_appending();
    Some(
        div()
            .flex()
            .w_full()
            .justify_center()
            .child(
                Button::new("explore-search-more")
                    .secondary()
                    .label(match appending {
                        true => "Loading…",
                        false => "Load more",
                    })
                    .disabled(appending)
                    .on_click(move |_, _, cx| {
                        search.update(cx, |store, cx| store.load_more(cx));
                    }),
            )
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// The shelves' vocabulary
// ---------------------------------------------------------------------------

/// The kind's index into the shelves' blocks.
fn kind_index(kind: MediaKind) -> usize {
    match kind {
        MediaKind::Anime => 0,
        MediaKind::Manga => 1,
    }
}

/// The heading the shelf reads on `kind`'s page, where the upcoming shelf's
/// name follows the query: anime scopes to the next season, manga has no
/// season calendar.
fn shelf_title(which: Shelf, kind: MediaKind) -> &'static str {
    match which {
        Shelf::Trending => "Trending Now",
        Shelf::Popular => "All-Time Popular",
        Shelf::Upcoming => match kind {
            MediaKind::Anime => "Upcoming Next Season",
            MediaKind::Manga => "Upcoming",
        },
        Shelf::TopRated => "Top Rated",
    }
}

/// The words the shelf says when the bucket came back empty.
fn empty_line(which: Shelf, kind: MediaKind) -> &'static str {
    match which {
        Shelf::Trending => "Nothing is trending right now.",
        Shelf::Popular => "Nothing to show yet.",
        Shelf::Upcoming => match kind {
            MediaKind::Anime => "Nothing announced for next season yet.",
            MediaKind::Manga => "Nothing unreleased yet.",
        },
        Shelf::TopRated => "Nothing to show yet.",
    }
}

/// The shelf's section id, which the headings, cards and states prefix.
fn section_id(which: Shelf) -> &'static str {
    match which {
        Shelf::Trending => "explore-trending",
        Shelf::Popular => "explore-popular",
        Shelf::Upcoming => "explore-upcoming",
        Shelf::TopRated => "explore-top-rated",
    }
}

/// The state's spoken id: the section id with `tail` on it, so a screen
/// reader names each shelf's vacancy and retry separately.
fn spoken_id(which: Shelf, tail: &'static str) -> ElementId {
    SharedString::from(format!("{}-{tail}", section_id(which))).into()
}

/// One media card: the media's title and cover, the format and length as the
/// eyebrow, the score and year as the detail, and a click to its page.
fn explore_card(media: &Media, id: impl Into<ElementId>, poster: Pixels) -> MediaCard {
    let title = media
        .title
        .user_preferred
        .as_deref()
        .or(media.title.romaji.as_deref())
        .or(media.title.english.as_deref())
        .or(media.title.native.as_deref())
        .unwrap_or("Unknown");
    let kind = router_kind(media.kind);
    let destination = Destination::Media(kind, media.id.get().to_string().into());
    let mut detail = String::new();
    if let Some(score) = media.average_score {
        detail.push_str(&format!("{score}%"));
    }
    if let Some(year) = media.season_year {
        if !detail.is_empty() {
            detail.push_str(" · ");
        }
        detail.push_str(&year.to_string());
    }
    MediaCard::new(id, kind, title)
        .width(poster)
        .cover(cover_of(media))
        .eyebrow(eyebrow_of(media))
        .when(!detail.is_empty(), |card| card.detail(detail))
        .on_open(move |_, _, cx| navigate(destination.clone(), cx))
}

/// A skeleton shelf: loading media cards, as the real shelf takes.
fn shelf_skeleton(poster: Pixels, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_wrap()
        .w_full()
        .gap_x(theme.metrics.pad * 2.)
        .gap_y(theme.metrics.pad)
        .children((0..6usize).map(|index| {
            MediaCard::new(("explore-shelf-loading", index), MediaKind::Anime, "")
                .width(poster)
                .loading()
        }))
        .into_any_element()
}
