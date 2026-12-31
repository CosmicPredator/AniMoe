//! The global search popup: the results the title bar's query asked for, in a
//! floating Finder-like panel over the current page. It reads the [`Search`]
//! store the bar's Enter and the open-search shortcut drive, asks it to fetch
//! while it is open, and lays out what it holds: a live search field, a scope
//! bar that switches between everything and one media or people channel, and
//! results honest through loading, empty and failure, with a Load more tail
//! per channel while AniList reports more pages.
//!
//! In the `All` scope the four result channels — media, characters, staff and
//! users — paint as independent sections: a slow, empty or failed channel
//! never blanks the others. The media scopes show the media grid alone and the
//! people scopes show their own grid of people cards.
//!
//! The pane arrives and leaves with a quick fade, scale and rise over a
//! frosted backdrop, reversing from where it stands if reopened mid-exit and
//! snapping under reduced motion. With the Blur UI setting on its fill is
//! translucent over a saturated blur; off, it falls back to an opaque popover.

use std::time::{Duration, Instant};

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, Focusable, IntoElement, MouseButton,
    Pixels, Point, Render, ScrollHandle, SharedString, Task, Window, div, point, px,
};
use router::{Destination, MediaKind, navigate};
use state::{Media, MediaKind as StoreKind, Search, SearchChannel, SearchScope, SearchState};
use ui::{
    ActiveTheme as _, Button, Dismiss, FORM_CONTEXT, Glass as _, IconButton, Input, ModalFocus,
    Motion, Scrollbar, Scroller, Submit, TabBar, Vacancy, blurring, ease_out_cubic, pane_fill,
};

use crate::screens::home::section_frame;
use crate::shared::media_card::MediaCard;

pub(crate) mod people;

/// How many skeleton cards a full-page loading grid lays out, in the shape
/// one page of results fills.
const SKELETON: usize = 12;
/// How many skeleton cards one loading section of the `All` scope lays out.
const SECTION_SKELETON: usize = 4;
/// The pause after a keystroke before the live query asks AniList, so typing
/// does not fire a request per character.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(220);
/// The floating panel's share of the window's width and height.
const POPUP_WIDTH_SHARE: f32 = 0.72;
const POPUP_HEIGHT_SHARE: f32 = 0.68;
/// How far the panel scales up from as it arrives.
const POPUP_SCALE: f32 = 0.96;
/// How far below its rest the panel starts, rising into place.
const POPUP_RISE: Pixels = px(8.);

/// The popup's presence on its way in or out: a linear level from 0 gone to 1 shown.
/// A reversal mid-flight turns back from wherever the level stands, so reopening while
/// the exit runs never jumps.
struct Presence {
    target: f32,
    from: f32,
    since: Option<Instant>,
    span: Duration,
}

impl Presence {
    fn new() -> Self {
        Self {
            target: 0.,
            from: 0.,
            since: None,
            span: Duration::ZERO,
        }
    }

    /// Where the presence stands now, before easing.
    fn level(&self) -> f32 {
        let Some(since) = self.since else {
            return self.from;
        };
        let passed = since.elapsed().as_secs_f32() / self.span.as_secs_f32().max(f32::EPSILON);
        self.from + (self.target - self.from) * passed.clamp(0., 1.)
    }

    /// Turns toward `target` from wherever it stands, over `span`. Reduced motion lands at
    /// once; a run already heading to `target` carries on untouched.
    fn turn(&mut self, target: f32, span: Duration, still: bool) {
        if still || span.is_zero() {
            self.snap(target);
            return;
        }
        if self.target == target {
            return;
        }
        self.from = self.level();
        self.target = target;
        self.span = span;
        self.since = Some(Instant::now());
    }

    fn snap(&mut self, target: f32) {
        self.target = target;
        self.from = target;
        self.since = None;
        self.span = Duration::ZERO;
    }

    /// Steps the clock for this frame and returns the current level, asking for the next
    /// frame while the run lasts.
    fn tick(&mut self, window: &mut Window, cx: &App) -> f32 {
        if cx.reduce_motion() && self.since.is_some() {
            self.snap(self.target);
            return self.target;
        }
        let level = self.level();
        if let Some(since) = self.since {
            if since.elapsed() >= self.span {
                self.snap(self.target);
                return self.target;
            }
            window.request_animation_frame();
        }
        level
    }

    /// Whether anything of the popup is still on screen, including an exit in flight.
    fn visible(&self) -> bool {
        self.target > 0. || self.level() > 0.
    }
}

pub(crate) struct SearchView {
    store: Entity<Search>,
    /// The popup's own search field, focused while the popup is open.
    input: Entity<Input>,
    bar: Entity<Scrollbar>,
    /// Saves and restores the focus around the popup.
    focus: ModalFocus,
    /// Whether the popup is showing over the current page.
    open: bool,
    /// The popup's entry and exit clock.
    presence: Presence,
    /// Finishes the exit and tells the shell to drop the popup.
    exit: Option<Task<()>>,
    /// The pending debounced query update; replaced on each keystroke.
    debounce: Option<Task<()>>,
}

impl Focusable for SearchView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.handle().clone()
    }
}

impl SearchView {
    /// Builds the popup over the running app's search store.
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let store = Search::global(cx);
        let me = cx.entity_id();
        let bar = cx.new(|_| Scrollbar::new(ScrollHandle::new()).watching(me));
        let input = cx.new(|cx| {
            Input::new("Search anime, manga, characters, staff and users…", cx)
                .name("Search")
                .icon(icons::path("icons/search.svg"))
                .clearable()
        });
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let search = store.clone();
        cx.observe(&input, move |this, input, cx| {
            if !this.open {
                return;
            }
            let text = input.read(cx).text().trim().to_owned();
            if text == this.store.read(cx).query() {
                return;
            }
            let search = search.clone();
            this.debounce = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SEARCH_DEBOUNCE).await;
                this.update(cx, |this, cx| {
                    if !this.open {
                        return;
                    }
                    search.update(cx, |store, cx| store.set_query(&text, cx));
                    this.bar
                        .update(cx, |bar, _| bar.scroll().set_offset(Point::default()));
                    cx.notify();
                })
                .ok();
            }));
        })
        .detach();
        Self {
            store,
            input,
            bar,
            focus: ModalFocus::new(cx),
            open: false,
            presence: Presence::new(),
            exit: None,
            debounce: None,
        }
    }

    /// Whether the popup is showing or still playing its exit, so the shell keeps it in
    /// the tree until it has faded away.
    pub(crate) fn is_visible(&self) -> bool {
        self.open || self.presence.visible()
    }

    /// Opens the popup, optionally handing it a query from the title bar. With
    /// no text the field shows the store's current query. The field takes the
    /// focus and the previously focused surface is restored on close.
    pub(crate) fn open(&mut self, text: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = text {
            let text = text.trim();
            if self.input.read(cx).text() != text {
                self.input
                    .update(cx, |input, cx| input.set_text(text.to_owned(), cx));
            }
            self.store.update(cx, |store, cx| store.set_query(text, cx));
        } else {
            let query = self.store.read(cx).query().to_owned();
            if self.input.read(cx).text() != query.as_str() {
                self.input.update(cx, |input, cx| input.set_text(query, cx));
            }
        }
        self.open = true;
        self.exit = None;
        self.debounce = None;
        self.presence
            .turn(1., Motion::Base.span(), cx.reduce_motion());
        self.bar
            .update(cx, |bar, _| bar.scroll().set_offset(Point::default()));
        let handle = self.input.read(cx).focus_handle(cx);
        self.focus.take(&handle, window, cx);
        cx.notify();
    }

    /// Closes the popup and hands the focus back to whatever had it before. The exit
    /// plays out before the shell drops the popup; reduced motion closes it at once.
    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.debounce = None;
        self.exit = None;
        self.focus.release(window, cx);
        self.presence
            .turn(0., Motion::Quick.span(), cx.reduce_motion());
        if self.presence.since.is_some() {
            let span = self.presence.span;
            self.exit = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(span).await;
                this.update(cx, |this, cx| {
                    if this.open {
                        return;
                    }
                    this.presence.snap(0.);
                    this.exit = None;
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    /// Enter in the popup's field: asks for the typed query at once, without
    /// waiting for the debounce.
    fn submit(&mut self, _: &Submit, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_owned();
        self.debounce = None;
        if self.store.read(cx).query() != text {
            self.store
                .update(cx, |store, cx| store.set_query(&text, cx));
            self.bar
                .update(cx, |bar, _| bar.scroll().set_offset(Point::default()));
        }
        cx.notify();
    }

    /// The scope bar, over the results. A pick asks the store to switch scope
    /// and fetch the scope's channels at once.
    fn scope_bar(&self, cx: &Context<Self>) -> AnyElement {
        let chosen = self.store.read(cx).scope();
        let store = self.store.clone();
        div()
            .flex()
            .flex_none()
            .child(
                TabBar::segmented(
                    "search-scope",
                    SearchScope::ALL
                        .into_iter()
                        .map(|scope| (scope, scope.label())),
                    chosen,
                    move |scope, _, cx| {
                        store.update(cx, |store, cx| store.set_scope(*scope, cx));
                    },
                )
                .name("Search scope")
                .into_any_element(),
            )
            .into_any_element()
    }

    /// The body for the current query and scope.
    fn results(&self, query: &str, cx: &App) -> AnyElement {
        match self.store.read(cx).scope() {
            SearchScope::All => self.all_results(query, cx),
            SearchScope::Anime | SearchScope::Manga => self.media_results(query, cx),
            SearchScope::Characters => self.people_scope(SearchChannel::Characters, query, cx),
            SearchScope::Staff => self.people_scope(SearchChannel::Staff, query, cx),
            SearchScope::Users => self.people_scope(SearchChannel::Users, query, cx),
        }
    }

    /// One media scope: the media channel's grid, tail, loading and failures.
    fn media_results(&self, query: &str, cx: &App) -> AnyElement {
        let store = self.store.read(cx);
        let channel = SearchChannel::Media;
        match store.state_of(channel) {
            SearchState::Loading => media_loading(SKELETON, cx),
            SearchState::Failed(reason) if store.items().is_empty() => {
                channel_failure(channel, reason, self.store.clone(), cx)
            }
            SearchState::Failed(reason) => {
                let failed = channel_failure(channel, reason, self.store.clone(), cx);
                stack(vec![media_grid(store.items(), cx), failed], cx)
            }
            SearchState::Ready if store.items().is_empty() => no_results(query),
            SearchState::Ready => {
                let mut parts = vec![media_grid(store.items(), cx)];
                if let Some(tail) = channel_tail(channel, self.store.clone(), cx) {
                    parts.push(tail);
                }
                stack(parts, cx)
            }
        }
    }

    /// One people scope: the channel's card grid, tail, loading and failures.
    fn people_scope(&self, channel: SearchChannel, query: &str, cx: &App) -> AnyElement {
        let poster = cx.theme().metrics.poster;
        let store = self.store.read(cx);
        let empty = channel_items_empty(store, channel);
        match store.state_of(channel) {
            SearchState::Loading => {
                people::skeleton_grid(channel_loading_prefix(channel), SKELETON, poster, cx)
            }
            SearchState::Failed(reason) if empty => {
                channel_failure(channel, reason, self.store.clone(), cx)
            }
            SearchState::Failed(reason) => {
                let failed = channel_failure(channel, reason, self.store.clone(), cx);
                let grid = channel_grid(store, channel, poster, cx);
                stack(vec![grid, failed], cx)
            }
            SearchState::Ready if empty => empty_people(channel, query),
            SearchState::Ready => {
                let mut parts = vec![channel_grid(store, channel, poster, cx)];
                if let Some(tail) = channel_tail(channel, self.store.clone(), cx) {
                    parts.push(tail);
                }
                stack(parts, cx)
            }
        }
    }

    /// The `All` scope: one section per channel that has results, is loading
    /// or failed. Empty ready channels hide; when every channel is loading the
    /// page shows the single loading grid, and when every channel is ready and
    /// empty it shows the one "No results" vacancy.
    fn all_results(&self, query: &str, cx: &App) -> AnyElement {
        let theme = *cx.theme();
        let poster = theme.metrics.poster;
        let store = self.store.read(cx);
        let all_loading = SearchChannel::ALL
            .iter()
            .all(|channel| matches!(store.state_of(*channel), SearchState::Loading));
        if all_loading {
            return media_loading(SKELETON, cx);
        }
        let all_empty = SearchChannel::ALL.iter().all(|channel| {
            matches!(store.state_of(*channel), SearchState::Ready)
                && channel_items_empty(store, *channel)
        });
        if all_empty {
            return no_results(query);
        }
        let mut sections = Vec::new();
        for channel in SearchChannel::ALL {
            let empty = channel_items_empty(store, channel);
            let body = match store.state_of(channel) {
                SearchState::Loading => channel_skeleton(channel, poster, cx),
                SearchState::Failed(reason) if empty => {
                    channel_failure(channel, reason, self.store.clone(), cx)
                }
                SearchState::Failed(reason) => {
                    let failed = channel_failure(channel, reason, self.store.clone(), cx);
                    let grid = channel_grid(store, channel, poster, cx);
                    stack(vec![grid, failed], cx)
                }
                SearchState::Ready if empty => continue,
                SearchState::Ready => {
                    let mut parts = vec![channel_grid(store, channel, poster, cx)];
                    if let Some(tail) = channel_tail(channel, self.store.clone(), cx) {
                        parts.push(tail);
                    }
                    stack(parts, cx)
                }
            };
            sections.push(section_frame(
                channel_title(channel),
                channel_section_id(channel),
                body,
                cx,
            ));
        }
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(theme.metrics.inset)
            .children(sections)
            .into_any_element()
    }
}

impl Render for SearchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The presence clock runs while the popup arrives or leaves, and keeps the
        // entity drawing frames until it lands. Nothing is drawn when it has rest at gone.
        let raw = self.presence.tick(window, cx);
        if !self.is_visible() {
            return div().into_any_element();
        }
        // The store's load follows the popup: a query that changed under the
        // bar fetches here, a loaded channel costs nothing, so this stays
        // cheap on every repaint.
        if self.open {
            self.store.update(cx, |store, cx| store.ensure(cx));
        }

        let theme = *cx.theme();
        let open = self.open;
        let shown = ease_out_cubic(raw);
        let panel_scale = POPUP_SCALE + (1. - POPUP_SCALE) * shown;
        let panel_rise = POPUP_RISE * (1. - shown);
        let frosting = blurring(cx);
        let touch = ui::compact(window);
        let viewport = window.viewport_size();
        let edge = match touch {
            true => theme.metrics.pad,
            false => theme.metrics.inset,
        };
        let (panel_w, panel_h) = match touch {
            true => (
                (viewport.width - edge * 2.).max(theme.metrics.control * 8.),
                (viewport.height - edge * 2.).max(theme.metrics.control * 8.),
            ),
            false => (
                (viewport.width * POPUP_WIDTH_SHARE)
                    .min(viewport.width - theme.metrics.inset * 2.)
                    .max(theme.metrics.poster * 4.),
                (viewport.height * POPUP_HEIGHT_SHARE)
                    .min(viewport.height - theme.metrics.inset * 4.)
                    .max(theme.metrics.control * 12.),
            ),
        };
        let query = self.store.read(cx).query().to_owned();

        let body = if query.is_empty() {
            Vacancy::new("Search anime, manga, characters, staff and users.")
                .compact()
                .icon(icons::path("icons/search.svg"))
                .spoken("search-prompt")
                .into_any_element()
        } else {
            self.results(&query, cx)
        };

        div()
            .id("search-popup")
            .role(Role::Dialog)
            .aria_label("Search")
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_start()
            .when_else(
                touch,
                |this| this.pt(edge),
                |this| this.pt(theme.metrics.inset * 4.),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(theme.overlay)
                    .when(shown < 1., |scrim| scrim.opacity(shown))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.close(window, cx);
                        }),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .w(panel_w)
                    .h(panel_h)
                    .max_w_full()
                    // The panel scales and fades as a filtered layer, which drops a
                    // backdrop inside it, so its frost is a sibling underneath that
                    // fades on the same level (the context menu's pattern).
                    .when(frosting, |frame| {
                        frame.pane_frost_under(theme.radius, shown)
                    })
                    .child(
                        div()
                            .id("search-panel")
                            .role(Role::Dialog)
                            .aria_label("Search")
                            .relative()
                            .occlude()
                            .flex()
                            .flex_col()
                            .w_full()
                            .h_full()
                            .rounded(theme.radius)
                            .border_1()
                            .border_color(theme.border)
                            .bg(pane_fill(cx))
                            .text_color(theme.foreground)
                            .shadow_lg()
                            .overflow_hidden()
                            .when(shown < 1., |panel| {
                                panel
                                    .layer_scale(panel_scale)
                                    .layer_translate(point(px(0.), panel_rise))
                                    .opacity(shown)
                            })
                            .key_context(FORM_CONTEXT)
                            .on_action(
                                cx.listener(|this, _: &Dismiss, window, cx| this.close(window, cx)),
                            )
                            .on_action(
                                cx.listener(|this, event: &Submit, _, cx| this.submit(event, cx)),
                            )
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px(theme.metrics.inset)
                                    .pt(theme.metrics.inset)
                                    .pb(theme.metrics.pad)
                                    .child(
                                        div().flex().flex_1().min_w_0().child(self.input.clone()),
                                    )
                                    .child(
                                        IconButton::new(
                                            "search-popup-close",
                                            icons::path("icons/x.svg"),
                                        )
                                        .small()
                                        .name("Close search")
                                        .tooltip("Close")
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.close(window, cx)
                                            }),
                                        ),
                                    ),
                            )
                            .when(!query.is_empty(), |panel| {
                                panel.child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .px(theme.metrics.inset)
                                        .pb(theme.metrics.pad)
                                        .child(self.scope_bar(cx)),
                                )
                            })
                            .child(
                                div().flex_1().min_h_0().overflow_hidden().child(
                                    Scroller::new("search-scroll", &self.bar)
                                        .h_full()
                                        .hold()
                                        .fade_scrolled(theme.metrics.inset)
                                        .fade_remaining(theme.metrics.inset)
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .w_full()
                                                .gap(theme.metrics.pad * 2.)
                                                .px(theme.metrics.inset)
                                                .pt(theme.metrics.pad)
                                                .pb(theme.metrics.inset)
                                                .child(body),
                                        ),
                                ),
                            )
                            // Once the popup is closing its content is only a picture:
                            // a shield over it swallows pointer input while it fades.
                            .when(!open, |panel| {
                                panel.child(
                                    div()
                                        .id("search-popup-shield")
                                        .absolute()
                                        .inset_0()
                                        .occlude()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_mouse_down(MouseButton::Right, |_, _, cx| {
                                            cx.stop_propagation()
                                        }),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }
}

// ---------------------------------------------------------------------------
// Channel vocabulary and shared pieces
// ---------------------------------------------------------------------------

/// The section heading a channel reads in the `All` scope.
fn channel_title(channel: SearchChannel) -> &'static str {
    match channel {
        SearchChannel::Media => "Media",
        SearchChannel::Characters => "Characters",
        SearchChannel::Staff => "Staff",
        SearchChannel::Users => "Users",
    }
}

/// The channel's key in element and spoken ids.
fn channel_key(channel: SearchChannel) -> &'static str {
    match channel {
        SearchChannel::Media => "media",
        SearchChannel::Characters => "characters",
        SearchChannel::Staff => "staff",
        SearchChannel::Users => "users",
    }
}

fn channel_section_id(channel: SearchChannel) -> &'static str {
    match channel {
        SearchChannel::Media => "search-media",
        SearchChannel::Characters => "search-characters",
        SearchChannel::Staff => "search-staff",
        SearchChannel::Users => "search-users",
    }
}

fn channel_retry_id(channel: SearchChannel) -> &'static str {
    match channel {
        SearchChannel::Media => "search-media-retry",
        SearchChannel::Characters => "search-characters-retry",
        SearchChannel::Staff => "search-staff-retry",
        SearchChannel::Users => "search-users-retry",
    }
}

fn channel_more_id(channel: SearchChannel) -> &'static str {
    match channel {
        SearchChannel::Media => "search-media-more",
        SearchChannel::Characters => "search-characters-more",
        SearchChannel::Staff => "search-staff-more",
        SearchChannel::Users => "search-users-more",
    }
}

fn channel_loading_prefix(channel: SearchChannel) -> &'static str {
    match channel {
        SearchChannel::Media => "search-media-loading",
        SearchChannel::Characters => "search-characters-loading",
        SearchChannel::Staff => "search-staff-loading",
        SearchChannel::Users => "search-users-loading",
    }
}

fn channel_spoken_id(channel: SearchChannel, tail: &'static str) -> ElementId {
    SharedString::from(format!("search-{}-{tail}", channel_key(channel))).into()
}

/// Whether a channel currently holds no results.
fn channel_items_empty(store: &Search, channel: SearchChannel) -> bool {
    match channel {
        SearchChannel::Media => store.items().is_empty(),
        SearchChannel::Characters => store.characters().is_empty(),
        SearchChannel::Staff => store.staff().is_empty(),
        SearchChannel::Users => store.users().is_empty(),
    }
}

/// A column of result pieces under the scope bar.
fn stack(parts: Vec<AnyElement>, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(theme.metrics.pad * 2.)
        .children(parts)
        .into_any_element()
}

/// The results grid: one media card per answer, the library grid's wrap at the
/// poster metric's width. A card opens the work's page.
fn media_grid(items: &[Media], cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let poster = theme.metrics.poster;
    div()
        .flex()
        .flex_wrap()
        .w_full()
        .gap_x(theme.metrics.pad * 2.)
        .gap_y(theme.metrics.pad)
        .children(
            items
                .iter()
                .enumerate()
                .map(|(index, media)| card(media, index, poster)),
        )
        .into_any_element()
}

/// The channel's grid, by which channel it is.
fn channel_grid(store: &Search, channel: SearchChannel, poster: Pixels, cx: &App) -> AnyElement {
    match channel {
        SearchChannel::Media => media_grid(store.items(), cx),
        SearchChannel::Characters => {
            people::character_grid(store.characters(), "search-characters-card", poster, cx)
        }
        SearchChannel::Staff => people::staff_grid(store.staff(), "search-staff-card", poster, cx),
        SearchChannel::Users => people::user_grid(store.users(), "search-users-card", poster, cx),
    }
}

/// A loading channel's section body: a short grid of skeletons in the
/// channel's shape.
fn channel_skeleton(channel: SearchChannel, poster: Pixels, cx: &App) -> AnyElement {
    match channel {
        SearchChannel::Media => media_loading(SECTION_SKELETON, cx),
        _ => people::skeleton_grid(
            channel_loading_prefix(channel),
            SECTION_SKELETON,
            poster,
            cx,
        ),
    }
}

/// The loading shape: a page-sized grid of skeleton cards.
fn media_loading(count: usize, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_wrap()
        .w_full()
        .gap_x(theme.metrics.pad * 2.)
        .gap_y(theme.metrics.pad)
        .children((0..count).map(|index| {
            MediaCard::new(("search-media-loading", index), MediaKind::Anime, "")
                .width(theme.metrics.poster)
                .loading()
        }))
        .into_any_element()
}

/// One channel's failure: the reason, and a Try again that reloads that
/// channel alone — from its first page when nothing stands, from the next page
/// when a tail failed behind loaded results.
fn channel_failure(
    channel: SearchChannel,
    reason: &str,
    store: Entity<Search>,
    cx: &App,
) -> AnyElement {
    let title = match channel {
        SearchChannel::Media => "Media did not load",
        SearchChannel::Characters => "Characters did not load",
        SearchChannel::Staff => "Staff did not load",
        SearchChannel::Users => "Users did not load",
    };
    let appending = store.read(cx).is_appending_channel(channel);
    Vacancy::new(title)
        .compact()
        .detail(reason.to_owned())
        .icon(icons::path("icons/wifi-off.svg"))
        .spoken(channel_spoken_id(channel, "lost"))
        .action(
            Button::new(channel_retry_id(channel))
                .secondary()
                .label(match appending {
                    true => "Loading…",
                    false => "Try again",
                })
                .disabled(appending)
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| {
                        if channel_items_empty(store, channel) {
                            store.retry_channel(channel, cx);
                        } else {
                            store.load_more_channel(channel, cx);
                        }
                    });
                }),
        )
        .into_any_element()
}

/// The channel's own Load more tail, while AniList reports a next page.
fn channel_tail(channel: SearchChannel, store: Entity<Search>, cx: &App) -> Option<AnyElement> {
    if !store.read(cx).has_next_of(channel) {
        return None;
    }
    let appending = store.read(cx).is_appending_channel(channel);
    Some(
        div()
            .flex()
            .w_full()
            .justify_center()
            .child(
                Button::new(channel_more_id(channel))
                    .secondary()
                    .label(match appending {
                        true => "Loading…",
                        false => "Load more",
                    })
                    .disabled(appending)
                    .on_click(move |_, _, cx| {
                        store.update(cx, |store, cx| store.load_more_channel(channel, cx));
                    }),
            )
            .into_any_element(),
    )
}

/// The shared empty vacancy for a ready scope with no results.
fn no_results(query: &str) -> AnyElement {
    Vacancy::new(format!("No results for '{query}'."))
        .compact()
        .icon(icons::path("icons/search.svg"))
        .spoken("search-empty")
        .into_any_element()
}

/// The people scope's empty vacancy: names its own kind.
fn empty_people(channel: SearchChannel, query: &str) -> AnyElement {
    let noun = match channel {
        SearchChannel::Characters => "characters",
        SearchChannel::Staff => "staff",
        SearchChannel::Users => "users",
        SearchChannel::Media => "results",
    };
    Vacancy::new(format!("No {noun} for '{query}'."))
        .compact()
        .icon(icons::path("icons/search.svg"))
        .spoken(channel_spoken_id(channel, "empty"))
        .into_any_element()
}

/// One result card, per kind: the cover over the truncated title, the
/// format-and-length eyebrow, the score-and-year detail under it. A click
/// opens the work's page.
fn card(media: &Media, index: usize, poster: Pixels) -> AnyElement {
    let kind = router_kind(media.kind);
    let media_id = media.id.get();
    let destination = Destination::Media(kind, media_id.to_string().into());
    MediaCard::new(
        ("search-card", index),
        kind,
        media.display_title().unwrap_or("Unknown").to_owned(),
    )
    .width(poster)
    .cover(cover_of(media))
    .eyebrow(eyebrow_of(media))
    .when_some(detail_of(media), |card, detail| card.detail(detail))
    .on_open(move |_, _, cx| navigate(destination.clone(), cx))
    .into_any_element()
}

/// The router kind a wire media kind names.
fn router_kind(kind: StoreKind) -> MediaKind {
    match kind {
        StoreKind::Anime => MediaKind::Anime,
        StoreKind::Manga => MediaKind::Manga,
    }
}

/// The cover address of a media, best size first.
fn cover_of(media: &Media) -> Option<String> {
    let cover = &media.cover_image;
    cover
        .extra_large
        .as_deref()
        .or(cover.large.as_deref())
        .or(cover.medium.as_deref())
        .map(str::to_owned)
}

/// The card's eyebrow: the release format, then the length it counts
/// against.
fn eyebrow_of(media: &Media) -> SharedString {
    let mut eyebrow = String::from(format_name(media.format));
    let length = match router_kind(media.kind) {
        MediaKind::Anime => media.episodes.map(|count| format!("{count} episodes")),
        MediaKind::Manga => media
            .chapters
            .map(|count| format!("{count} chapters"))
            .or_else(|| media.volumes.map(|count| format!("{count} volumes"))),
    };
    if let Some(length) = length {
        eyebrow.push_str(" · ");
        eyebrow.push_str(&length);
    }
    SharedString::from(eyebrow)
}

/// The card's detail: the score AniList averages, then the release year.
fn detail_of(media: &Media) -> Option<SharedString> {
    let score = media.average_score.map(|score| format!("{score}%"));
    let year = media.season_year.map(|year| year.to_string());
    let line = match (score, year) {
        (Some(score), Some(year)) => Some(format!("{score} · {year}")),
        (score, None) => score,
        (None, year) => year,
    };
    line.map(SharedString::from)
}

/// The release format's name.
fn format_name(format: state::MediaFormat) -> &'static str {
    match format {
        state::MediaFormat::Tv => "TV",
        state::MediaFormat::TvShort => "TV short",
        state::MediaFormat::Movie => "Movie",
        state::MediaFormat::Special => "Special",
        state::MediaFormat::Ova => "OVA",
        state::MediaFormat::Ona => "ONA",
        state::MediaFormat::Music => "Music",
        state::MediaFormat::Manga => "Manga",
        state::MediaFormat::Novel => "Novel",
        state::MediaFormat::OneShot => "One shot",
        state::MediaFormat::Unknown => "Unknown",
    }
}
