#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use gpui::Decorations;
use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, App, Context, Entity, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Render, SharedString, Window, div, px,
};
use input::{SEARCH_CONTEXT, ToggleSidebar};
use state::{
    Activity, ActivityFeed, ActivityFeedState, ActivityScope, FeedState, Notification,
    NotificationKind, Notifications,
};
use std::rc::Rc;
use ui::{
    ActiveTheme as _, Button, Dismiss, IconButton, Input, Label, Menu, MenuItem, Picker, Popovers,
    Scrollbar, Skeleton, Spinner, Submit, Text, Vacancy, WindowControls, scrolled,
};

use crate::chrome::toasts::{ToastRequest, ToastStack};
use crate::screens::search::SearchView;
use crate::shared::activity_row::{ago, near_bottom, request_more};

/// Whether the system zooms on a title-bar double click, or the window does.
const SYSTEM_ZOOMS: bool = cfg!(target_os = "windows");
/// The rule between the history pair and the corner's buttons.
const SEGMENT_RULE: Pixels = px(1.);
/// How wide the corner panels (notifications, activity) stand.
const PANEL_WIDTH: Pixels = px(320.);

/// What the bar shows this frame, handed over by the root on every render.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct TitleBarOptions {
    /// Whether the sidebar stands open, which the toggle shows.
    pub(crate) sidebar_open: bool,
    pub(crate) can_go_back: bool,
    pub(crate) can_go_forward: bool,
    /// Whether the shell stands behind the sign-in gate: the bar then keeps
    /// only the window controls and the drag area, since there is no
    /// sidebar to fold, no history to walk and no account to notify.
    pub(crate) gated: bool,
    /// Content the bar draws centred, between the history pair and the corner buttons.
    pub(crate) content: Option<AnyView>,
}

pub(crate) struct TitleBar {
    options: TitleBarOptions,
    /// One popover group, so opening one corner panel closes the other.
    popovers: Popovers,
    /// The signed-in viewer's notifications, for the bell and its unread dot.
    notifications: Entity<Notifications>,
    /// The signed-in user's activity, for the Activity button's panel.
    activity: Entity<ActivityFeed>,
    /// The shell's toast stack, for the rows' share copies and like
    /// failures.
    toasts: Entity<ToastStack>,
    /// The panel menus' scrollbars, which carry their scroll state.
    notifications_scroll: Entity<Scrollbar>,
    activity_scroll: Entity<Scrollbar>,
    /// The global search field, centred on the window over the bar. Enter
    /// hands its line to the search popup; Escape clears it or lets the page
    /// take the keyboard back.
    search: Entity<Input>,
    /// The floating search popup the field's Enter opens.
    search_view: Entity<SearchView>,
    grabbed: bool,
}

impl TitleBar {
    pub fn new(
        toasts: Entity<ToastStack>,
        search_view: Entity<SearchView>,
        cx: &mut Context<Self>,
    ) -> Self {
        let trail = router::trail(cx);
        cx.observe(&trail, |_, _, cx| cx.notify()).detach();
        // The corner panels' stores are built on first use; the bar follows
        // them so a load landing repaints the panels and the badge.
        let notifications = state::Notifications::global(cx);
        let activity = state::ActivityFeed::global(cx);
        cx.observe(&notifications, |_, _, cx| cx.notify()).detach();
        cx.observe(&activity, |_, _, cx| cx.notify()).detach();
        // A failed like speaks through the shell's toasts, the way the
        // library's save failures do.
        cx.subscribe(&activity, |this, _, event: &state::ActivityEvent, cx| {
            let state::ActivityEvent::LikeFailed { reason } = event;
            this.toasts.update(cx, |stack, cx| {
                stack.push(
                    ToastRequest::new("The like did not save")
                        .detail(reason.clone())
                        .icon(icons::path("icons/circle-alert.svg"))
                        .tint(cx.theme().status_error),
                    cx,
                );
            });
        })
        .detach();
        let me = cx.entity_id();
        let notifications_scroll = cx.new(|_| Scrollbar::inset().thin().watching(me));
        let activity_scroll = cx.new(|_| Scrollbar::inset().thin().watching(me));
        // Dragging the activity panel's scrollbar bypasses the menu's wheel
        // listener, so its guard asks for the next page near the bottom too.
        let activity_scroll_handle = activity_scroll.read(cx).scroll().clone();
        let scroll_activity = activity.clone();
        activity_scroll.update(cx, |bar, _| {
            bar.set_scroll_guard(move |_, cx: &mut App| -> Option<Pixels> {
                let near = near_bottom(
                    scrolled(&activity_scroll_handle),
                    activity_scroll_handle.max_offset().y,
                    activity_scroll_handle.bounds().size.height,
                    cx,
                );
                if near {
                    request_more(&scroll_activity, ActivityScope::Own, cx);
                }
                None
            });
        });
        // The search field rides the shared input: the search glyph, a
        // clear button, and the hint the bar's compact height asks for.
        let search = cx.new(|cx| {
            Input::new("Search AniList", cx)
                .name("Search")
                .icon(icons::path("icons/search.svg"))
                .compact()
                .clearable()
        });

        Self {
            options: TitleBarOptions::default(),
            popovers: Popovers::default(),
            notifications,
            activity,
            toasts,
            notifications_scroll,
            activity_scroll,
            search,
            search_view,
            grabbed: false,
        }
    }

    pub fn set_options(&mut self, options: TitleBarOptions, cx: &mut Context<Self>) {
        if self.options == options {
            return;
        }
        self.options = options;
        cx.notify();
    }

    /// Opens the notifications panel, as the shell's `OpenNotifications`
    /// action asks; a second dispatch closes it again. Opening reads the
    /// feed afresh and rests the unread dot.
    pub fn open_notifications(&mut self, cx: &mut Context<Self>) {
        let open = self.popovers.shows("topbar-notifications");
        if !open {
            self.notifications.update(cx, |store, cx| {
                store.mark_seen(cx);
                store.refresh(cx);
            });
        }
        self.toggle_panel("topbar-notifications", open, cx);
    }

    /// Opens the activity panel, the same way.
    pub fn open_activity(&mut self, cx: &mut Context<Self>) {
        let open = self.popovers.shows("topbar-activity");
        if !open {
            self.activity
                .update(cx, |store, cx| store.refresh_scope(ActivityScope::Own, cx));
        }
        self.toggle_panel("topbar-activity", open, cx);
    }

    /// Opens or closes one corner panel, whichever the dispatch asks for.
    fn toggle_panel(&mut self, key: &'static str, open: bool, cx: &mut Context<Self>) {
        if open {
            self.popovers.close();
        } else {
            self.popovers.open(key);
        }
        cx.refresh_windows();
    }

    /// Enter in the field: the typed line becomes the search query and the
    /// floating search popup opens over the current page. An empty line is
    /// ignored.
    fn search_enter(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.search.read(cx).text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.search_view
            .update(cx, |view, cx| view.open(Some(&text), window, cx));
    }

    /// Escape in the field: a line typed is cleared first, then a second
    /// press returns the keyboard to the page.
    fn search_escape(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.search.read(cx).text().trim().to_owned();
        if text.is_empty() {
            ui::FocusFallback::release(window, cx);
        } else {
            self.search.update(cx, |field, cx| field.set_text("", cx));
        }
    }

    /// The search field's wrapper: its own key context, so Enter and Escape
    /// are answered here and never reach a page behind, and a mouse press
    /// that never reaches the bar's drag area.
    fn search_field(&self, cx: &Context<Self>) -> impl IntoElement {
        div()
            .key_context(SEARCH_CONTEXT)
            .flex()
            .flex_1()
            .min_w_0()
            .max_w(cx.theme().metrics.control * 12.)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(Self::search_enter))
            .on_action(cx.listener(Self::search_escape))
            .child(self.search.clone())
    }

    /// The bar's centred search: a full-width overlay so the field sits on the
    /// window's centre rather than on the centre of the room between the
    /// history pair and the corner. The side padding reserves enough room for
    /// the widest cluster — the sidebar toggle and the history pair on the
    /// left, the corner buttons and client window controls on the right — so
    /// the field shrinks into a narrow window instead of overlapping either
    /// cluster. The overlay carries no hitbox of its own, so the drag area and
    /// buttons behind it keep their pointer events; only the field takes the
    /// mouse.
    fn search_overlay(&self, cx: &Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .right_0()
            .flex()
            .items_center()
            .justify_center()
            .px(cx.theme().metrics.control * 7.)
            .child(self.search_field(cx))
    }

    /// The sidebar toggle, which dispatches the shared action so the shell and every caller
    /// agree on one handler.
    fn toggle(&self) -> impl IntoElement {
        let icon = match self.options.sidebar_open {
            true => "icons/panel-left-close.svg",
            false => "icons/panel-left-open.svg",
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new("sidebar-toggle", icons::path(icon))
                    .small()
                    .toggled(self.options.sidebar_open)
                    .tooltip("Toggle sidebar")
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleSidebar), cx)),
            )
    }

    /// The back and forward pair. The way to settings stands at the right corner now, beside
    /// the notifications and activity buttons.
    fn history(&self) -> impl IntoElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new("history-back", icons::path("icons/chevron-left.svg"))
                    .small()
                    .disabled(!self.options.can_go_back)
                    .tooltip("Back")
                    .on_click(|_, _, cx| router::back(cx)),
            )
            .child(
                IconButton::new("history-forward", icons::path("icons/chevron-right.svg"))
                    .small()
                    .disabled(!self.options.can_go_forward)
                    .tooltip("Forward")
                    .on_click(|_, _, cx| router::forward(cx)),
            )
    }

    /// The right corner, read left to right: the notifications bell, the
    /// Activity button, a rule, and the way to settings. All three hide
    /// behind the gate, where there is no account to notify and no pages to
    /// reach.
    fn corner(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .pr_2()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.bell(cx))
            .child(self.activity_button(cx))
            .child(
                div()
                    .flex_none()
                    .w(SEGMENT_RULE)
                    .h(theme.metrics.control_small / 2.)
                    .mx_1()
                    .bg(theme.border),
            )
            .child(
                IconButton::new("corner-settings", icons::path("icons/settings.svg"))
                    .small()
                    .tooltip("Settings")
                    .on_click(|_, _, cx| router::open_settings(cx)),
            )
    }

    /// The notifications bell. A picker with an icon trigger, which carries
    /// the muted unread dot and opens the notifications panel anchored under
    /// itself; opening it reads the feed afresh and rests the dot.
    fn bell(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let notifications = self.notifications.clone();
        let dot = self
            .notifications
            .read(cx)
            .unread_dot(cx)
            .then_some(theme.muted_foreground);
        Picker::icon("topbar-notifications", &self.popovers, "icons/bell.svg")
            .name("Notifications")
            .tooltip("Notifications")
            .when_some(dot, Picker::status)
            .on_open(move |_, _, cx| {
                notifications.update(cx, |store, cx| {
                    store.mark_seen(cx);
                    store.refresh(cx);
                })
            })
            .menu(self.notifications_menu(cx))
    }

    /// The Activity button. The same popover pattern as the bell, with the
    /// signed-in user's recent activity in the panel.
    fn activity_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let activity = self.activity.clone();
        Picker::icon(
            "topbar-activity",
            &self.popovers,
            "icons/message-circle.svg",
        )
        .name("Activity")
        .tooltip("Activity")
        .on_open(move |_, _, cx| {
            activity.update(cx, |store, cx| store.refresh_scope(ActivityScope::Own, cx));
        })
        .menu(self.activity_menu(cx))
    }

    /// The notifications panel: the panel's heading, then the viewer's recent
    /// notifications — an icon per kind, a one-line summary and the relative
    /// time — or the loading, empty or failed shape while the feed says so.
    fn notifications_menu(&self, cx: &App) -> Menu {
        let store = self.notifications.read(cx);
        let mut items: Vec<MenuItem> = match store.state() {
            FeedState::Loading => {
                vec![MenuItem::new("topbar-notifications-loading", "").content(panel_skeleton(cx))]
            }
            FeedState::Failed(reason) => {
                let store = self.notifications.clone();
                vec![
                    MenuItem::new("topbar-notifications-failed", "").content(panel_failed(
                        "topbar-notifications-retry",
                        reason,
                        move |cx| store.update(cx, |store, cx| store.refresh(cx)),
                    )),
                ]
            }
            FeedState::Ready => store
                .items()
                .iter()
                .map(|notification| notification_row(notification, cx))
                .collect(),
        };
        if matches!(store.state(), FeedState::Ready) && store.items().is_empty() {
            items.push(
                MenuItem::new("topbar-notifications-empty", "").content(panel_empty(
                    "topbar-notifications-vacancy",
                    "Nothing here yet.",
                )),
            );
        }

        Menu::new("topbar-notifications-menu")
            .name("Notifications")
            .w(PANEL_WIDTH)
            // A bounded body, so a long feed scrolls inside the panel
            // instead of running the window's full height.
            .max_h(cx.theme().metrics.control * 7.)
            .scrollbar(self.notifications_scroll.clone())
            .header(panel_header("Notifications"))
            .items(items)
    }

    /// The activity panel: the same shape as the notifications panel, with
    /// the signed-in user's recent activity. An entry with a page on
    /// AniList opens it in the browser.
    fn activity_menu(&self, cx: &App) -> Menu {
        let store = self.activity.read(cx);
        let state = store.state_of(ActivityScope::Own);
        let entries = store.items_of(ActivityScope::Own);
        let mut items: Vec<MenuItem> = match state {
            ActivityFeedState::Loading => {
                vec![MenuItem::new("topbar-activity-loading", "").content(panel_skeleton(cx))]
            }
            ActivityFeedState::Failed(reason) => {
                let store = self.activity.clone();
                vec![
                    MenuItem::new("topbar-activity-failed", "").content(panel_failed(
                        "topbar-activity-retry",
                        reason,
                        move |cx| {
                            store
                                .update(cx, |store, cx| store.refresh_scope(ActivityScope::Own, cx))
                        },
                    )),
                ]
            }
            ActivityFeedState::Ready => {
                let mut rows: Vec<MenuItem> = entries
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| activity_row(entry, index, cx, &self.toasts))
                    .collect();
                if !entries.is_empty() {
                    if store.is_loading_more_of(ActivityScope::Own) {
                        rows.push(
                            MenuItem::new("topbar-activity-more-loading", "")
                                .content(panel_more_loading(cx)),
                        );
                    } else if let Some(reason) = store.more_error_of(ActivityScope::Own) {
                        let activity = self.activity.clone();
                        rows.push(MenuItem::new("topbar-activity-more-failed", "").content(
                            panel_more_failed(reason, cx, move |cx| {
                                activity.update(cx, |store, cx| {
                                    store.load_more_scope(ActivityScope::Own, cx)
                                });
                            }),
                        ));
                    } else if store.has_more_of(ActivityScope::Own) {
                        let activity = self.activity.clone();
                        rows.push(MenuItem::new("topbar-activity-more-load", "").content(
                            panel_more_load(cx, move |cx| {
                                activity.update(cx, |store, cx| {
                                    store.load_more_scope(ActivityScope::Own, cx)
                                });
                            }),
                        ));
                    }
                }
                rows
            }
        };
        if matches!(state, ActivityFeedState::Ready) && entries.is_empty() {
            items.push(
                MenuItem::new("topbar-activity-empty", "")
                    .content(panel_empty("topbar-activity-vacancy", "Nothing here yet.")),
            );
        }

        Menu::new("topbar-activity-menu")
            .name("Activity")
            .w(PANEL_WIDTH)
            // A bounded body, so a long feed scrolls inside the panel
            // instead of running the window's full height.
            .max_h(cx.theme().metrics.control * 7.)
            .scrollbar(self.activity_scroll.clone())
            .header(panel_header("Activity"))
            .items(items)
    }
}

/// One notifications row: the work's cover where the notification is about
/// one, the actor's avatar where it is about a person, the kind's icon
/// otherwise — the per-type summary and the relative time beside it.
fn notification_row(notification: &Notification, cx: &App) -> MenuItem {
    let theme = *cx.theme();
    let face = crate::shared::row_face(
        notification.media_cover.clone(),
        notification
            .actor
            .as_ref()
            .and_then(|actor| actor.avatar.large.clone()),
        notification_icon(notification.kind),
        px(20.),
    );
    let summary = MenuItem::new(
        SharedString::from(format!("topbar-notification-{}", notification.id)),
        state::notification_summary(notification),
    )
    .when_some(ago(notification.created_at), |item, time| {
        item.trailing(
            Label::new(time)
                .text_size(theme.text(Text::Tiny))
                .text_color(theme.muted_foreground),
        )
    });
    match face {
        crate::shared::RowFace::Cover(face) | crate::shared::RowFace::Avatar(face) => {
            summary.leading(face)
        }
        crate::shared::RowFace::Icon(icon) => summary.icon(icon),
    }
}

/// One activity row: the shared enriched row content — attribution, action
/// line, and the like/replies/share interactions — wrapped as a content
/// menu item. The action line opens the activity's page on AniList, the
/// way the panel always did.
fn activity_row(
    activity: &Activity,
    index: usize,
    cx: &App,
    toasts: &Entity<ToastStack>,
) -> MenuItem {
    let on_open = {
        let url = state::activity_permalink(activity);
        Rc::new(move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| cx.open_url(&url))
    };
    MenuItem::new(SharedString::from(format!("topbar-activity-{index}")), "").content(
        crate::shared::activity_row::activity_row_content(
            SharedString::from(format!("topbar-activity-{index}")).into(),
            activity,
            cx,
            toasts,
            px(20.),
            crate::shared::activity_row::ContentMode::Compact,
            Some(on_open),
        ),
    )
}

/// The icon a notification kind draws, from the icon pack. Only the kinds
/// whose rows show no avatar face reach for it.
fn notification_icon(kind: NotificationKind) -> &'static str {
    match kind {
        NotificationKind::ActivityMessage | NotificationKind::ActivityReplySubscribed => {
            "icons/message-circle.svg"
        }
        NotificationKind::ActivityReply
        | NotificationKind::ActivityMention
        | NotificationKind::ThreadCommentMention
        | NotificationKind::ThreadCommentReply => "icons/message-circle.svg",
        NotificationKind::Follow => "icons/user-round.svg",
        NotificationKind::ThreadSubscribed => "icons/message-circle.svg",
        NotificationKind::Airing => "icons/tv.svg",
        NotificationKind::ActivityLike
        | NotificationKind::ActivityReplyLike
        | NotificationKind::ThreadLike
        | NotificationKind::ThreadCommentLike => "icons/heart.svg",
        NotificationKind::RelatedMediaAddition => "icons/sparkles.svg",
        NotificationKind::MediaDataChange
        | NotificationKind::MediaMerge
        | NotificationKind::MediaDeletion
        | NotificationKind::MediaSubmissionUpdate
        | NotificationKind::StaffSubmissionUpdate
        | NotificationKind::CharacterSubmissionUpdate => "icons/pencil.svg",
        NotificationKind::Unknown => "icons/bell.svg",
    }
}

/// The heading a panel opens with.
fn panel_header(title: &'static str) -> AnyElement {
    div()
        .px_2()
        .pt_1()
        .child(Label::new(title).eyebrow())
        .into_any_element()
}

/// The loading shape: a few skeleton rows in the panel's width.
fn panel_skeleton(cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_col()
        .gap(theme.metrics.pad)
        .w_full()
        .py_1()
        .children([
            Skeleton::new()
                .h(theme.metrics.inset * 2.)
                .w(theme.metrics.control * 7.),
            Skeleton::new()
                .h(theme.metrics.inset * 2.)
                .w(theme.metrics.control * 10.),
            Skeleton::new()
                .h(theme.metrics.inset * 2.)
                .w(theme.metrics.control * 8.),
        ])
        .into_any_element()
}

/// The empty shape, honest and quiet.
fn panel_empty(spoken: &'static str, label: &'static str) -> AnyElement {
    Vacancy::new(label)
        .compact()
        .icon("icons/bell.svg")
        .spoken(spoken)
        .into_any_element()
}

/// The activity panel's tail while its next page is on its way.
fn panel_more_loading(cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .w_full()
        .items_center()
        .justify_center()
        .gap(theme.metrics.pad / 2.)
        .py(theme.metrics.pad / 2.)
        .child(
            Spinner::new("topbar-activity-more-spinner")
                .size(theme.metrics.pad * 2.)
                .text_color(theme.muted_foreground),
        )
        .child(
            Label::new("Loading…")
                .text_size(theme.text(Text::Small))
                .text_color(theme.muted_foreground),
        )
        .into_any_element()
}

/// The activity panel's tail after a next-page fetch failed: a compact
/// reason line beside a retry that asks for the same page again.
fn panel_more_failed(
    reason: &str,
    cx: &App,
    retry: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .py_1()
        .child(
            div().flex_1().min_w_0().child(
                Label::new(format!("Could not load more. {reason}"))
                    .text_size(theme.text(Text::Tiny))
                    .text_color(theme.muted_foreground)
                    .truncate(),
            ),
        )
        .child(
            Button::new("topbar-activity-more-retry")
                .small()
                .outline()
                .label("Try again")
                .on_click(move |_, _, cx| retry(cx)),
        )
        .into_any_element()
}

/// The activity panel's tail while AniList reports another page: an
/// explicit button for older activity, in addition to the automatic
/// near-bottom load.
fn panel_more_load(cx: &App, load: impl Fn(&mut gpui::App) + 'static) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .w_full()
        .justify_center()
        .py(theme.metrics.pad / 2.)
        .child(
            Button::new("topbar-activity-more-load")
                .small()
                .secondary()
                .label("Load more")
                .on_click(move |_, _, cx| load(cx)),
        )
        .into_any_element()
}

/// The failed shape: the reason, and a retry that reads the feed again.
fn panel_failed(
    id: &'static str,
    reason: &str,
    retry: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    Vacancy::new("Could not load.")
        .compact()
        .icon("icons/wifi-off.svg")
        .detail(reason.to_owned())
        .action(
            ui::Button::new(id)
                .small()
                .outline()
                .label("Retry")
                .on_click(move |_, _, cx| retry(cx)),
        )
        .into_any_element()
}

impl Render for TitleBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let height = ui::snapped(theme.metrics.title_bar, window);
        let content = self.options.content.clone();
        // While the open activity panel still has pages, re-check the panel's
        // own scrollbar once the frame has laid out: nearing its bottom asks
        // for the next page, and a short page may ask again on the next frame.
        if self.popovers.shows("topbar-activity") {
            let can_more = {
                let store = self.activity.read(cx);
                matches!(store.state_of(ActivityScope::Own), ActivityFeedState::Ready)
                    && !store.items_of(ActivityScope::Own).is_empty()
                    && store.has_more_of(ActivityScope::Own)
                    && !store.is_loading_more_of(ActivityScope::Own)
                    && store.more_error_of(ActivityScope::Own).is_none()
            };
            if can_more {
                let activity = self.activity.clone();
                let scroll = self.activity_scroll.clone();
                let popovers = self.popovers.clone();
                window.on_next_frame(move |_, cx| {
                    if !popovers.shows("topbar-activity") {
                        return;
                    }
                    let (offset, hidden, viewport) = {
                        let bar = scroll.read(cx);
                        (bar.offset(), bar.hidden(), bar.viewport())
                    };
                    if near_bottom(offset, hidden, viewport, cx) {
                        request_more(&activity, ActivityScope::Own, cx);
                    }
                });
            }
        }
        // The top corners round with the window under client-side decorations, where no
        // compositor frames the window. Rounding the bar's own fill keeps a square
        // sidebar-coloured corner from painting over the rounded window edge.
        let radius = super::window_radius(window, cx);
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        let controls = matches!(window.window_decorations(), Decorations::Client { .. })
            && !window.is_fullscreen();
        // Windows always draws the app's own title bar (the native one is
        // hidden through `TitlebarOptions::appears_transparent`), so its
        // custom caption controls stand in for the system ones.
        #[cfg(target_os = "windows")]
        let controls = !window.is_fullscreen();
        #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "windows")))]
        let controls = false;

        div()
            .id("title-bar")
            .role(Role::Banner)
            .relative()
            .flex()
            .items_center()
            .w_full()
            .h(height)
            .flex_none()
            .when_some(radius, |this, radius| this.rounded_t(radius))
            .bg(theme.sidebar)
            .window_control_area(gpui::WindowControlArea::Drag)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(
                    |this, event: &MouseDownEvent, window, _| match event.click_count {
                        1 => this.grabbed = true,
                        2 if !SYSTEM_ZOOMS => window.zoom_window(),
                        _ => {}
                    },
                ),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.grabbed = false),
            )
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, _| this.grabbed = false))
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, window, _| {
                if this.grabbed {
                    this.grabbed = false;
                    window.start_window_move();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .pl_2()
                    .pr_1()
                    .gap_1()
                    // Behind the gate there is no sidebar to fold.
                    .when(!self.options.gated, |this| this.child(self.toggle())),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    // Behind the gate there is no history to walk either; the
                    // content keeps its centred place.
                    .when(!self.options.gated, |this| this.child(self.history()))
                    // The content stands centred between the history pair and the
                    // corner buttons, as near to the window's middle as that room allows.
                    .child(
                        div().flex().flex_1().min_w_0().justify_center().child(
                            div()
                                .flex()
                                .min_w_0()
                                .max_w_full()
                                .occlude()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .children(content),
                        ),
                    ),
            )
            // Behind the gate there is no account to search with. The corner
            // comes after the overlay so its buttons stay on top of the field
            // should a very narrow window ever bring them close.
            .when(!self.options.gated, |this| {
                this.child(self.search_overlay(cx)).child(self.corner(cx))
            })
            // The window controls close the bar on the right, in the desktop's
            // minimize, maximize-or-restore, close order. `leading` is false for
            // that order; the default Linux layout puts them on the right
            // the same way, with `leading` reserved for a left-hand placement.
            // They stand outside the gate branch, so the sign-in gate keeps its
            // only way to close, minimize or maximize the window.
            .when(controls, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_none()
                        .h_full()
                        .items_center()
                        .pr_2()
                        .child(WindowControls::new(false)),
                )
            })
    }
}
