//! The Review screen: one AniList user review, opened by its own id.
//!
//! The screen holds no review data of its own: everything comes through the
//! [`ReviewStore`] (which loads `Review(id:)` and keeps the last pages on a
//! small shelf). It mirrors only the destination it shows: the review id
//! parsed out of it, or the raw id string that did not parse.
//!
//! Layout: a centred reading column — the back-to-media breadcrumb (cover
//! and title, opening the media page), the review's title (AniList's
//! `summary`), the author row with the date and the score badge, the
//! AniList/media actions, and the full body through the markdown pipeline
//! inside a scrolling column with fade bands. Loading, failure and invalid-id
//! states stay honest.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, Global, IntoElement,
    Pixels, Render, SharedString, Window, div, px, svg,
};
use router::{Destination, MediaKind, navigate};
use state::{ReviewFull, ReviewId, ReviewState, ReviewStore};
use ui::{
    ActiveTheme as _, Artwork, Avatar, Button, Label, Scrollbar, Scroller, Skeleton, Text, Vacancy,
    tabular,
};

use crate::chrome::Chrome;
use crate::shared::date::calendar_date;
use crate::shared::markdown::Markdown;

/// The reading column's width as a share of the poster token; wider windows
/// keep the measure readable instead of stretching the body across the page.
const COLUMN_SHARE: f32 = 5.5;

/// The screen the shell holds, reachable by the harness through
/// [`ReviewView::global`].
struct Registered(Entity<ReviewView>);

impl Global for Registered {}

/// The Review screen. The shell builds it once; the router lands on it for
/// every `Destination::Review`.
pub struct ReviewView {
    store: Entity<ReviewStore>,
    /// The destination payload on screen, kept so a re-show of the same page
    /// does not reset anything.
    shown: Option<(MediaKind, SharedString)>,
    /// The id parsed out of the destination, when it is one.
    parsed: Option<ReviewId>,
    /// The raw destination id when it did not parse; the page answers its
    /// own failure then and never asks the store.
    invalid: Option<SharedString>,
    bar: Entity<Scrollbar>,
    focus: FocusHandle,
}

impl Focusable for ReviewView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ReviewView {
    /// Builds the screen over the running app's review store.
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let store = ReviewStore::global(cx);
        let me = cx.entity_id();
        let bar = cx.new(|_| Scrollbar::new(gpui::ScrollHandle::new()).watching(me));
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        // The page margins the chrome publishes move the content column.
        let chrome = Chrome::entity(cx);
        cx.observe(&chrome, |_, _, cx| cx.notify()).detach();
        let view = Self {
            store,
            shown: None,
            parsed: None,
            invalid: None,
            bar,
            focus: cx.focus_handle(),
        };
        // The harness reaches the screen through this registration.
        cx.set_global(Registered(cx.entity()));
        view
    }

    /// The review screen the shell built.
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<Registered>().0.clone()
    }

    /// The page's scrollbar, for the harness: a capture scrolls the page
    /// through it rather than synthesizing wheel input.
    pub fn scrollbar(&self) -> Entity<Scrollbar> {
        self.bar.clone()
    }

    /// Shows the page `destination` names: the kind it was opened from and
    /// the raw review id string. An id that does not parse shows the honest
    /// failure page without ever asking the store.
    pub fn show(&mut self, kind: MediaKind, id: SharedString, cx: &mut Context<Self>) {
        if self.shown.as_ref() == Some(&(kind, id.clone())) {
            return;
        }
        self.shown = Some((kind, id.clone()));
        match id.trim().parse::<u32>() {
            Ok(raw) => {
                let id = ReviewId(raw);
                self.parsed = Some(id);
                self.invalid = None;
                self.store.update(cx, |store, cx| store.show(id, cx));
                // A new page starts at its top, even when it comes from the
                // shelf and no load follows.
                self.bar.update(cx, |bar, _| bar.place(px(0.)));
            }
            Err(_) => {
                self.parsed = None;
                self.invalid = Some(id);
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------------- page

    /// The loaded review: one centred reading column through a scrolling
    /// region with the fade bands a long page reads by.
    fn page(&self, review: &ReviewFull, column_w: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let body = review.body.as_deref().unwrap_or_default();
        let content: AnyElement = if body.trim().is_empty() {
            div()
                .min_w_0()
                .text_size(theme.text(Text::Small))
                .text_color(theme.muted_foreground)
                .child("This review has no body.")
                .into_any_element()
        } else {
            Markdown::new(
                format!("review-body-{}", review.id.unwrap_or_default()),
                body,
            )
            .into_any_element()
        };
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                Scroller::new("review-scroll", &self.bar)
                    .hold()
                    .fade_scrolled(theme.metrics.inset)
                    .fade_remaining(theme.metrics.inset)
                    .child(
                        div().flex().w_full().justify_center().child(
                            div()
                                .flex()
                                .flex_col()
                                .w(column_w)
                                .min_w_0()
                                .pt(theme.metrics.inset)
                                .pb(pad * 4.)
                                .gap(pad * 2.)
                                .child(self.header(review, cx))
                                .child(content),
                        ),
                    ),
            )
            .into_any_element()
    }

    /// The review's header: the media breadcrumb, the title, the author and
    /// score row, and the actions.
    fn header(&self, review: &ReviewFull, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;

        let breadcrumb = review.media.as_ref().map(|media| {
            let kind = router_kind(media.kind);
            let media_id = media.id.get().to_string();
            let title = media.display_title().unwrap_or("Unknown").to_owned();
            let cover = media
                .cover_image
                .medium
                .as_deref()
                .filter(|url| !url.is_empty())
                .map(SharedString::from);
            div()
                .id("review-media-link")
                .role(Role::Button)
                .aria_label(format!("Open {title}"))
                .flex()
                .items_center()
                .self_start()
                .min_w_0()
                .gap(pad / 2.)
                .rounded(theme.radius)
                .pr(pad)
                .cursor_pointer()
                .hover(|style| style.bg(theme.table_hover))
                .on_click(move |_, _, cx| {
                    navigate(
                        Destination::Media(kind, SharedString::from(media_id.clone())),
                        cx,
                    )
                })
                .child(
                    Artwork::new(cover)
                        .id("review-media-cover")
                        .size(theme.metrics.thumb)
                        .corner_radius(theme.radius)
                        .fallback(icons::path(match kind {
                            MediaKind::Anime => "icons/tv.svg",
                            MediaKind::Manga => "icons/library-big.svg",
                        }))
                        .flex_none(),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.text(Text::Small))
                        .text_color(theme.muted_foreground)
                        .child(title),
                )
                .child(
                    svg()
                        .path(icons::path("icons/chevron-right.svg"))
                        .size(theme.text(Text::Small))
                        .flex_none()
                        .text_color(theme.muted_foreground),
                )
                .into_any_element()
        });

        let title: SharedString = review
            .summary
            .as_deref()
            .map(str::trim)
            .filter(|summary| !summary.is_empty())
            .unwrap_or("Untitled review")
            .to_owned()
            .into();

        let user = review.user.as_ref();
        let author: SharedString = user
            .map(|user| user.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Someone".to_owned())
            .into();
        let avatar = user
            .and_then(|user| {
                user.avatar
                    .large
                    .as_deref()
                    .or(user.avatar.medium.as_deref())
            })
            .filter(|url| !url.is_empty())
            .map(SharedString::from);
        let date: SharedString = match review.created_at {
            Some(seconds) => calendar_date(seconds).into(),
            None => "—".into(),
        };

        let score: SharedString = match review.score {
            Some(score) => format!("{score} / 100").into(),
            None => "Unscored".into(),
        };
        let score_panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .px(pad)
            .py(pad / 2.)
            .rounded(theme.radius)
            .bg(ui::motion::mix(theme.secondary, theme.primary, 0.18))
            .child(
                div()
                    .text_size(theme.text(Text::Heading))
                    .font_features(tabular())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(score),
            )
            .child(
                div()
                    .text_size(theme.text(Text::Tiny))
                    .text_color(theme.muted_foreground)
                    .child("Score"),
            );

        let site_url = review
            .site_url
            .as_deref()
            .filter(|url| !url.is_empty())
            .map(SharedString::from);
        let browser = Button::new("review-open-browser")
            .secondary()
            .icon(icons::path("icons/external-link.svg"))
            .label("Open on AniList")
            .disabled(site_url.is_none())
            .on_click({
                let url = site_url.unwrap_or_else(|| SharedString::from(""));
                move |_, _, cx| cx.open_url(&url)
            });
        let open_media = review.media.as_ref().map(|media| {
            let kind = router_kind(media.kind);
            let media_id = media.id.get().to_string();
            Button::new("review-open-media")
                .secondary()
                .label("Open media")
                .on_click(move |_, _, cx| {
                    navigate(
                        Destination::Media(kind, SharedString::from(media_id.clone())),
                        cx,
                    )
                })
                .into_any_element()
        });

        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(pad * 1.5)
            .children(breadcrumb)
            .child(
                Label::new(title)
                    .heading("review-title", 1)
                    .text_size(theme.text(Text::Title))
                    .min_w_0(),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .min_w_0()
                    .gap(pad * 2.)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .min_w_0()
                            .gap(pad)
                            .child(
                                Avatar::new(avatar)
                                    .size(theme.metrics.control * 1.5)
                                    .fallback(icons::path("icons/user.svg")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .gap(pad / 4.)
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(theme.text(Text::Small))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .child(author),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(theme.text(Text::Tiny))
                                            .font_features(tabular())
                                            .text_color(theme.muted_foreground)
                                            .child(date),
                                    ),
                            ),
                    )
                    .child(score_panel),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(pad)
                    .child(browser)
                    .children(open_media),
            )
            .child(div().h(px(1.)).w_full().bg(theme.border))
            .into_any_element()
    }

    /// The skeleton a loading review shows, shaped like the header and body
    /// to come.
    fn loading_page(&self, column_w: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                Scroller::new("review-scroll", &self.bar).child(
                    div().flex().w_full().justify_center().child(
                        div()
                            .flex()
                            .flex_col()
                            .w(column_w)
                            .min_w_0()
                            .pt(theme.metrics.inset)
                            .pb(pad * 4.)
                            .gap(pad * 2.)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(pad / 2.)
                                    .child(Skeleton::new().size(theme.metrics.thumb))
                                    .child(
                                        Skeleton::new()
                                            .w(theme.metrics.poster * 2.)
                                            .h(theme.text(Text::Small)),
                                    ),
                            )
                            .child(
                                Skeleton::new()
                                    .w(theme.metrics.poster * 4.)
                                    .h(theme.text(Text::Title)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(pad)
                                    .child(
                                        Skeleton::new().circle().size(theme.metrics.control * 1.5),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(pad / 2.)
                                            .child(
                                                Skeleton::new()
                                                    .w(theme.metrics.poster)
                                                    .h(theme.text(Text::Small)),
                                            )
                                            .child(
                                                Skeleton::new()
                                                    .w(theme.metrics.poster / 2.)
                                                    .h(theme.text(Text::Tiny)),
                                            ),
                                    ),
                            )
                            .children(
                                (0..8).map(|_| Skeleton::new().w_full().h(theme.text(Text::Body))),
                            ),
                    ),
                ),
            )
            .into_any_element()
    }

    /// The vacancy a failed load shows, with the reason and a retry.
    fn failure_page(&self, reason: &str, _cx: &Context<Self>) -> AnyElement {
        let store = self.store.clone();
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(
                Vacancy::new("This review did not load")
                    .detail(reason)
                    .icon(icons::path("icons/wifi-off.svg"))
                    .spoken("review-failed-vacancy")
                    .action(
                        Button::new("review-retry")
                            .secondary()
                            .label("Try again")
                            .on_click(move |_, _, cx| {
                                store.update(cx, |store, cx| store.retry(cx));
                            }),
                    ),
            )
            .into_any_element()
    }

    /// The vacancy a destination that never parsed shows: nothing was asked
    /// of the API, so there is nothing to retry.
    fn invalid_page(&self, raw: &SharedString, _cx: &Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(
                Vacancy::new("That is not an AniList review id")
                    .detail(format!("“{raw}” does not name a review."))
                    .icon(icons::path("icons/info.svg"))
                    .spoken("review-invalid-vacancy"),
            )
            .into_any_element()
    }
}

impl Render for ReviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let sides = Chrome::sides(theme.metrics.pad, window, cx);
        let page_w = Chrome::page(window, cx);
        let available = (page_w - sides.left - sides.right).max(theme.metrics.poster * 2.);
        let column_w = available.min(theme.metrics.poster * COLUMN_SHARE);

        let state = self.store.read(cx).state().cloned();
        let review = self.parsed.and_then(|id| self.store.read(cx).review(id));

        let body: AnyElement = if let Some(raw) = self.invalid.clone() {
            self.invalid_page(&raw, cx)
        } else if let (Some(_), Some(ReviewState::Ready)) = (self.parsed, state.as_ref()) {
            match review {
                Some(review) => self.page(&review, column_w, cx),
                None => self.failure_page("The review was not ready.", cx),
            }
        } else if let Some(ReviewState::Failed(reason)) = state.as_ref() {
            self.failure_page(reason, cx)
        } else {
            self.loading_page(column_w, cx)
        };

        div()
            .id("review-screen")
            .role(Role::Main)
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .h_full()
            .min_h_0()
            .min_w_0()
            .text_color(theme.foreground)
            .track_focus(&self.focus)
            .pl(sides.left)
            .pr(sides.right)
            .pt(theme.metrics.pad * 1.5)
            .pb(theme.metrics.pad * 3.)
            .child(body)
    }
}

/// The router kind a wire media kind names.
fn router_kind(kind: state::MediaKind) -> MediaKind {
    match kind {
        state::MediaKind::Anime => MediaKind::Anime,
        state::MediaKind::Manga => MediaKind::Manga,
    }
}
