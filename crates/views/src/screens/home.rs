//! The Home screen: the signed-in dashboard. A frosted header bar that the
//! page scrolls under — the greeting and the day — then two columns: Your
//! activity fills the left column (the feed's Following and Global slices
//! over a pane that loads the next page as its scroller nears the bottom),
//! while Quick update, AniList's trending shelf, and the recently touched
//! shelf stack in the right. Narrow windows stack everything in one column.
//!
//! The screen holds no collection data of its own: it reads both kinds'
//! [`Library`] entities (loaded eagerly at sign-in), the [`ActivityFeed`]
//! (loaded on `SignedIn`, switched between its Following and Global slices
//! here) and the [`Trending`] shelf (fetched when the page shows). Saves go
//! through the libraries' own optimistic `save_entry` path; a failed save is
//! toasted by the Library screen's subscription, so one failure speaks once
//! whatever page started it.

use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    Anchor, AnchoredPositionMode, AnyElement, App, ClickEvent, Context, ElementId, Entity,
    FocusHandle, Focusable, FontWeight, IntoElement, MouseButton, Pixels, Render, ScrollDelta,
    ScrollEvent, ScrollHandle, SharedString, TextAlign, Window, anchored, deferred, div, point, px,
    relative,
};
use router::{Destination, LibraryTab, MediaKind, navigate};
use state::{
    Activity, ActivityFeed, ActivityFeedState, ActivityScope, EntryEdit, Library, LibraryState,
    Media, MediaId, MediaListEntry, MediaListStatus, Session, SessionEvent, Trending,
    TrendingState, display_title, title_language,
};
use ui::{
    ActiveTheme as _, Artwork, Avatar, Button, Glass as _, Glow, Glowing as _, HoverFade,
    IconButton, LEADING, Label, Motion, POSTER_RATIO, PRESS_SCALE_CARD, Pressing as _, Room,
    Scrollbar, Scroller, Skeleton, Spinner, TabBar, Text, Vacancy, blurring, glow_fill, scrolled,
    tabular,
};

use crate::LibraryView;
use crate::ToastStack;
use crate::chrome::Chrome;
use crate::shared::activity_row::{near_bottom, request_more};
use crate::shared::date::timezone_offset;
use crate::shared::media_card::{MediaCard, Step, step_control_sized};
use crate::shared::status::Status;

/// How many cards a shelf lays out.
const SHELF_SHOWN: usize = 10;
/// The fallback glyphs an avatar and a vacancy stand in with.
const AVATAR_FALLBACK: &str = "icons/user-round.svg";
const LOST_ICON: &str = "icons/wifi-off.svg";
const ACTIVITY_ICON: &str = "icons/message-circle.svg";
pub struct HomeView {
    toasts: Entity<ToastStack>,
    session: Entity<Session>,
    trending: Entity<Trending>,
    activity: Entity<ActivityFeed>,
    /// The right-hand column's scrollbar, shared by the stacked narrow layout.
    right_bar: Entity<Scrollbar>,
    /// The activity pane's own inset bar, the corner panel's look.
    pane_bar: Entity<Scrollbar>,
    /// Whether the frame after the next should re-check the activity pane
    /// against its bottom once the latest layout is in.
    pane_probe: bool,
    focus: FocusHandle,
}

impl Focusable for HomeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl HomeView {
    /// Builds the screen over the running app's stores and the shell's toast
    /// stack, registering it as the crate's one home screen.
    pub fn new(toasts: Entity<ToastStack>, cx: &mut Context<Self>) -> Self {
        let session = Session::global(cx);
        let trending = Trending::global(cx);
        let activity = ActivityFeed::global(cx);
        let me = cx.entity_id();
        let right_bar = cx.new(|_| Scrollbar::new(ScrollHandle::new()).watching(me));
        let pane_bar = cx.new(|_| Scrollbar::inset().thin().watching(me));
        // Dragging the pane's own scrollbar bypasses the wheel listener, so
        // its guard asks for the next page near the bottom too.
        let pane_scroll = pane_bar.read(cx).scroll().clone();
        let pane_activity = activity.clone();
        pane_bar.update(cx, |bar, _| {
            bar.set_scroll_guard(move |_, cx: &mut App| -> Option<Pixels> {
                let near = near_bottom(
                    scrolled(&pane_scroll),
                    pane_scroll.max_offset().y,
                    pane_scroll.bounds().size.height,
                    cx,
                );
                if near {
                    let scope = pane_activity.read(cx).scope();
                    request_more(&pane_activity, scope, cx);
                }
                None
            });
        });

        // The Home pane opens on Following; the title-bar panel reads and
        // refreshes its own Own scope explicitly.
        activity.update(cx, |activity, cx| {
            activity.set_scope(ActivityScope::Following, cx);
        });
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        // Sign-out clears the store back to its own default; signing in puts
        // Home back on Following.
        cx.subscribe(&session, |this, _, event: &SessionEvent, cx| {
            if matches!(event, SessionEvent::SignedIn) {
                let activity = this.activity.clone();
                activity.update(cx, |activity, cx| {
                    activity.set_scope(ActivityScope::Following, cx);
                });
            }
        })
        .detach();
        cx.observe(&trending, |_, _, cx| cx.notify()).detach();
        // Any activity change (a page landing, a scope switch, a failure)
        // arms one bottom re-check for the frame after the new rows lay out.
        cx.observe(&activity, |this, _, cx| {
            this.pane_probe = true;
            cx.notify();
        })
        .detach();
        // Both kinds' libraries paint sections here; a save landing or
        // failing anywhere repaints the page. Save failures are toasted once
        // by the library screen, which stays subscribed for the whole session.
        for library in [
            library_of(cx, MediaKind::Anime),
            library_of(cx, MediaKind::Manga),
        ] {
            cx.observe(&library, |_, _, cx| cx.notify()).detach();
        }
        // The page margins the chrome publishes move this page, so it
        // repaints when they do.
        let chrome = Chrome::entity(cx);
        cx.observe(&chrome, |_, _, cx| cx.notify()).detach();

        Self {
            toasts,
            session,
            trending,
            activity,
            right_bar,
            pane_bar,
            pane_probe: true,
            focus: cx.focus_handle(),
        }
    }

    /// Shows the page: `destination` must be Home, and the trending shelf
    /// fetches now if it has nothing to show yet (a loaded shelf is kept,
    /// so revisits cost no request).
    pub fn show(&mut self, destination: &Destination, cx: &mut Context<Self>) {
        let Destination::Home = destination else {
            return;
        };
        self.trending.update(cx, |trending, cx| trending.ensure(cx));
        // The store warms the default Following slice only; Global loads
        // lazily when picked, and Own when the title-bar panel opens.
        self.activity
            .update(cx, |activity, cx| activity.prefetch(cx));
        self.pane_probe = true;
        cx.notify();
    }

    // ------------------------------------------------------- page pieces

    /// The pinned header: the greeting block stands in a bar over the
    /// region's top, and the page's sections scroll under it. Both looks keep
    /// the page's own background — frosted over what scrolls beneath with
    /// Blur UI on, flat with it off — so the header and the sheet below read
    /// as one rounded surface against the sidebar instead of a lighter slab
    /// with its own corner.
    fn header_overlay(&self, content_w: Pixels, height: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let corners = Chrome::sheet_corners(cx);
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(height)
            .flex()
            .justify_center()
            .rounded_tl(corners.top_left)
            .rounded_tr(corners.top_right)
            // The bar sits over the page for good: a click meant for it stays
            // here, and never reaches the content scrolling beneath.
            .block_mouse_except_scroll()
            .map(|bar| match blurring(cx) {
                true => bar.page_bar(cx),
                false => bar.bg(theme.background),
            })
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .w(content_w)
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(self.greeting_row(cx)),
            )
            .into_any_element()
    }

    /// The greeting row: the day's words in the display scale, the viewer's
    /// name beside a quiet avatar, and the date line under it.
    fn greeting_row(&self, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let viewer = self.session.read(cx).viewer();
        let (name, avatar) = viewer
            .map(|viewer| {
                (
                    viewer.user.name.clone(),
                    viewer
                        .user
                        .avatar
                        .large
                        .clone()
                        .or_else(|| viewer.user.avatar.medium.clone()),
                )
            })
            .unwrap_or_else(|| ("friend".to_owned(), None));
        let greeting = match local_hour(cx) {
            0..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        };

        div()
            .flex()
            .items_center()
            .gap(pad * 2.)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(pad / 4.)
                    .child(
                        Label::new(format!("{greeting}, {name}."))
                            .heading("home-greeting", 1)
                            .text_size(theme.text(Text::Display))
                            .line_height(relative(LEADING))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        Label::new(date_line(cx))
                            .text_size(theme.text(Text::Small))
                            .line_height(relative(LEADING))
                            .text_color(theme.muted_foreground),
                    ),
            )
            .child(
                Avatar::new(avatar)
                    .size(theme.metrics.control * 1.5)
                    .fallback(icons::path(AVATAR_FALLBACK)),
            )
            .into_any_element()
    }

    /// The band's activity column: the feed's scope toggle over a bounded
    /// pane of the rows the title-bar panel uses. The pane scrolls whatever
    /// the feed has loaded behind its own inset bar, and the wheel stays
    /// with the pane until it reaches its end — then the page takes over,
    /// the way a capped tab row does.
    fn activity_section(&self, height: Option<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let store = self.activity.read(cx);
        let body = match store.state() {
            ActivityFeedState::Loading => rows_skeleton(cx),
            ActivityFeedState::Failed(reason) => {
                let store = self.activity.clone();
                Vacancy::new("Could not load.")
                    .compact()
                    .detail(reason)
                    .icon(icons::path(LOST_ICON))
                    .spoken("home-activity-lost")
                    .action(
                        Button::new("home-activity-retry")
                            .secondary()
                            .label("Retry")
                            .on_click(move |_, _, cx| {
                                store.update(cx, |store, cx| store.refresh(cx));
                            }),
                    )
                    .into_any_element()
            }
            ActivityFeedState::Ready if store.items().is_empty() => {
                Vacancy::new("Nothing here yet.")
                    .compact()
                    .icon(icons::path(ACTIVITY_ICON))
                    .spoken("home-activity-empty")
                    .into_any_element()
            }
            ActivityFeedState::Ready => {
                let rows: Vec<AnyElement> = store
                    .items()
                    .iter()
                    .enumerate()
                    .filter_map(|(index, entry)| self.activity_row(index, entry, cx))
                    .collect();
                let footer = if store.is_loading_more() {
                    Some(more_loading_row(cx))
                } else {
                    store
                        .more_error()
                        .map(|reason| more_failed_row(reason, self.activity.clone(), cx))
                };
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(theme.metrics.pad)
                    .py(theme.metrics.pad / 2.)
                    .children(rows)
                    .children(footer)
                    .into_any_element()
            }
        };
        // In the two-column desktop layout the activity pane fills the whole
        // left column; in the stacked narrow layout it keeps the old bounded
        // height. The toggle rides above it, hugging its chips.
        let pane = Scroller::new("home-activity-pane", &self.pane_bar)
            .h_full()
            .on_scroll(pane_wheel(self.pane_bar.clone(), self.activity.clone()))
            .child(body);
        match height {
            None => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .pl(theme.metrics.inset)
                .gap(theme.metrics.pad * 1.5)
                .child(
                    Label::new("Your activity")
                        .title()
                        .heading("home-activity", 2),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .gap(theme.metrics.pad)
                        .child(div().flex().flex_none().child(self.scope_toggle(cx)))
                        .child(div().flex_1().min_h_0().child(pane)),
                )
                .into_any_element(),
            Some(height) => {
                let column = div()
                    .flex()
                    .flex_col()
                    .gap(theme.metrics.pad)
                    .h(height)
                    .child(div().flex().flex_none().child(self.scope_toggle(cx)))
                    .child(div().flex_1().min_h_0().child(pane));
                section_frame(
                    "Your activity",
                    "home-activity",
                    column.into_any_element(),
                    cx,
                )
            }
        }
    }

    /// The scope toggle: the feed's two site-wide slices in one segmented
    /// control, the scope in force lit. The Home pane leaves the viewer's
    /// own slice to the title-bar panel; a pick shows that scope's cached
    /// rows when it has them and only loads an empty or failed slice. The
    /// store's own loading and failure states speak through the pane.
    fn scope_toggle(&self, cx: &Context<Self>) -> AnyElement {
        let activity = self.activity.clone();
        let chosen = self.activity.read(cx).scope();
        TabBar::segmented(
            "home-activity-scope",
            [ActivityScope::Following, ActivityScope::Global]
                .into_iter()
                .map(|scope| (scope, scope_chip(scope))),
            chosen,
            move |scope, _, cx| {
                activity.update(cx, |store, cx| store.set_scope(*scope, cx));
            },
        )
        .into_any_element()
    }

    /// The trending shelf, from the lazy store the page fetches on show. A
    /// failed load is a quiet line with a retry, never a dead page.
    fn trending(&self, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let poster = theme.metrics.poster;
        let store = self.trending.read(cx);
        let body = match store.state() {
            TrendingState::Loading => shelf_skeleton(poster, cx),
            TrendingState::Failed(reason) => {
                let store = self.trending.clone();
                Vacancy::new("Trending could not load")
                    .compact()
                    .detail(reason)
                    .icon(icons::path(LOST_ICON))
                    .spoken("home-trending-lost")
                    .action(
                        Button::new("home-trending-retry")
                            .secondary()
                            .label("Try again")
                            .on_click(move |_, _, cx| {
                                store.update(cx, |store, cx| store.retry(cx));
                            }),
                    )
                    .into_any_element()
            }
            TrendingState::Ready => {
                let cards: Vec<AnyElement> = store
                    .items()
                    .iter()
                    .take(SHELF_SHOWN)
                    .enumerate()
                    .map(|(index, media)| trending_card(media, index, poster).into_any_element())
                    .collect();
                if cards.is_empty() {
                    Vacancy::new("Nothing is trending right now.")
                        .compact()
                        .spoken("home-trending-empty")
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
        section_frame("Trending now", "home-trending", body, cx)
    }

    /// One activity row: the shared enriched row content — the leading
    /// face, the author's name, the action line, and the like/replies/share
    /// interactions — inside the band's hover row. The Home band asks for
    /// rich content, so user-authored texts render as markdown; a list
    /// entry opens its media page, while enriched text keeps its own links
    /// and interactions.
    fn activity_row(
        &self,
        index: usize,
        activity: &Activity,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        use std::rc::Rc;
        let theme = *cx.theme();
        if matches!(activity, Activity::Unknown) {
            return None;
        }
        let media = match activity {
            Activity::List { media, .. } => media.clone(),
            _ => None,
        };
        let url = state::activity_permalink(activity);
        let on_open = Rc::new(
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| match &media {
                Some(media) => navigate(
                    Destination::Media(router_kind(media.kind), media.id.get().to_string().into()),
                    cx,
                ),
                None => cx.open_url(&url),
            },
        );
        let content = crate::shared::activity_row::activity_row_content(
            SharedString::from(format!("home-activity-{index}")).into(),
            activity,
            cx,
            &self.toasts,
            theme.metrics.control,
            Some(on_open),
        );
        Some(
            div()
                .id(("home-activity-row", index))
                .role(Role::Button)
                .flex()
                .flex_col()
                .w_full()
                .px(theme.metrics.pad * 2.)
                .py(theme.metrics.pad * 5. / 4.)
                .rounded(theme.radius)
                .hover(|style| style.bg(theme.table_hover))
                .child(content)
                .into_any_element(),
        )
    }
}

impl Render for HomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let pad = theme.metrics.inset;
        let content_w = (Chrome::page(window, cx) - pad * 2.).max(theme.metrics.poster * 2.);
        let header_h = header_height(cx);

        // After a page lands or the scope changes, measure the pane once the
        // frame's layout has updated its scroll extent; a short page can then
        // ask for the next one without waiting for a wheel event.
        if std::mem::take(&mut self.pane_probe) {
            let activity = self.activity.clone();
            let pane_bar = self.pane_bar.clone();
            window.on_next_frame(move |_, cx| {
                let (offset, hidden, viewport) = {
                    let bar = pane_bar.read(cx);
                    (bar.offset(), bar.hidden(), bar.viewport())
                };
                if near_bottom(offset, hidden, viewport, cx) {
                    let scope = activity.read(cx).scope();
                    request_more(&activity, scope, cx);
                }
            });
        }

        let collection = Collection::of(cx);

        div()
            .id("home-screen")
            .role(Role::Main)
            .relative()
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
                div()
                    .flex()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .justify_center()
                    .pt(header_h + theme.metrics.inset)
                    .pb(theme.metrics.inset * 1.5)
                    .child(
                        div()
                            .w(content_w)
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .child(self.columns(&collection, content_w, window, cx)),
                    ),
            )
            .child(self.header_overlay(content_w, header_h, cx))
            .into_any_element()
    }
}

impl HomeView {
    /// The Quick update column of the band: the current and repeating
    /// entries of both libraries, most recently touched first, as the
    /// smaller-card grid. The row's capacity comes from the width the
    /// column actually gets — half the page beside the pane, the full page
    /// when the band stacks — and the grid shows exactly two full rows of
    /// that capacity, so the band's height and its content agree wherever
    /// it is laid out. Each card steps its progress in place and opens the
    /// entry editor the way a library card does.
    fn update_section(
        &self,
        collection: &Collection,
        available: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = *cx.theme();
        let body = collection.display(
            cx,
            |cx| mini_skeleton(available, cx),
            |entries, cx| {
                let gap = grid_gap(theme.metrics.pad);
                let columns = mini_columns(available, cx);
                let width = mini_card_width(available, cx);
                let cards: Vec<AnyElement> = updates_of(entries)
                    .into_iter()
                    .take(columns * 2)
                    .enumerate()
                    .map(|(index, (kind, media_id, entry))| {
                        mini_card(kind, media_id, &entry, index, width, window, cx)
                    })
                    .collect();
                match cards.is_empty() {
                    true => Vacancy::new("Nothing in progress right now.")
                        .compact()
                        .spoken("home-update-empty")
                        .into_any_element(),
                    false => div()
                        .flex()
                        .flex_wrap()
                        .w_full()
                        .gap(gap)
                        .children(cards)
                        .into_any_element(),
                }
            },
        );
        section_frame("Quick update", "home-quick-update", body, cx)
    }

    /// The dashboard columns: on wide pages Your activity fills the whole
    /// left column with its own scroll view, while Quick update, Trending now
    /// and Recently updated stack in a second scroll view on the right.
    /// Narrow pages use one scroll view with all four sections stacked.
    fn columns(
        &self,
        collection: &Collection,
        content_w: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = *cx.theme();
        let gap = theme.metrics.inset;
        match Room::of(content_w).fits(Room::Roomy) {
            true => {
                let column_w = (content_w - gap) / 2.;
                let activity = self.activity_section(None, cx);
                let update = self.update_section(collection, column_w, window, cx);
                let trending = self.trending(cx);
                let recent = self.recent_section(collection, cx);
                div()
                    .flex()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap(gap)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .child(activity),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .child(
                                Scroller::new("home-right-scroll", &self.right_bar)
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .fade_remaining(theme.metrics.inset)
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .w_full()
                                            .gap(gap)
                                            .child(update)
                                            .child(trending)
                                            .child(recent),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            false => {
                let activity = self.activity_section(Some(band_body_height(content_w, cx)), cx);
                let update = self.update_section(collection, content_w, window, cx);
                let trending = self.trending(cx);
                let recent = self.recent_section(collection, cx);
                Scroller::new("home-right-scroll", &self.right_bar)
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .fade_remaining(theme.metrics.inset)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .gap(gap)
                            .child(activity)
                            .child(update)
                            .child(trending)
                            .child(recent),
                    )
                    .into_any_element()
            }
        }
    }

    /// The Recently updated shelf: the last touched entries across kinds,
    /// each card opening its media page.
    fn recent_section(&self, collection: &Collection, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let poster = theme.metrics.poster;
        let body = collection.display(
            cx,
            |cx| shelf_skeleton(poster, cx),
            |entries, cx| {
                let cards: Vec<AnyElement> = recent_of(entries)
                    .into_iter()
                    .take(SHELF_SHOWN)
                    .enumerate()
                    .filter_map(|(index, (kind, media_id, entry))| {
                        let media = entry.media.as_ref()?;
                        let title = display_title(&media.title, title_language(cx))
                            .unwrap_or_else(|| "Unknown".to_owned());
                        let destination =
                            Destination::Media(kind, media_id.get().to_string().into());
                        Some(
                            MediaCard::new(("home-recent-card", index), kind, title)
                                .width(poster)
                                .cover(entry_cover(&entry))
                                .eyebrow(status_line(kind, &entry.status))
                                .progress(entry.progress, length_of(&entry, kind))
                                .on_open(move |_, _, cx| navigate(destination.clone(), cx))
                                .into_any_element(),
                        )
                    })
                    .collect();
                match cards.is_empty() {
                    true => Vacancy::new("Your lists have nothing in them yet.")
                        .compact()
                        .spoken("home-recent-empty")
                        .into_any_element(),
                    false => div()
                        .flex()
                        .flex_wrap()
                        .w_full()
                        .gap_x(theme.metrics.pad * 2.)
                        .gap_y(theme.metrics.pad)
                        .children(cards)
                        .into_any_element(),
                }
            },
        );
        section_frame("Recently updated", "home-recent", body, cx)
    }
}

// ---------------------------------------------------------------------------
// The sections' shared data
// ---------------------------------------------------------------------------

/// What the collection-derived sections read this frame: the libraries' one
/// shared shape. A loading library asks for the skeleton, a failed one with
/// nothing left of an earlier load asks for the failure, and ready (or
/// recovered) libraries hand their entries over.
enum Collection {
    Loading,
    Failed(String),
    Ready(Vec<(MediaKind, MediaId, MediaListEntry)>),
}

impl Collection {
    fn of(cx: &Context<HomeView>) -> Self {
        let libraries = [
            (MediaKind::Anime, library_of(cx, MediaKind::Anime)),
            (MediaKind::Manga, library_of(cx, MediaKind::Manga)),
        ];
        let any_loading = libraries
            .iter()
            .any(|(_, library)| library.read(cx).is_loading());
        if any_loading {
            return Collection::Loading;
        }
        if let Some(reason) = libraries
            .iter()
            .filter_map(|(_, library)| {
                let library = library.read(cx);
                (matches!(library.state(), LibraryState::Failed(_)) && library.count_all() == 0)
                    .then(|| library.error().unwrap_or_default().to_owned())
            })
            .next()
        {
            return Collection::Failed(reason);
        }
        let mut entries = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (_, library) in libraries {
            let library = library.read(cx);
            for index in 0..library.count_all() {
                let Some(entry) = library.entry_at(None, index) else {
                    continue;
                };
                // An entry's own kind is what its media says it is; across
                // the two libraries a media id names one work, so the pair
                // is deduplicated by id, first library wins.
                if seen.insert(entry.media_id) {
                    entries.push((router_kind(entry.kind), entry.media_id, entry.clone()));
                }
            }
        }
        Collection::Ready(entries)
    }

    /// Builds the section body under the shared shape: the section's own
    /// skeleton while the libraries load, the reason and a retry where
    /// nothing stands, and `build` over the entries otherwise.
    fn display(
        &self,
        cx: &mut Context<HomeView>,
        loading: impl Fn(&App) -> AnyElement,
        build: impl FnOnce(
            &[(MediaKind, MediaId, MediaListEntry)],
            &mut Context<HomeView>,
        ) -> AnyElement,
    ) -> AnyElement {
        match self {
            Collection::Loading => loading(cx),
            Collection::Failed(reason) => {
                let reason = reason.clone();
                let retry = {
                    let anime = library_of(cx, MediaKind::Anime);
                    let manga = library_of(cx, MediaKind::Manga);
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        anime.update(cx, |library, cx| library.retry(cx));
                        manga.update(cx, |library, cx| library.retry(cx));
                    }
                };
                Vacancy::new("The library did not load")
                    .compact()
                    .detail(reason)
                    .icon(icons::path(LOST_ICON))
                    .spoken("home-library-lost")
                    .action(
                        Button::new("home-library-retry")
                            .secondary()
                            .label("Try again")
                            .on_click(move |event, window, cx| retry(event, window, cx)),
                    )
                    .into_any_element()
            }
            Collection::Ready(entries) => build(entries, cx),
        }
    }
}

/// The quick-update selection: the current and repeating entries, most
/// recently touched first.
fn updates_of(
    entries: &[(MediaKind, MediaId, MediaListEntry)],
) -> Vec<(MediaKind, MediaId, MediaListEntry)> {
    let mut listed: Vec<(MediaKind, MediaId, MediaListEntry)> = entries
        .iter()
        .filter(|(_, _, entry)| {
            matches!(
                entry.status,
                MediaListStatus::Current | MediaListStatus::Repeating
            )
        })
        .cloned()
        .collect();
    listed.sort_by_key(|(_, _, entry)| std::cmp::Reverse(updated_key(entry)));
    listed
}

/// The recently-updated selection: every entry, most recently touched
/// first.
fn recent_of(
    entries: &[(MediaKind, MediaId, MediaListEntry)],
) -> Vec<(MediaKind, MediaId, MediaListEntry)> {
    let mut listed = entries.to_vec();
    listed.sort_by_key(|(_, _, entry)| std::cmp::Reverse(updated_key(entry)));
    listed
}

/// When an entry was last touched, as the sort key: the server's stamp,
/// falling back to the local one.
fn updated_key(entry: &MediaListEntry) -> u64 {
    entry
        .server_updated_at
        .or(entry.created_at)
        .unwrap_or(entry.local_updated_at)
}

// ---------------------------------------------------------------------------
// Row and card builders
// ---------------------------------------------------------------------------

/// The frame every section hangs its body from: the heading, then the body.
/// Shared with the Explore screen's shelves.
pub(crate) fn section_frame(
    name: &'static str,
    id: &'static str,
    body: AnyElement,
    cx: &App,
) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(theme.metrics.pad)
        .child(Label::new(name).title().heading(id, 2))
        .child(body)
        .into_any_element()
}

/// The gap between quick-update cards, in both columns and rows: two steps
/// of the padding, the library grid's own rhythm.
fn grid_gap(pad: Pixels) -> Pixels {
    pad * 2.
}

/// The quick-update card's hover state: the card and its pop-out panel are
/// separate hit regions, so the panel stays open while the pointer travels
/// from the card onto it.
struct UpdateHover {
    fade: HoverFade,
    card: bool,
    popup: bool,
}

impl UpdateHover {
    fn new() -> Self {
        Self {
            fade: HoverFade::new(Motion::Base.span()),
            card: false,
            popup: false,
        }
    }

    fn set(&mut self, card: bool, popup: bool) {
        self.card = card;
        self.popup = popup;
        self.fade.set(card || popup);
    }
}

/// One quick-update mini card, the site's own shape at the band's size: the
/// full-bleed cover and the truncated title. The progress readout — the
/// count against its known total, or the bare count when it has none — and
/// the steppers share a frosted strip over the cover's foot: a `−` that is
/// disabled at zero, the progress text, and the shared `+` step control,
/// which shows a check once a known total is met. The strip sits out of the
/// layout and slides up into view with a fade while the card is hovered,
/// respecting reduced motion. The score chip the row list carried is left
/// to the editor. The card click opens the entry editor through the library
/// screen; the steppers never reach it.
fn mini_card(
    kind: MediaKind,
    media_id: MediaId,
    entry: &MediaListEntry,
    index: usize,
    width: Pixels,
    window: &mut Window,
    cx: &mut Context<HomeView>,
) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let media = entry.media.as_ref();
    let title = media
        .and_then(|media| display_title(&media.title, title_language(cx)))
        .unwrap_or_else(|| "Unknown".to_owned());
    let total = length_of(entry, kind);
    let known = total.filter(|total| *total > 0);
    let counted: SharedString = match known {
        Some(total) => format!("{} / {}", entry.progress, total).into(),
        None => entry.progress.to_string().into(),
    };
    let complete = known.is_some_and(|total| entry.progress >= total);
    let library = library_of(cx, kind);
    let step = |next: u32| {
        let library = library.clone();
        let edit = EntryEdit {
            progress: Some(next),
            score: entry.score,
            ..Default::default()
        };
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            library.update(cx, |library, cx| {
                library.save_entry(media_id, edit.clone(), cx)
            });
        }
    };
    let card_id: ElementId = ("home-update-card", index).into();
    // The hover light, the progress strip and the pop-out panel share one
    // hover state, so moving onto the panel keeps the card expanded.
    let hover = window.use_keyed_state(("home-update-hover", index), cx, |_, _| UpdateHover::new());
    let touch = ui::compact(window);
    let (level, show_popup) = hover.update(cx, |hover, cx| {
        if touch {
            hover.set(false, false);
        }
        let level = hover.fade.level(window, cx);
        (level, !touch && level > 0.001)
    });
    let strip_level = match touch {
        true => 1.,
        false => level,
    };
    let glow = Glow::keyed(&card_id, window, cx);
    let (lit, dimming) = glow.update(cx, |glow, cx| glow.fading_level(false, cx));
    if dimming {
        window.request_animation_frame();
    }
    let control_side = match touch {
        true => ui::TOUCH,
        false => (theme.metrics.control_small - theme.metrics.pad).min(width / 4.),
    };
    let minus = IconButton::new(("home-update-minus", index), icons::path("icons/minus.svg"))
        .small()
        .size(control_side)
        .rounded_full()
        .px(px(0.))
        .name("One less")
        .disabled(entry.progress == 0);
    let minus = match entry.progress {
        0 => minus,
        progress => minus.on_click(step(progress - 1)),
    };
    // A disabled button is inert, so the guard keeps a click on the muted
    // `−` from falling through to the card's editor.
    let minus = div()
        .id(("home-update-minus-guard", index))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(minus);

    let open_card = move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
        open_update_entry(kind, media_id, event, window, cx);
    };
    let open_popup = move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
        open_update_entry(kind, media_id, event, window, cx);
    };
    let heard = {
        let hover = hover.clone();
        move |hovered: &bool, window: &mut Window, cx: &mut App| {
            let hovered = *hovered;
            hover.update(cx, |hover, _| {
                let popup = hover.popup;
                hover.set(hovered, popup);
            });
            window.refresh();
        }
    };
    let popup_heard = {
        let hover = hover.clone();
        move |hovered: &bool, window: &mut Window, cx: &mut App| {
            let hovered = *hovered;
            hover.update(cx, |hover, _| {
                let card = hover.card;
                hover.set(card, hovered);
            });
            window.refresh();
        }
    };
    let strip_rise = pad / 2.;

    let popup_overlay = show_popup.then(|| {
        let popup_w = width * 2.45;
        let popup_cover_w = width * 0.82;
        let popup_cover_h = popup_cover_w * POSTER_RATIO;
        let popup_pad = pad;
        let popup_side = theme.metrics.control_small;
        let popup_minus = IconButton::new(
            ("home-update-popup-minus", index),
            icons::path("icons/minus.svg"),
        )
        .small()
        .outline()
        .size(popup_side)
        .rounded_full()
        .px(px(0.))
        .name("One less")
        .disabled(entry.progress == 0);
        let popup_minus = match entry.progress {
            0 => popup_minus,
            progress => popup_minus.on_click(step(progress - 1)),
        };
        let popup_minus = div()
            .id(("home-update-popup-minus-guard", index))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(popup_minus);
        let popup_step = if complete {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(popup_side)
                .rounded_full()
                .border_1()
                .border_color(theme.status_success.opacity(0.45))
                .child(
                    gpui::svg()
                        .path(icons::path("icons/circle-check.svg"))
                        .size(theme.metrics.pad * 2.)
                        .text_color(theme.status_success),
                )
                .into_any_element()
        } else {
            IconButton::new(
                ("home-update-popup-step", index),
                icons::path("icons/plus.svg"),
            )
            .small()
            .outline()
            .size(popup_side)
            .rounded_full()
            .px(px(0.))
            .name("One more")
            .on_click(step(entry.progress + 1))
            .into_any_element()
        };
        let ratio = known
            .map(|total| (entry.progress as f32 / total as f32).clamp(0., 1.))
            .unwrap_or(0.);
        let meta = media.and_then(|media| {
            let mut parts = Vec::new();
            if let Some(format) = media.format {
                parts.push(format_name(format).to_owned());
            }
            if let Some(year) = media.season_year {
                parts.push(year.to_string());
            }
            if let Some(score) = media.average_score {
                parts.push(format!("{score}%"));
            }
            (!parts.is_empty()).then(|| parts.join(" · "))
        });
        let popup = div()
            .id(("home-update-popup", index))
            .relative()
            .w(popup_w)
            .flex()
            .flex_col()
            .gap(pad / 2.)
            .p(popup_pad)
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .popover_surface(cx)
            .shadow_lg()
            .occlude()
            .cursor_pointer()
            .aria_label(title.clone())
            .opacity(level)
            .layer_scale(0.92 + 0.08 * level)
            .on_hover(popup_heard.clone())
            .on_click(open_popup)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(pad)
                    .child(
                        Artwork::new(entry_cover(entry))
                            .id(("home-update-popup-cover", index))
                            .size(popup_cover_w)
                            .wide(popup_cover_h)
                            .fallback(icons::path(match kind {
                                MediaKind::Anime => "icons/tv.svg",
                                MediaKind::Manga => "icons/library-big.svg",
                            }))
                            .corner_radius(theme.radius)
                            .w(popup_cover_w)
                            .h(popup_cover_h),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(pad / 4.)
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(theme.text(Text::Small))
                                    .line_height(relative(LEADING))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(title.clone()),
                            )
                            .child(
                                Label::new(SharedString::from(format!(
                                    "{} · {counted}",
                                    status_line(kind, &entry.status)
                                )))
                                .text_size(theme.text(Text::Tiny))
                                .text_color(theme.muted_foreground),
                            )
                            .children(meta.map(|meta| {
                                Label::new(SharedString::from(meta))
                                    .text_size(theme.text(Text::Tiny))
                                    .text_color(theme.muted_foreground)
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(pad / 2.)
                    .w_full()
                    .child(popup_minus)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(popup_side)
                            .rounded_full()
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.secondary)
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(2.))
                            .px(pad / 2.)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_features(tabular())
                                    .line_height(relative(LEADING))
                                    .text_size(theme.text(Text::Tiny))
                                    .text_color(theme.foreground)
                                    .child(counted.clone()),
                            )
                            .when(known.is_some(), |pill| {
                                pill.child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .h(px(3.))
                                        .rounded_full()
                                        .overflow_hidden()
                                        .bg(theme.border)
                                        .child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left_0()
                                                .w(relative(ratio))
                                                .rounded_full()
                                                .bg(theme.progress_bar),
                                        ),
                                )
                            }),
                    )
                    .child(popup_step),
            );
        let lift = pad * 0.5 * level;
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Local)
                .anchor(Anchor::TopLeft)
                .position(point(-lift, -lift))
                .child(popup),
        )
        .with_priority(1)
        .into_any_element()
    });

    let card = div()
        .id(card_id.clone())
        .relative()
        .role(Role::Button)
        .aria_label(title.clone())
        .w(width)
        .flex()
        .flex_col()
        .flex_none()
        .rounded(theme.radius)
        .glow_for(glow, heard)
        .cursor_pointer()
        .on_click(open_card)
        .pressing(&card_id, PRESS_SCALE_CARD, window, cx)
        .child(
            div()
                .relative()
                .w_full()
                .h(width * POSTER_RATIO)
                .rounded(theme.radius)
                .overflow_hidden()
                .child(
                    // The artwork's own width and height, not `.poster()`,
                    // which pins the inner image to the poster metric and
                    // leaves it drawn twice the box on a card this small —
                    // the frame would crop a slice out of the middle.
                    Artwork::new(entry_cover(entry))
                        .id(("home-update-cover", index))
                        .size(width)
                        .wide(width * POSTER_RATIO)
                        .fallback(icons::path(match kind {
                            MediaKind::Anime => "icons/tv.svg",
                            MediaKind::Manga => "icons/library-big.svg",
                        }))
                        .corner_radius(theme.radius)
                        .w_full()
                        .h_full(),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(strip_rise * (strip_level - 1.))
                        .flex()
                        .items_center()
                        .gap(pad / 8.)
                        .w_full()
                        .when_else(
                            touch,
                            |strip| strip.h(ui::TOUCH),
                            |strip| strip.h(theme.metrics.control_small),
                        )
                        .px(pad / 8.)
                        .popover_surface(cx)
                        .opacity(strip_level)
                        .child(minus)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_align(TextAlign::Center)
                                .font_features(tabular())
                                .line_height(relative(LEADING))
                                .text_size(theme.text(Text::Tiny))
                                .text_color(theme.muted_foreground)
                                .child(counted),
                        )
                        .when_some(
                            step_control_sized(
                                ("home-update-step", index),
                                &theme,
                                complete,
                                Some(Rc::new(step(entry.progress + 1)) as Step),
                                control_side,
                            ),
                            |strip, control| strip.child(control),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .px(pad / 2.)
                .py(pad / 3.)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.text(Text::Small))
                        .line_height(relative(LEADING))
                        .text_color(theme.foreground)
                        .child(title),
                ),
        );
    card.when_some(popup_overlay, |card, popup| card.child(popup))
        .when_some(glow_fill(None, theme.table_hover, lit), |card, fill| {
            card.bg(fill)
        })
        .into_any_element()
}

/// Opens the library entry editor for a quick-update card, the way a card click does.
fn open_update_entry(
    kind: MediaKind,
    media_id: MediaId,
    _: &ClickEvent,
    window: &mut Window,
    cx: &mut App,
) {
    navigate(Destination::Library(kind, LibraryTab::Current), cx);
    // The navigation lands after this handler and dismisses the library's
    // editor, so the entry opens on the pass after it.
    window.defer(cx, move |window, cx| {
        LibraryView::global(cx).update(cx, |view, cx| view.edit_entry(media_id, window, cx));
    });
}

// ---------------------------------------------------------------------------
// The band's geometry
// ---------------------------------------------------------------------------

/// The width a quick-update mini card takes: a smaller poster, just over
/// half the library's, so the grid reads like the site's own compact one.
fn mini_w(cx: &App) -> Pixels {
    cx.theme().metrics.poster * 0.55
}

/// How many mini cards a row of the band's grid holds at `available`: the
/// library grid's own column math over the width the column actually gets.
fn mini_columns(available: Pixels, cx: &App) -> usize {
    let width = mini_w(cx);
    let gap = grid_gap(cx.theme().metrics.pad);
    (((available + gap) / (width + gap)).floor().max(1.)) as usize
}

/// The width a mini card takes in a column of `available`: fills the column
/// edge to edge across `mini_columns` cards instead of leaving a remainder
/// on the right.
fn mini_card_width(available: Pixels, cx: &App) -> Pixels {
    let gap = grid_gap(cx.theme().metrics.pad);
    let columns = mini_columns(available, cx) as f32;
    ((available - gap * (columns - 1.).max(0.)) / columns.max(1.)).max(px(1.))
}

/// The height a mini card lays out to at `width`: the full-bleed cover and
/// the title's one line. The hover strip floats over the cover, so it adds
/// no height to the card.
fn mini_h(width: Pixels, cx: &App) -> Pixels {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    width * POSTER_RATIO + pad / 3. * 2. + theme.text(Text::Small) * LEADING
}

/// The narrow layout's activity height: exactly two rows of the
/// quick-update grid, so the bounded pane matches the grid beside it.
fn band_body_height(available: Pixels, cx: &App) -> Pixels {
    mini_h(mini_card_width(available, cx), cx) * 2. + grid_gap(cx.theme().metrics.pad)
}

/// The wheel rule for the band's activity pane: the pane keeps the wheel
/// while it has somewhere to go in the direction it is turning, and at its
/// end the page behind takes over, the way a capped tab row does. Near the
/// bottom it also asks the feed for its next page, making the pane an
/// infinite scroller as the reader reaches the end of what is loaded.
fn pane_wheel(
    pane_bar: Entity<Scrollbar>,
    activity: Entity<ActivityFeed>,
) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static {
    move |event: &ScrollEvent, _, cx: &mut App| {
        let (offset, hidden, viewport) = {
            let bar = pane_bar.read(cx);
            (bar.offset(), bar.hidden(), bar.viewport())
        };
        let down = match &event.delta {
            ScrollDelta::Pixels(delta) => delta.y < Pixels::ZERO,
            ScrollDelta::Lines(delta) => delta.y < 0.,
            ScrollDelta::Pages(delta) => delta.y < 0.,
        };
        let near = near_bottom(offset, hidden, viewport, cx);
        // While more rows are on their way (or can be asked for), the pane
        // keeps the wheel at its foot instead of handing the page behind it
        // a scroll that would move it away mid-load.
        let waiting_for_more = near && down && {
            let store = activity.read(cx);
            (store.has_more() && store.more_error().is_none()) || store.is_loading_more()
        };
        let can_take = match down {
            true => hidden - offset > px(0.5) || waiting_for_more,
            false => offset > px(0.5),
        };
        if can_take {
            cx.stop_propagation();
        }
        if near {
            let scope = activity.read(cx).scope();
            request_more(&activity, scope, cx);
        }
    }
}

/// The pane's quiet tail while the next activity page is on its way.
fn more_loading_row(cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .id("home-activity-more-loading")
        .flex()
        .items_center()
        .justify_center()
        .gap(theme.metrics.pad / 2.)
        .px(theme.metrics.pad)
        .py(theme.metrics.pad / 2.)
        .child(
            Spinner::new("home-activity-more-spinner")
                .size(theme.metrics.pad * 2.)
                .text_color(theme.muted_foreground),
        )
        .child(
            Label::new("Loading more…")
                .text_size(theme.text(Text::Small))
                .text_color(theme.muted_foreground),
        )
        .into_any_element()
}

/// The pane's retry tail after a next-page fetch failed: the loaded rows stay
/// above it and the button asks the feed for the same page again.
fn more_failed_row(reason: &str, activity: Entity<ActivityFeed>, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .id("home-activity-more-failed")
        .flex()
        .items_center()
        .justify_between()
        .gap(theme.metrics.pad)
        .px(theme.metrics.pad)
        .py(theme.metrics.pad / 2.)
        .child(
            div().flex_1().min_w_0().child(
                Label::new(format!("Could not load more. {reason}"))
                    .text_size(theme.text(Text::Small))
                    .text_color(theme.muted_foreground)
                    .truncate(),
            ),
        )
        .child(
            Button::new("home-activity-more-retry")
                .secondary()
                .small()
                .label("Try again")
                .on_click(move |_, _, cx| {
                    activity.update(cx, |store, cx| store.load_more(cx));
                }),
        )
        .into_any_element()
}

/// The words a scope chip shows: the Home toggle lists the two site-wide
/// slices, while the title-bar panel still names the viewer's own slice.
fn scope_chip(scope: ActivityScope) -> &'static str {
    match scope {
        ActivityScope::Own => "You",
        ActivityScope::Following => "Following",
        ActivityScope::Global => "Global",
    }
}

/// A skeleton shelf of loading mini cards, in the shape the band's grid
/// takes: two full rows of the capacity the column actually gets, each card
/// the full height [`mini_h`] gives a real one.
fn mini_skeleton(available: Pixels, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let width = mini_card_width(available, cx);
    let gap = grid_gap(pad);
    div()
        .flex()
        .flex_wrap()
        .w_full()
        .gap(gap)
        .children((0..mini_columns(available, cx) * 2).map(|index| {
            div()
                .id(("home-mini-loading", index))
                .w(width)
                .flex()
                .flex_col()
                .flex_none()
                .child(
                    Skeleton::new()
                        .w_full()
                        .h(width * POSTER_RATIO)
                        .rounded(theme.radius),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .px(pad / 2.)
                        .py(pad / 3.)
                        .child(
                            Skeleton::new()
                                .w_full()
                                .h(theme.text(Text::Small) * LEADING),
                        ),
                )
        }))
        .into_any_element()
}

/// The height the frosted header bar computes to, from the same tokens the
/// greeting block lays out with — its lines are pinned to [`LEADING`] in the
/// bar — with the bar's top and bottom pad around it, so the content column
/// starts below it exactly.
fn header_height(cx: &App) -> Pixels {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let greeting =
        (theme.text(Text::Display) * LEADING + pad / 4. + theme.text(Text::Small) * LEADING)
            .max(theme.metrics.control * 1.5);
    // The same top breathing room the library page's heading keeps, mirrored
    // above and below the greeting inside the frosted bar.
    theme.metrics.inset * 2.5 + greeting
}

/// One trending card: the media's title and cover, the format and length as
/// the eyebrow, the score and year as the detail, and a click to its page.
fn trending_card(media: &Media, index: usize, poster: Pixels) -> MediaCard {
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
    MediaCard::new(("home-trending-card", index), kind, title)
        .width(poster)
        .cover(cover_of(media))
        .eyebrow(eyebrow_of(media))
        .when(!detail.is_empty(), |card| card.detail(detail))
        .rank(index + 1)
        .on_open(move |_, _, cx| navigate(destination.clone(), cx))
}

/// A few skeleton rows in the shape the activity section's rows take.
fn rows_skeleton(cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap_1()
        .children((0..3usize).map(|index| {
            div()
                .id(("home-skeleton-row", index))
                .flex()
                .items_center()
                .gap(pad)
                .px(pad)
                .py(pad / 2.)
                .child(Skeleton::new().size(theme.metrics.table_thumb))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(pad / 4.)
                        .child(
                            Skeleton::new()
                                .w(theme.metrics.poster * 2.)
                                .h(theme.text(Text::Body)),
                        )
                        .child(
                            Skeleton::new()
                                .w(theme.metrics.poster)
                                .h(theme.text(Text::Small)),
                        ),
                )
                .child(
                    Skeleton::new()
                        .w(theme.metrics.pad * 3.)
                        .h(theme.text(Text::Small)),
                )
        }))
        .into_any_element()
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
            MediaCard::new(("home-shelf-loading", index), MediaKind::Anime, "")
                .width(poster)
                .loading()
        }))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Vocabulary the wire types need from the view side
// ---------------------------------------------------------------------------

/// The library entity of one kind, one of the two the app holds.
fn library_of(cx: &App, kind: MediaKind) -> Entity<Library> {
    Library::for_kind(
        cx,
        match kind {
            MediaKind::Anime => state::MediaKind::Anime,
            MediaKind::Manga => state::MediaKind::Manga,
        },
    )
}

/// The router kind a wire media kind names. Shared with the Explore screen.
pub(crate) fn router_kind(kind: state::MediaKind) -> MediaKind {
    match kind {
        state::MediaKind::Anime => MediaKind::Anime,
        state::MediaKind::Manga => MediaKind::Manga,
    }
}

/// The cover address of an entry's media, best size first.
fn entry_cover(entry: &MediaListEntry) -> Option<String> {
    let cover = &entry.media.as_ref()?.cover_image;
    cover
        .extra_large
        .as_deref()
        .or(cover.large.as_deref())
        .or(cover.medium.as_deref())
        .map(str::to_owned)
}

/// The cover address of a media, best size first. Shared with the Explore
/// screen.
pub(crate) fn cover_of(media: &Media) -> Option<String> {
    let cover = &media.cover_image;
    cover
        .extra_large
        .as_deref()
        .or(cover.large.as_deref())
        .or(cover.medium.as_deref())
        .map(str::to_owned)
}

/// The length the progress counts against for a kind, from an entry's own
/// media fields.
fn length_of(entry: &MediaListEntry, kind: MediaKind) -> Option<u32> {
    let media = entry.media.as_ref()?;
    match kind {
        MediaKind::Anime => media.episodes,
        MediaKind::Manga => media.chapters,
    }
}

/// The card's eyebrow: the release format, then the length it counts
/// against. Shared with the Explore screen.
pub(crate) fn eyebrow_of(media: &Media) -> SharedString {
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

/// The release format's name. Shared with the Explore screen.
pub(crate) fn format_name(format: state::MediaFormat) -> &'static str {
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

/// The status line a shelf card carries: where the entry stands, in the
/// words its own library page uses.
fn status_line(kind: MediaKind, status: &MediaListStatus) -> SharedString {
    let said = match status {
        MediaListStatus::Current => Status::Current.name_on(kind),
        MediaListStatus::Planning => Status::Planning.name_on(kind),
        MediaListStatus::Completed => Status::Completed.name_on(kind),
        MediaListStatus::Paused => Status::Paused.name_on(kind),
        MediaListStatus::Dropped => Status::Dropped.name_on(kind),
        MediaListStatus::Repeating => Status::Repeating.name_on(kind),
        MediaListStatus::Unknown => "In your lists",
    };
    SharedString::from(said)
}

/// The local hour the greeting reads, from the signed-in account's stored
/// timezone offset (`-?HH:MM`) over UTC; without one, UTC speaks.
fn local_hour(cx: &App) -> u32 {
    let offset = timezone_offset(cx).unwrap_or(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or(0);
    (((now + offset) / 3_600).rem_euclid(24)) as u32
}

/// Today's date line: "Friday, December 25", in the same offset the
/// greeting reads. The civil arithmetic is Howard Hinnant's, the one ui's
/// date picker and the relative-time rows use.
fn date_line(cx: &App) -> SharedString {
    let offset = timezone_offset(cx).unwrap_or(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or(0);
    let days = (now + offset) / 86_400;
    const WEEKDAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    // Unix day 0 was a Thursday, so the week counts from four days before it.
    let weekday = WEEKDAYS[(days + 4).rem_euclid(7) as usize];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let (month, day) = month_day(days);
    SharedString::from(format!("{weekday}, {} {day}", MONTHS[month - 1]))
}

/// The month and day-of-month a unix day count falls in, Hinnant's
/// civil-from-days.
fn month_day(days: i64) -> (usize, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let day = doy - (153 * mp + 2) / 5 + 1;
    (month as usize, day as u32)
}
