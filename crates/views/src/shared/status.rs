//! A user's standing for a piece of media, and the chip that names it.

use gpui::prelude::*;
use gpui::{App, Hsla, IntoElement, RenderOnce, Window, div};
use router::MediaKind;
use ui::{ActiveTheme as _, Label, Text};

/// Where a piece of media stands in the user's list, in AniList's terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Current,
    Planning,
    Completed,
    Paused,
    Dropped,
    Repeating,
}

impl Status {
    pub const ALL: [Self; 6] = [
        Self::Current,
        Self::Planning,
        Self::Completed,
        Self::Paused,
        Self::Dropped,
        Self::Repeating,
    ];

    /// The status's name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Current => "Watching",
            Self::Planning => "Planning",
            Self::Completed => "Completed",
            Self::Paused => "Paused",
            Self::Dropped => "Dropped",
            Self::Repeating => "Rewatching",
        }
    }

    /// The status's name on `kind`'s page, where watching and reading differ.
    pub fn name_on(self, kind: MediaKind) -> &'static str {
        match kind {
            MediaKind::Anime => self.name(),
            MediaKind::Manga => match self {
                Self::Current => "Reading",
                Self::Planning => "Planning",
                Self::Completed => "Completed",
                Self::Paused => "Paused",
                Self::Dropped => "Dropped",
                Self::Repeating => "Re-reading",
            },
        }
    }

    /// The colour the status carries, from the theme's status tokens. A list the user has not
    /// started keeps the muted colour, and a list being watched again takes the accent.
    pub fn color(self, cx: &App) -> Hsla {
        let theme = *cx.theme();
        match self {
            Self::Current => theme.status_info,
            Self::Planning => theme.muted_foreground,
            Self::Completed => theme.status_success,
            Self::Paused => theme.status_warning,
            Self::Dropped => theme.status_error,
            Self::Repeating => theme.primary,
        }
    }
}

/// A pill that names a media's status, in the colour the status carries.
#[derive(IntoElement)]
pub(crate) struct StatusChip {
    status: Status,
    small: bool,
}

impl StatusChip {
    pub fn new(status: Status) -> Self {
        Self {
            status,
            small: false,
        }
    }

    /// A chip for the foot of a card, one text step smaller.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
}

impl RenderOnce for StatusChip {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *cx.theme();
        let color = self.status.color(cx);
        let size = match self.small {
            true => theme.text(Text::Tiny),
            false => theme.text(Text::Small),
        };
        let height = match self.small {
            true => theme.metrics.control_small,
            false => theme.metrics.control_small + theme.metrics.pad,
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .h(height)
            .px(theme.metrics.pad / 2.)
            .rounded(theme.radius)
            // The status's colour tints the chip's ground at a fifth, so it names the status
            // without shouting it.
            .bg(ui::motion::mix(theme.secondary, color, 0.2))
            .text_size(size)
            .text_color(theme.foreground)
            .child(Label::new(self.status.name()).status("status-chip"))
    }
}
