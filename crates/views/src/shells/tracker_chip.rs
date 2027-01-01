//! The tracker chip: the small floating indicator at the workspace's foot,
//! visible only while playback tracking is on. It names the foreground app
//! and what it matched, spins while the matched window is active, and opens
//! a popover with the detected entry, watch progress, an editor shortcut and
//! the tracker's controls. When no library entry matches the parsed title,
//! the popover lists the best AniList search results so the user can pick the
//! right media and store that mapping for future sessions.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, IntoElement, Render, SharedString,
    Stateful, Window, div,
};
use router::{Destination, LibraryTab, MediaKind};
use state::{
    CandidateSearch, MediaId, MediaListStatus, THRESHOLD_STEP, TitleCandidate, Tracker,
    TrackerConfig, Tracking, Unmatched,
};
use ui::{ActiveTheme as _, Artwork, Button, Checkbox, Spinner};

use crate::LibraryView;
use crate::screens::library_filter::{format_label, status_label};

/// The popover's width, in font-size multiples.
const POPOVER_WIDTH: f32 = 26.;

/// The workspace's floating tracker chip.
pub struct TrackerChip {
    open: bool,
}

impl TrackerChip {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // The tracker's state is what paints this view; follow it.
        cx.observe(&Tracker::global(cx), |_, _, cx| cx.notify())
            .detach();
        Self { open: false }
    }

    /// Applies `change` to the tracker's configuration, persisting it.
    fn reconfigure(&self, change: impl FnOnce(&mut TrackerConfig), cx: &mut App) {
        let mut config = Tracker::global(cx).read(cx).config().clone();
        change(&mut config);
        Tracker::global(cx).update(cx, |tracker, cx| tracker.set_config(config, cx));
    }

    /// Navigates to the anime library and opens the entry's editor, the same
    /// path a card click uses. The navigation's `show` runs before the editor
    /// opens, so the fresh page does not dismiss it.
    fn open_editor(
        &mut self,
        media_id: MediaId,
        status: MediaListStatus,
        window: &mut Window,
        cx: &mut App,
    ) {
        let tab = match status {
            MediaListStatus::Planning => LibraryTab::Planning,
            MediaListStatus::Completed => LibraryTab::Completed,
            MediaListStatus::Paused => LibraryTab::Paused,
            MediaListStatus::Dropped => LibraryTab::Dropped,
            MediaListStatus::Repeating => LibraryTab::Repeating,
            MediaListStatus::Current | MediaListStatus::Unknown => LibraryTab::Current,
        };
        self.open = false;
        router::navigate(Destination::Library(MediaKind::Anime, tab), cx);
        LibraryView::global(cx).update(cx, |view, cx| view.edit_entry(media_id, window, cx));
    }

    fn chip(
        &self,
        tracking: Option<&Tracking>,
        unmatched: Option<&Unmatched>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let label = match tracking {
            Some(tracking) => match (tracking.series.as_deref(), tracking.episode) {
                (series, Some(episode)) => format!(
                    "{} · {} · EP {}",
                    tracking.player,
                    series.unwrap_or("Unknown series"),
                    episode
                ),
                (series, None) => format!(
                    "{} · {}",
                    tracking.player,
                    series.unwrap_or("Unknown series")
                ),
            },
            None => match unmatched {
                Some(unmatched) => match unmatched.episode {
                    Some(episode) => format!(
                        "{} · {} · EP {}",
                        unmatched.player, unmatched.title, episode
                    ),
                    None => format!("{} · {}", unmatched.player, unmatched.title),
                },
                None => "Tracking".to_owned(),
            },
        };
        let playing = tracking.is_some_and(|tracking| tracking.playing)
            || unmatched.is_some_and(|unmatched| unmatched.playing);
        div()
            .id("tracker-chip")
            .role(Role::Button)
            .flex()
            .items_center()
            .gap(pad)
            .px(pad * 2.)
            .py(pad)
            .rounded(theme.radius)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_size(theme.font_size * 0.8)
            .border_1()
            .border_color(theme.border)
            .cursor_pointer()
            .hover(|style| style.bg(theme.secondary_hover))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.open = !this.open;
                cx.notify();
            }))
            .when(playing, |this| {
                this.child(Spinner::new("tracker-chip-spin"))
            })
            .child(label)
    }

    /// The detected text block, naming the matched entry or the unmatched
    /// parsed title and its watch progress.
    fn detected(
        &self,
        config: &TrackerConfig,
        tracking: Option<&Tracking>,
        unmatched: Option<&Unmatched>,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        if let Some(unmatched) = unmatched {
            let span = match (unmatched.episode, unmatched.episode_end) {
                (Some(episode), Some(end)) => format!("EP {episode}–{end}"),
                (Some(episode), None) => format!("EP {episode}"),
                _ => String::new(),
            };
            let state = format!(
                "{:.0}% · {} / {}",
                unmatched.fraction * 100.,
                clock(unmatched.watched_seconds),
                clock(unmatched.episode_seconds),
            );
            return div()
                .flex()
                .flex_col()
                .gap(pad)
                .child(unmatched.title.clone())
                .child(
                    div().text_color(theme.muted_foreground).child(
                        [span, state]
                            .into_iter()
                            .filter(|part| !part.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · "),
                    ),
                )
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .text_size(theme.font_size * 0.75)
                        .line_clamp(2)
                        .child(format!("{} · {}", unmatched.player, unmatched.file_title)),
                );
        }

        let Some(tracking) = tracking else {
            return div()
                .flex()
                .flex_col()
                .gap(pad)
                .child("Unknown series")
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child("no matching anime in the foreground window"),
                );
        };
        let thumb_w = theme.metrics.control * 1.25;
        let media_id = tracking.media_id;
        let mut meta = vec![
            format_label(tracking.format).to_string(),
            status_label(tracking.media_status).to_string(),
        ];
        if let Some(year) = tracking.year {
            meta.push(year.to_string());
        }
        let card = div()
            .id("tracker-match-card")
            .role(Role::Button)
            .flex()
            .items_center()
            .gap(pad)
            .p(pad)
            .rounded(theme.radius)
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .cursor_pointer()
            .hover(|style| style.bg(theme.secondary_hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let Some(media_id) = media_id {
                    this.open = false;
                    router::navigate(
                        Destination::Media(MediaKind::Anime, media_id.get().to_string().into()),
                        cx,
                    );
                }
            }))
            .child(
                Artwork::new(tracking.cover.clone())
                    .id("tracker-match-cover")
                    .size(thumb_w)
                    .wide(thumb_w * 1.5)
                    .corner_radius(theme.radius),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(pad / 4.)
                    .child(
                        div().font_weight(FontWeight::MEDIUM).truncate().child(
                            tracking
                                .series
                                .clone()
                                .unwrap_or_else(|| "Unknown series".to_owned()),
                        ),
                    )
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .text_size(theme.font_size * 0.75)
                            .truncate()
                            .child(meta.join(" · ")),
                    ),
            );

        // Where the session stands against the threshold. An entry already at
        // or past the window's span — or one absent from the library — can
        // never be written, and says so.
        let span = match (tracking.episode, tracking.episode_end) {
            (Some(episode), Some(end)) => format!("EP {episode}–{end}"),
            (Some(episode), None) => format!("EP {episode}"),
            _ => String::new(),
        };
        let progress = match (tracking.in_library, tracking.entry_total) {
            (false, _) => String::new(),
            (true, Some(total)) => format!("progress {}/{}", tracking.entry_progress, total),
            (true, None) => format!("progress {}", tracking.entry_progress),
        };
        let at_threshold = (tracking.fraction * 100.).floor() >= config.threshold as f32;
        let already = tracking
            .covers_through()
            .is_some_and(|end| tracking.entry_progress >= end);
        let state = if !tracking.in_library {
            "not in your library".to_owned()
        } else if already {
            format!("already at {}", tracking.entry_progress)
        } else if at_threshold {
            "at threshold".to_owned()
        } else {
            format!(
                "{:.0}% · {} / {}",
                tracking.fraction * 100.,
                clock(tracking.watched_seconds),
                clock(tracking.episode_seconds),
            )
        };
        div()
            .flex()
            .flex_col()
            .gap(pad)
            .child(card)
            .child(
                div().text_color(theme.muted_foreground).child(
                    [span, progress, state]
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · "),
                ),
            )
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .text_size(theme.font_size * 0.75)
                    .line_clamp(2)
                    .child(format!("{} · {}", tracking.player, tracking.file_title)),
            )
    }

    /// The fallback search results for an unmatched title: loading, failure
    /// with retry, empty, or clickable candidate rows that store a mapping.
    fn candidates(&self, unmatched: &Unmatched, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let body = match &unmatched.search {
            CandidateSearch::Loading => div()
                .flex()
                .items_center()
                .gap(pad)
                .text_color(theme.muted_foreground)
                .child(Spinner::new("tracker-search-spinner"))
                .child("Searching AniList…")
                .into_any_element(),
            CandidateSearch::Failed(reason) => div()
                .flex()
                .flex_col()
                .items_start()
                .gap(pad)
                .child(
                    div()
                        .text_color(theme.status_error)
                        .child(format!("Search failed: {reason}")),
                )
                .child(
                    Button::new("tracker-search-retry")
                        .ghost()
                        .small()
                        .label("Retry")
                        .on_click(cx.listener(|_, _, _, cx| {
                            Tracker::global(cx).update(cx, |tracker, cx| tracker.retry_search(cx));
                        })),
                )
                .into_any_element(),
            CandidateSearch::Ready(candidates) if candidates.is_empty() => div()
                .text_color(theme.muted_foreground)
                .child("No matches found on AniList.")
                .into_any_element(),
            CandidateSearch::Ready(candidates) => div()
                .flex()
                .flex_col()
                .gap(pad / 2.)
                .children(
                    candidates
                        .iter()
                        .enumerate()
                        .map(|(index, candidate)| self.candidate_row(index, candidate, cx)),
                )
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap(pad)
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child("No library match — choose the anime:"),
            )
            .child(body)
            .into_any_element()
    }

    fn candidate_row(
        &self,
        index: usize,
        candidate: &TitleCandidate,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let media_id = candidate.media_id;
        let thumb_w = theme.metrics.control * 1.25;
        let mut meta = vec![
            format_label(candidate.format).to_string(),
            status_label(candidate.media_status).to_string(),
        ];
        if let Some(episodes) = candidate.episodes {
            meta.push(format!("{episodes} eps"));
        }
        if let Some(year) = candidate.year {
            meta.push(year.to_string());
        }
        meta.push(match candidate.in_library {
            true => "In library".to_owned(),
            false => "Not in library".to_owned(),
        });
        let mut alternates: Vec<&str> = Vec::new();
        for title in [
            candidate.romaji.as_deref(),
            candidate.english.as_deref(),
            candidate.native.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if !alternates.contains(&title) {
                alternates.push(title);
            }
        }
        let alternates: SharedString = alternates.join(" · ").into();
        div()
            .id(("tracker-candidate", index))
            .role(Role::Button)
            .flex()
            .items_center()
            .gap(pad)
            .p(pad)
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(|style| style.bg(theme.secondary_hover))
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                Tracker::global(cx)
                    .update(cx, |tracker, cx| tracker.select_candidate(media_id, cx));
            }))
            .child(
                Artwork::new(candidate.cover.clone())
                    .id(("tracker-candidate-cover", index))
                    .size(thumb_w)
                    .wide(thumb_w * 1.5)
                    .corner_radius(theme.radius),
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
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(candidate.title.clone()),
                    )
                    .when(!alternates.is_empty(), |this| {
                        this.child(
                            div()
                                .text_color(theme.muted_foreground)
                                .text_size(theme.font_size * 0.75)
                                .truncate()
                                .child(alternates),
                        )
                    })
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .text_size(theme.font_size * 0.75)
                            .truncate()
                            .child(meta.join(" · ")),
                    ),
            )
    }

    fn popover(
        &self,
        config: &TrackerConfig,
        tracking: Option<&Tracking>,
        unmatched: Option<&Unmatched>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let width = theme.font_size * POPOVER_WIDTH;

        div()
            .id("tracker-popover")
            .occlude()
            .flex()
            .flex_col()
            .gap(pad * 2.)
            .p(pad * 2.)
            .w(width)
            .rounded(theme.radius)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_size(theme.font_size * 0.85)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Playback tracking"),
            )
            .child(self.detected(config, tracking, unmatched, cx))
            .when_some(unmatched, |this, unmatched| {
                this.child(self.candidates(unmatched, cx))
            })
            .when_some(
                tracking
                    .filter(|tracking| tracking.in_library)
                    .and_then(|tracking| tracking.media_id),
                |this, media_id| {
                    let status = tracking.map_or(MediaListStatus::Current, |t| t.status);
                    this.child(
                        Button::new("tracker-open-editor")
                            .ghost()
                            .label("Open editor")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_editor(media_id, status, window, cx);
                            })),
                    )
                },
            )
            .child(
                Checkbox::new("tracker-enabled", config.enabled)
                    .label("Track playback")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reconfigure(|config| config.enabled = !config.enabled, cx);
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("tracker-mpv", config.mpv.enabled)
                    .label("mpv socket")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reconfigure(|config| config.mpv.enabled = !config.mpv.enabled, cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(pad * 1.5)
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child(format!("Save at {}%", config.threshold)),
                    )
                    .child(
                        Button::new("tracker-threshold-down")
                            .ghost()
                            .label("−")
                            .on_click(cx.listener(|_, _, _, cx| {
                                Tracker::global(cx).update(cx, |tracker, cx| {
                                    tracker.step_threshold(-(THRESHOLD_STEP as i32), cx)
                                });
                            })),
                    )
                    .child(
                        Button::new("tracker-threshold-up")
                            .ghost()
                            .label("+")
                            .on_click(cx.listener(|_, _, _, cx| {
                                Tracker::global(cx).update(cx, |tracker, cx| {
                                    tracker.step_threshold(THRESHOLD_STEP as i32, cx)
                                });
                            })),
                    ),
            )
    }
}

/// Clock text for a watch duration: `m:ss`.
fn clock(seconds: f64) -> String {
    let total = seconds.max(0.).round() as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

impl Render for TrackerChip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The tracker's answer, cloned out of the read before the listeners
        // take the context back. Behind the sign-in gate there is no session
        // to track against, so `is_active` hides the chip there too.
        let (active, config, tracking, unmatched) = {
            let tracker = Tracker::global(cx).read(cx);
            (
                tracker.is_active(),
                tracker.config().clone(),
                tracker.current().cloned(),
                tracker.unmatched().cloned(),
            )
        };
        if !active {
            // The feature is opt-in: no chrome at all while it is off.
            return div().into_any_element();
        }
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        div()
            .id("tracker-float")
            .role(Role::Complementary)
            .absolute()
            .bottom(pad * 2.)
            .right(pad * 2.)
            .flex()
            .flex_col()
            .items_end()
            .gap(pad * 2.)
            .when(self.open, |this| {
                this.child(self.popover(&config, tracking.as_ref(), unmatched.as_ref(), cx))
            })
            .child(self.chip(tracking.as_ref(), unmatched.as_ref(), cx))
            .into_any_element()
    }
}
