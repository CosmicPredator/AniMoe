//! The Profile screen: a user's page — the banner and avatar hero, the anime
//! and manga statistics with their chart breakdowns, the favourite shelves
//! and the recent activity feed, on one sectioned, centred, scrolling page.
//!
//! The screen holds no profile data of its own: it reads everything through
//! the [`Profile`] entity keyed by the destination's name (`"me"` or a user
//! name), keeps only the page's identity in step with the router, and toasts
//! the follow failures the store reports.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, MouseButton,
    Pixels, Render, ScrollHandle, SharedString, Task, Window, div, point, px,
};
use router::{Destination, MediaKind, navigate};
use state::{
    Activity, CharacterName, CharacterSummary, ME, Media, MediaFormat, Profile, ProfileEvent,
    ProfilePage, ProfileState, Session, StaffName, StaffSummary, StatBlock, User,
};
use ui::{
    ActiveTheme as _, Artwork, Avatar, Badge, Button, Card, Dismiss, FORM_CONTEXT, Glass as _,
    IconButton, Label, ModalFocus, Motion, Scrollbar, Scroller, Skeleton, Text, Vacancy, blurring,
    ease_out_cubic, pane_fill, tabular,
};

use crate::chrome::{Chrome, ToastStack, toasts::ToastRequest};
use crate::shared::date::calendar_date;
use crate::shared::markdown::Markdown;
use crate::shared::media_card::MediaCard;

mod charts;

/// How many favourites a shelf lays out; the API keeps 25, the page shows a
/// shelf's worth.
const FAVOURITES_SHOWN: usize = 8;
/// How many activity entries the page lays out.
const ACTIVITY_SHOWN: usize = 8;
/// The cards a shelf lays out while it is still loading.
const PENDING: usize = 6;
/// The About popup's arrival scale, rise and size shares, the search popup's motion.
const ABOUT_SCALE: f32 = 0.96;
const ABOUT_RISE: Pixels = px(8.);
const ABOUT_WIDTH_SHARE: f32 = 0.40;
const ABOUT_HEIGHT_SHARE: f32 = 0.82;

/// The fallback glyphs the hero and the failure page stand in with.
const AVATAR_FALLBACK: &str = "icons/user-round.svg";
const LOST_ICON: &str = "icons/wifi-off.svg";

/// The About popup's entry and exit clock, matching the global search popup.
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

    fn level(&self) -> f32 {
        let Some(since) = self.since else {
            return self.from;
        };
        let passed = since.elapsed().as_secs_f32() / self.span.as_secs_f32().max(f32::EPSILON);
        self.from + (self.target - self.from) * passed.clamp(0., 1.)
    }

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

    fn visible(&self) -> bool {
        self.target > 0. || self.level() > 0.
    }
}

/// The screen the shell holds for one `Destination::Profile`.
pub struct ProfileView {
    profile: Entity<Profile>,
    session: Entity<Session>,
    toasts: Entity<ToastStack>,
    /// The page on screen: `"me"` or a user name, exactly as the destination
    /// carries it — the store's cache key.
    requested: String,
    bar: Entity<Scrollbar>,
    /// The About popup's own scroller and focus, opened from the hero button.
    about_open: bool,
    about_presence: Presence,
    about_exit: Option<Task<()>>,
    about_bar: Entity<Scrollbar>,
    about_focus: ModalFocus,
    focus: FocusHandle,
}

impl Focusable for ProfileView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ProfileView {
    /// Builds the screen over the running app's profile store and the shell's
    /// toast stack.
    pub fn new(toasts: Entity<ToastStack>, cx: &mut Context<Self>) -> Self {
        let profile = Profile::global(cx);
        let session = Session::global(cx);
        let me = cx.entity_id();
        let bar = cx.new(|_| Scrollbar::new(ScrollHandle::new()).watching(me));
        let about_bar = cx.new(|_| Scrollbar::new(ScrollHandle::new()).thin().watching(me));

        cx.observe(&profile, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&profile, |this, _, event: &ProfileEvent, cx| {
            let ProfileEvent::FollowFailed { reason, .. } = event;
            let reason = reason.clone();
            this.toasts.update(cx, |stack, cx| {
                stack.push(
                    ToastRequest::new("The follow did not land")
                        .detail(reason)
                        .icon(icons::path("icons/circle-alert.svg"))
                        .tint(cx.theme().status_error),
                    cx,
                );
            });
        })
        .detach();
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        // The page margins the chrome publishes move this page, so it repaints
        // when they do.
        let chrome = Chrome::entity(cx);
        cx.observe(&chrome, |_, _, cx| cx.notify()).detach();

        Self {
            profile,
            session,
            toasts,
            requested: ME.to_owned(),
            bar,
            about_open: false,
            about_presence: Presence::new(),
            about_exit: None,
            about_bar,
            about_focus: ModalFocus::new(cx),
            focus: cx.focus_handle(),
        }
    }

    /// Shows the page `destination` stands for. A new name rewinds the scroll
    /// so a landing never opens mid-page.
    pub fn show(&mut self, destination: &Destination, cx: &mut Context<Self>) {
        let Destination::Profile(name) = destination else {
            return;
        };
        let requested = if name.as_ref() == ME {
            ME
        } else {
            name.as_ref()
        };
        if self.requested != requested {
            self.requested = requested.to_owned();
            self.bar
                .update(cx, |bar, _| bar.scroll().set_offset(gpui::Point::default()));
            self.about_open = false;
            self.about_presence.snap(0.);
            self.about_exit = None;
            self.about_focus.clear();
        }
        cx.notify();
    }

    /// Whether the page on screen is the signed-in user's own, so the follow
    /// control stays away.
    fn own_page(&self, cx: &gpui::App) -> bool {
        self.requested == ME
            || self
                .session
                .read(cx)
                .viewer()
                .is_some_and(|viewer| viewer.user.name == self.requested)
    }

    // ------------------------------------------------------------ failure

    /// The page a profile that did not load shows instead of its sections,
    /// with the reason and the retry. Opening the same profile again is the
    /// retry too, once the trail has moved.
    fn failure(&self, reason: &str, _cx: &Context<Self>) -> AnyElement {
        let profile = self.profile.clone();
        let requested = self.requested.clone();
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(
                Vacancy::new("This profile did not load")
                    .detail(reason)
                    .icon(icons::path(LOST_ICON))
                    .spoken("profile-failed-vacancy")
                    .action(
                        Button::new("profile-retry")
                            .secondary()
                            .label("Try again")
                            .on_click(move |_, _, cx| {
                                let requested = requested.clone();
                                profile.update(cx, |profile, cx| profile.retry(&requested, cx));
                            }),
                    ),
            )
            .into_any_element()
    }

    // ------------------------------------------------------- page pieces

    /// The hero: the banner (a theme-tinted panel without one), the avatar
    /// overlapping its foot, the name, the follow control for another user
    /// and the AniList link.
    fn hero(&self, page: &ProfilePage, content_w: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let user = &page.user;
        let banner_h = theme.metrics.banner_height;
        let avatar_size = theme.metrics.control * 2.5;
        let inset = theme.metrics.inset;

        let banner = match user.banner_image.as_deref() {
            Some(url) => Artwork::new(Some(url))
                .id("profile-banner")
                .size(content_w)
                .wide(banner_h)
                .corner_radius(theme.radius)
                .into_any_element(),
            None => div()
                .w_full()
                .h(banner_h)
                .rounded(theme.radius)
                .bg(theme.muted)
                .into_any_element(),
        };

        // The follow control answers only where it can: on another user whose
        // follow state the API reported. Own pages and unknown states show
        // none.
        let own = self.own_page(cx);
        let toggling = self.profile.read(cx).is_toggling(&self.requested);
        let following = user.is_following;
        let follow = (!own && following.is_some()).then(|| {
            let already = following.unwrap_or(false);
            Button::new("profile-follow")
                .label(match toggling {
                    true => "…",
                    false if already => "Following",
                    false => "Follow",
                })
                .when(already && !toggling, |button| button.ghost())
                .when(!already && !toggling, |button| button.primary())
                .disabled(toggling)
                .on_click(cx.listener(|this, _, _, cx| {
                    let requested = this.requested.clone();
                    this.profile
                        .update(cx, |profile, cx| profile.toggle_follow(&requested, cx));
                }))
        });

        let mut badge_row = div().flex().flex_wrap().items_center().gap_2();
        if user.is_follower.unwrap_or(false) {
            badge_row = badge_row.child(Badge::text("Follows you"));
        }
        if user
            .about
            .as_deref()
            .is_some_and(|about| !about.trim().is_empty())
        {
            badge_row = badge_row.child(
                Button::new("profile-about-open")
                    .ghost()
                    .small()
                    .icon(icons::path("icons/info.svg"))
                    .label("About")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.about_open = true;
                        this.about_exit = None;
                        this.about_presence
                            .turn(1., Motion::Base.span(), cx.reduce_motion());
                        this.about_focus.take_own(window, cx);
                        cx.notify();
                    })),
            );
        }
        badge_row = badge_row.child(
            Button::new("profile-site")
                .ghost()
                .small()
                .icon(icons::path("icons/external-link.svg"))
                .label("AniList")
                .on_click({
                    let url = user.site_url.clone();
                    move |_, _, cx| cx.open_url(&url)
                }),
        );

        let donation = donator_label(user);
        let member_since = user
            .created_at
            .map(|stamp| format!("Member since {}", calendar_date(stamp)));
        let has_meta = donation.is_some() || member_since.is_some();

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .child(
                div().relative().w_full().child(banner).child(
                    div()
                        .absolute()
                        .left(inset)
                        .top(banner_h - avatar_size / 2.)
                        .p(theme.metrics.pad / 4.)
                        .rounded_full()
                        .bg(theme.background)
                        .child(
                            Avatar::new(
                                user.avatar
                                    .large
                                    .as_deref()
                                    .or(user.avatar.medium.as_deref()),
                            )
                            .size(avatar_size)
                            .fallback(icons::path(AVATAR_FALLBACK)),
                        ),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .pt(avatar_size / 2. + theme.metrics.pad)
                    .gap(theme.metrics.pad)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_end()
                            .justify_between()
                            .gap(theme.metrics.pad)
                            .child(
                                Label::new(user.name.clone())
                                    .heading("profile-name", 1)
                                    .text_size(theme.text(Text::Title)),
                            )
                            .children(follow.map(|button| div().flex_none().child(button)))
                            .child(badge_row),
                    )
                    .when(has_meta, |column| {
                        column.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .when_some(donation, |line, label| line.child(Badge::text(label)))
                                .when_some(member_since, |line, text| {
                                    line.child(
                                        Label::new(text)
                                            .spoken("profile-member-since")
                                            .text_size(theme.text(Text::Small))
                                            .text_color(theme.muted_foreground),
                                    )
                                }),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The statistics: one group per kind the user has statistics for, each
    /// with its four summary tiles and its chart breakdowns.
    fn stats(&self, user: &User, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let groups: Vec<AnyElement> = [
            (
                "Anime",
                "anime",
                "profile-stats-anime",
                "Episodes watched",
                "Days watched",
            ),
            (
                "Manga",
                "manga",
                "profile-stats-manga",
                "Chapters read",
                "Days read",
            ),
        ]
        .into_iter()
        .filter_map(|(kind, key, id, progress_label, days_label)| {
            let block = user.statistics.as_ref().and_then(|stats| match key {
                "anime" => stats.anime.as_ref(),
                _ => stats.manga.as_ref(),
            })?;
            if !charts::has_content(block) {
                return None;
            }
            let progress = match key {
                "anime" => block.episodes_watched,
                _ => block.chapters_read,
            };
            Some(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(theme.metrics.pad)
                    .child(Label::new(kind).title().heading(id, 2))
                    .child(self.stat_tiles(cx, progress_label, days_label, progress, block))
                    .child(charts::stat_charts(block, key, cx))
                    .into_any_element(),
            )
        })
        .collect();
        if groups.is_empty() {
            return div().into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(theme.metrics.inset)
            .children(groups)
            .into_any_element()
    }

    /// The four summary tiles of one statistics block: entries, episodes
    /// watched (or chapters read), mean score and days watched or read.
    fn stat_tiles(
        &self,
        cx: &Context<Self>,
        progress_label: &'static str,
        days_label: &'static str,
        progress: u32,
        block: &StatBlock,
    ) -> AnyElement {
        let theme = *cx.theme();
        let tiles = [
            (block.count.to_string(), "Entries"),
            (progress.to_string(), progress_label),
            (format!("{:.1}", block.mean_score), "Mean score"),
            ((block.minutes_watched / 1_440).to_string(), days_label),
        ];
        div()
            .flex()
            .flex_wrap()
            .w_full()
            .gap(theme.metrics.pad)
            .children(tiles.map(|(value, label)| {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(theme.metrics.poster / 2.)
                    .px(theme.metrics.pad)
                    .py(theme.metrics.pad)
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .gap(theme.metrics.pad / 2.)
                    .child(
                        div()
                            .font_features(tabular())
                            .text_size(theme.text(Text::Title))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(value),
                    )
                    .child(
                        Label::new(label)
                            .eyebrow()
                            .text_size(theme.text(Text::Tiny)),
                    )
            }))
            .into_any_element()
    }

    /// The favourite shelves: one wrap row of media cards per kind, a card
    /// click opening the media page. A user without favourites for a kind
    /// gets no row; a user without any gets one quiet line.
    fn favourites(&self, user: &User, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let poster = theme.metrics.poster;
        let gap = theme.metrics.pad * 2.;
        let mut shelves: Vec<AnyElement> = Vec::new();
        for (kind, label, id) in [
            (
                MediaKind::Anime,
                "Favourite anime",
                "profile-favourites-anime",
            ),
            (
                MediaKind::Manga,
                "Favourite manga",
                "profile-favourites-manga",
            ),
        ] {
            let listed: Vec<&Media> = user
                .favourites
                .iter()
                .filter(|media| router_kind(media.kind) == kind)
                .take(FAVOURITES_SHOWN)
                .collect();
            if listed.is_empty() {
                continue;
            }
            shelves.push(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(theme.metrics.pad)
                    .child(Label::new(label).eyebrow().heading(id, 3))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .w_full()
                            .gap_x(gap)
                            .gap_y(theme.metrics.pad)
                            .children(listed.iter().enumerate().map(|(index, media)| {
                                let title = media.display_title().unwrap_or("Unknown").to_owned();
                                let media_id = media.id.get();
                                MediaCard::new((id, index), kind, title)
                                    .width(poster)
                                    .cover(cover_of(media))
                                    .eyebrow(eyebrow_of(media))
                                    .on_open(move |_, _, cx| {
                                        navigate(
                                            Destination::Media(kind, media_id.to_string().into()),
                                            cx,
                                        )
                                    })
                            })),
                    )
                    .into_any_element(),
            );
        }

        let characters: Vec<&CharacterSummary> = user
            .favourite_characters
            .iter()
            .take(FAVOURITES_SHOWN)
            .collect();
        if !characters.is_empty() {
            shelves.push(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(theme.metrics.pad)
                    .child(
                        Label::new("Favourite characters")
                            .eyebrow()
                            .heading("profile-favourites-characters", 3),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .w_full()
                            .gap_x(gap)
                            .gap_y(theme.metrics.pad)
                            .children(characters.iter().enumerate().map(|(index, character)| {
                                let name = character_name(&character.name);
                                let character_id = character.id.get().to_string();
                                Card::new(("profile-character-favourite", index), name)
                                    .tile(poster)
                                    .cover(
                                        character
                                            .image
                                            .large
                                            .clone()
                                            .or_else(|| character.image.medium.clone()),
                                    )
                                    .fallback(icons::path(AVATAR_FALLBACK))
                                    .press(move |_, _, cx| {
                                        navigate(
                                            Destination::Character(character_id.clone().into()),
                                            cx,
                                        )
                                    })
                            })),
                    )
                    .into_any_element(),
            );
        }

        let staff: Vec<&StaffSummary> =
            user.favourite_staff.iter().take(FAVOURITES_SHOWN).collect();
        if !staff.is_empty() {
            shelves.push(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(theme.metrics.pad)
                    .child(
                        Label::new("Favourite staff")
                            .eyebrow()
                            .heading("profile-favourites-staff", 3),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .w_full()
                            .gap_x(gap)
                            .gap_y(theme.metrics.pad)
                            .children(staff.iter().enumerate().map(|(index, person)| {
                                let name = staff_name(&person.name);
                                let staff_id = person.id.get().to_string();
                                let mut card = Card::new(("profile-staff-favourite", index), name)
                                    .tile(poster)
                                    .cover(
                                        person
                                            .image
                                            .large
                                            .clone()
                                            .or_else(|| person.image.medium.clone()),
                                    )
                                    .fallback(icons::path(AVATAR_FALLBACK));
                                if let Some(subtitle) = staff_subtitle(person) {
                                    card = card.meta(
                                        Label::new(subtitle)
                                            .text_size(theme.text(Text::Tiny))
                                            .text_color(theme.muted_foreground),
                                    );
                                }
                                card.press(move |_, _, cx| {
                                    navigate(Destination::Staff(staff_id.clone().into()), cx)
                                })
                            })),
                    )
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(theme.metrics.inset)
            .child(
                Label::new("Favourites")
                    .title()
                    .heading("profile-favourites", 2),
            )
            .when(shelves.is_empty(), |section| {
                section.child(
                    Vacancy::new("No favourites yet")
                        .compact()
                        .spoken("profile-favourites-empty"),
                )
            })
            .when(!shelves.is_empty(), |section| section.children(shelves))
            .into_any_element()
    }

    /// The recent activity feed: one quiet row per entry, the media's title
    /// and cover where the entry has media, and the relative time at the
    /// end. A feed that could not load says so instead of reading as none.
    fn activity(&self, page: &ProfilePage, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let rows: Vec<AnyElement> = page
            .activity
            .as_ref()
            .into_iter()
            .flatten()
            .take(ACTIVITY_SHOWN)
            .enumerate()
            .filter_map(|(index, entry)| activity_row(index, entry, cx))
            .collect();

        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(theme.metrics.pad)
            .child(
                Label::new("Recent activity")
                    .title()
                    .heading("profile-activity", 2),
            )
            .when(page.activity.is_none(), |section| {
                section.child(
                    Vacancy::new("Recent activity could not load")
                        .detail("Reload the page to try again.")
                        .compact()
                        .spoken("profile-activity-lost"),
                )
            })
            .when(
                page.activity.as_ref().is_some_and(|items| items.is_empty()),
                |section| {
                    section.child(
                        Vacancy::new("No recent activity")
                            .compact()
                            .spoken("profile-activity-empty"),
                    )
                },
            )
            .when(!rows.is_empty(), |section| {
                section.child(div().flex().flex_col().w_full().gap_1().children(rows))
            })
            .into_any_element()
    }

    /// Whether the About popup is on screen, including its exit animation.
    pub(crate) fn about_is_visible(&self) -> bool {
        self.about_open || self.about_presence.visible()
    }

    /// The About popup overlay, ticked for the frame: the shell renders it
    /// deferred so it centres on the whole window, like the search popup.
    pub(crate) fn about_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let raw = self.about_presence.tick(window, cx);
        if !self.about_is_visible() {
            return None;
        }
        let user = self.profile.read(cx).page(&self.requested)?.user.clone();
        let shown = ease_out_cubic(raw);
        Some(self.about_popup(&user, shown, window, cx))
    }

    /// Closes the About popup and returns the focus to where it was. The
    /// exit animation plays out before the overlay is dropped; reduced motion
    /// closes it at once.
    fn close_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.about_open {
            return;
        }
        self.about_open = false;
        self.about_focus.release(window, cx);
        self.about_exit = None;
        self.about_presence
            .turn(0., Motion::Quick.span(), cx.reduce_motion());
        if self.about_presence.since.is_some() {
            let span = self.about_presence.span;
            self.about_exit = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(span).await;
                this.update(cx, |this, cx| {
                    if this.about_open {
                        return;
                    }
                    this.about_presence.snap(0.);
                    this.about_exit = None;
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    /// The About popup: the user's AniList markdown in a frosted floating
    /// pane like the global search popup, animated in and out over the page.
    fn about_popup(
        &self,
        user: &User,
        shown: f32,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = *cx.theme();
        let doc = ui::markdown::parse(user.about.as_deref().unwrap_or_default());
        let viewport = window.viewport_size();
        let panel_w = (viewport.width * ABOUT_WIDTH_SHARE)
            .min(viewport.width - theme.metrics.inset * 2.)
            .max(theme.metrics.poster * 3.5);
        let panel_h = (viewport.height * ABOUT_HEIGHT_SHARE)
            .min(viewport.height - theme.metrics.inset * 4.)
            .max(theme.metrics.control * 12.);
        let scale = ABOUT_SCALE + (1. - ABOUT_SCALE) * shown;
        let rise = ABOUT_RISE * (1. - shown);
        let frosting = blurring(cx);
        let open = self.about_open;
        let close = cx.listener(|this, _, window, cx| this.close_about(window, cx));
        div()
            .id("profile-about-overlay")
            .role(Role::Dialog)
            .aria_label("About")
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_start()
            .pt(theme.metrics.inset * 2.5)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(theme.overlay)
                    .when(shown < 1., |scrim| scrim.opacity(shown))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.close_about(window, cx);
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
                    .when(frosting, |frame| {
                        frame.pane_frost_under(theme.radius, shown)
                    })
                    .child(
                        div()
                            .id("profile-about-popup")
                            .role(Role::Dialog)
                            .aria_label("About")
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
                                    .layer_scale(scale)
                                    .layer_translate(point(px(0.), rise))
                                    .opacity(shown)
                            })
                            .key_context(FORM_CONTEXT)
                            .track_focus(self.about_focus.handle())
                            .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                                this.close_about(window, cx)
                            }))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_between()
                                    .gap(theme.metrics.pad)
                                    .px(theme.metrics.inset)
                                    .pt(theme.metrics.inset)
                                    .pb(theme.metrics.pad)
                                    .child(
                                        Label::new(format!("About {}", user.name))
                                            .title()
                                            .heading("profile-about-title", 2),
                                    )
                                    .child(
                                        IconButton::new(
                                            "profile-about-close",
                                            icons::path("icons/x.svg"),
                                        )
                                        .small()
                                        .name("Close about")
                                        .tooltip("Close")
                                        .on_click(close),
                                    ),
                            )
                            .child(
                                div().flex_1().min_h_0().overflow_hidden().child(
                                    Scroller::new("profile-about-scroll", &self.about_bar)
                                        .h_full()
                                        .hold()
                                        .fade_scrolled(theme.metrics.inset)
                                        .fade_remaining(theme.metrics.inset)
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .w_full()
                                                .min_w_0()
                                                .px(theme.metrics.inset)
                                                .pb(theme.metrics.inset)
                                                .child(Markdown::from_blocks(
                                                    format!("profile-about-{}", user.id.get()),
                                                    doc.blocks,
                                                )),
                                        ),
                                ),
                            )
                            .when(!open, |panel| {
                                panel.child(
                                    div()
                                        .id("profile-about-shield")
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

/// The page a loading profile shows: the hero and every section as skeletons
/// in the shapes the real sections take.
fn skeleton(content_w: Pixels, cx: &Context<ProfileView>) -> AnyElement {
    let theme = *cx.theme();
    let banner_h = theme.metrics.banner_height;
    let avatar_size = theme.metrics.control * 2.5;
    let poster = theme.metrics.poster;
    let gap = theme.metrics.pad * 2.;
    let pad = theme.metrics.pad;

    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(theme.metrics.inset)
        .child(Skeleton::new().w(content_w).h(banner_h))
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .pt(avatar_size / 2. + pad)
                .gap(pad)
                .child(
                    div()
                        .flex()
                        .items_end()
                        .justify_between()
                        .gap(gap)
                        .child(Skeleton::new().w(poster * 2.).h(theme.text(Text::Title)))
                        .child(Skeleton::new().w(poster).h(theme.metrics.control)),
                ),
        )
        .child(stat_skeleton(cx))
        .child(stat_skeleton(cx))
        .child(shelf_skeleton(poster, gap, pad, cx))
        .child(shelf_skeleton(poster, gap, pad, cx))
        .into_any_element()
}

/// One statistics group's skeleton: four tiles.
fn stat_skeleton(cx: &Context<ProfileView>) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_wrap()
        .w_full()
        .gap(theme.metrics.pad)
        .children((0..4usize).map(|index| {
            div()
                .id(("profile-stat-loading", index))
                .flex_1()
                .min_w(theme.metrics.poster / 2.)
                .h(theme.metrics.list_row)
                .child(Skeleton::new().w_full().h_full())
        }))
        .into_any_element()
}

/// One favourite shelf's skeleton: a heading line and loading media cards.
fn shelf_skeleton(
    poster: Pixels,
    gap: Pixels,
    pad: Pixels,
    cx: &Context<ProfileView>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(pad)
        .child(
            Skeleton::new()
                .w(poster * 3.)
                .h(cx.theme().text(Text::Title)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .w_full()
                .gap_x(gap)
                .gap_y(pad)
                .children((0..PENDING).map(|index| {
                    MediaCard::new(("profile-fav-loading", index), MediaKind::Anime, "")
                        .width(poster)
                        .loading()
                })),
        )
        .into_any_element()
}

impl Render for ProfileView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The store's request follows the page on screen; a show on a loading
        // or ready key is a no-op, so this stays cheap on every repaint.
        let requested = self.requested.clone();
        self.profile
            .update(cx, |profile, cx| profile.show(&requested, cx));

        let theme = *cx.theme();
        let pad = theme.metrics.inset;
        let page_w = Chrome::page(window, cx);
        let content_w = (page_w - pad * 2.).max(theme.metrics.poster * 2.);
        let state = self.profile.read(cx).state(&self.requested);

        let body = match state {
            ProfileState::Failed(reason) => self.failure(&reason, cx),
            ProfileState::Loading => div()
                .flex()
                .flex_1()
                .min_h_0()
                .items_start()
                .justify_center()
                .child(
                    div()
                        .w(content_w)
                        .min_w_0()
                        .pt(pad)
                        .child(skeleton(content_w, cx)),
                )
                .into_any_element(),
            ProfileState::Ready => {
                let Some(page) = self.profile.read(cx).page(&self.requested) else {
                    // A page flipped ready and stale within one frame;
                    // draw as loading rather than a blank sheet.
                    return div().into_any_element();
                };
                self.page(page, content_w, cx)
            }
        };

        div()
            .id("profile")
            .role(Role::Main)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .child(body)
            .into_any_element()
    }
}

impl ProfileView {
    /// The loaded page: one centred column of sections through a scrolling
    /// region with the fade bands a long page reads by.
    fn page(&self, page: &ProfilePage, content_w: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                Scroller::new("profile-scroll", &self.bar)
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
                                .py(theme.metrics.inset)
                                .gap(theme.metrics.inset)
                                .child(self.hero(page, content_w, cx))
                                .child(self.stats(&page.user, cx))
                                .child(self.favourites(&page.user, cx))
                                .child(self.activity(page, cx)),
                        ),
                    ),
            )
            .into_any_element()
    }
}

// ---------------------------------------------------------------------------
// Vocabulary the wire types need from the view side
// ---------------------------------------------------------------------------

/// The router kind a wire media kind names.
fn router_kind(kind: state::MediaKind) -> MediaKind {
    match kind {
        state::MediaKind::Anime => MediaKind::Anime,
        state::MediaKind::Manga => MediaKind::Manga,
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

/// The card's eyebrow: the release format, then the length it counts against.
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

/// The release format's name.
fn format_name(format: MediaFormat) -> &'static str {
    match format {
        MediaFormat::Tv => "TV",
        MediaFormat::TvShort => "TV short",
        MediaFormat::Movie => "Movie",
        MediaFormat::Special => "Special",
        MediaFormat::Ova => "OVA",
        MediaFormat::Ona => "ONA",
        MediaFormat::Music => "Music",
        MediaFormat::Manga => "Manga",
        MediaFormat::Novel => "Novel",
        MediaFormat::OneShot => "One shot",
        MediaFormat::Unknown => "Unknown",
    }
}

/// One recent-activity row, or `None` for an entry the page cannot say
/// anything about. List entries carry their media's title and cover and open
/// its page; text and message entries speak for themselves.
fn activity_row(index: usize, entry: &Activity, cx: &Context<ProfileView>) -> Option<AnyElement> {
    let theme = *cx.theme();
    let said = match entry {
        Activity::List {
            status,
            progress,
            media,
            ..
        } => {
            let words = match (status.as_deref(), progress.as_deref()) {
                (Some(status), Some(progress)) => format!("{status} {progress}"),
                (Some(status), None) => status.to_owned(),
                (None, Some(progress)) => format!("progress {progress}"),
                (None, None) => "List update".to_owned(),
            };
            let media = media.as_ref()?;
            (
                media.display_title()?.to_owned(),
                words,
                cover_of(media),
                Some((router_kind(media.kind), media.id.get())),
            )
        }
        Activity::Text { text, .. } => {
            let first = text.lines().next().unwrap_or("Status update").to_owned();
            (first, "Status update".to_owned(), None, None)
        }
        Activity::Message { message, .. } => {
            let first = message.lines().next().unwrap_or("").to_owned();
            (
                if first.is_empty() {
                    "Message".to_owned()
                } else {
                    first
                },
                "Message".to_owned(),
                None,
                None,
            )
        }
        Activity::Unknown => return None,
    };
    let (title, words, cover, target) = said;
    let time = relative_time(created_at_of(entry));
    let time = div()
        .flex_none()
        .font_features(tabular())
        .text_size(theme.text(Text::Small))
        .text_color(theme.muted_foreground)
        .child(time);

    let mut row = Card::new(("profile-activity", index), title)
        .flat()
        .cover(cover)
        .eyebrow(words)
        .trailing(time);
    if let Some((kind, id)) = target {
        let destination = Destination::Media(kind, id.to_string().into());
        row = row.press(move |_, _, cx| navigate(destination.clone(), cx));
    }
    Some(row.into_any_element())
}

/// The unix seconds an activity was created at, or zero when it never said.
fn created_at_of(entry: &Activity) -> u64 {
    match entry {
        Activity::Text { created_at, .. }
        | Activity::List { created_at, .. }
        | Activity::Message { created_at, .. } => *created_at,
        Activity::Unknown => 0,
    }
}

/// The hero's donation badge, when the account is a donator. A tier of zero
/// means the account is not a donator, even when the API echoes a badge.
fn donator_label(user: &User) -> Option<SharedString> {
    if user.donator_tier == Some(0) {
        return None;
    }
    let badge = user
        .donator_badge
        .as_deref()
        .map(str::trim)
        .filter(|badge| !badge.is_empty());
    match (badge, user.donator_tier) {
        (Some(badge), Some(tier)) => Some(SharedString::from(format!("{badge} · Tier {tier}"))),
        (Some(badge), None) => Some(SharedString::from(badge)),
        (None, Some(tier)) => Some(SharedString::from(format!("Donator tier {tier}"))),
        (None, None) => None,
    }
}

/// A trimmed non-empty string, or its fallback label.
fn non_empty(value: &str, fallback: &'static str) -> SharedString {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        SharedString::from(fallback)
    } else {
        SharedString::from(trimmed)
    }
}

/// A character's display name, best variant first, trimmed, with a fallback.
fn character_name(name: &CharacterName) -> SharedString {
    name.user_preferred
        .as_deref()
        .or(name.full.as_deref())
        .or(name.native.as_deref())
        .or_else(|| name.alternative.first().map(String::as_str))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(|| SharedString::from("Unknown"), SharedString::from)
}

/// A staff member's display name, best variant first, trimmed, with a fallback.
fn staff_name(name: &StaffName) -> SharedString {
    name.user_preferred
        .as_deref()
        .or(name.full.as_deref())
        .or(name.native.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(|| SharedString::from("Unknown"), SharedString::from)
}

/// A staff card's one-line subtitle: up to two occupations, or the language
/// when no occupation is listed.
fn staff_subtitle(person: &StaffSummary) -> Option<SharedString> {
    let occupations: Vec<&str> = person
        .primary_occupations
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|occupation| !occupation.is_empty())
        .take(2)
        .collect();
    if !occupations.is_empty() {
        return Some(SharedString::from(occupations.join(" · ")));
    }
    person
        .language_v2
        .as_deref()
        .map(str::trim)
        .filter(|language| !language.is_empty())
        .map(SharedString::from)
}

/// How long ago a unix stamp was, in words: `Just now`, `5m ago`, `3h ago`,
/// `2d ago`, then the month and year, which is all the row promises.
fn relative_time(stamp: u64) -> SharedString {
    if stamp == 0 {
        return SharedString::default();
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default();
    let elapsed = now.saturating_sub(stamp);
    let said = if elapsed < 60 {
        "Just now".to_owned()
    } else if elapsed < 3_600 {
        format!("{}m ago", elapsed / 60)
    } else if elapsed < 86_400 {
        format!("{}h ago", elapsed / 3_600)
    } else if elapsed < 86_400 * 30 {
        format!("{}d ago", elapsed / 86_400)
    } else {
        // Howard Hinnant's civil_from_days, so a plain unix stamp reads as a
        // date without dragging a date library into the views crate.
        let days = (stamp / 86_400) as i64;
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
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        format!("{} {year}", MONTHS[(month - 1).clamp(0, 11) as usize])
    };
    SharedString::from(said)
}
