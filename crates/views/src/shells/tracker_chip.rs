//! The tracker chip: the small floating indicator at the workspace's foot,
//! visible only while playback tracking is on. It names the player and what
//! it matched, spins while the player runs, and opens a popover with the
//! detected entry, an editor shortcut and — until the Settings pane lands —
//! every control the tracker has.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{App, ClickEvent, Context, Div, Entity, IntoElement, Render, Stateful, Window, div};
use router::{Destination, LibraryTab, MediaKind};
use state::{MediaId, MediaListStatus, THRESHOLD_STEP, Tracker, TrackerConfig, Tracking};
use ui::{ActiveTheme as _, Button, Checkbox, Input, Spinner};

use crate::LibraryView;

/// The popover's width, in font-size multiples.
const POPOVER_WIDTH: f32 = 26.;

/// The workspace's floating tracker chip.
pub struct TrackerChip {
    open: bool,
    vlc_port: Entity<Input>,
    vlc_password: Entity<Input>,
    mpv_socket: Entity<Input>,
}

impl TrackerChip {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let config = Tracker::global(cx).read(cx).config().clone();
        let vlc_port = cx.new(|cx| {
            let mut input = Input::new("VLC port", cx);
            input.set_text(config.vlc.port.to_string(), cx);
            input
        });
        let vlc_password = cx.new(|cx| {
            let mut input = Input::new("VLC password", cx).masked();
            input.set_text(config.vlc.password.clone(), cx);
            input
        });
        let mpv_socket = cx.new(|cx| {
            let mut input = Input::new("mpv socket path", cx);
            input.set_text(config.mpv.socket_path.clone(), cx);
            input
        });
        // The tracker's state is what paints this view; follow it.
        cx.observe(&Tracker::global(cx), |_, _, cx| cx.notify())
            .detach();
        Self {
            open: false,
            vlc_port,
            vlc_password,
            mpv_socket,
        }
    }

    /// Applies `change` to the tracker's configuration, persisting it.
    fn reconfigure(&self, change: impl FnOnce(&mut TrackerConfig), cx: &mut App) {
        let mut config = Tracker::global(cx).read(cx).config().clone();
        change(&mut config);
        Tracker::global(cx).update(cx, |tracker, cx| tracker.set_config(config, cx));
    }

    /// Commits the three text fields (VLC port, VLC password, mpv socket)
    /// into the configuration. A field that does not parse (an empty port, an
    /// empty socket path) keeps the stored value.
    fn save_players(&mut self, cx: &mut App) {
        let port = self.vlc_port.read(cx).text().trim().to_owned();
        let password = self.vlc_password.read(cx).text().to_owned();
        let socket = self.mpv_socket.read(cx).text().trim().to_owned();
        self.reconfigure(
            |config| {
                if let Ok(port) = port.parse() {
                    config.vlc.port = port;
                }
                config.vlc.password = password;
                if !socket.is_empty() {
                    config.mpv.socket_path = socket;
                }
            },
            cx,
        );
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

    fn chip(&self, tracking: Option<&Tracking>, cx: &mut Context<Self>) -> Stateful<Div> {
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
            None => "Tracking".to_owned(),
        };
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
            .when(tracking.is_some_and(|tracking| tracking.playing), |this| {
                this.child(Spinner::new("tracker-chip-spin"))
            })
            .child(label)
    }

    fn popover(
        &self,
        config: &TrackerConfig,
        tracking: Option<&Tracking>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let width = theme.font_size * POPOVER_WIDTH;

        // The detected entry's line, and where the file stands against the
        // threshold. An entry already at or past the file's span — or no
        // match at all — can never be written, and says so.
        let detected = div()
            .flex()
            .flex_col()
            .gap(pad)
            .child(
                tracking
                    .and_then(|tracking| tracking.series.clone())
                    .unwrap_or_else(|| "Unknown series".to_owned()),
            )
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(match tracking {
                        Some(tracking) => {
                            let span = match (tracking.episode, tracking.episode_end) {
                                (Some(episode), Some(end)) => format!("EP {episode}–{end}"),
                                (Some(episode), None) => format!("EP {episode}"),
                                _ => String::new(),
                            };
                            let progress = match tracking.entry_total {
                                Some(total) => {
                                    format!("progress {}/{}", tracking.entry_progress, total)
                                }
                                None => format!("progress {}", tracking.entry_progress),
                            };
                            let at_threshold =
                                (tracking.fraction * 100.).floor() >= config.threshold as f32;
                            let already = tracking
                                .covers_through()
                                .is_some_and(|end| tracking.entry_progress >= end);
                            let state = if already {
                                format!("already at {}", tracking.entry_progress)
                            } else if at_threshold {
                                "at threshold".to_owned()
                            } else {
                                format!("{:.0}%", tracking.fraction * 100.)
                            };
                            [span, progress, state]
                                .into_iter()
                                .filter(|part| !part.is_empty())
                                .collect::<Vec<_>>()
                                .join(" · ")
                        }
                        None => "no player is responding".to_owned(),
                    }),
            );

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
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Playback tracking"),
            )
            .child(detected)
            .when_some(
                tracking.and_then(|tracking| tracking.media_id),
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
                div()
                    .flex()
                    .flex_col()
                    .gap(pad * 1.5)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(pad * 1.5)
                            .child(
                                Checkbox::new("tracker-vlc", config.vlc.enabled)
                                    .label("VLC")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reconfigure(
                                            |config| config.vlc.enabled = !config.vlc.enabled,
                                            cx,
                                        );
                                        cx.notify();
                                    })),
                            )
                            .child(self.vlc_port.clone())
                            .child(self.vlc_password.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(pad * 1.5)
                            .child(
                                Checkbox::new("tracker-mpv", config.mpv.enabled)
                                    .label("mpv")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reconfigure(
                                            |config| config.mpv.enabled = !config.mpv.enabled,
                                            cx,
                                        );
                                        cx.notify();
                                    })),
                            )
                            .child(self.mpv_socket.clone()),
                    )
                    .child(
                        Button::new("tracker-save-players")
                            .ghost()
                            .label("Save players")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_players(cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(pad * 1.5)
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child(format!("Threshold {}%", config.threshold)),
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

impl Render for TrackerChip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The tracker's answer, cloned out of the read before the listeners
        // take the context back. Behind the sign-in gate there is no session
        // to track against, so `is_active` hides the chip there too.
        let (active, config, tracking) = {
            let tracker = Tracker::global(cx).read(cx);
            (
                tracker.is_active(),
                tracker.config().clone(),
                tracker.current().cloned(),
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
                this.child(self.popover(&config, tracking.as_ref(), cx))
            })
            .child(self.chip(tracking.as_ref(), cx))
            .into_any_element()
    }
}
