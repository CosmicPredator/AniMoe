use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    App, Div, ElementId, Hsla, Pixels, RenderOnce, SharedString, StyleRefinement, Window, div, px,
    relative,
};

use crate::theme::ActiveTheme as _;

/// The regular track's height.
const TRACK: Pixels = px(8.);
/// The thin track's height, for a bar that sits inside a row or a card.
const THIN: Pixels = px(4.);

/// A bar that shows how much of a whole is done, from `value` 0 to 1. The value is
/// server-validated, so the bar moves only when the truth moves: no animation, no easing, no
/// spring, only the fill at its honest width.
#[derive(IntoElement)]
pub struct ProgressBar {
    id: ElementId,
    base: Div,
    value: f32,
    thin: bool,
    /// The fill's colour, which leaves the theme's `progress_bar` when not set.
    tint: Option<Hsla>,
    /// What a screen reader calls the bar, for one whose progress a label alone does not name.
    name: Option<SharedString>,
}

impl ProgressBar {
    #[track_caller]
    pub fn new(id: impl Into<ElementId>, value: f32) -> Self {
        Self {
            id: id.into(),
            base: div(),
            value: clamp_value(value),
            thin: false,
            tint: None,
            name: None,
        }
    }

    /// Draws a 4 px track instead of the metrics-based 8 px one, for a bar that sits inside a
    /// row or a card.
    pub fn thin(mut self) -> Self {
        self.thin = true;
        self
    }

    /// Fills the bar with `color` instead of the theme's `progress_bar`.
    pub fn tint(mut self, color: Hsla) -> Self {
        self.tint = Some(color);
        self
    }

    /// Names the bar for screen readers, the way "Syncing" names a bar whose number alone says
    /// little.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }
}

/// Keeps a value inside the bar, whether a caller's fraction came in over or under the whole.
fn clamp_value(value: f32) -> f32 {
    value.clamp(0., 1.)
}

impl Styled for ProgressBar {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for ProgressBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            mut base,
            value,
            thin,
            tint,
            name,
        } = self;
        let theme = *cx.theme();
        let overrides = std::mem::take(base.style());
        let fill = tint.unwrap_or(theme.progress_bar);
        let height = match thin {
            true => THIN,
            false => TRACK,
        };

        let mut bar = base
            .id(id)
            .role(Role::ProgressIndicator)
            .when_some(name, |this, name| this.aria_label(name))
            .aria_numeric_value((value * 100.) as f64)
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(100.)
            .flex()
            .flex_none()
            .items_center()
            .overflow_hidden()
            .h(height)
            .rounded_full()
            .bg(theme.muted)
            .child(
                div()
                    .flex_none()
                    .h_full()
                    .rounded_full()
                    .bg(fill)
                    .w(relative(value)),
            );
        bar.style().refine(&overrides);
        bar
    }
}

#[cfg(test)]
mod tests {
    use super::clamp_value;

    #[test]
    fn clamping_keeps_a_value_within_the_bar() {
        assert_eq!(clamp_value(0.), 0.);
        assert_eq!(clamp_value(0.35), 0.35);
        assert_eq!(clamp_value(1.), 1.);
        assert_eq!(clamp_value(-0.2), 0.);
        assert_eq!(clamp_value(1.4), 1.);
        assert_eq!(clamp_value(f32::NEG_INFINITY), 0.);
        assert_eq!(clamp_value(f32::INFINITY), 1.);
    }
}
