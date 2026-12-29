//! The per-page header: the page's title as a level-one heading, an eyebrow above it and a
//! detail beside it, with the page's actions at its end.

use gpui::prelude::*;
use gpui::{AnyElement, IntoElement, RenderOnce, SharedString, Window, div};
use ui::{ActiveTheme as _, ClippedText, Label};

/// The per-page "navigation header" every screen opens with. The title is announced as a
/// heading at level one; the actions are laid at the end of the row, past whatever room the
/// title and detail leave.
#[derive(IntoElement)]
pub(crate) struct PageHeader {
    title: SharedString,
    eyebrow: Option<SharedString>,
    detail: Option<SharedString>,
    actions: Vec<AnyElement>,
}

impl PageHeader {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            eyebrow: None,
            detail: None,
            actions: Vec::new(),
        }
    }

    /// A line above the title, in the eyebrow voice.
    #[allow(
        dead_code,
        reason = "per-page header eyebrow/actions for the screen groups"
    )]
    pub fn eyebrow(mut self, eyebrow: impl Into<SharedString>) -> Self {
        self.eyebrow = Some(eyebrow.into());
        self
    }

    /// A line beside the title, muted.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// An action for the end of the row.
    #[allow(
        dead_code,
        reason = "per-page header eyebrow/actions for the screen groups"
    )]
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for PageHeader {
    fn render(self, _window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        let theme = *cx.theme();

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.metrics.pad * 2.)
                    .h(theme.metrics.control + theme.metrics.pad)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .when_some(self.eyebrow, |column, eyebrow| {
                                column.child(
                                    Label::new(eyebrow)
                                        .eyebrow()
                                        .text_size(theme.text(ui::Text::Tiny)),
                                )
                            })
                            .child(
                                Label::new(self.title.clone())
                                    .heading("page-header", 1)
                                    .min_w_0()
                                    .truncate(),
                            ),
                    )
                    .when_some(self.detail, |row, detail| {
                        row.child(
                            div()
                                .min_w_0()
                                .child(ClippedText::new("page-header-detail", detail).quiet(true)),
                        )
                    })
                    .when(!self.actions.is_empty(), |row| {
                        row.child(div().flex_1()).child(
                            div()
                                .flex()
                                .items_center()
                                .gap(theme.metrics.pad * 1.5)
                                .children(self.actions),
                        )
                    }),
            )
            // The gap every page keeps under its header.
            .child(div().h(theme.metrics.pad * 2.))
    }
}
