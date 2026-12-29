use gpui::prelude::*;
use gpui::{
    App, ClickEvent, ElementId, Hsla, Interactivity, IntoElement, RenderOnce, SharedString,
    StyleRefinement, Window,
};

use crate::button::Button;

/// A button whose whole face is an icon, a thin wrapper over [`Button`] so the design system has
/// one name for it and one place for its rules: ghost by default, and a tooltip key that doubles
/// as the name screen readers hear, since an icon alone says nothing.
#[derive(IntoElement)]
pub struct IconButton {
    button: Button,
}

impl IconButton {
    #[track_caller]
    pub fn new(id: impl Into<ElementId>, icon: impl Into<SharedString>) -> Self {
        Self {
            button: Button::new(id).ghost().icon(icon),
        }
    }

    pub fn small(mut self) -> Self {
        self.button = self.button.small();
        self
    }

    pub fn large(mut self) -> Self {
        self.button = self.button.large();
        self
    }

    pub fn ghost(mut self) -> Self {
        self.button = self.button.ghost();
        self
    }

    pub fn secondary(mut self) -> Self {
        self.button = self.button.secondary();
        self
    }

    pub fn outline(mut self) -> Self {
        self.button = self.button.outline();
        self
    }

    pub fn primary(mut self) -> Self {
        self.button = self.button.primary();
        self
    }

    pub fn destructive(mut self) -> Self {
        self.button = self.button.destructive();
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.button = self.button.selected(selected);
        self
    }

    pub fn toggled(mut self, toggled: bool) -> Self {
        self.button = self.button.toggled(toggled);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.button = self.button.disabled(disabled);
        self
    }

    pub fn tint(mut self, tint: Hsla) -> Self {
        self.button = self.button.tint(tint);
        self
    }

    pub fn lit(mut self, lit: bool, color: Hsla) -> Self {
        self.button = self.button.lit(lit, color);
        self
    }

    pub fn status(mut self, color: Hsla) -> Self {
        self.button = self.button.status(color);
        self
    }

    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.button = self.button.name(name);
        self
    }

    /// A tooltip below the icon, which also serves as the button's accessible name, the way a
    /// hover text does for a button with no label.
    pub fn tooltip(mut self, key: impl Into<SharedString>) -> Self {
        self.button = self.button.tooltip(key);
        self
    }

    pub fn tooltip_above(mut self, key: impl Into<SharedString>) -> Self {
        self.button = self.button.tooltip_above(key);
        self
    }

    pub fn tooltip_trailing(mut self, key: impl Into<SharedString>) -> Self {
        self.button = self.button.tooltip_trailing(key);
        self
    }

    /// Why the button is off, shown on hover in the place of the usual tooltip while it is
    /// disabled.
    pub fn reason(mut self, reason: impl Into<SharedString>) -> Self {
        self.button = self.button.reason(reason);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.button = self.button.on_click(handler);
        self
    }
}

impl Styled for IconButton {
    fn style(&mut self) -> &mut StyleRefinement {
        self.button.style()
    }
}

impl InteractiveElement for IconButton {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.button.interactivity()
    }
}

impl StatefulInteractiveElement for IconButton {
    fn on_hover(mut self, listener: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.button = self.button.on_hover(listener);
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.button.render(window, cx).into_any_element()
    }
}
