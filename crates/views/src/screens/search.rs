//! The Search screen: the results the title bar's query asked for. The page
//! holds no state of its own — it reads the [`Search`] store the bar's Enter
//! drives, asks it to fetch while it is on view, and lays out what it holds:
//! the page header with the query echoed, an All/Anime/Manga filter that
//! refetches by kind, and the media cards' grid, honest through loading,
//! empty and failure, with a Load more tail while AniList reports more pages.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, Pixels, Render,
    ScrollHandle, SharedString, Window, div,
};
use router::{Destination, MediaKind, navigate};
use state::{Media, MediaKind as StoreKind, Search, SearchState};
use ui::{ActiveTheme as _, Button, Scrollbar, Scroller, TabBar, Vacancy};

use crate::chrome::Chrome;
use crate::shared::PageHeader;
use crate::shared::media_card::MediaCard;

/// How many skeleton cards a loading grid lays out, in the shape one page
/// of results fills.
const SKELETON: usize = 12;

pub(crate) struct SearchView {
    store: Entity<Search>,
    bar: Entity<Scrollbar>,
    focus: FocusHandle,
}

impl Focusable for SearchView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The kind filter the page's segmented control walks: everything, or one
/// kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    All,
    Anime,
    Manga,
}

const FILTERS: [Filter; 3] = [Filter::All, Filter::Anime, Filter::Manga];

impl Filter {
    /// The chip's name.
    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Anime => "Anime",
            Self::Manga => "Manga",
        }
    }

    /// The store kind the filter holds: `None` is every kind.
    fn kind(self) -> Option<StoreKind> {
        match self {
            Self::All => None,
            Self::Anime => Some(StoreKind::Anime),
            Self::Manga => Some(StoreKind::Manga),
        }
    }

    /// The filter a store kind answers, so the control lights the one in
    /// force.
    fn of(kind: Option<StoreKind>) -> Self {
        match kind {
            None => Self::All,
            Some(StoreKind::Anime) => Self::Anime,
            Some(StoreKind::Manga) => Self::Manga,
        }
    }
}

impl SearchView {
    /// Builds the screen over the running app's search store.
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let store = Search::global(cx);
        let me = cx.entity_id();
        let bar = cx.new(|_| Scrollbar::new(ScrollHandle::new()).watching(me));
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            bar,
            focus: cx.focus_handle(),
        }
    }

    /// The kind filter row, over the results. A pick asks the store to
    /// refetch by that kind at once.
    fn filter(&self, cx: &Context<Self>) -> AnyElement {
        let chosen = Filter::of(self.store.read(cx).kind());
        let store = self.store.clone();
        div()
            .flex()
            .flex_none()
            .child(
                TabBar::segmented(
                    "search-filter",
                    FILTERS.into_iter().map(|filter| (filter, filter.label())),
                    chosen,
                    move |filter, _, cx| {
                        store.update(cx, |store, cx| store.set_kind(filter.kind(), cx));
                    },
                )
                .into_any_element(),
            )
            .into_any_element()
    }
}

impl Render for SearchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The store's load follows the page on screen, the way the profile's
        // does: a query that changed under the bar fetches here, a loaded
        // one costs nothing, so this stays cheap on every repaint.
        self.store.update(cx, |store, cx| store.ensure(cx));

        let theme = *cx.theme();
        let pad = theme.metrics.inset;
        let page_w = Chrome::page(window, cx);
        let content_w = (page_w - pad * 2.).max(theme.metrics.poster * 2.);
        let query = self.store.read(cx).query().to_owned();
        let state = self.store.read(cx).state().clone();

        let body = if query.is_empty() {
            // Reached without a query, say by the open-search keybind: the
            // page keeps its silence until the bar hands one over.
            Vacancy::new("Search from the bar above.")
                .compact()
                .icon(icons::path("icons/search.svg"))
                .spoken("search-prompt")
                .into_any_element()
        } else {
            match &state {
                SearchState::Loading => loading_grid(cx),
                SearchState::Failed(reason) => {
                    let failed = failure(reason, self.store.clone());
                    match self.store.read(cx).items().is_empty() {
                        true => failed,
                        false => div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .gap(theme.metrics.pad * 2.)
                            .child(self.grid(cx))
                            .child(failed)
                            .into_any_element(),
                    }
                }
                SearchState::Ready if self.store.read(cx).items().is_empty() => {
                    Vacancy::new(format!("No results for '{query}'."))
                        .compact()
                        .icon(icons::path("icons/search.svg"))
                        .spoken("search-empty")
                        .into_any_element()
                }
                SearchState::Ready => {
                    let store = self.store.clone();
                    let tail = self.store.read(cx).has_next().then(|| {
                        div()
                            .flex()
                            .w_full()
                            .justify_center()
                            .child(
                                Button::new("search-more")
                                    .secondary()
                                    .label(match store.read(cx).is_appending() {
                                        true => "Loading…",
                                        false => "Load more",
                                    })
                                    .disabled(store.read(cx).is_appending())
                                    .on_click(move |_, _, cx| {
                                        store.update(cx, |store, cx| store.load_more(cx));
                                    }),
                            )
                            .into_any_element()
                    });
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .gap(theme.metrics.pad * 2.)
                        .child(self.grid(cx))
                        .children(tail)
                        .into_any_element()
                }
            }
        };

        div()
            .id("search-screen")
            .role(Role::Main)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .text_color(theme.foreground)
            .track_focus(&self.focus)
            .child(
                Scroller::new("search-scroll", &self.bar)
                    .h_full()
                    .hold()
                    .fade_scrolled(theme.metrics.inset)
                    .fade_remaining(theme.metrics.inset)
                    .child(
                        div().flex().w_full().justify_center().child(
                            div()
                                .w(content_w)
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(theme.metrics.pad * 2.)
                                .pt(theme.metrics.pad)
                                .pb(theme.metrics.inset)
                                .child(
                                    PageHeader::new("Search").when(!query.is_empty(), |header| {
                                        header.detail(query.clone())
                                    }),
                                )
                                .when(!query.is_empty(), |column| column.child(self.filter(cx)))
                                .child(body),
                        ),
                    ),
            )
            .into_any_element()
    }
}

impl SearchView {
    /// The results grid: one media card per answer, the library grid's
    /// wrap at the poster metric's width. A card opens the work's page.
    fn grid(&self, cx: &App) -> AnyElement {
        let theme = *cx.theme();
        let poster = theme.metrics.poster;
        let items = self.store.read(cx).items().to_vec();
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
}

/// The loading shape: a page-sized grid of skeleton cards.
fn loading_grid(cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_wrap()
        .w_full()
        .gap_x(theme.metrics.pad * 2.)
        .gap_y(theme.metrics.pad)
        .children((0..SKELETON).map(|index| {
            MediaCard::new(("search-loading", index), MediaKind::Anime, "")
                .width(theme.metrics.poster)
                .loading()
        }))
        .into_any_element()
}

/// The failure shape: the reason, and a retry that loads again — from the
/// first page where nothing stands, from the next one where results do.
fn failure(reason: &str, retry: Entity<Search>) -> AnyElement {
    Vacancy::new("Search did not load")
        .compact()
        .detail(reason)
        .icon(icons::path("icons/wifi-off.svg"))
        .spoken("search-lost")
        .action(
            Button::new("search-retry")
                .secondary()
                .label("Try again")
                .on_click(move |_, _, cx| {
                    retry.update(cx, |store, cx| {
                        if store.items().is_empty() {
                            store.retry(cx);
                        } else {
                            store.load_more(cx);
                        }
                    });
                }),
        )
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
