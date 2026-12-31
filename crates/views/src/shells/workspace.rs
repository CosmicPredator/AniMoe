use std::time::Duration;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, App, Context, Div, Entity, FocusHandle, Pixels, Render, SpringConfig,
    StyleRefinement, Window, div, px,
};
use input::WORKSPACE_CONTEXT;
use ui::{ActiveTheme as _, Entrance, Sprung, Veiled as _};

use crate::chrome::{Chrome, SidebarLeft};
use crate::shells::{TrackerChip, shell_context};

/// How close a sliding sidebar has to come to its width to count as landed.
const SLIDE_REST: f32 = 0.5;

/// How long a sidebar takes to slide out and back at the default animation speed. The
/// reference `SLIDE` motion token: longer than a quick interaction, so the page keeps up with the panel
/// instead of snapping out from under it.
const SLIDE: Duration = Duration::from_millis(200);

/// A screen the shell holds until the root has shown the real one, so the workspace exists
/// before the router's first move arrives.
struct Blank;

impl Render for Blank {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub(crate) struct Workspace {
    sidebar: Entity<SidebarLeft>,
    /// The playback tracker's floating chip, bottom-right while tracking is on.
    chip: Entity<TrackerChip>,
    content: AnyView,
    /// Whether the page is laid out cached. A page that redraws part of itself every frame is
    /// not, since a cached view that redraws builds every view in it again, and it caches its
    /// own parts instead.
    cached: bool,
    /// A screen's own header, floated over the top of the page and outside its transition. The
    /// page pads itself to start beneath it.
    header: Option<AnyView>,
    transition: Option<Entrance>,
    focus: FocusHandle,
    slide: Slide,
    /// The shell behind the sign-in gate: no sidebar, no slide, no chrome
    /// beside the page, and the toggle does nothing.
    bare: bool,
}

/// How far the sidebar beside the page has slid out. It springs when the listener opens or
/// closes the sidebar or a drag snaps it across a midpoint, and follows any other change of
/// width at once.
#[derive(Default)]
struct Slide {
    spring: Option<Sprung>,
    /// The sidebar's count of slides as last seen.
    slides: usize,
}

impl Slide {
    /// Steps towards `width` and answers how wide the sidebar shows this frame. A new count in
    /// `slides` starts a slide from where the last one is, so a reversal turns back mid-flight.
    /// The first call lands at once, so the window opens with its sidebar already out.
    fn follow(&mut self, width: Pixels, slides: usize, window: &Window, cx: &App) -> Pixels {
        let target = width / px(1.);
        let spring = self.spring.get_or_insert_with(|| Sprung::at(target));
        if slides == self.slides && spring.resting() {
            spring.jump(target);
        }
        self.slides = slides;
        px(spring
            .follow(target, slide(), SLIDE_REST, window, cx)
            .max(0.))
    }
}

impl Workspace {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let sidebar = cx.new(SidebarLeft::new);
        cx.observe(&sidebar, |_, _, cx| cx.notify()).detach();
        let chip = cx.new(TrackerChip::new);
        cx.observe(&chip, |_, _, cx| cx.notify()).detach();

        Self {
            sidebar,
            chip,
            content: cx.new(|_| Blank).into(),
            header: None,
            cached: true,
            transition: None,
            focus: cx.focus_handle(),
            slide: Slide::default(),
            bare: false,
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn toggle_sidebar(&self, cx: &mut App) {
        if self.bare {
            // Behind the gate there is no sidebar to toggle.
            return;
        }
        self.sidebar.update(cx, |sidebar, cx| sidebar.toggle(cx));
    }

    /// Whether the shell stands behind the sign-in gate, and only moves the
    /// workspace when it changes, so a repaint is never asked for twice.
    pub fn set_bare(&mut self, bare: bool, cx: &mut Context<Self>) {
        if self.bare == bare {
            return;
        }
        self.bare = bare;
        cx.notify();
    }

    pub fn sidebar_open(&self, cx: &App) -> bool {
        self.sidebar.read(cx).is_open()
    }

    /// Closes the overlaid drawer, if one is open, and says whether it did.
    pub fn close_drawer_on_back(&mut self, cx: &mut Context<Self>) -> bool {
        let sidebar = self.sidebar.read(cx);
        if !(sidebar.overlays() && sidebar.is_open()) {
            return false;
        }
        self.sidebar.update(cx, |sidebar, cx| sidebar.dismiss(cx));
        true
    }

    /// How many slides the sidebar has started, which the workspace's slide spring counts.
    pub fn sidebar_slides(&self, cx: &App) -> usize {
        self.sidebar.read(cx).slides()
    }

    /// Shows a page, with the header it wants above it or none, and laid out `cached` or not.
    /// The three arrive together so a header can never outlive its screen.
    pub fn set_content(
        &mut self,
        content: AnyView,
        header: Option<AnyView>,
        cached: bool,
        cx: &mut Context<Self>,
    ) {
        self.content = content;
        self.header = header;
        self.cached = cached;
        cx.notify();
    }

    /// Plays the page entrance, answering how long it runs so the root can clear it once done.
    pub fn reveal_content(&mut self, cx: &mut Context<Self>) -> Duration {
        if cx.reduce_motion() {
            self.transition = None;
            return Duration::ZERO;
        }

        let entrance = Entrance::start();
        self.transition = Some(entrance);
        cx.notify();
        entrance.span()
    }

    pub fn finish_transition(&mut self, cx: &mut Context<Self>) {
        if self.transition.take().is_some() {
            cx.notify();
        }
    }

    fn hidden(&mut self, window: &mut Window, cx: &Context<Self>) -> f32 {
        if cx.reduce_motion() {
            self.transition = None;
            return 0.;
        }
        let Some(transition) = self.transition else {
            return 0.;
        };
        if transition.running() {
            window.request_animation_frame();
        }
        transition.hidden()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bare = self.bare;
        // A bare workspace has no sidebar: the page fills the window alone, so
        // the chrome it reads is empty, and the slide machinery sleeps.
        let (shown, overlay, overlay_width, breadth, sliding, wrapped) = if bare {
            Chrome::publish(Pixels::ZERO, Pixels::ZERO, cx);
            Chrome::set_sheet(0., cx);
            (
                Pixels::ZERO,
                false,
                Pixels::ZERO,
                Pixels::ZERO,
                false,
                false,
            )
        } else {
            if !cx.has_active_drag() {
                self.sidebar.update(cx, |sidebar, cx| sidebar.settle(cx));
            }
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.adapt(window, cx));
            // The sidebar beside the page slides out and back, and the page gives way as it goes.
            let target = self.sidebar.read(cx).occupied_width();
            let slides = self.sidebar_slides(cx);
            let shown = self.slide.follow(target, slides, window, cx);
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.present(shown, target, cx));
            // In narrow windows the same spring moves the overlay without resizing the page.
            let overlay = self.sidebar.read(cx).overlays();
            let (shown, target, overlay_width) = match overlay {
                true => (Pixels::ZERO, Pixels::ZERO, shown),
                false => (shown, target, Pixels::ZERO),
            };
            let breadth = self.sidebar.read(cx).breadth();
            // While the sidebar slides the page fills the sheet on every frame and is laid out
            // again at its width, as it is while the window is resized, so it never jumps or runs
            // under a sidebar.
            Chrome::publish(shown, target, cx);
            // Whether the sliding panel is the wrapped kind below, whose breadth the page has
            // not covered yet this frame. The wrapped panel paints whole beneath the page, so
            // this cover stands where its clip used to: it keeps the rows and the grip that lie
            // past the page's edge out of the pointer, as the clip's mask once did.
            let wrapped = !overlay && shown > Pixels::ZERO && shown < breadth;
            // The sheet meets the window's edge wherever no chrome lies beside it, rounding into
            // a sidebar as it slides out.
            Chrome::set_sheet(f32::from(target > Pixels::ZERO), cx);
            let sliding = shown != target;
            (shown, overlay, overlay_width, breadth, sliding, wrapped)
        };

        // Under an overlaid sidebar the page keeps the window's width and its place: the
        // wrappers that hold the content and the header reach back left beneath the sliding
        // panel, so the page lays out once at the full width and never reflows or moves a frame
        // of the slide. Nothing clips the reached-back part here: the panel paints over it, so
        // the page's cached view holds one constant mask the whole slide and replays instead of
        // repainting the page for every frame.
        let place = move |this: Div| this.left(-overlay_width).right_0();

        // A cached view is laid out from the style given here and its own root style is never
        // consulted, so it can only be cached while it is in the flow at a width this knows: an
        // overlaid sidebar places itself, and a closed one hides itself and takes no space at
        // all. A sliding one keeps its full breadth and is never clipped here — the page beside
        // it paints over the part that has not slid out — so the cached panel's bounds and mask
        // hold still through the whole slide, and a slide never rebuilds what it moves.
        let sidebar = (!bare).then(|| {
            match overlay || (shown == Pixels::ZERO && !self.sidebar.read(cx).is_open()) {
                true => self.sidebar.clone().into_any_element(),
                false => slid(
                    self.sidebar
                        .clone()
                        .cached(StyleRefinement::default().w(breadth).h_full())
                        .into_any_element(),
                    shown,
                    breadth,
                ),
            }
        });
        let slid_cover = wrapped.then(|| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(shown)
                .w(breadth - shown)
                .occlude()
        });

        let hidden = self.hidden(window, cx);
        // The scrim is what fades the outgoing page: it is the page's own colour at full
        // strength, so covering the content with it costs no layout and the content view keeps
        // its cache. A see-through window has no such colour, so there the content carries the
        // fade itself, the same curve at the price of leaving the cached layout path while it
        // runs.
        let dissolving = cx.theme().transparent;
        let scrim = match dissolving {
            true => 0.,
            false => hidden,
        };
        let theme = *cx.theme();
        let backdrop = theme.background;
        // The page's bottom corners round where they meet the window's edge under
        // client-side decorations; the row behind them rounds too, so the corner outside
        // the radius shows the root's rounded ground instead of a square chrome fill.
        let radius = crate::chrome::window_radius(window, cx);
        let content = match (dissolving && hidden > 0.) || !self.cached || sliding {
            true => self.content.clone().into_any_element(),
            false => self
                .content
                .clone()
                .cached(StyleRefinement::default().size_full())
                .into_any_element(),
        };

        div()
            .id("workspace")
            .role(Role::Main)
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .flex_1()
            .min_h_0()
            .key_context(shell_context(WORKSPACE_CONTEXT))
            .track_focus(&self.focus)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    // Under an opaque window the chrome backs the whole row. A see-through one
                    // paints its own part of it. Bare, the page fills the row alone.
                    .when(!theme.transparent && !bare, |this| this.bg(theme.sidebar))
                    .when_some(radius, |this, radius| this.rounded_b(radius))
                    .children(sidebar)
                    .children(slid_cover)
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .ml(overlay_width)
                            // The page lies on the chrome as a sheet, rounding into the
                            // sidebar's edge as it comes and goes, and into the window's
                            // bottom corners under client-side decorations.
                            .bg(theme.background)
                            // A hairline separates the page sheet from the title bar and the
                            // sidebar beside it; the left edge only exists while the sidebar shows.
                            .border_t_1()
                            .when(
                                shown > Pixels::ZERO || overlay_width > Pixels::ZERO,
                                |this| this.border_l_1(),
                            )
                            .border_color(theme.border)
                            .rounded_tl(Chrome::sheet_corners(cx).top_left)
                            .rounded_tr(Chrome::sheet_corners(cx).top_right)
                            .when_some(radius, |this, radius| {
                                this.rounded_bl(radius).rounded_br(radius)
                            })
                            .child(
                                div()
                                    .relative()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_h_0()
                                    .when(hidden > 0., |this| this.overflow_hidden())
                                    .child(
                                        div()
                                            .absolute()
                                            .map(place)
                                            .top_0()
                                            .bottom_0()
                                            .flex()
                                            .flex_col()
                                            .map(|this| match dissolving {
                                                true => this.entering(hidden),
                                                false => this.veiled(hidden),
                                            })
                                            .child(content),
                                    )
                                    .when(scrim > 0., |this| {
                                        this.child(
                                            div()
                                                .absolute()
                                                .left_0()
                                                .right_0()
                                                .top_0()
                                                .bottom_0()
                                                .bg(backdrop)
                                                .opacity(scrim),
                                        )
                                    })
                                    // The header comes last, so it paints over the page and
                                    // the scrim, and spans the same width the page does
                                    // beneath an overlaid sidebar.
                                    .when_some(self.header.clone(), |this, header| {
                                        this.child(
                                            div().absolute().map(place).top_0().child(header),
                                        )
                                    }),
                            ),
                    )
                    .when(overlay, |this| this.child(self.sidebar.clone())),
            )
            // The tracker chip floats at the workspace's foot; it hides
            // itself while tracking is off.
            .child(self.chip.clone())
    }
}

/// Lays the sliding sidebar out at its full `breadth` beside a page that only makes room for
/// `shown` of it. Nothing here clips the panel: its cached view holds bounds and a mask that
/// never move, and the page painted beside it covers the part that has not slid out yet, which
/// is what makes the reveal edge. A panel all the way out — and a first frame that has not
/// started its slide at all — shows as it did before the wrapper existed.
fn slid(sidebar: AnyElement, shown: Pixels, breadth: Pixels) -> AnyElement {
    if shown >= breadth {
        return sidebar;
    }
    div()
        .relative()
        .flex_none()
        .h_full()
        .w(shown)
        // The zero-width frame of a slide that has not started yet shows nothing at all, where
        // the clip this wrapper used to hold did the hiding at width zero.
        .when(shown <= Pixels::ZERO, |this| this.hidden())
        .child(sidebar)
        .into_any_element()
}

/// The spring the sidebar slides out and back on: paced to the reference `SLIDE` span by the
/// listener's animation speed, without overshoot.
fn slide() -> SpringConfig {
    ui::spring(ui::paced(SLIDE).as_secs_f32(), 0.)
}
