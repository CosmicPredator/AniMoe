//! The enriched activity row, shared by the top bar's panel and the home
//! page's band so the two cannot drift: attribution, the action line, and
//! the interactions row (like / replies / share) under it.
//!
//! The schema (docs.anilist.co, verified on the per-type pages) carries
//! everything the row needs inline: `user { name avatar }` for the
//! attribution, `replyCount: Int!` and `likeCount: Int!` / `isLiked` for
//! the interactions — `isLiked` is the authenticated viewer's own state,
//! derivable straight from the wire — and `siteUrl`, the activity's
//! permalink (`https://anilist.co/activity/{id}`). Replies render as a
//! quiet count; a replies surface is a later feature, so it is no button.

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, ElementId, Entity, IntoElement, Pixels, SharedString, Window, div,
    px,
};
use state::{Activity, ActivityFeed, ActivityScope};
use ui::ActiveTheme as _;

use crate::chrome::toasts::{ToastRequest, ToastStack};
use crate::shared::markdown::Markdown;
use crate::shared::{RowFace, row_face};
use ui::{Label, Text};

/// How a row draws user-authored text: the title bar's panel keeps one
/// truncated plain line, while the Home band renders the app's native
/// markdown so formatting, links, spoilers and lists read properly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContentMode {
    Compact,
    Rich,
}

/// How close to the end of an activity pane counts as reaching for the next
/// page: two small controls' worth of travel.
pub(crate) fn paging_reach(cx: &App) -> Pixels {
    cx.theme().metrics.control_small * 2.
}

/// Whether a scrolling region standing at `offset` of `hidden` with a
/// `viewport` this tall sits within [`paging_reach`] of its bottom. A region
/// that has not laid out yet never counts.
pub(crate) fn near_bottom(offset: Pixels, hidden: Pixels, viewport: Pixels, cx: &App) -> bool {
    viewport > Pixels::ZERO && (hidden - offset).max(Pixels::ZERO) <= paging_reach(cx)
}

/// Asks `activity` for the next page of `scope` when it can take one: the
/// scope is ready with more pages reported, no next-page load is already
/// running, and no failed next page is waiting for its explicit retry.
pub(crate) fn request_more(activity: &Entity<ActivityFeed>, scope: ActivityScope, cx: &mut App) {
    let can_load = {
        let store = activity.read(cx);
        store.has_more_of(scope)
            && !store.is_loading_more_of(scope)
            && store.more_error_of(scope).is_none()
    };
    if can_load {
        activity.update(cx, |store, cx| store.load_more_scope(scope, cx));
    }
}

/// Who an activity is about: the owner of a text or list entry, the sender
/// of a message.
pub(crate) fn author(activity: &Activity) -> Option<&state::UserSummary> {
    match activity {
        Activity::Text { user, .. } | Activity::List { user, .. } => user.as_ref(),
        Activity::Message { messenger, .. } => messenger.as_ref(),
        Activity::Unknown => None,
    }
}

/// The first line of a text, so a multi-line post reads as one row. The
/// full text stays behind the entry's own page.
pub(crate) fn one_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_owned()
}

/// The summary of a list activity: what the status and progress said about
/// the work, as "watched episode 12 — Frieren", titled in the account's
/// chosen language.
pub(crate) fn list_summary(
    status: Option<&str>,
    progress: Option<&str>,
    media: Option<&state::Media>,
    language: Option<state::UserTitleLanguage>,
) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if let Some(status) = status {
        parts.push(status);
    }
    if let Some(progress) = progress {
        parts.push(progress);
    }
    let done = parts.join(" ");
    let title = media.and_then(|media| state::display_title(&media.title, language));
    match (done.is_empty(), title) {
        (false, Some(title)) => format!("{done} — {title}"),
        (false, None) => done,
        (true, Some(title)) => title,
        (true, None) => "List activity".to_owned(),
    }
}

/// When an activity entry happened, as unix seconds.
pub(crate) fn activity_stamp(activity: &Activity) -> Option<u64> {
    match activity {
        Activity::Text { created_at, .. }
        | Activity::List { created_at, .. }
        | Activity::Message { created_at, .. } => Some(*created_at),
        Activity::Unknown => None,
    }
}

/// How long ago a moment was, as the rows show it: "just now", so many
/// minutes, hours or days, or a "Dec 25" stamp once it is older than a week.
pub(crate) fn ago(created_at: Option<u64>) -> Option<SharedString> {
    let created_at = created_at?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|span| span.as_secs())
        .unwrap_or(0);
    let seconds = now.saturating_sub(created_at);
    Some(match seconds {
        0..=59 => SharedString::from("just now"),
        60..=3_599 => SharedString::from(format!("{}m", seconds / 60)),
        3_600..=86_399 => SharedString::from(format!("{}h", seconds / 3_600)),
        86_400..=604_799 => SharedString::from(format!("{}d", seconds / 86_400)),
        _ => date_stamp(created_at),
    })
}

/// A "Dec 25" stamp from unix seconds. The civil-from-days arithmetic is
/// Howard Hinnant's algorithm, the one ui's date picker uses.
fn date_stamp(secs: u64) -> SharedString {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = (secs / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    SharedString::from(format!("{} {}", MONTHS[(month - 1) as usize], day))
}

/// What a row's action line opens: the media page or the AniList page, as
/// the caller decides. Shared by the panel and the home band's call sites.
pub(crate) type OnOpen = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One enriched activity row: the leading face (the work's cover, else the
/// actor's avatar, else the kind's icon — the shared chain), the author's
/// name, the action line, and the interactions row. The action line opens
/// `on_open` when the caller carries one and the content is plain; enriched
/// markdown keeps its own links and interactions and never wraps them in a
/// row-level click. Like toggles through the store's optimistic path; Share
/// copies the activity's permalink to the clipboard and speaks through a
/// toast. `face_size` sets the leading face's side.
///
/// Unknown activities degrade to the plain icon row.
pub(crate) fn activity_row_content(
    key: ElementId,
    activity: &Activity,
    cx: &App,
    toasts: &Entity<ToastStack>,
    face_size: Pixels,
    mode: ContentMode,
    on_open: Option<OnOpen>,
) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let (body, icon, cover, avatar) = match activity {
        Activity::Text { text, .. } => (
            Body::Text(text),
            "icons/message-circle.svg",
            None,
            author(activity).and_then(|author| author.avatar.large.clone()),
        ),
        Activity::List {
            status,
            progress,
            media,
            ..
        } => (
            Body::Summary(list_summary(
                status.as_deref(),
                progress.as_deref(),
                media.as_ref(),
                state::title_language(cx),
            )),
            "icons/tv.svg",
            media
                .as_ref()
                .and_then(|media| media.cover_image.medium.clone()),
            author(activity).and_then(|author| author.avatar.large.clone()),
        ),
        Activity::Message { message, .. } => (
            Body::Text(message),
            "icons/send.svg",
            None,
            author(activity).and_then(|author| author.avatar.large.clone()),
        ),
        Activity::Unknown => (
            Body::Summary("Activity".to_owned()),
            "icons/bell.svg",
            None,
            None,
        ),
    };

    // The leading face, at this row's size; a faceless row draws the kind's
    // icon itself, the way a bare menu row does.
    let face = match row_face(cover, avatar, icon, face_size) {
        RowFace::Cover(face) | RowFace::Avatar(face) => Some(face),
        RowFace::Icon(_) => None,
    };

    // Attribution: the author's name, semibold and truncating, in every
    // scope (on the viewer's own rows the name is theirs, which reads
    // honest rather than redundant). The relative time trails.
    let name = author(activity)
        .map(|author| author.name.clone())
        .unwrap_or_else(|| "AniList".to_owned());
    let time = ago(activity_stamp(activity));

    // The action line: enriched user text renders through the native
    // markdown view in rich mode, keeping its links and spoilers clickable;
    // list summaries and compact rows keep the single truncated line that
    // opens `on_open` (the media page for list entries, the AniList page
    // otherwise).
    let action = match (mode, body) {
        (ContentMode::Rich, Body::Text(source)) => {
            let markdown_id = ElementId::NamedChild(Arc::new(key.clone()), "rich-text".into());
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    Markdown::new(markdown_id, source)
                        .size(Text::Small)
                        .into_any_element(),
                )
                .into_any_element()
        }
        (_, body) => {
            let summary = match body {
                Body::Text(text) => one_line(text),
                Body::Summary(summary) => summary,
            };
            let mut action = div()
                .id(SharedString::from(format!("{key}-action")))
                .min_w_0()
                .truncate()
                .text_size(theme.text(Text::Small))
                .child(summary);
            if let Some(on_open) = on_open {
                action = action.cursor_pointer().on_click(move |event, window, cx| {
                    (on_open)(event, window, cx);
                });
            }
            action.into_any_element()
        }
    };

    // The interactions row: like (a real toggle through the store's
    // optimistic path), replies (a quiet count — the replies surface is a
    // later feature, so this is no button), and share (the permalink onto
    // the clipboard).
    let (like_count, liked, reply_count) =
        state::activity_interactions(activity).unwrap_or((0, false, 0));
    let activity_id = activity.id().unwrap_or(state::ActivityId(0));
    let like = ui::Button::new(SharedString::from(format!("{key}-like")))
        .small()
        .ghost()
        .icon(icons::path(match liked {
            true => "icons/heart-filled.svg",
            false => "icons/heart.svg",
        }))
        .when(liked, |button| button.tint(theme.status_error))
        .tooltip("Like")
        .on_click(move |_, _, cx| {
            ActivityFeed::global(cx).update(cx, |store, cx| store.toggle_like(activity_id, cx));
        })
        .when(like_count > 0, |button| {
            button.label(SharedString::from(format!("{like_count}")))
        });

    let replies = match reply_count {
        0 => None,
        count => Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    gpui::svg()
                        .path(icons::path("icons/message-circle.svg"))
                        .size(theme.text(ui::Text::Small))
                        .text_color(theme.muted_foreground),
                )
                .child(
                    Label::new(SharedString::from(format!("{count}")))
                        .text_size(theme.text(ui::Text::Tiny))
                        .text_color(theme.muted_foreground),
                )
                .into_any_element(),
        ),
    };

    let share_toasts = toasts.clone();
    let permalink = state::activity_permalink(activity);
    let share = ui::Button::new(SharedString::from(format!("{key}-share")))
        .small()
        .ghost()
        .icon(icons::path("icons/link.svg"))
        .tooltip("Share")
        .on_click(move |_, _, cx| {
            cx.write_clipboard(
                gpui::ClipboardKind::Standard,
                gpui::ClipboardItem::new_string(permalink.clone()),
            );
            share_toasts.update(cx, |stack, cx| {
                stack.push(ToastRequest::new("Link copied."), cx);
            });
        });

    div()
        .flex()
        .items_start()
        .gap(pad)
        .w_full()
        .min_w_0()
        .child(match face {
            Some(face) => face,
            None => icon_fallback(icon, face_size, cx),
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.text(ui::Text::Small))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(name),
                        )
                        .when_some(time, |line, time| {
                            line.child(
                                div()
                                    .flex_none()
                                    .font_features(ui::tabular())
                                    .text_size(theme.text(ui::Text::Tiny))
                                    .text_color(theme.muted_foreground)
                                    .child(time),
                            )
                        }),
                )
                .child(action)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(like)
                        .children(replies)
                        .child(share),
                ),
        )
        .into_any_element()
}

/// What a row's main line carries before presentation: a list's generated
/// summary, or user-authored text the rich mode can parse as markdown.
enum Body<'a> {
    Text(&'a str),
    Summary(String),
}

/// The kind's icon drawn in a bare face-sized slot, for rows with neither
/// cover nor avatar.
fn icon_fallback(icon: &'static str, size: Pixels, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(size)
        .child(
            gpui::svg()
                .path(icons::path(icon))
                .size(theme.text(ui::Text::Small))
                .text_color(theme.muted_foreground),
        )
        .into_any_element()
}
