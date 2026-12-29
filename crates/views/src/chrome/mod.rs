pub(crate) mod sidebar_left;
pub(crate) mod title_bar;
pub(crate) mod toasts;

pub(crate) use sidebar_left::SidebarLeft;
pub(crate) use title_bar::{TitleBar, TitleBarOptions};
pub use toasts::ToastStack;

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use gpui::Decorations;
use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{App, Div, Entity, Global, Pixels, SharedString, Stateful, Window, div, px};
use ui::{ActiveTheme as _, Label, MIN_CONTENT, Rounding};

/// The width a page takes out of a content area of `content`. A page stops at the theme's page
/// metric and centres what is left of the content area around itself.
pub(crate) fn page_fit(content: Pixels, page: Pixels) -> Pixels {
    content.min(page)
}

/// The width a page takes out of a content area of `content` under the chosen theme.
pub(crate) fn page_of(content: Pixels, cx: &App) -> Pixels {
    page_fit(content, cx.theme().metrics.page)
}

pub(crate) fn cap(min: Pixels, max: Pixels, keep: Pixels, window: &Window) -> Pixels {
    let room = window.viewport_size().width - keep;
    max.min(room.max(min))
}

/// The content area a window leaves beside a sidebar `left` wide.
pub(crate) fn content_beside(left: Pixels, window: &Window) -> Pixels {
    (window.viewport_size().width - left).max(MIN_CONTENT)
}

/// A heading over a group of rows, sized like a settings group's heading and left where the
/// glyphs of the rows below it start. The caller positions it for its own sidebar or page.
pub(crate) fn section_label(name: &'static str, cx: &App) -> Stateful<Div> {
    let id = SharedString::from(format!("chrome-section-{name}"));

    div()
        .id(id)
        .role(Role::Heading)
        .aria_label(name)
        .flex()
        .flex_none()
        .items_end()
        .h(cx.theme().metrics.list_row)
        .px_2()
        .pb_1()
        .child(
            Label::new(name)
                .eyebrow()
                .font_weight(gpui::FontWeight::MEDIUM),
        )
}

/// The radius every element touching a corner of the window rounds that corner with, or `None`
/// while the window is maximized, fullscreen or framed by the compositor, or under
/// `Rounding::Square`. A compositor without server-side decorations, such as GNOME's, leaves the
/// frame to the app even when they were asked for, and then the window keeps rounding anyway.
/// It never exceeds half the title bar's height, since GPUI clamps a quad's radius to half its
/// shorter side and the title bar would otherwise draw a tighter corner than the rest of the
/// chrome.
pub(crate) fn window_radius(window: &Window, cx: &App) -> Option<Pixels> {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    if window.is_fullscreen()
        || window.is_maximized()
        || matches!(window.window_decorations(), Decorations::Server)
    {
        return None;
    }
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    if window.is_fullscreen() || window.is_maximized() {
        return None;
    }
    let _ = (window, cx);
    match Chrome::get(cx).rounding {
        Rounding::Square => None,
        rounding => Some(rounding.radius().min(cx.theme().metrics.title_bar / 2.)),
    }
}

/// The edge drag and slide state of the sidebar. A drag snaps to closed, to the icon rail when
/// there is one, or to any width from the minimum up.
#[derive(Default)]
pub(crate) struct SidebarResize {
    /// The snapped width the held grip asks for. It is cleared when the drag ends and the
    /// sidebar keeps it.
    pub(crate) drag: Option<Pixels>,
    /// The width the panel lays out at while a drag or slide moves it, never below the minimum,
    /// so its rows keep their layout while the workspace clips them. It is cleared at rest.
    panel: Option<Pixels>,
    /// How wide the workspace showed the sidebar on the last frame.
    shown: Pixels,
    /// How many slides a toggle or a snap has started. The workspace springs only when this
    /// moves.
    slides: usize,
}

impl SidebarResize {
    /// Snaps the grip at `width` and starts a slide when the snap crosses a midpoint. Widths
    /// above the minimum follow the pointer without a slide.
    pub(crate) fn drag_to(&mut self, width: Pixels, rest: Pixels, rail: Pixels, minimum: Pixels) {
        let target = if width < rail / 2. {
            Pixels::ZERO
        } else if width < (rail + minimum) / 2. {
            rail
        } else {
            width.max(minimum)
        };
        if self.drag.unwrap_or(rest).min(minimum) != target.min(minimum) {
            self.slides += 1;
        }
        self.drag = Some(target);
    }

    /// Records the width the workspace shows this frame and answers whether the panel has to
    /// redraw.
    pub(crate) fn present(&mut self, shown: Pixels, target: Pixels, minimum: Pixels) -> bool {
        let previous = (self.panel, self.shown > Pixels::ZERO);
        let moving = self.drag.is_some() || (self.panel.is_some() && shown != target);
        self.panel = moving.then(|| shown.max(minimum));
        self.shown = shown;
        previous != (self.panel, shown > Pixels::ZERO)
    }

    pub(crate) fn slides(&self) -> usize {
        self.slides
    }

    /// Counts one slide, which makes the workspace's spring follow the new width from where the
    /// old one stands.
    pub(crate) fn nudge(&mut self) {
        self.slides += 1;
    }

    /// How wide the workspace showed the sidebar on the last frame.
    pub(crate) fn shown(&self) -> Pixels {
        self.shown
    }

    /// Ends a drag, answering the width to keep. `None` when no drag is under way.
    pub(crate) fn settle(&mut self) -> Option<Pixels> {
        self.drag.take()
    }
}

/// The chrome the shell and the screens share: how wide the sidebar shows beside the page, what
/// it rests at, and how the page's corners round.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Chrome {
    /// How wide the sidebar shows this frame, zero while it is closed.
    sidebar_left: Pixels,
    /// How wide the sidebar rests at once its slide lands.
    rest_left: Pixels,
    /// How round each corner of the page's sheet is once the sidebar has landed.
    sheet_corners: gpui::Corners<Pixels>,
    /// The corner rounding the window's chrome keeps, published by `Appearance`.
    rounding: Rounding,
}

impl Default for Chrome {
    fn default() -> Self {
        Self {
            sidebar_left: Pixels::ZERO,
            rest_left: Pixels::ZERO,
            sheet_corners: gpui::Corners::default(),
            rounding: ui::Rounding::Subtle,
        }
    }
}

struct Installed(Entity<Chrome>);

impl Global for Installed {}

impl Chrome {
    pub fn entity(cx: &mut App) -> Entity<Chrome> {
        if cx.try_global::<Installed>().is_none() {
            let chrome = cx.new(|_| Chrome::default());
            cx.set_global(Installed(chrome));
        }
        cx.global::<Installed>().0.clone()
    }

    /// Publishes the sidebar as how wide it shows this frame and how wide it lands once its
    /// slide ends.
    pub(crate) fn publish(sidebar_left: Pixels, rest_left: Pixels, cx: &mut App) {
        let next = Self {
            sidebar_left,
            rest_left,
            ..Self::get(cx)
        };
        let chrome = Self::entity(cx);
        chrome.update(cx, |chrome, cx| {
            if *chrome != next {
                *chrome = next;
                cx.notify();
            }
        });
    }

    pub fn get(cx: &App) -> Self {
        cx.try_global::<Installed>()
            .map(|installed| *installed.0.read(cx))
            .unwrap_or_default()
    }

    /// The width a page lays itself out in, centred once the content area outgrows the page
    /// metric.
    pub fn page(window: &Window, cx: &App) -> Pixels {
        page_of(Self::content(window, cx), cx)
    }

    pub fn content(window: &Window, cx: &App) -> Pixels {
        content_beside(Self::get(cx).sidebar_left, window)
    }

    /// How much wider than its page the content area is on each side. A page adds it to its side
    /// padding, so on a wide window it stands centred while its background still reaches the
    /// edges.
    pub fn margin(window: &Window, cx: &App) -> Pixels {
        ((Self::content(window, cx) - Self::page(window, cx)) / 2.).max(Pixels::ZERO)
    }

    /// The side padding of a page that keeps `pad` of its own inside the margin, shifted by the
    /// difference between the sidebar's shown and resting widths while it slides.
    pub fn sides(pad: Pixels, window: &Window, cx: &App) -> Sides {
        let margin = Self::margin(window, cx);
        Sides {
            left: pad + margin,
            right: pad + margin,
        }
    }

    /// How round each corner of the sheet the page lies on is. A corner rounds where it meets
    /// the chrome and stays square against the window's edge. A sidebar's top corners round the
    /// page from `Rounding::Rounded` up, since rounder ones cut into what the page lays along
    /// its top.
    pub(crate) fn sheet_shape(left: f32, cx: &App) -> gpui::Corners<Pixels> {
        let radius = cx.theme().radius.min(Rounding::Rounded.radius()) * 1.5;
        let round = radius * left.clamp(0., 1.);
        gpui::Corners {
            top_left: round,
            top_right: round,
            ..gpui::Corners::default()
        }
    }

    /// Publishes the corners of the sheet the page lies on once the sidebar has landed, which
    /// pages pad against.
    pub(crate) fn set_sheet(left: f32, cx: &mut App) {
        let corners = Self::sheet_shape(left, cx);
        Self::entity(cx).update(cx, |chrome, cx| {
            if chrome.sheet_corners != corners {
                chrome.sheet_corners = corners;
                cx.notify();
            }
        });
    }

    pub fn sheet_corners(cx: &App) -> gpui::Corners<Pixels> {
        Self::get(cx).sheet_corners
    }

    /// Publishes the corner rounding the chrome keeps, which `Appearance` changes.
    pub(crate) fn set_rounding(rounding: Rounding, cx: &mut App) {
        Self::entity(cx).update(cx, |chrome, cx| {
            if chrome.rounding != rounding {
                chrome.rounding = rounding;
                cx.notify();
            }
        });
    }
}

/// The padding on either side of a page.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Sides {
    pub(crate) left: Pixels,
    pub(crate) right: Pixels,
}

impl Sides {
    /// Pads `element` on its left and right.
    pub(crate) fn pad<E: gpui::Styled>(self, element: E) -> E {
        element.pl(self.left).pr(self.right)
    }
}

/// One logical pixel, used where two surfaces meet without a fill between them.
pub(crate) const BORDER: Pixels = px(1.);

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::SidebarResize;

    #[test]
    fn the_grip_springs_across_each_midpoint_before_release() {
        let mut resize = SidebarResize::default();
        let (rail, full) = (px(60.), px(160.));
        for (width, target, slides) in [
            (200., 200., 0),
            (120., 160., 0),
            (109., 60., 1),
            (31., 60., 1),
            (29., 0., 2),
            (0., 0., 2),
            (30., 60., 3),
            (110., 160., 4),
        ] {
            resize.drag_to(px(width), full, rail, full);
            assert_eq!((resize.drag, resize.slides()), (Some(px(target)), slides));
        }
    }

    #[test]
    fn a_panel_without_a_rail_slides_shut_at_its_minimum_width() {
        let mut resize = SidebarResize::default();
        let full = px(240.);
        resize.drag_to(px(119.), full, px(0.), full);
        assert_eq!(resize.drag, Some(px(0.)));
        resize.present(px(90.), px(0.), full);
        assert_eq!(resize.panel, Some(full));
        resize.drag = None;
        resize.present(px(8.), px(0.), full);
        assert_eq!(resize.panel, Some(full));
        resize.present(px(0.), px(0.), full);
        assert_eq!(resize.panel, None);
    }
}
