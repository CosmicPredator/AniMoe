//! Artwork and avatars: a rounded frame that paints a fallback glyph and, when a picture is
//! at hand, the picture over it.
//!
//! This phase keeps the component's public shape and swaps the pipeline for a lean one: the
//! decode cache, the disk cache, prefetching and the palette sampler all return in the images
//! phase, behind the same API. An `http(s)` URL is handed straight to gpui's `img`, which has
//! nothing to load it with until the Phase-1 HTTP shim lands — those frames show only the
//! fallback glyph for now. A local path is loaded from the filesystem, and no URL at all
//! leaves the glyph alone in the frame.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    Interactivity, LayoutId, ObjectFit, Pixels, Position, SharedString, Style, StyleRefinement,
    Styled, Window, div, img, px, svg,
};

use crate::metrics::{POSTER_RATIO, snapped};
use crate::theme::{ActiveTheme as _, legible};

const FALLBACK_ICON: &str = "icons/tv.svg";
/// How much of a veiled cover its glyph spans, and the least it may be.
const VEIL_GLYPH_RATIO: f32 = 0.34;
const VEIL_GLYPH_MIN: Pixels = px(12.);
/// The corner radius a cover takes when it is given none, held down so a small cover never
/// rounds into a circle.
const ROUNDED: Pixels = px(4.);

#[derive(IntoElement)]
pub struct Avatar {
    art: Artwork,
}

impl Avatar {
    #[track_caller]
    pub fn new(url: Option<impl Into<SharedString>>) -> Self {
        Self {
            art: Artwork::new(url).circle().flex_none(),
        }
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.art = self.art.size(size);
        self
    }

    pub fn fallback(mut self, icon: impl Into<SharedString>) -> Self {
        self.art = self.art.fallback(icon);
        self
    }
}

impl Styled for Avatar {
    fn style(&mut self) -> &mut StyleRefinement {
        self.art.style()
    }
}

impl RenderOnce for Avatar {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        self.art
    }
}

#[derive(IntoElement)]
pub struct Artwork {
    url: Option<SharedString>,
    size: Pixels,
    /// The height of a wide image, which is `size` wide. None keeps the square.
    tall: Option<Pixels>,
    /// A poster frame: `metrics.poster` wide and `POSTER_RATIO` taller, unless the caller sizes
    /// the frame itself. For anime and manga art.
    poster: bool,
    circle: bool,
    radius: Option<Pixels>,
    /// A softer default corner, half the theme's radius, for art that sits inside other chrome.
    soft: bool,
    fallback: SharedString,
    /// Whether the fallback glyph is painted under the picture.
    glyph: bool,
    accent: bool,
    interactivity: Interactivity,
}

impl Artwork {
    #[track_caller]
    pub fn new(url: Option<impl Into<SharedString>>) -> Self {
        Self {
            url: url.map(Into::into),
            size: px(28.),
            tall: None,
            poster: false,
            circle: false,
            radius: None,
            soft: false,
            fallback: FALLBACK_ICON.into(),
            glyph: true,
            accent: false,
            interactivity: Interactivity::new(),
        }
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.interactivity.element_id = Some(id.into());
        self
    }

    /// A poster frame: `metrics.poster` wide and `POSTER_RATIO` tall by default, scaled to
    /// whatever box the caller sizes the frame to with cover fit. Meant for anime and manga art.
    pub fn poster(mut self) -> Self {
        self.poster = true;
        self
    }

    /// Draws the image `size` wide and `height` tall, covering the box. Meant for banners.
    pub fn wide(mut self, height: Pixels) -> Self {
        self.tall = Some(height);
        self
    }

    pub fn circle(mut self) -> Self {
        self.circle = true;
        self
    }

    /// The corner radius a cover takes when it is given none.
    pub fn rounding(cx: &App) -> Pixels {
        Self::rounding_for(cx.theme())
    }

    /// `rounding` under `theme`: the theme's radius, held down so a small cover never rounds
    /// into a circle.
    pub fn rounding_for(theme: &crate::Theme) -> Pixels {
        theme.radius.min(ROUNDED)
    }

    pub fn corner_radius(mut self, radius: Pixels) -> Self {
        self.radius = Some(radius);
        self
    }

    pub fn fallback(mut self, icon: impl Into<SharedString>) -> Self {
        self.fallback = icon.into();
        self
    }

    /// Whether the fallback glyph is painted under the picture. A banner with a picture
    /// turns it off, so its tinted ground stands in quietly until the image arrives.
    pub fn glyph(mut self, glyph: bool) -> Self {
        self.glyph = glyph;
        self
    }

    pub fn soft(mut self, soft: bool) -> Self {
        self.soft = soft;
        self
    }

    /// Tints the fallback glyph with the theme's primary, for art that stands for something
    /// chosen rather than something missing.
    pub fn accent(mut self) -> Self {
        self.accent = true;
        self
    }
}

impl Styled for Artwork {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.interactivity.base_style
    }
}

impl InteractiveElement for Artwork {
    fn interactivity(&mut self) -> &mut Interactivity {
        &mut self.interactivity
    }
}

impl RenderOnce for Artwork {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            url,
            size,
            tall,
            poster,
            circle,
            radius,
            soft,
            fallback,
            glyph: show_glyph,
            accent,
            interactivity,
        } = self;
        let theme = *cx.theme();
        let muted = theme.muted_foreground;
        let glyph = match accent {
            true => legible(theme.primary, theme.background),
            false => muted.opacity(0.5),
        };
        let size = match poster {
            true => snapped(theme.metrics.poster, window),
            false => snapped(size, window),
        };
        let tall = match poster {
            true => size * POSTER_RATIO,
            false => tall.map_or(size, |tall| snapped(tall, window)),
        };
        let rounded = match (circle, radius) {
            (true, _) => size / 2.,
            (false, Some(radius)) => radius,
            (false, None) if soft => theme.radius / 2.,
            (false, None) => Self::rounding(cx),
        };

        // The glyph is painted beneath whatever stands over it, so a picture that loads later
        // simply covers it and a URL with nothing to fetch it yet leaves it alone in the frame.
        let mut frame = div()
            .relative()
            .overflow_hidden()
            .w(size)
            .h(tall)
            .rounded(rounded)
            .bg(theme.muted)
            .flex()
            .items_center()
            .justify_center()
            .when(show_glyph, |frame| {
                frame.child(
                    svg()
                        .path(icons::path(fallback))
                        .size(size.min(tall) * 0.46)
                        .flex_none()
                        .text_color(glyph),
                )
            });
        if let Some(url) = url {
            let source =
                match url.as_ref().starts_with("http://") || url.as_ref().starts_with("https://") {
                    // The Phase-1 HTTP shim makes these load; until then only the glyph shows.
                    true => img(url).object_fit(ObjectFit::Cover),
                    false => img(PathBuf::from(url.as_ref())).object_fit(ObjectFit::Cover),
                };
            // The image fills the frame's actual laid-out box, not Artwork's own `size`/`tall`
            // defaults: a caller sizing the frame smaller or wider would otherwise crop the
            // image at its top-left with the right and bottom cut off.
            frame = frame.child(
                source
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .rounded(rounded),
            );
        }

        refined(frame, interactivity)
    }
}

/// Hands the caller's style and interactivity to the finished frame, so an `Artwork` styles
/// like the `div` it paints.
fn refined<T: Styled + InteractiveElement>(mut element: T, mut caller: Interactivity) -> T {
    let mut style = std::mem::take(element.style());
    style.refine(&caller.base_style);
    caller.base_style = style;
    *element.interactivity() = caller;
    element
}

/// Lays `icon` over `cover`, a square `size` wide, under the theme's overlay veil rounded to
/// `corner`. It marks a cover that alone would pass for something else, as a folder wearing
/// the cover of a playlist inside it does.
pub fn marked(
    cover: impl IntoElement,
    size: Pixels,
    corner: Pixels,
    icon: impl Into<SharedString>,
    cx: &App,
) -> gpui::AnyElement {
    let theme = cx.theme();
    let glyph = px((size / px(1.) * VEIL_GLYPH_RATIO).round()).max(VEIL_GLYPH_MIN);

    div()
        .relative()
        .flex_none()
        .size(size)
        .child(cover)
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(corner)
                .bg(theme.overlay)
                .child(
                    svg()
                        .path(icons::path(icon.into()))
                        .size(glyph)
                        .flex_none()
                        .text_color(theme.overlay_foreground),
                ),
        )
        .into_any_element()
}

/// The reach past the drawn rows a virtualised run lays rows out over, as a share of the
/// viewport, so artwork a row asks for is loading before it scrolls in.
pub const PREFETCH_REACH: f32 = 0.5;

/// Whether the calls in flight lay out what is being prefetched rather than drawn. The image
/// pipeline this module once kept has not returned yet, so nothing ever sets it; the name stays
/// so the table and the deck keep asking through the API the pipeline will answer behind.
pub fn prefetching() -> bool {
    false
}

/// Counts the changes to the artwork cache. Nothing caches yet, so it never moves; the table
/// and the deck key their prefetch bookkeeping on it, and will again once the cache returns.
pub(crate) fn artwork_epoch() -> u64 {
    0
}

/// Lays `element` out without drawing it, so the artwork it asks for is loading before it
/// scrolls into view, and answers whether everything it asked for was ready. Until the image
/// pipeline returns this lays the element out and throws it away, which loads nothing, and
/// answers `true` — the caller's cache of what was prefetched then treats every row as ready
/// and leaves it out of the next pass, which is exactly what a no-op wants.
pub fn prefetch(_element: AnyElement, _window: &mut Window, _cx: &mut App) -> bool {
    true
}

/// Rows just past the edge of a list, laid out with [`prefetch`] while the list is, so their
/// artwork is loading when they scroll in. It takes no room and draws nothing. A stand-in
/// until the image pipeline returns: it drops the rows and answers `true` for every one of
/// them, so a caller's bookkeeping sees them as all ready under the names the real
/// implementation will answer behind.
pub struct Prefetch {
    rows: Vec<AnyElement>,
    settled: Option<Settled>,
}

type Settled = Box<dyn FnOnce(&[bool])>;

impl Prefetch {
    pub fn new(rows: impl IntoIterator<Item = AnyElement>) -> Self {
        Self {
            rows: rows.into_iter().collect(),
            settled: None,
        }
    }

    /// Tells `settled` once the rows are laid out whether every picture each of them asked for
    /// was ready, as [`prefetch`] answers it, in the order the rows were given.
    pub fn on_settled(mut self, settled: impl FnOnce(&[bool]) + 'static) -> Self {
        self.settled = Some(Box::new(settled));
        self
    }
}

impl Element for Prefetch {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let ready: Vec<bool> = self
            .rows
            .drain(..)
            .map(|row| prefetch(row, window, cx))
            .collect();
        if let Some(settled) = self.settled.take() {
            settled(&ready);
        }
        let style = Style {
            position: Position::Absolute,
            ..Style::default()
        };

        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}
