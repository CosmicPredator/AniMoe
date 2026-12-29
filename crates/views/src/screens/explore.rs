//! The Explore screen: AniList's browse shelves for one kind on one page,
//! common to anime and manga. The page's kind switch is the segmented Anime |
//! Manga control in the header; a pick navigates to that kind's `Discover`
//! destination, so the trail walks the kinds and Back returns through them,
//! the way the library tabs do. Under the header, one shelf per browse
//! bucket — Trending Now, All-Time Popular, Upcoming Next Season (anime) or
//! Upcoming (manga), and Top Rated — each a lazy `ExploreShelf` store of its
//! own: fetched when the page shows, kept on revisits, and retried from the
//! page on a failure, so one slow or failing call never holds the others.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    Pixels, Render, ScrollHandle, SharedString, Window, div, relative,
};
use router::{Destination, MediaKind, navigate};
use state::{ExploreShelf, Media, Shelf, ShelfState};
use ui::{ActiveTheme as _, Button, LEADING, Label, Scrollbar, Scroller, TabBar, Text, Vacancy};

use crate::chrome::Chrome;
use crate::screens::home::{cover_of, eyebrow_of, router_kind, section_frame};
use crate::screens::library::state_kind;
use crate::shared::media_card::MediaCard;

/// How many cards a shelf lays out, the home shelf's count.
const SHELF_SHOWN: usize = 10;
/// The glyph a failed load stands in with.
const LOST_ICON: &str = "icons/wifi-off.svg";

/// An Explore page: both kinds' shelves at the ready, the kind on screen in
/// `kind` and every shelf fetched only when its page shows.
pub struct ExploreView {
    kind: MediaKind,
    /// The two kinds' shelves, each kind's four in `Shelf::ALL` order.
    shelves: [[Entity<ExploreShelf>; 4]; 2],
    bar: Entity<Scrollbar>,
    focus: FocusHandle,
}

impl Focusable for ExploreView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ExploreView {
    /// Builds the screen over the shelf stores, registering it as the
    /// crate's one Explore screen.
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
        // The page margins the chrome publishes move this page, so it
        // repaints when they do.
        let chrome = Chrome::entity(cx);
        cx.observe(&chrome, |_, _, cx| cx.notify()).detach();

        Self {
            kind: MediaKind::Anime,
            shelves,
            bar,
            focus: cx.focus_handle(),
        }
    }

    /// Shows the page for `destination`'s kind: the kind switch moves, and
    /// that kind's shelves fetch now if they have nothing to show yet (a
    /// loaded shelf is kept, so revisits cost no request).
    pub fn show(&mut self, destination: &Destination, cx: &mut Context<Self>) {
        let Destination::Discover(kind) = destination else {
            return;
        };
        self.kind = *kind;
        for shelf in &self.shelves[kind_index(*kind)] {
            shelf.update(cx, |shelf, cx| shelf.ensure(cx));
        }
        cx.notify();
    }

    // ------------------------------------------------------- page pieces

    /// The page header, in the library's typography: the display title
    /// alone on its row, the Anime | Manga switch on the row below.
    fn header(&self, cx: &App) -> AnyElement {
        let theme = *cx.theme();
        let kind = self.kind;
        let switch = TabBar::segmented(
            "explore-kind",
            MediaKind::ALL.into_iter().map(|tab| (tab, tab.name())),
            kind,
            move |picked, _, cx| {
                if *picked != kind {
                    navigate(Destination::Discover(*picked), cx);
                }
            },
        )
        .name("Explore media kind");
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
            .child(div().flex().w_full().min_w_0().items_center().child(switch))
            .into_any_element()
    }

    /// One shelf: its lazy store's state drawn as the section body — the
    /// skeleton while loading, the reason and a retry where a load failed,
    /// and the cards once it is ready, or the honest vacancy when the bucket
    /// came back empty.
    fn shelf(&self, which: Shelf, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let poster = theme.metrics.poster;
        let kind = self.kind;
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
                        explore_card(media, which, index, poster).into_any_element()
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
        let theme = *cx.theme();
        let pad = theme.metrics.inset;
        let content_w = (Chrome::page(window, cx) - pad * 2.).max(theme.metrics.poster * 2.);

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
                                .child(self.shelf(Shelf::Trending, cx))
                                .child(self.shelf(Shelf::Popular, cx))
                                .child(self.shelf(Shelf::Upcoming, cx))
                                .child(self.shelf(Shelf::TopRated, cx)),
                        ),
                    ),
            )
            .into_any_element()
    }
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

/// One shelf card: the media's title and cover, the format and length as the
/// eyebrow, the score and year as the detail, and a click to its page.
fn explore_card(media: &Media, which: Shelf, index: usize, poster: Pixels) -> MediaCard {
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
    MediaCard::new((section_id(which), index), kind, title)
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
