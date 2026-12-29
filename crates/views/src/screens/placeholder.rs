//! The stand-in every destination without a screen this phase shows: the page's header and a
//! vacancy that names the screen still to land.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{Context, Render, Window, div};
use router::Destination;
use ui::{ActiveTheme as _, Vacancy};

use crate::chrome::Chrome;
use crate::shared::{PageHeader, destination_title};

pub(crate) struct PlaceholderView {
    destination: Destination,
}

impl PlaceholderView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // The page margins the chrome publishes move this page, so it repaints when they do.
        let chrome = Chrome::entity(cx);
        cx.observe(&chrome, |_, _, cx| cx.notify()).detach();
        Self {
            destination: router::trail(cx).read(cx).current(),
        }
    }

    /// Shows the page `destination` stands for, or rather the vacancy it stands for until the
    /// page lands in a later phase.
    pub fn show(&mut self, destination: Destination, cx: &mut Context<Self>) {
        self.destination = destination;
        cx.notify();
    }
}

impl Render for PlaceholderView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let title = destination_title(&self.destination);
        let sides = Chrome::sides(theme.metrics.pad, window, cx);

        div()
            .id("placeholder")
            .role(Role::Main)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .child(
                        div()
                            .w(Chrome::page(window, cx))
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .pt(theme.metrics.pad)
                            .child(sides.pad(div().w_full().child(
                                PageHeader::new(title).detail("This page lands in a later phase."),
                            )))
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_h_0()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Vacancy::new("This page lands in a later phase.")
                                            .spoken("placeholder-vacancy"),
                                    ),
                            ),
                    ),
            )
    }
}
