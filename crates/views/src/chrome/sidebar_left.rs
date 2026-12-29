use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    Render, ScrollHandle, SharedString, Window, canvas, div, px,
};
use router::{Destination, MediaKind, Navigation, NavigationEvent, navigate};
use state::{Session, SessionState};
use ui::{ActiveTheme as _, Button, Menu, MenuItem, Popup, SNUG, Scroller, Shield, snapped};

use crate::chrome::{BORDER, SidebarResize, cap, section_label};

/// The widths of a full sidebar: the minimum the rows keep, the width it starts at, and the
/// maximum a wide window offers.
const MIN_WIDTH: Pixels = px(160.);
const DEFAULT_WIDTH: Pixels = px(200.);
const MAX_WIDTH: Pixels = px(400.);
/// How far the scrollbar's thumb stands in from the sidebar's edge.
const BAR_INSET: Pixels = px(2.);
/// The side padding of a navigation row, which the section headings line up with. It matches
/// the regular `ui::Button`.
const ROW_INSET: Pixels = px(12.);
/// The rail's side padding, in rem.
const RAIL_INSET: f32 = 0.5;
/// How wide the grip that drags the sidebar's edge is.
const GRIP: Pixels = px(6.);

/// What a navigation row does when it is used.
#[derive(Clone)]
enum RowAction {
    /// Opens the page a destination stands for.
    Go(Destination),
    /// Signs the session out.
    SignOut,
}

/// One destination of the navigation rows.
struct Row {
    id: &'static str,
    /// The English text of the row.
    label: &'static str,
    icon: &'static str,
    action: RowAction,
}

fn home() -> Vec<Row> {
    vec![Row {
        id: "nav-home",
        label: "Home",
        icon: "icons/house.svg",
        action: RowAction::Go(Destination::Home),
    }]
}

fn explore() -> Vec<Row> {
    vec![Row {
        id: "nav-explore",
        label: "Explore",
        icon: "icons/sparkles.svg",
        action: RowAction::Go(Destination::Discover(MediaKind::Anime)),
    }]
}

fn lists() -> Vec<Row> {
    vec![
        Row {
            id: "nav-library-anime",
            label: "Anime Library",
            icon: "icons/layout-grid.svg",
            action: RowAction::Go(Destination::Library(
                MediaKind::Anime,
                router::LibraryTab::Current,
            )),
        },
        Row {
            id: "nav-library-manga",
            label: "Manga Library",
            icon: "icons/list.svg",
            action: RowAction::Go(Destination::Library(
                MediaKind::Manga,
                router::LibraryTab::Current,
            )),
        },
    ]
}

/// The left sidebar: the navigation sections as a full panel, and the icon rail it folds onto.
/// The rail is the same rows with their labels folded away, crossfading through the fold.
pub(crate) struct SidebarLeft {
    trail: Entity<Navigation>,
    session: Entity<Session>,
    /// The width of a full sidebar, starting at [`DEFAULT_WIDTH`].
    width: Pixels,
    /// The saved open state.
    open: bool,
    /// Whether the listener folded the sidebar down to the rail.
    rail: bool,
    rail_width: Pixels,
    /// Whether the window leaves too little room for the full width, so only the rail fits.
    narrow: bool,
    cramped: bool,
    forced: Option<bool>,
    resize: SidebarResize,
    /// Whether a drag on the edge grip is under way.
    grip: bool,
    /// The row a right click opened the menu for, its destination and where it opened.
    context_menu: Option<(&'static str, Destination, Point<Pixels>)>,
    scrollbar: Entity<ui::Scrollbar>,
}

impl SidebarLeft {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let me = cx.entity_id();
        let scrollbar = cx.new(|_| {
            ui::Scrollbar::new(ScrollHandle::new())
                .passive()
                .edge_inset(BAR_INSET)
                .watching(me)
        });
        let trail = router::trail(cx);
        cx.observe(&trail, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&trail, |this, _, _: &NavigationEvent, cx| {
            this.dismiss(cx);
            cx.notify();
        })
        .detach();
        // The bottom rows answer the session: the sign out row comes and goes with it.
        let session = Session::global(cx);
        cx.observe(&session, |_, _, cx| cx.notify()).detach();

        Self {
            trail,
            session,
            width: DEFAULT_WIDTH,
            open: true,
            rail: false,
            rail_width: Pixels::ZERO,
            narrow: false,
            cramped: false,
            forced: None,
            resize: SidebarResize::default(),
            grip: false,
            context_menu: None,
            scrollbar,
        }
    }

    pub fn is_open(&self) -> bool {
        self.forced.unwrap_or(self.open && !self.cramped)
    }

    /// The account rows at the bottom: the profile and the settings, and the sign out once a
    /// session is in.
    fn bottom(&self, cx: &App) -> Vec<Row> {
        let mut rows = vec![
            Row {
                id: "nav-profile",
                label: "Profile",
                icon: "icons/circle-user-round.svg",
                action: RowAction::Go(Destination::Profile("me".into())),
            },
            Row {
                id: "nav-settings",
                label: "Settings",
                icon: "icons/settings.svg",
                action: RowAction::Go(Destination::Settings(router::SettingsPage::General)),
            },
        ];
        if matches!(self.session.read(cx).state(), SessionState::SignedIn(_)) {
            rows.push(Row {
                id: "nav-sign-out",
                label: "Sign Out",
                icon: "icons/log-out.svg",
                action: RowAction::SignOut,
            });
        }
        rows
    }

    pub fn overlays(&self) -> bool {
        self.cramped && (self.is_open() || self.resize.shown() > Pixels::ZERO)
    }

    /// Whether the window has folded a full sidebar onto the rail by itself. An overlaid one
    /// floats over the content, so it keeps the listener's own width.
    fn squeezed(&self) -> bool {
        self.narrow && !self.cramped
    }

    /// Whether the sidebar is drawn as the rail, which it is whenever its current width is
    /// below halfway between the rail and the minimum, partway through a slide or drag too.
    fn folded(&self) -> bool {
        self.breadth() < (self.rail_width + MIN_WIDTH) / 2.
    }

    /// Takes the width the workspace shows this frame, so the sidebar keeps drawing until a
    /// slide or drag is over.
    pub(crate) fn present(&mut self, shown: Pixels, target: Pixels, cx: &mut Context<Self>) {
        if self.resize.present(shown, target, self.rail_width) {
            cx.notify();
        }
    }

    pub fn slides(&self) -> usize {
        self.resize.slides()
    }

    /// How wide the sidebar is when it shows, whether or not it shows now.
    pub fn breadth(&self) -> Pixels {
        self.resize.panel.unwrap_or_else(|| self.rest_width())
    }

    /// The width the sidebar settles at once no drag or slide moves it.
    fn rest_width(&self) -> Pixels {
        match self.rail || self.squeezed() {
            true => self.rail_width,
            false => self.width,
        }
    }

    /// Closes an overlaid sidebar once the page it floats over is used.
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !(self.cramped && self.is_open()) {
            return;
        }
        self.resize.nudge();
        self.forced = Some(false);
        cx.notify();
    }

    pub fn occupied_width(&self) -> Pixels {
        match self.is_open() {
            true => self.resize.drag.unwrap_or_else(|| self.rest_width()),
            false => Pixels::ZERO,
        }
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        self.resize.nudge();
        match self.cramped {
            true => self.forced = Some(!self.is_open()),
            false => self.open = !self.open,
        }
        cx.notify();
    }

    /// The room a drag keeps the page, held clear of it.
    fn ceiling(&self, window: &Window) -> Pixels {
        let reserved = match self.overlays() {
            true => Pixels::ZERO,
            false => SNUG,
        };

        cap(MIN_WIDTH, MAX_WIDTH, reserved, window)
    }

    /// Steps the sidebar down as the window narrows: a full sidebar folds onto the rail once it
    /// would leave the content less than `SNUG`, and it goes cramped when even the rail leaves
    /// less than that. This runs inside a render, where a notify schedules nothing, so a flip
    /// asks for a full window refresh too. That effect lands once the draw is over.
    pub fn adapt(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.width = snapped(self.width, window).min(self.ceiling(window));
        self.rail_width = rail_width(window, cx);

        let room = window.viewport_size().width;
        let narrow = room - self.width < SNUG;
        let cramped = room - self.rail_width < SNUG;
        if narrow == self.narrow && cramped == self.cramped {
            return;
        }
        if cramped != self.cramped {
            self.forced = None;
        }
        self.narrow = narrow;
        self.cramped = cramped;
        cx.notify();
        cx.refresh_windows();
    }

    /// Ends an edge drag. One let go of at zero closes the sidebar and keeps the saved width and
    /// fold, so the toggle reopens it as it was. Runs inside a render, so it asks for a window
    /// refresh for the title bar's toggle to follow.
    pub(crate) fn settle(&mut self, cx: &mut Context<Self>) {
        let Some(width) = self.resize.settle() else {
            return;
        };
        if width == Pixels::ZERO {
            match self.cramped {
                true => self.forced = Some(false),
                false => self.open = false,
            }
        } else if !self.squeezed() {
            self.rail = width == self.rail_width;
            if !self.rail {
                self.width = width;
            }
        }
        cx.notify();
        cx.refresh_windows();
    }

    /// One navigation row: a ghost button with its icon and label at the start, lit while its
    /// page is open. On the rail it folds to its icon, named by a tooltip beside it. A right
    /// click on a row that opens a page opens its context menu.
    fn row(&self, row: &Row, folded: bool, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let destination = match &row.action {
            RowAction::Go(destination) => Some(destination),
            RowAction::SignOut => None,
        };
        let active = destination
            .map(|destination| self.trail.read(cx).current().same_section(destination))
            .unwrap_or(false);
        let label = row.label;
        let mut button = Button::new(SharedString::from(format!("sidebar-{}", row.id)))
            .ghost()
            .icon(icons::path(row.icon))
            .tint(theme.muted_foreground)
            .lit(active, theme.sidebar_accent)
            .justify_start();
        if let Some(destination) = destination {
            let destination = destination.clone();
            button = button.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.open_menu(label, destination.clone(), event, cx)
                }),
            );
        }
        let action = row.action.clone();
        let session = self.session.clone();
        let button = button.on_click(move |_, _, cx| match &action {
            RowAction::Go(destination) => navigate(destination.clone(), cx),
            RowAction::SignOut => session.update(cx, |session, cx| session.sign_out(cx)),
        });
        match folded {
            true => button.tooltip(row.label).self_center().into_any_element(),
            false => button.label(row.label).name(row.label).into_any_element(),
        }
    }

    /// A heading over a group of entries, starting where the glyphs of the rows below it start.
    fn section(&self, name: &'static str, cx: &App) -> AnyElement {
        section_label(name, cx)
            .h(cx.theme().metrics.control_small)
            .items_center()
            .pl(ROW_INSET)
            .mt(cx.theme().metrics.pad)
            .into_any_element()
    }

    /// A rule between two groups on the rail, where there is no room for a heading.
    fn divider(&self, cx: &App) -> AnyElement {
        div()
            .h(BORDER)
            .mx_2()
            .my_1()
            .bg(cx.theme().sidebar_border)
            .into_any_element()
    }

    /// The rows of one section, under its heading in the full sidebar and under a rule on the
    /// rail.
    fn group(
        &self,
        name: &'static str,
        rows: &[Row],
        folded: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let mut elements = Vec::new();
        match folded {
            true => elements.push(self.divider(cx)),
            false => elements.push(self.section(name, cx)),
        }
        elements.extend(rows.iter().map(|row| self.row(row, folded, cx)));
        elements
    }

    /// Opens the row's context menu at `position`.
    fn open_menu(
        &mut self,
        label: &'static str,
        destination: Destination,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = Some((label, destination, event.position));
        cx.notify();
    }

    /// The menu a right click on a row opened: the way to open the page it stands for.
    fn menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (name, destination, position) = self.context_menu.as_ref()?;
        let menu = Menu::new("sidebar-row-menu").item(
            MenuItem::new("sidebar-row-open", format!("Open {name}"))
                .icon("icons/external-link.svg")
                .on_click({
                    let destination = destination.clone();
                    move |_, _, cx| navigate(destination.clone(), cx)
                }),
        );
        Some(
            Popup::new(*position, menu)
                .above()
                .on_close(cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }))
                .into_any_element(),
        )
    }
}

impl Render for SidebarLeft {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.adapt(window, cx);
        let theme = *cx.theme();

        let folded = self.folded();
        let mut rows = self.group("Browse", &home(), folded, cx);
        rows.extend(self.group("Explore", &explore(), folded, cx));
        rows.extend(self.group("My Lists", &lists(), folded, cx));
        rows.extend(self.group("Settings", &self.bottom(cx), folded, cx));

        let overlaid = self.overlays();
        self.scrollbar
            .update(cx, |scrollbar, cx| scrollbar.set_passive(folded, cx));
        // Fade through the layout change using the spring's actual width, so reversing the grip
        // reverses the fade too.
        let fold = ((MIN_WIDTH - self.breadth()) / (MIN_WIDTH - self.rail_width)).clamp(0., 1.);
        let opacity = 0.25 + 0.75 * (1. - 2. * fold).abs();
        let (listener, tracker) = tracker(cx);
        // The trip back to the top, floated over the rows' foot once the sidebar is far enough
        // down its list for the trip to be worth one.
        let perch = ui::return_top("sidebar-return-top", &self.scrollbar, cx);

        let panel = div()
            .id("sidebar-left")
            .role(Role::Navigation)
            .relative()
            .h_full()
            .flex_none()
            .w(self.breadth())
            .when(
                !self.is_open() && self.resize.shown() == Pixels::ZERO,
                |this| this.hidden(),
            )
            .bg(theme.sidebar)
            // The panel touches the window's bottom-left corner when open, so it rounds
            // that corner with the window under client-side decorations.
            .when_some(super::window_radius(window, cx), |this, radius| {
                this.rounded_bl(radius)
            })
            .when(overlaid, |this| {
                this.occlude()
                    .absolute()
                    .top_0()
                    // The panel hangs off the window's left edge by how much of the slide is
                    // still to come, so it glides in from the edge instead of fading into
                    // place at zero.
                    .left(self.resize.shown() - self.breadth())
                    .bottom_0()
                    .border_r_1()
                    .border_color(theme.sidebar_border)
            })
            .child(
                div().relative().flex_1().min_h_0().child(
                    Scroller::new("sidebar-left-rows", &self.scrollbar)
                        // The rows start right under the title bar, so they fade out there
                        // as they scroll away instead of being cut off at its edge.
                        .fade_scrolled(theme.metrics.inset)
                        .fade_remaining(theme.metrics.inset)
                        .size_full()
                        .child(
                            div()
                                .id("sidebar-navigation")
                                .flex()
                                .flex_col()
                                .w_full()
                                // The first row keeps a little clear of the title bar.
                                .pt(theme.metrics.pad)
                                // Leave the last row somewhere to go, clear of the button that
                                // floats over the bottom.
                                .pb(ui::perch_room(cx))
                                .map(|column| match folded {
                                    true => column.px(window.rem_size() * RAIL_INSET
                                        + (self.breadth() - self.rail_width) / 2.),
                                    false => column.px_3(),
                                })
                                .when(opacity < 1., |column| column.opacity(opacity))
                                .children(rows),
                        ),
                ),
            )
            .child(
                // The edge grip that drags the sidebar wider and narrower. A drag past the rail
                // snaps it shut. On the rail itself the grip stands down, since the fold owns
                // that width.
                div()
                    .id("sidebar-grip")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(-GRIP / 2.)
                    .w(GRIP)
                    .cursor_ew_resize()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        listener(true, window, cx)
                    })
                    .when(folded, |this| this.hidden()),
            )
            .child(tracker)
            .children(perch)
            .children(self.menu(cx));

        match overlaid {
            false => panel.into_any_element(),
            true => div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0()
                .child(
                    Shield::new("sidebar-shield")
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| this.dismiss(cx)),
                        ),
                )
                .child(panel)
                .into_any_element(),
        }
    }
}

/// The grip's press-and-release switch, shared with the window-wide tracker.
type Grip = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Listens to the pointer across the whole window while the edge grip is held, so the drag
/// keeps following it off the sidebar and ends wherever the button comes up.
fn tracker(cx: &mut Context<SidebarLeft>) -> (Grip, AnyElement) {
    let sidebar = cx.entity().downgrade();
    let listener: Grip = Rc::new(move |down, _window, cx| {
        sidebar
            .update(cx, |this, cx| {
                this.grip = down;
                if !down {
                    cx.notify();
                    cx.refresh_windows();
                }
            })
            .ok();
    });
    let dragged = cx.entity().downgrade();
    let released = listener.clone();
    let tracker = canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    dragged
                        .update(cx, |this, cx| {
                            if !this.grip {
                                return;
                            }
                            // An overlaid sidebar keeps the page's width, so its drag stops at
                            // the rail.
                            let width = match this.squeezed() {
                                true => event.position.x.min(this.rail_width),
                                false => event.position.x,
                            };
                            this.resize.drag_to(
                                width,
                                this.rest_width(),
                                this.rail_width,
                                MIN_WIDTH,
                            );
                            cx.notify();
                        })
                        .ok();
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture && event.button == MouseButton::Left {
                    released(false, window, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
    .into_any_element();
    (listener, tracker)
}

/// How wide the icon rail stands: an icon's row plus its padding and border.
fn rail_width(window: &Window, cx: &App) -> Pixels {
    snapped(
        cx.theme().metrics.control + window.rem_size() * (RAIL_INSET * 2.) + BORDER,
        window,
    )
}
