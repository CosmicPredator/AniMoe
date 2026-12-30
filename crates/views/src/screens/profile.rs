//! The Profile screen: a user's page — the banner and avatar hero, the anime
//! and manga statistics with their per-status breakdown, the favourite
//! shelves and the recent activity feed, on one sectioned, centred, scrolling
//! page.
//!
//! The screen holds no profile data of its own: it reads everything through
//! the [`Profile`] entity keyed by the destination's name (`"me"` or a user
//! name), keeps only the page's identity in step with the router, and toasts
//! the follow failures the store reports.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, Pixels, Render,
    ScrollHandle, SharedString, Window, div,
};
use router::{Destination, MediaKind, navigate};
use state::{
    Activity, CharacterName, CharacterSummary, ME, Media, MediaFormat, MediaListStatus, Profile,
    ProfileEvent, ProfilePage, ProfileState, Score, Session, StaffName, StaffSummary, StatBlock,
    StatusCount, User,
};
use ui::{
    ActiveTheme as _, Artwork, Avatar, Badge, Button, Card, Label, Scrollbar, Scroller, Skeleton,
    Text, Vacancy, tabular,
};

use crate::chrome::{Chrome, ToastStack, toasts::ToastRequest};
use crate::shared::date::calendar_date;
use crate::shared::markdown::Markdown;
use crate::shared::media_card::MediaCard;
use crate::shared::status::Status;

/// How many favourites a shelf lays out; the API keeps 25, the page shows a
/// shelf's worth.
const FAVOURITES_SHOWN: usize = 8;
/// How many activity entries the page lays out.
const ACTIVITY_SHOWN: usize = 8;
/// The cards a shelf lays out while it is still loading.
const PENDING: usize = 6;
/// How many entries each statistics breakdown panel lists; the API keeps many,
/// the page shows the head of each ranking.
const BREAKDOWN_SHOWN: usize = 6;

/// The fallback glyphs the hero and the failure page stand in with.
const AVATAR_FALLBACK: &str = "icons/user-round.svg";
const LOST_ICON: &str = "icons/wifi-off.svg";

/// The screen the shell holds for one `Destination::Profile`.
pub struct ProfileView {
    profile: Entity<Profile>,
    session: Entity<Session>,
    toasts: Entity<ToastStack>,
    /// The page on screen: `"me"` or a user name, exactly as the destination
    /// carries it — the store's cache key.
    requested: String,
    bar: Entity<Scrollbar>,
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
    /// with its four summary tiles and its per-status breakdown.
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
                    .child(self.status_breakdown(&block.statuses, cx))
                    .child(self.stat_breakdown(block, key, cx))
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

    /// The block's per-status counts as a quiet row of coloured dots, one per
    /// status the API reported. Statuses AniList did not report are left out
    /// rather than guessed at zero.
    fn status_breakdown(&self, statuses: &[StatusCount], cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let rows: Vec<AnyElement> = statuses
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let status = status_of(entry.status)?;
                Some(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_none()
                                .size(theme.text(Text::Small))
                                .rounded_full()
                                .bg(status.color(cx)),
                        )
                        .child(
                            Label::new(format!("{} {}", status.name(), entry.count))
                                .spoken(("profile-status", index))
                                .text_size(theme.text(Text::Small))
                                .text_color(theme.muted_foreground),
                        )
                        .into_any_element(),
                )
            })
            .collect();
        if rows.is_empty() {
            return div().into_any_element();
        }
        div()
            .flex()
            .flex_wrap()
            .w_full()
            .items_center()
            .gap_x(theme.metrics.pad * 2.)
            .gap_y_1()
            .children(rows)
            .into_any_element()
    }

    /// The block's richer rankings: one compact panel per non-empty breakdown,
    /// capped at [`BREAKDOWN_SHOWN`]. A kind with no breakdown data renders
    /// nothing rather than an empty grid.
    fn stat_breakdown(
        &self,
        block: &StatBlock,
        kind: &'static str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = *cx.theme();
        let format = state::score_format(cx);
        let mut sections: Vec<(&'static str, &'static str, Vec<StatEntry>)> = Vec::new();
        let mut add = |title: &'static str, key: &'static str, entries: Vec<StatEntry>| {
            if !entries.is_empty() {
                sections.push((title, key, entries));
            }
        };

        add(
            "Top genres",
            "genres",
            block
                .genres
                .iter()
                .take(BREAKDOWN_SHOWN)
                .map(|entry| StatEntry {
                    label: non_empty(&entry.genre, "Unknown genre"),
                    count: entry.count,
                    mean_score: entry.mean_score,
                    staff_id: None,
                })
                .collect(),
        );
        add(
            "Top tags",
            "tags",
            block
                .tags
                .iter()
                .take(BREAKDOWN_SHOWN)
                .map(|entry| StatEntry {
                    label: non_empty(&entry.tag, "Unknown tag"),
                    count: entry.count,
                    mean_score: entry.mean_score,
                    staff_id: None,
                })
                .collect(),
        );
        add(
            "Top voice actors",
            "voice-actors",
            block
                .voice_actors
                .iter()
                .take(BREAKDOWN_SHOWN)
                .map(|entry| StatEntry {
                    label: staff_name(&entry.voice_actor_name),
                    count: entry.count,
                    mean_score: entry.mean_score,
                    staff_id: entry
                        .voice_actor_id
                        .map(|id| SharedString::from(id.get().to_string())),
                })
                .collect(),
        );
        add(
            "Studios",
            "studios",
            block
                .studios
                .iter()
                .take(BREAKDOWN_SHOWN)
                .map(|entry| StatEntry {
                    label: non_empty(&entry.studio_name, "Unknown studio"),
                    count: entry.count,
                    mean_score: entry.mean_score,
                    staff_id: None,
                })
                .collect(),
        );
        add(
            "Staff",
            "staff",
            block
                .staff
                .iter()
                .take(BREAKDOWN_SHOWN)
                .map(|entry| StatEntry {
                    label: staff_name(&entry.staff_name),
                    count: entry.count,
                    mean_score: entry.mean_score,
                    staff_id: entry
                        .staff_id
                        .map(|id| SharedString::from(id.get().to_string())),
                })
                .collect(),
        );
        add(
            "Formats",
            "formats",
            block
                .formats
                .iter()
                .take(BREAKDOWN_SHOWN)
                .map(|entry| StatEntry {
                    label: SharedString::from(format_name(entry.format)),
                    count: entry.count,
                    mean_score: entry.mean_score,
                    staff_id: None,
                })
                .collect(),
        );
        add(
            "Scores",
            "scores",
            block
                .scores
                .iter()
                .take(BREAKDOWN_SHOWN)
                .map(|entry| StatEntry {
                    label: match entry.score {
                        Some(score) => {
                            SharedString::from(state::score_label(format, Score(f32::from(score))))
                        }
                        None => SharedString::from("Unscored"),
                    },
                    count: entry.count,
                    mean_score: entry.mean_score,
                    staff_id: None,
                })
                .collect(),
        );
        add(
            "Release years",
            "release-years",
            block
                .release_years
                .iter()
                .take(BREAKDOWN_SHOWN)
                .map(|entry| StatEntry {
                    label: match entry.release_year {
                        Some(year) => SharedString::from(year.to_string()),
                        None => SharedString::from("Unknown year"),
                    },
                    count: entry.count,
                    mean_score: entry.mean_score,
                    staff_id: None,
                })
                .collect(),
        );
        add(
            "Start years",
            "start-years",
            block
                .start_years
                .iter()
                .take(BREAKDOWN_SHOWN)
                .map(|entry| StatEntry {
                    label: match entry.start_year {
                        Some(year) => SharedString::from(year.to_string()),
                        None => SharedString::from("Unknown year"),
                    },
                    count: entry.count,
                    mean_score: entry.mean_score,
                    staff_id: None,
                })
                .collect(),
        );
        add(
            "Lengths",
            "lengths",
            block
                .lengths
                .iter()
                .take(BREAKDOWN_SHOWN)
                .map(|entry| StatEntry {
                    label: non_empty(&entry.length, "Unknown length"),
                    count: entry.count,
                    mean_score: entry.mean_score,
                    staff_id: None,
                })
                .collect(),
        );

        let panels: Vec<AnyElement> = sections
            .into_iter()
            .map(|(title, key, entries)| stat_panel(kind, key, title, entries, cx))
            .collect();
        if panels.is_empty() {
            return div().into_any_element();
        }
        div()
            .flex()
            .flex_wrap()
            .w_full()
            .gap(theme.metrics.pad * 2.)
            .children(panels)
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

    /// The about text: the user's AniList markdown rendered natively under
    /// its own heading. Absent text shows nothing.
    fn about(&self, user: &User, cx: &Context<Self>) -> AnyElement {
        let doc = ui::markdown::parse(user.about.as_deref().unwrap_or_default());
        if doc.is_empty() {
            return div().into_any_element();
        }
        let theme = *cx.theme();
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(theme.metrics.pad)
            .child(Label::new("About").title().heading("profile-about", 2))
            .child(div().w_full().min_w_0().child(Markdown::from_blocks(
                format!("profile-about-{}", user.id.get()),
                doc.blocks,
            )))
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

        div()
            .id("profile")
            .role(Role::Main)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .child(match state {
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
            })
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
                                .child(self.activity(page, cx))
                                .child(self.about(&page.user, cx)),
                        ),
                    ),
            )
            .into_any_element()
    }
}

// ---------------------------------------------------------------------------
// Vocabulary the wire types need from the view side
// ---------------------------------------------------------------------------

/// The view-side status a wire status names, or `None` for the unknown one.
fn status_of(status: MediaListStatus) -> Option<Status> {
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

/// One row of a statistics breakdown panel.
struct StatEntry {
    label: SharedString,
    count: u32,
    mean_score: f32,
    /// The staff page a clickable row opens, when the entry carries an id.
    staff_id: Option<SharedString>,
}

/// One breakdown panel: a title over its capped, ranked rows. Rows with a
/// known staff id open that staff member's page.
fn stat_panel(
    kind: &'static str,
    key: &'static str,
    title: &'static str,
    entries: Vec<StatEntry>,
    cx: &gpui::App,
) -> AnyElement {
    let theme = *cx.theme();
    let rows = entries.into_iter().enumerate().map(|(index, entry)| {
        let StatEntry {
            label: name,
            count,
            mean_score,
            staff_id,
        } = entry;
        let aria = staff_id
            .as_ref()
            .map(|_| SharedString::from(format!("Open {name}")));
        let mut row = div()
            .id(format!("profile-stat-{kind}-{key}-{index}"))
            .flex()
            .items_center()
            .w_full()
            .min_w_0()
            .gap_2()
            .px(theme.metrics.pad / 2.)
            .py(theme.metrics.pad / 4.)
            .rounded(theme.radius)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.text(Text::Small))
                    .child(name),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .font_features(tabular())
                    .child(
                        div()
                            .text_size(theme.text(Text::Tiny))
                            .text_color(theme.muted_foreground)
                            .child(count.to_string()),
                    )
                    .when(mean_score > 0., |value| {
                        value.child(
                            div()
                                .text_size(theme.text(Text::Small))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("{mean_score:.1}")),
                        )
                    }),
            );
        if let Some(staff_id) = staff_id {
            let destination = Destination::Staff(staff_id);
            row = row
                .role(Role::Button)
                .aria_label(aria.unwrap_or_default())
                .cursor_pointer()
                .hover(|style| style.bg(theme.table_hover))
                .on_click(move |_, _, cx| navigate(destination.clone(), cx));
        }
        row
    });

    div()
        .flex()
        .flex_1()
        .flex_col()
        .min_w(theme.metrics.poster * 1.75)
        .gap(theme.metrics.pad / 2.)
        .px(theme.metrics.pad * 1.5)
        .py(theme.metrics.pad * 1.5)
        .rounded(theme.radius)
        .bg(theme.muted)
        .child(
            Label::new(title)
                .eyebrow()
                .heading(format!("profile-stat-{kind}-{key}-title"), 3),
        )
        .children(rows)
        .into_any_element()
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
