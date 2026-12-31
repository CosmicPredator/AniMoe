use gpui::{App, Global, Pixels, Window, px};

pub const ALWAYS: Pixels = Pixels::ZERO;
pub const SNUG: Pixels = px(420.);
pub const ROOMY: Pixels = px(620.);
pub const WIDE: Pixels = px(740.);
pub const VAST: Pixels = px(1180.);
pub const GRAND: Pixels = px(1440.);

/// Below this logical window width the shell switches to its compact,
/// single-column layout, regardless of the operating system.
pub const COMPACT_WIDTH: Pixels = px(600.);

/// The smallest touch target on a compact layout.
pub const TOUCH: Pixels = px(48.);

/// Whether a window is narrow enough for the compact layout. Driven by the
/// current window width, never by the target OS.
pub fn compact(window: &Window) -> bool {
    window.viewport_size().width < COMPACT_WIDTH
}

/// Width-based form for call sites that only hold a measured content width.
pub fn compact_width(width: Pixels) -> bool {
    width < COMPACT_WIDTH
}

/// The compact state of the current window, published by the shell each
/// frame so helpers that only receive an `App`/`Context` can follow the same
/// width choice.
#[derive(Clone, Copy, Default)]
struct CompactLayout(bool);

impl Global for CompactLayout {}

/// Records whether the window being rendered is compact.
pub fn publish_compact(window: &Window, cx: &mut App) {
    let next = compact(window);
    if cx.try_global::<CompactLayout>().map(|layout| layout.0) != Some(next) {
        cx.set_global(CompactLayout(next));
    }
}

/// Whether the last rendered window is below the compact breakpoint.
pub fn compact_app(cx: &App) -> bool {
    cx.try_global::<CompactLayout>()
        .is_some_and(|layout| layout.0)
}

pub const MIN_CONTENT: Pixels = px(200.);

/// How far a width has to move before a [`Steady`] follows it.
const STEADY: Pixels = px(0.5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Room {
    Tight,
    Snug,
    Roomy,
    Wide,
    Vast,
    Grand,
}

/// A width that follows the page but ignores moves under half a pixel, so layout measured from
/// it holds still while the window's float maths jitters from frame to frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Steady(Pixels);

impl Room {
    pub fn of(width: Pixels) -> Self {
        match width {
            width if width >= GRAND => Self::Grand,
            width if width >= VAST => Self::Vast,
            width if width >= WIDE => Self::Wide,
            width if width >= ROOMY => Self::Roomy,
            width if width >= SNUG => Self::Snug,
            _ => Self::Tight,
        }
    }

    pub fn fits(self, step: Room) -> bool {
        self >= step
    }

    /// The narrowest width that counts as this step, for an element that has to be as wide as a
    /// window of this room.
    pub fn least(self) -> Pixels {
        match self {
            Self::Tight => ALWAYS,
            Self::Snug => SNUG,
            Self::Roomy => ROOMY,
            Self::Wide => WIDE,
            Self::Vast => VAST,
            Self::Grand => GRAND,
        }
    }
}

impl Steady {
    pub fn new(width: Pixels) -> Self {
        Self(width)
    }

    /// Follows `width` when it moved by half a pixel or more, and says whether it did.
    pub fn follow(&mut self, width: Pixels) -> bool {
        let moved = (width - self.0).abs() >= STEADY;
        if moved {
            self.0 = width;
        }
        moved
    }

    pub fn get(self) -> Pixels {
        self.0
    }
}
