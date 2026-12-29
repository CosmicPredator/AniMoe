//! A multi-select combobox: a trigger button that names the group it edits and
//! shows how it is set, opening a searchable list of checkable rows over it.
//!
//! The trigger reads "Any" while nothing is chosen, the one chosen label while
//! a single value is, and "N selected" beyond that — the caller computes the
//! text and hands it over. Rows toggle in place: picking one keeps the list
//! open, and the caller rebuilds the control from its state on the next frame.
//! A clear row at the foot empties the group when the caller provides it.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, ClickEvent, Pixels, SharedString, StyleRefinement, Window, px};

use crate::badge::Badge;
use crate::button::Button;
use crate::menu::{Menu, MenuItem, MenuSearch, TRIGGER_GAP};
use crate::popover::{Popover, Popovers};
use crate::scrollbar::Scrollbar;
use crate::theme::ActiveTheme as _;

/// One choice in the list: its label, whether it is checked, and what picking
/// it does. `None` renders a row that cannot be picked, for a choice the
/// group does not hold.
pub type Press = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// How tall the list grows before it scrolls.
const SCROLL_AFTER: Pixels = px(280.);

/// How wide the trigger and its list are by default, matching the header pickers.
const WIDTH: Pixels = px(190.);

#[derive(IntoElement)]
pub struct MultiSelect {
    style: StyleRefinement,
    key: &'static str,
    group: Popovers,
    /// What a screen reader calls the trigger, and the popover's menu.
    name: SharedString,
    /// How the group is set, shown on the trigger: `None` while nothing is
    /// chosen, which shows the muted "Select" placeholder instead.
    summary: Option<SharedString>,
    width: Pixels,
    /// How tall the list grows before it scrolls, as far as the window allows
    /// when `None`.
    scroll_after: Option<Pixels>,
    options: Vec<MultiOption>,
    clear: Option<(SharedString, Press)>,
    disabled: bool,
}

/// A checkable row of the list.
pub struct MultiOption {
    label: SharedString,
    checked: bool,
    press: Option<Press>,
}

impl MultiOption {
    /// A row: its label, whether it is checked, and what picking it does —
    /// `None` for a row the list shows but cannot pick.
    pub fn new(label: impl Into<SharedString>, checked: bool, press: Option<Press>) -> Self {
        Self {
            label: label.into(),
            checked,
            press,
        }
    }
}

impl MultiSelect {
    #[track_caller]
    pub fn new(
        key: &'static str,
        group: &Popovers,
        name: impl Into<SharedString>,
        summary: Option<SharedString>,
    ) -> Self {
        Self {
            style: StyleRefinement::default(),
            key,
            group: group.clone(),
            name: name.into(),
            summary,
            width: WIDTH,
            scroll_after: Some(SCROLL_AFTER),
            options: Vec::new(),
            clear: None,
            disabled: false,
        }
    }

    /// Adds a row to the list.
    pub fn option(mut self, option: MultiOption) -> Self {
        self.options.push(option);
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = MultiOption>) -> Self {
        self.options.extend(options);
        self
    }

    /// Adds the clear row at the foot of the list, labelled `label`.
    pub fn clear(
        mut self,
        label: impl Into<SharedString>,
        press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.clear = Some((label.into(), Rc::new(press)));
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// Caps the list at `height` even where the window has room for more.
    pub fn scroll_after(mut self, height: Pixels) -> Self {
        self.scroll_after = Some(height);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Styled for MultiSelect {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MultiSelect {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            style,
            key,
            group,
            name,
            summary,
            width,
            scroll_after,
            options,
            clear,
            disabled,
        } = self;

        let theme = *cx.theme();
        let drop = theme.metrics.control_small + TRIGGER_GAP;

        // An empty group reads as a muted "Select" placeholder, with no badge;
        // a set group shows its name with the summary beside it.
        let button = match summary {
            Some(said) => Button::new(SharedString::from(format!("{key}-picker")))
                .label(name.clone())
                .aside(Badge::text(said))
                .trailing("icons/chevron-down.svg")
                .outline()
                .small()
                .name(name.clone())
                .disabled(disabled),
            None => Button::new(SharedString::from(format!("{key}-picker")))
                .label("Select")
                .trailing("icons/chevron-down.svg")
                .outline()
                .small()
                .tint(theme.muted_foreground)
                .name(name.clone())
                .disabled(disabled),
        };

        // The search field lives as long as the list is drawn, so its text
        // outlives a redraw while the pointer moves over rows.
        let search =
            window.use_keyed_state(SharedString::from(format!("{key}-search")), cx, |_, cx| {
                MenuSearch::new("Search", cx)
            });
        let query = search.read(cx).query(cx);

        let view = window.current_view();
        let scrollbar =
            window.use_keyed_state(SharedString::from(format!("{key}-scroll")), cx, |_, _| {
                Scrollbar::inset().watching(view)
            });

        let rows = options
            .into_iter()
            .enumerate()
            .filter(|(_, option)| option.label.to_lowercase().contains(&query))
            .map(|(index, option)| {
                let mut item = MenuItem::new((key, index), option.label.clone())
                    .checked(option.checked)
                    .stays_open();
                match option.press {
                    Some(press) => {
                        item = item.on_click(move |event, window, cx| press(event, window, cx))
                    }
                    None => item = item.disabled(),
                }
                item
            });
        let mut menu = Menu::new(SharedString::from(format!("{key}-menu")))
            .search(search.read(cx).clone())
            .scrollbar(scrollbar)
            .w(width)
            .when_some(scroll_after, |menu, height| menu.max_h(height))
            .top(drop)
            .name(name)
            .left_0()
            .items(rows);
        if let Some((label, press)) = clear {
            menu = menu
                .item(MenuItem::separator(SharedString::from(format!(
                    "{key}-clear-sep"
                ))))
                .item(
                    MenuItem::new(SharedString::from(format!("{key}-clear")), label)
                        .icon("icons/minus.svg")
                        .on_click(move |event, window, cx| press(event, window, cx)),
                );
        }

        let mut popover = Popover::new(key, group).button(button).menu(menu);
        *popover.style() = style;
        popover
    }
}

/// How a group's trigger reads: `None` while nothing is chosen (the trigger
/// shows the muted "Select" placeholder), the one label while a single value
/// is, and "N selected" beyond that.
pub fn summary(chosen: usize, label: Option<SharedString>) -> Option<SharedString> {
    match chosen {
        0 => None,
        1 => Some(label.unwrap_or_else(|| said(1))),
        count => Some(said(count)),
    }
}

/// "N selected" for `count` chosen values.
fn said(count: usize) -> SharedString {
    SharedString::from(format!("{count} selected"))
}
