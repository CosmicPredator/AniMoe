//! The design-system showcase: every ported component in every state, one scrolling page.
//! Phase 0 only: the page exists so the design system can be inspected in the running app,
//! and leaves again when the real screens land.

use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, FontWeight, Hsla, IntoElement,
    MouseDownEvent, Pixels, Point, Render, ScrollHandle, SharedString, Window, div,
};
use router::{Destination, navigate};
use ui::{
    ActiveTheme as _, Badge, Button, Card, Cascade, Checkbox, ClippedText, Dropdown, Entrance,
    Fading as _, Field, Form, Glowing as _, Hint, IconButton, Initials, Input, Kbd, Label,
    MAX_FONT, MIN_FONT, Menu, MenuItem, MenuSearch, MiddleScrolling as _, Notice, POSTER_RATIO,
    PRESS_SCALE, Pace, Perch, Picker, Popover, Popovers, Popup, Pressing as _, ProgressBar, Radio,
    Rounding, RowSize, SCALE_STEP, Scrollbar, Scroller, Separator, Skeleton, Spinner, Stillness,
    SubmenuState, Switch, TabBar, Tabs, Text, ThemeKind, Tipped as _, Unfold, Vacancy, Veiled as _,
    return_top,
};

use crate::chrome::{Chrome, ToastStack, toasts::ToastRequest};
use crate::shared::PageHeader;
use crate::shared::appearance::{Appearance, Tint};
use crate::shared::media_card::MediaCard;
use crate::shared::search::search_input;
use crate::shared::status::Status;

/// The dialog opener the root hands over, so the showcase's button paints over the whole window.
type Opener = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// How many rows the scrolling section's fixed-height region holds.
const DEMO_ROWS: usize = 40;

/// The tabs of the tab section, in order.
const TAB_KEYS: [&str; 5] = [
    "Overview",
    "Characters & Staff",
    "Related",
    "Activity",
    "Schedule",
];

/// The states the selection section's radio group offers, in `Status::ALL` order.
const RADIO_CHOICES: usize = 3;

pub struct ShowcaseView {
    /// The page's scrollbar, owned here and drawn by the page scroller.
    scrollbar: Entity<Scrollbar>,
    /// The scrolling section's own scrollbar, for its fixed-height region.
    demo_bar: Entity<Scrollbar>,
    appearance: Entity<Appearance>,
    toasts: Entity<ToastStack>,
    open_dialog: Opener,

    input: Entity<Input>,
    input_compact: Entity<Input>,
    input_masked: Entity<Input>,
    input_invalid: Entity<Input>,
    input_clearable: Entity<Input>,
    input_suffix: Entity<Input>,
    input_shortcut: Entity<Input>,
    search: Entity<Input>,
    form_notes: Entity<Input>,
    form_private: Entity<Input>,
    /// The field of the searchable menu, which filters its items while it is open.
    menu_search: MenuSearch,

    checkbox_on: bool,
    switch_on: bool,
    radio: usize,

    tab: usize,
    segmented: usize,
    picker_choice: usize,

    /// The media card's context menu: where it opened and the state of its submenu.
    card_menu: Option<(Point<Pixels>, SubmenuState)>,
    /// The overlay section's menu demo, the same pair.
    demo_menu: Option<(Point<Pixels>, SubmenuState)>,
    /// The searchable menu demo, the same pair.
    search_menu: Option<(Point<Pixels>, SubmenuState)>,

    popovers: Popovers,
    dropdown_open: bool,

    /// The entrance the replay box plays, `None` once it has run to rest.
    entrance: Option<Entrance>,
    cascade: Cascade,
    rows: Vec<u32>,
    next_row: u32,
    unfold: Unfold,
    unfold_open: bool,
}

impl ShowcaseView {
    pub fn new(
        appearance: Entity<Appearance>,
        toasts: Entity<ToastStack>,
        open_dialog: Opener,
        cx: &mut Context<Self>,
    ) -> Self {
        let me = cx.entity_id();
        let scrollbar = cx.new(|_| Scrollbar::new(ScrollHandle::new()).watching(me));
        let demo_bar = cx.new(|_| Scrollbar::new(ScrollHandle::new()).watching(me));

        let input = cx.new(|cx| Input::new("Type here…", cx));
        let input_compact = cx.new(|cx| Input::new("Type here…", cx).compact());
        let input_masked = cx.new(|cx| Input::new("Password", cx).masked());
        let input_invalid = cx.new(|cx| Input::new("Type here…", cx));
        input_invalid.update(cx, |input, cx| input.set_invalid(true, cx));
        let input_clearable = cx.new(|cx| Input::new("Type here…", cx).clearable());
        let input_suffix = cx.new(|cx| Input::new("Type here…", cx).suffix("characters"));
        let input_shortcut = cx.new(|cx| Input::new("Type here…", cx).shortcut("ctrl-f"));
        let search = search_input(cx);
        let form_notes = cx.new(|cx| Input::new("Type here…", cx));
        let form_private = cx.new(|cx| Input::new("Password", cx).masked());
        let menu_search = MenuSearch::new("Search anime, manga, users…", cx);

        cx.observe(&appearance, |_, _, cx| cx.notify()).detach();
        // The page margins the chrome publishes move this page, so it repaints when they do.
        let chrome = Chrome::entity(cx);
        cx.observe(&chrome, |_, _, cx| cx.notify()).detach();

        Self {
            scrollbar,
            demo_bar,
            appearance,
            toasts,
            open_dialog,
            input,
            input_compact,
            input_masked,
            input_invalid,
            input_clearable,
            input_suffix,
            input_shortcut,
            search,
            form_notes,
            form_private,
            menu_search,
            checkbox_on: true,
            switch_on: true,
            radio: 0,
            tab: 0,
            segmented: 0,
            picker_choice: 0,
            card_menu: None,
            demo_menu: None,
            search_menu: None,
            popovers: Popovers::default(),
            dropdown_open: false,
            entrance: Some(Entrance::start()),
            cascade: Cascade::default(),
            rows: vec![0, 1, 2],
            next_row: 3,
            unfold: Unfold::default(),
            unfold_open: false,
        }
    }

    /// Pushes a plain toast, as the stand-in action for demo controls.
    fn toast(&self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        let message = message.into();
        self.toasts
            .update(cx, |stack, cx| stack.push(ToastRequest::new(message), cx));
    }

    /// A plain toast trigger: a button that shows a toast with `label`'s wording.
    fn toast_trigger(&self, id: &'static str, label: &'static str) -> Button {
        let toasts = self.toasts.clone();
        let message = SharedString::from(label);
        Button::new(id)
            .secondary()
            .label(message.clone())
            .on_click(move |_, _, cx| {
                toasts.update(cx, |stack, cx| {
                    stack.push(ToastRequest::new(message.clone()), cx)
                });
            })
    }

    // -- Sections ----------------------------------------------------------

    /// Theme & tokens: a swatch for every theme colour, and the appearance's own controls.
    fn theme_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let look = self.appearance.read(cx).look();
        let stillness = self.appearance.read(cx).stillness();
        let pace = self.appearance.read(cx).pace();
        let tint = self.appearance.read(cx).tint();

        let swatches: Vec<(&'static str, Hsla)> = vec![
            ("background", theme.background),
            ("foreground", theme.foreground),
            ("border", theme.border),
            ("muted", theme.muted),
            ("overlay", theme.overlay),
            ("overlay_foreground", theme.overlay_foreground),
            ("muted_foreground", theme.muted_foreground),
            ("secondary", theme.secondary),
            ("secondary_hover", theme.secondary_hover),
            ("secondary_active", theme.secondary_active),
            ("primary", theme.primary),
            ("primary_foreground", theme.primary_foreground),
            ("primary_hover", theme.primary_hover),
            ("danger", theme.danger),
            ("danger_foreground", theme.danger_foreground),
            ("danger_hover", theme.danger_hover),
            ("popover", theme.popover),
            ("popover_foreground", theme.popover_foreground),
            ("progress_bar", theme.progress_bar),
            ("selection", theme.selection),
            ("sidebar", theme.sidebar),
            ("sidebar_accent", theme.sidebar_accent),
            ("sidebar_border", theme.sidebar_border),
            ("title_bar_border", theme.title_bar_border),
            ("table_head", theme.table_head),
            ("table_head_foreground", theme.table_head_foreground),
            ("table_row_border", theme.table_row_border),
            ("table_hover", theme.table_hover),
            ("table_active", theme.table_active),
            ("table_active_border", theme.table_active_border),
            ("status_error", theme.status_error),
            ("status_success", theme.status_success),
            ("status_warning", theme.status_warning),
            ("status_info", theme.status_info),
        ];
        let grid = div().flex().flex_wrap().gap(theme.metrics.pad).children(
            swatches
                .into_iter()
                .enumerate()
                .map(|(index, (name, color))| {
                    div()
                        .id(SharedString::from(format!("showcase-swatch-{index}")))
                        .aria_label(SharedString::from(name))
                        .flex()
                        .items_center()
                        .gap(theme.metrics.pad / 2.)
                        .child(
                            div()
                                .size(theme.metrics.control_small)
                                .rounded(theme.radius)
                                .bg(color),
                        )
                        .child(
                            Label::new(SharedString::from(name))
                                .text_size(theme.text(Text::Tiny))
                                .text_color(theme.muted_foreground),
                        )
                }),
        );

        let appearance = self.appearance.clone();
        let theme_bar = TabBar::segmented(
            "showcase-look-theme",
            ThemeKind::ALL.map(|kind| (kind, kind.label())),
            look.kind,
            cx.listener(move |_, kind: &ThemeKind, _, cx| {
                appearance.update(cx, |appearance, cx| appearance.set_kind(*kind, cx))
            }),
        );
        let appearance = self.appearance.clone();
        let rounding_bar = TabBar::segmented(
            "showcase-look-rounding",
            Rounding::ALL.map(|rounding| (rounding, rounding.label())),
            look.rounding,
            cx.listener(move |_, rounding: &Rounding, _, cx| {
                appearance.update(cx, |appearance, cx| appearance.set_rounding(*rounding, cx))
            }),
        );
        let appearance = self.appearance.clone();
        let rows_bar = TabBar::segmented(
            "showcase-look-rows",
            RowSize::ALL.map(|rows| (rows, rows.label())),
            look.rows,
            cx.listener(move |_, rows: &RowSize, _, cx| {
                appearance.update(cx, |appearance, cx| appearance.set_rows(*rows, cx))
            }),
        );
        let appearance = self.appearance.clone();
        let stillness_bar = TabBar::segmented(
            "showcase-look-stillness",
            Stillness::ALL.map(|stillness| (stillness, stillness.label())),
            stillness,
            cx.listener(move |_, stillness: &Stillness, _, cx| {
                appearance.update(cx, |appearance, cx| {
                    appearance.set_stillness(*stillness, cx)
                })
            }),
        );
        let appearance = self.appearance.clone();
        let pace_bar = TabBar::segmented(
            "showcase-look-pace",
            Pace::ALL.map(|pace| (pace, pace.label())),
            pace,
            cx.listener(move |_, pace: &Pace, _, cx| {
                appearance.update(cx, |appearance, cx| appearance.set_pace(*pace, cx))
            }),
        );
        let appearance = self.appearance.clone();
        let tint_bar = TabBar::segmented(
            "showcase-look-tint",
            Tint::ALL.map(|tint| (tint, tint.name())),
            tint,
            cx.listener(move |_, tint: &Tint, _, cx| {
                appearance.update(cx, |appearance, cx| appearance.set_tint(*tint, cx))
            }),
        );

        let appearance = self.appearance.clone();
        let smaller = IconButton::new("showcase-font-smaller", icons::path("icons/minus.svg"))
            .tooltip("Smaller")
            .disabled(look.font <= MIN_FONT)
            .on_click(cx.listener(move |_, _, _, cx| {
                appearance.update(cx, |appearance, cx| {
                    appearance.set_font(appearance.look().font - SCALE_STEP, cx)
                })
            }));
        let appearance = self.appearance.clone();
        let larger = IconButton::new("showcase-font-larger", icons::path("icons/plus.svg"))
            .tooltip("Larger")
            .disabled(look.font >= MAX_FONT)
            .on_click(cx.listener(move |_, _, _, cx| {
                appearance.update(cx, |appearance, cx| {
                    appearance.set_font(appearance.look().font + SCALE_STEP, cx)
                })
            }));

        let label = |name: &'static str| {
            div()
                .w(theme.metrics.control * 3.)
                .child(
                    Label::new(name)
                        .text_size(theme.text(Text::Small))
                        .text_color(theme.muted_foreground),
                )
                .into_any_element()
        };
        let mut rows = Vec::new();
        rows.push(row(vec![grid.into_any_element()], cx));
        rows.push(row(
            vec![
                label("Theme"),
                theme_bar.into_any_element(),
                label("Corners"),
                rounding_bar.into_any_element(),
            ],
            cx,
        ));
        rows.push(row(
            vec![
                label("Row size"),
                rows_bar.into_any_element(),
                label("Motion"),
                stillness_bar.into_any_element(),
            ],
            cx,
        ));
        rows.push(row(
            vec![
                label("Animation pace"),
                pace_bar.into_any_element(),
                label("Accent"),
                tint_bar.into_any_element(),
            ],
            cx,
        ));
        rows.push(row(
            vec![
                label("Text size"),
                smaller.into_any_element(),
                div()
                    .w(theme.metrics.control * 2.)
                    .flex()
                    .justify_center()
                    .child(Label::new(SharedString::from(format!("{:.0}", look.font))))
                    .into_any_element(),
                larger.into_any_element(),
            ],
            cx,
        ));

        section("Theme & tokens", rows, cx)
    }

    /// Typography & layout: one label per text step, a page header sample and the spacing
    /// metrics drawn at their real size.
    fn typography_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let steps: [(&'static str, Text); 8] = [
            ("Tiny", Text::Tiny),
            ("Small", Text::Small),
            ("Label", Text::Label),
            ("Body", Text::Body),
            ("Heading", Text::Heading),
            ("Large", Text::Large),
            ("Title", Text::Title),
            ("Display", Text::Display),
        ];

        let mut rows = Vec::new();
        rows.push(row(
            steps
                .into_iter()
                .enumerate()
                .map(|(index, (name, step))| {
                    div()
                        .id(SharedString::from(format!("showcase-text-{index}")))
                        .aria_label(SharedString::from(name))
                        .child(Label::new(SharedString::from(name)).text_size(theme.text(step)))
                        .into_any_element()
                })
                .collect(),
            cx,
        ));
        rows.push(
            div()
                .w_full()
                .child(
                    PageHeader::new("Overview")
                        .detail("Every component in every state, for visual inspection."),
                )
                .into_any_element(),
        );

        let widths: Vec<(&'static str, gpui::Pixels)> = vec![
            ("pad", theme.metrics.pad),
            ("inset", theme.metrics.inset),
            ("control", theme.metrics.control),
            ("control_small", theme.metrics.control_small),
            ("field", theme.metrics.field),
            ("title_bar", theme.metrics.title_bar),
            ("status_strip", theme.metrics.status_strip),
        ];
        let mut bars = Vec::new();
        for (index, (name, width)) in widths.into_iter().enumerate() {
            bars.push(
                div()
                    .id(SharedString::from(format!("showcase-metric-{index}")))
                    .aria_label(SharedString::from(name))
                    .flex()
                    .items_center()
                    .gap(theme.metrics.pad)
                    .child(
                        div().w(theme.metrics.control * 3.).child(
                            Label::new(SharedString::from(name))
                                .text_size(theme.text(Text::Tiny))
                                .text_color(theme.muted_foreground),
                        ),
                    )
                    .child(
                        div()
                            .w(width)
                            .h(theme.metrics.control_small)
                            .rounded(theme.radius)
                            .bg(theme.muted),
                    )
                    .into_any_element(),
            );
        }
        bars.push(
            div()
                .id("showcase-metric-poster")
                .aria_label("poster")
                .flex()
                .items_center()
                .gap(theme.metrics.pad)
                .child(
                    div().w(theme.metrics.control * 3.).child(
                        Label::new("poster")
                            .text_size(theme.text(Text::Tiny))
                            .text_color(theme.muted_foreground),
                    ),
                )
                .child(
                    div()
                        .w(theme.metrics.poster)
                        .h(theme.metrics.poster * POSTER_RATIO)
                        .rounded(theme.radius)
                        .bg(theme.muted),
                )
                .into_any_element(),
        );
        bars.push(
            div()
                .id("showcase-metric-banner")
                .aria_label("banner")
                .flex()
                .items_center()
                .gap(theme.metrics.pad)
                .child(
                    div().w(theme.metrics.control * 3.).child(
                        Label::new("banner_height")
                            .text_size(theme.text(Text::Tiny))
                            .text_color(theme.muted_foreground),
                    ),
                )
                .child(
                    div()
                        .w(theme.metrics.banner_height * ui::BANNER_RATIO)
                        .h(theme.metrics.banner_height)
                        .rounded(theme.radius)
                        .bg(theme.muted),
                )
                .into_any_element(),
        );
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap(theme.metrics.pad / 2.)
                .w_full()
                .children(bars)
                .into_any_element(),
        );

        section("Typography & layout", rows, cx)
    }

    /// Buttons: the variant and size matrix, every state, and the icon button set.
    fn buttons_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let variants: [&'static str; 5] =
            ["ghost", "secondary", "outline", "primary", "destructive"];
        let sizes: [&'static str; 3] = ["regular", "small", "large"];

        let mut rows = Vec::new();
        for size_index in 0..sizes.len() {
            let items: Vec<AnyElement> = variants
                .into_iter()
                .enumerate()
                .map(|(variant_index, variant)| {
                    let mut button = Button::new(SharedString::from(format!(
                        "showcase-btn-{variant}-{size_index}"
                    )))
                    .label(SharedString::from(variant));
                    button = match variant_index {
                        0 => button.ghost(),
                        1 => button.secondary(),
                        2 => button.outline(),
                        3 => button.primary(),
                        _ => button.destructive(),
                    };
                    button = match size_index {
                        1 => button.small(),
                        2 => button.large(),
                        _ => button,
                    };
                    button.into_any_element()
                })
                .collect();
            rows.push(row(items, cx));
        }

        rows.push(row(
            vec![
                Button::new("showcase-btn-disabled")
                    .secondary()
                    .label("disabled")
                    .disabled(true),
                Button::new("showcase-btn-disabled-reason")
                    .secondary()
                    .label("disabled")
                    .reason("Not available")
                    .disabled(true),
            ],
            cx,
        ));
        rows.push(row(
            vec![
                Button::new("showcase-btn-selected")
                    .secondary()
                    .label("selected")
                    .selected(true),
                Button::new("showcase-btn-toggled-on")
                    .ghost()
                    .label("toggled")
                    .toggled(true),
                Button::new("showcase-btn-toggled-off")
                    .ghost()
                    .label("toggled")
                    .toggled(false),
                Button::new("showcase-btn-expanded-on")
                    .ghost()
                    .label("expanded")
                    .trailing(icons::path("icons/chevron-down.svg"))
                    .expanded(true),
                Button::new("showcase-btn-expanded-off")
                    .ghost()
                    .label("expanded")
                    .trailing(icons::path("icons/chevron-down.svg"))
                    .expanded(false),
                Button::new("showcase-btn-tab")
                    .ghost()
                    .label("tab")
                    .tab()
                    .selected(true),
                Button::new("showcase-btn-indicator")
                    .secondary()
                    .label("indicator")
                    .indicator(true),
                Button::new("showcase-btn-lit")
                    .secondary()
                    .label("lit")
                    .lit(true, theme.selection),
                Button::new("showcase-btn-tint")
                    .secondary()
                    .label("tint")
                    .tint(theme.status_warning),
            ],
            cx,
        ));
        rows.push(row(
            vec![
                Button::new("showcase-btn-icon")
                    .ghost()
                    .icon(icons::path("icons/plus.svg"))
                    .name("More"),
                Button::new("showcase-btn-label").ghost().label("Plain"),
                Button::new("showcase-btn-icon-label")
                    .secondary()
                    .icon(icons::path("icons/check.svg"))
                    .label("Save"),
                Button::new("showcase-btn-detail")
                    .secondary()
                    .label("Open menu")
                    .detail("Every component in every state, for visual inspection."),
                Button::new("showcase-btn-trailing")
                    .secondary()
                    .label("Overview")
                    .trailing(icons::path("icons/chevron-right.svg")),
            ],
            cx,
        ));
        rows.push(row(
            vec![
                Button::new("showcase-btn-tip-below")
                    .secondary()
                    .label("Hover or focus me")
                    .tooltip("A tooltip, perched below its owner."),
                Button::new("showcase-btn-tip-above")
                    .secondary()
                    .label("Hover or focus me")
                    .tooltip_above("A tooltip, perched below its owner."),
                Button::new("showcase-btn-tip-trailing")
                    .secondary()
                    .label("Hover or focus me")
                    .tooltip_trailing("A tooltip, perched below its owner."),
            ],
            cx,
        ));
        rows.push(row(
            vec![
                IconButton::new("showcase-ib-ghost", icons::path("icons/settings.svg"))
                    .tooltip("Settings"),
                IconButton::new("showcase-ib-small", icons::path("icons/search.svg"))
                    .small()
                    .tooltip("Search"),
                IconButton::new("showcase-ib-large", icons::path("icons/plus.svg"))
                    .large()
                    .tooltip("Larger"),
                IconButton::new("showcase-ib-disabled", icons::path("icons/lock.svg"))
                    .disabled(true)
                    .name("Not available"),
                IconButton::new("showcase-ib-selected", icons::path("icons/check.svg"))
                    .selected(true)
                    .name("Save"),
                IconButton::new("showcase-ib-status", icons::path("icons/bell.svg"))
                    .status(theme.status_info)
                    .name("Notifications"),
            ],
            cx,
        ));

        section("Buttons", rows, cx)
    }

    /// Inputs: the input in its states, the search field, and a small form.
    fn inputs_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();

        let field = |name: &'static str, control: Entity<Input>| {
            div()
                .flex()
                .items_center()
                .gap(theme.metrics.pad)
                .child(
                    div().w(theme.metrics.inset * 6.).flex_none().child(
                        Label::new(name)
                            .text_size(theme.text(Text::Small))
                            .text_color(theme.muted_foreground),
                    ),
                )
                .child(div().flex_1().min_w_0().child(control))
                .into_any_element()
        };

        let fields = vec![
            field("Inputs", self.input.clone()),
            field("Row size", self.input_compact.clone()),
            field("Motion", self.input_masked.clone()),
            field("Accent", self.input_clearable.clone()),
            field("Text size", self.input_suffix.clone()),
            field("Animation pace", self.input_shortcut.clone()),
            field("Theme", self.search.clone()),
            div()
                .flex()
                .items_center()
                .gap(theme.metrics.pad)
                .child(
                    div().w(theme.metrics.inset * 6.).flex_none().child(
                        Label::new("That value is not valid.")
                            .text_size(theme.text(Text::Small))
                            .text_color(theme.muted_foreground),
                    ),
                )
                .child(div().flex_1().min_w_0().child(self.input_invalid.clone()))
                .child(Hint::new("showcase-input-invalid", "That value is not valid.").warning())
                .into_any_element(),
        ];

        let form = Form::new("showcase-form")
            .name("Edit list entry")
            .field(
                Field::new(&self.form_notes, cx)
                    .label("Notes")
                    .required(true)
                    .note("Optional notes about this entry"),
            )
            .field(
                Field::new(&self.form_private, cx)
                    .label("Private")
                    .note("characters"),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(theme.metrics.pad / 2.)
                    .child(
                        Button::new("showcase-form-cancel")
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.toast("Plain", cx))),
                    )
                    .child(
                        Button::new("showcase-form-save")
                            .primary()
                            .label("Save")
                            .on_click(cx.listener(|this, _, _, cx| this.toast("Done", cx))),
                    ),
            )
            .on_submit(cx.listener(|this, _, _, cx| this.toast("Done", cx)))
            .on_dismiss(cx.listener(|this, _, _, cx| this.toast("Plain", cx)));

        let rows = vec![
            div()
                .w_full()
                .max_w(theme.metrics.page / 2.)
                .flex()
                .flex_col()
                .gap(theme.metrics.pad)
                .children(fields)
                .into_any_element(),
            form.into_any_element(),
        ];

        section("Inputs", rows, cx)
    }

    /// Selection & feedback: the small controls, labels, hints and the progress bar.
    fn selection_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();

        let mut rows = Vec::new();
        rows.push(row(
            vec![
                Checkbox::new("showcase-cb-on", self.checkbox_on)
                    .label("Private")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.checkbox_on = !this.checkbox_on;
                        cx.notify();
                    })),
                Checkbox::new("showcase-cb-off", false).name("Private"),
                Checkbox::new("showcase-cb-disabled", true)
                    .label("Private")
                    .disabled(true),
            ],
            cx,
        ));
        rows.push(row(
            vec![
                Switch::new("showcase-sw-on", self.switch_on)
                    .name("Private")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.switch_on = !this.switch_on;
                        cx.notify();
                    })),
                Switch::new("showcase-sw-off", false).name("Private"),
                Switch::new("showcase-sw-disabled", false)
                    .name("Private")
                    .disabled(true),
            ],
            cx,
        ));

        let radios: Vec<AnyElement> = (0..RADIO_CHOICES)
            .map(|index| {
                let status = Status::ALL[index];
                div()
                    .id(SharedString::from(format!("showcase-radio-{index}")))
                    .flex()
                    .items_center()
                    .gap(theme.metrics.pad / 2.)
                    .cursor_pointer()
                    .child(
                        Radio::new(
                            SharedString::from(format!("showcase-radio-mark-{index}")),
                            self.radio == index,
                        )
                        .name(status.name()),
                    )
                    .child(Label::new(status.name()).text_size(theme.text(Text::Small)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.radio = index;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        rows.push(row(radios, cx));

        rows.push(
            div()
                .w_full()
                .child(Separator::horizontal())
                .into_any_element(),
        );
        rows.push(row(
            vec![
                Label::new("Selection & feedback")
                    .text_size(theme.text(Text::Small))
                    .into_any_element(),
                div()
                    .h(theme.metrics.control)
                    .flex()
                    .items_center()
                    .child(Separator::vertical())
                    .into_any_element(),
                Label::new("Buttons")
                    .text_size(theme.text(Text::Small))
                    .into_any_element(),
            ],
            cx,
        ));
        rows.push(row(
            vec![
                div()
                    .id("showcase-badge-icon")
                    .aria_label("Required")
                    .child(Badge::icon(icons::path("icons/check.svg"))),
                div()
                    .id("showcase-badge-text")
                    .aria_label("EP 12 airing")
                    .child(Badge::text("EP 12 airing")),
            ],
            cx,
        ));
        rows.push(row(
            vec![
                Label::new("Design System Showcase").title(),
                Label::new("Every component in every state, for visual inspection.").eyebrow(),
                Label::new("Nothing here yet").vacant(),
                Label::new("Anime").icon("icons/tv.svg"),
            ],
            cx,
        ));
        rows.push(row(
            vec![
                Hint::new(
                    "showcase-hint-info",
                    "Every component in every state, for visual inspection.",
                ),
                Hint::new("showcase-hint-warning", "That value is not valid.").warning(),
            ],
            cx,
        ));
        rows.push(row(
            vec![
                div()
                    .flex()
                    .h(theme.metrics.control)
                    .items_center()
                    .child(Spinner::new("showcase-spinner"))
                    .into_any_element(),
                Kbd::new("ctrl-b")
                    .spoken("showcase-kbd-b")
                    .into_any_element(),
                Kbd::new("ctrl-shift-f")
                    .large()
                    .spoken("showcase-kbd-f")
                    .into_any_element(),
            ],
            cx,
        ));

        let mut bars = Vec::new();
        for (index, value) in [0., 0.35, 0.7, 1.].into_iter().enumerate() {
            bars.push(
                ProgressBar::new(
                    SharedString::from(format!("showcase-progress-{index}")),
                    value,
                )
                .w(theme.metrics.poster * 2.)
                .name(SharedString::from(format!("{:.0}", value * 100.)))
                .into_any_element(),
            );
        }
        bars.push(
            ProgressBar::new("showcase-progress-thin", 0.35)
                .thin()
                .w(theme.metrics.poster * 2.)
                .name("12 of 28 episodes")
                .into_any_element(),
        );
        bars.push(
            ProgressBar::new("showcase-progress-tint", 0.7)
                .tint(theme.status_success)
                .w(theme.metrics.poster * 2.)
                .name("374 of 374 chapters")
                .into_any_element(),
        );
        rows.push(row(bars, cx));

        section("Selection & feedback", rows, cx)
    }

    /// Cards & media: the plain card, its skeleton, and the media cards.
    fn cards_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();

        let mut rows = Vec::new();
        rows.push(row(
            vec![
                Card::new("showcase-card", "Frieren: Beyond Journey's End")
                    .fallback(icons::path("icons/tv.svg"))
                    .eyebrow("TV · 28 episodes")
                    .description("Score 92 · 2023")
                    .meta(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme.metrics.pad / 2.)
                            .child(Badge::text("EP 12 airing"))
                            .child(
                                Label::new(
                                    "Every component in every state, for visual inspection.",
                                )
                                .text_size(theme.text(Text::Tiny))
                                .text_color(theme.muted_foreground),
                            ),
                    )
                    .action(
                        Button::new("showcase-card-action")
                            .ghost()
                            .small()
                            .icon(icons::path("icons/plus.svg"))
                            .tooltip("More"),
                    )
                    .press(cx.listener(|this, _, _, cx| this.toast("Plain", cx))),
                Card::skeleton("showcase-card-skeleton").tile(theme.metrics.poster),
            ],
            cx,
        ));

        let media = vec![
            MediaCard::anime("showcase-media-anime", "Frieren: Beyond Journey's End")
                .eyebrow("TV · 28 episodes")
                .detail("Score 92 · 2023")
                .status(Status::Current)
                .progress(12, Some(28))
                .badge("EP 12 airing")
                // The hover quick-status overlay, over the progress strip's foot.
                .hint("Watching")
                .on_open(cx.listener(|this, _, _, cx| this.toast("Plain", cx))),
            MediaCard::manga("showcase-media-manga", "Berserk")
                .eyebrow("Manga · 374 chapters")
                .detail("Score 92 · 2023")
                .status(Status::Completed)
                .progress(374, Some(374)),
            MediaCard::anime("showcase-media-loading", "Frieren: Beyond Journey's End").loading(),
            MediaCard::manga("showcase-media-selected", "Berserk").selected(true),
            MediaCard::anime("showcase-media-menu", "Frieren: Beyond Journey's End")
                .eyebrow("TV · 28 episodes")
                .on_menu(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.card_menu = Some((event.position, SubmenuState::instant()));
                    cx.notify();
                })),
        ];
        rows.push(
            div()
                .flex()
                .flex_wrap()
                .gap(theme.metrics.pad)
                .children(media)
                .into_any_element(),
        );

        section("Cards & media", rows, cx)
    }

    /// Overlays: the dialog, the menus, the pickers, the toasts and the tooltips.
    fn overlays_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();

        let mut rows = Vec::new();
        let open_dialog = self.open_dialog.clone();
        rows.push(row(
            vec![
                Button::new("showcase-dialog-open")
                    .primary()
                    .label("Open dialog")
                    .on_click(move |event, window, cx| open_dialog(event, window, cx)),
                Button::new("showcase-menu-open")
                    .secondary()
                    .label("Open menu")
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        this.demo_menu = Some((event.position(), SubmenuState::instant()));
                        cx.notify();
                    })),
                Button::new("showcase-menu-search")
                    .secondary()
                    .label("Search")
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        this.search_menu = Some((event.position(), SubmenuState::instant()));
                        cx.notify();
                    })),
            ],
            cx,
        ));

        let picker_items: Vec<MenuItem> = Status::ALL
            .into_iter()
            .enumerate()
            .map(|(index, status)| {
                let said = status.name();
                MenuItem::new(
                    SharedString::from(format!("showcase-picker-item-{index}")),
                    said,
                )
                .checked(index == self.picker_choice)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.picker_choice = index;
                    cx.notify();
                }))
            })
            .collect();
        let picker = Picker::plain(
            "showcase-picker",
            &self.popovers,
            Status::ALL[self.picker_choice].name(),
        )
        .items(picker_items);

        let popover = Popover::new("showcase-popover", self.popovers.clone())
            .button(
                Button::new("showcase-popover-button")
                    .secondary()
                    .label("Profile"),
            )
            .menu(
                Menu::new("showcase-popover-menu")
                    .item(
                        MenuItem::new("showcase-popover-account", "Profile")
                            .icon("icons/user-round.svg"),
                    )
                    .item(MenuItem::separator("showcase-popover-sep"))
                    .item(
                        MenuItem::new("showcase-popover-settings", "Settings")
                            .icon("icons/settings.svg"),
                    )
                    .item(
                        MenuItem::new("showcase-popover-signout", "Sign Out")
                            .icon("icons/log-out.svg"),
                    ),
            );

        let entity = cx.entity();
        let dropdown = Dropdown::new(
            "showcase-dropdown",
            Button::new("showcase-dropdown-anchor")
                .secondary()
                .label("More")
                .trailing(icons::path("icons/chevron-down.svg"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dropdown_open = !this.dropdown_open;
                    cx.notify();
                })),
        )
        .open(self.dropdown_open)
        .on_close(move |_, cx| {
            entity.update(cx, |this, cx| {
                this.dropdown_open = false;
                cx.notify();
            });
        })
        .children([
            Button::new("showcase-dropdown-item-0")
                .ghost()
                .label("Overview")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dropdown_open = false;
                    cx.notify();
                })),
            Button::new("showcase-dropdown-item-1")
                .ghost()
                .label("Related")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dropdown_open = false;
                    cx.notify();
                })),
            Button::new("showcase-dropdown-item-2")
                .ghost()
                .label("Schedule")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dropdown_open = false;
                    cx.notify();
                })),
        ]);

        rows.push(row(
            vec![
                picker.into_any_element(),
                popover.into_any_element(),
                dropdown.into_any_element(),
            ],
            cx,
        ));

        let toasts = self.toasts.clone();
        let done = Button::new("showcase-toast-done")
            .secondary()
            .label("Done")
            .on_click(move |_, _, cx| {
                toasts.update(cx, |stack, cx| {
                    stack.push(
                        ToastRequest::new("Done")
                            .tint(cx.theme().status_success)
                            .icon(icons::path("icons/circle-check.svg"))
                            .action("Undo", {
                                let toasts = toasts.clone();
                                move |_, _, cx| {
                                    toasts.update(cx, |stack, cx| {
                                        stack.push(ToastRequest::new("Plain"), cx);
                                    });
                                }
                            }),
                        cx,
                    );
                });
            });
        let toasts = self.toasts.clone();
        let failed = Button::new("showcase-toast-failed")
            .secondary()
            .label("Failed")
            .on_click(move |_, _, cx| {
                toasts.update(cx, |stack, cx| {
                    stack.push(
                        ToastRequest::new("Failed")
                            .tint(cx.theme().status_error)
                            .icon(icons::path("icons/circle-alert.svg")),
                        cx,
                    );
                });
            });

        let loading = {
            let toasts = self.toasts.clone();
            Button::new("showcase-toast-loading")
                .secondary()
                .label("Loading")
                .on_click(move |_, _, cx| {
                    toasts.update(cx, |stack, cx| {
                        stack.push(ToastRequest::new("Loading").loading(), cx);
                    });
                })
        };
        rows.push(row(
            vec![
                self.toast_trigger("showcase-toast-plain", "Plain")
                    .into_any_element(),
                done.into_any_element(),
                self.toast_trigger("showcase-toast-info", "Info")
                    .tint(theme.status_info)
                    .into_any_element(),
                self.toast_trigger("showcase-toast-warning", "Warning")
                    .tint(theme.status_warning)
                    .into_any_element(),
                failed.into_any_element(),
                loading.into_any_element(),
                Button::new("showcase-toast-clear")
                    .ghost()
                    .label("Clear toasts")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toasts.update(cx, |stack, cx| stack.clear(cx));
                    }))
                    .into_any_element(),
            ],
            cx,
        ));

        rows.push(row(
            vec![
                div()
                    .id("showcase-tip-follow")
                    .aria_label("Hover or focus me")
                    .cursor_pointer()
                    .tip("A tooltip, perched below its owner.", Perch::Follow)
                    .bg(theme.secondary)
                    .rounded(theme.radius)
                    .h(theme.metrics.control)
                    .px(theme.metrics.pad)
                    .flex()
                    .items_center()
                    .child(Label::new("Hover or focus me"))
                    .into_any_element(),
                div()
                    .w(theme.metrics.poster * 1.5)
                    .min_w_0()
                    .text_size(theme.text(Text::Small))
                    .child(ClippedText::new(
                        "showcase-clipped",
                        "A tooltip, perched below its owner.",
                    ))
                    .into_any_element(),
            ],
            cx,
        ));

        section("Overlays", rows, cx)
    }

    /// Tabs: a tab bar with the reveal, the `Tabs` rail with the swapping content below it,
    /// and a segmented bar.
    fn tabs_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();

        let bar = TabBar::new("showcase-tabbar")
            .name("Tabs")
            .items(
                TAB_KEYS
                    .into_iter()
                    .enumerate()
                    .map(|(index, key)| {
                        Button::new(SharedString::from(format!("showcase-tab-{index}")))
                            .tab()
                            .label(key)
                            .selected(self.tab == index)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.tab = index;
                                cx.notify();
                            }))
                    })
                    .collect::<Vec<_>>(),
            )
            .reveal(Some(self.tab));

        let rail = Tabs::new().items(TAB_KEYS.iter().enumerate().map(|(index, key)| {
            Button::new(SharedString::from(format!("showcase-rail-{index}")))
                .tab()
                .label(*key)
                .selected(self.tab == index)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = index;
                    cx.notify();
                }))
        }));

        // `Tabs` is a fixed-height rail-list — one control-height row per item — so the
        // per-tab content lives outside it, in the panel below, which swaps on selection.
        // Each tab paints its own composition, so the swap is unmistakable.
        let content = {
            let index = self.tab;
            let panel = div()
                .w_full()
                .p(theme.metrics.pad)
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .flex()
                .flex_col()
                .gap(theme.metrics.pad / 2.)
                .fading(SharedString::from(format!("showcase-tab-content-{index}")))
                .child(Label::new(TAB_KEYS[index]).title())
                .child(
                    Label::new("Every component in every state, for visual inspection.")
                        .text_size(theme.text(Text::Small))
                        .text_color(theme.muted_foreground),
                );
            let body = match index {
                // Overview: one wide placeholder block.
                0 => div()
                    .h(theme.metrics.list_row)
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .into_any_element(),
                // Characters & Staff: a row of initials.
                1 => div()
                    .flex()
                    .items_center()
                    .gap(theme.metrics.pad / 2.)
                    .children((0..3).map(|n| {
                        Initials::new(
                            SharedString::from(format!("Cast {n}")),
                            theme.metrics.control,
                        )
                    }))
                    .into_any_element(),
                // Related: two posters.
                2 => div()
                    .flex()
                    .gap(theme.metrics.pad / 2.)
                    .children((0..2).map(|_| {
                        div()
                            .w(theme.metrics.poster)
                            .h(theme.metrics.poster * POSTER_RATIO)
                            .rounded(theme.radius)
                            .bg(theme.muted)
                    }))
                    .into_any_element(),
                // Activity: a short run of list rows.
                3 => div()
                    .flex()
                    .flex_col()
                    .gap(theme.metrics.pad / 4.)
                    .children((0..3).map(|_| {
                        div()
                            .h(theme.metrics.list_row)
                            .rounded(theme.radius)
                            .bg(theme.muted)
                    }))
                    .into_any_element(),
                // Schedule: skeleton lines still loading their entries.
                _ => div()
                    .flex()
                    .flex_col()
                    .gap(theme.metrics.pad / 4.)
                    .children((0..3).map(|_| Skeleton::new().h(theme.text(Text::Body)).w_full()))
                    .into_any_element(),
            };
            panel.child(body)
        };

        let segmented = TabBar::segmented(
            "showcase-tab-segmented",
            [(0usize, "Anime"), (1, "Manga")],
            self.segmented,
            cx.listener(move |this, option: &usize, _, cx| {
                this.segmented = *option;
                cx.notify();
            }),
        );

        let rows = vec![
            bar.into_any_element(),
            rail.into_any_element(),
            content.into_any_element(),
            row(vec![segmented.into_any_element()], cx),
        ];

        section("Tabs", rows, cx)
    }

    /// Scrolling: a fixed-height region with fade bands, its own scrollbar and the float
    /// back-to-top control, all over a middle-scroll surface.
    fn scroll_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();

        let demo_rows: Vec<AnyElement> = (0..DEMO_ROWS)
            .map(|index| {
                div()
                    .id(SharedString::from(format!("showcase-scroll-row-{index}")))
                    .aria_label(SharedString::from(format!("Row {index}")))
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(theme.metrics.list_row)
                    .px(theme.metrics.pad)
                    .rounded(theme.radius)
                    .when(index % 2 == 1, |row| row.bg(theme.muted))
                    .child(Label::new(SharedString::from(format!("Row {index}"))))
                    .into_any_element()
            })
            .collect();

        let demo = div()
            .relative()
            .w_full()
            .h(theme.metrics.banner_height * 2.)
            .middle_scroll(&self.demo_bar)
            .child(
                Scroller::new("showcase-scroll-demo", &self.demo_bar)
                    .h_full()
                    .fade_scrolled(theme.metrics.inset)
                    .fade_remaining(theme.metrics.inset)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(theme.metrics.pad / 2.)
                            .children(demo_rows),
                    ),
            )
            .children(return_top("showcase-return-top", &self.demo_bar, cx));

        let rows = vec![demo.into_any_element()];

        section("Scrolling", rows, cx)
    }

    /// Empty & error states: the vacancies, the notices, the skeletons and the initials.
    fn empty_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();

        let rows = vec![
            div()
                .flex()
                .flex_wrap()
                .gap(theme.metrics.pad)
                .child(
                    Vacancy::new("Nothing here yet")
                        .detail("Components without data show a vacancy, never a blank page.")
                        .icon(icons::path("icons/image-off.svg"))
                        .spoken("showcase-vacancy")
                        .action(
                            Button::new("showcase-vacancy-action")
                                .secondary()
                                .label("Explore anime")
                                .on_click(|_, _, cx| navigate(Destination::Home, cx)),
                        ),
                )
                .child(
                    Vacancy::new("Nothing here yet")
                        .compact()
                        .detail("Components without data show a vacancy, never a blank page.")
                        .spoken("showcase-vacancy-compact"),
                )
                .into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(theme.metrics.pad)
                .child(
                    Notice::new(
                        "Connection lost",
                        "Showing cached content until the connection returns.",
                    )
                    .spoken("showcase-notice"),
                )
                .child(
                    Notice::new(
                        "Something went wrong",
                        "The request could not be completed.",
                    )
                    .failed()
                    .icon(icons::path("icons/wifi-off.svg"))
                    .spoken("showcase-notice-failed"),
                )
                .child(
                    Notice::new(
                        "Connection lost",
                        "Showing cached content until the connection returns.",
                    )
                    .centered()
                    .spoken("showcase-notice-centered"),
                )
                .into_any_element(),
            row(
                vec![
                    Skeleton::new()
                        .h(theme.text(Text::Body))
                        .w(theme.metrics.poster)
                        .into_any_element(),
                    Skeleton::new()
                        .size(theme.metrics.poster)
                        .into_any_element(),
                    Skeleton::new()
                        .circle()
                        .size(theme.metrics.thumb)
                        .into_any_element(),
                    Initials::new(ui::APP_NAME, theme.metrics.control).into_any_element(),
                    Initials::new(ui::APP_NAME, theme.metrics.control)
                        .icon(icons::path("icons/user-round.svg"))
                        .into_any_element(),
                ],
                cx,
            ),
        ];

        section("Empty & error states", rows, cx)
    }

    /// Motion: the entrance replay, the cascade, the unfold, the press and the glow.
    fn motion_section(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = *cx.theme();

        let mut rows = Vec::new();

        let entrance = self.entrance;
        let hidden = match entrance {
            // Reduce motion lands the entrance at once: nothing hides and no frame is asked
            // for, as the workspace's transition does.
            Some(_) if cx.reduce_motion() => 0.,
            Some(entrance) => {
                if entrance.running() {
                    window.request_animation_frame();
                }
                entrance.hidden()
            }
            None => 0.,
        };
        rows.push(row(
            vec![
                Button::new("showcase-motion-replay")
                    .secondary()
                    .label("Replay entrance")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.entrance = Some(Entrance::start());
                        cx.notify();
                    })),
            ]
            .into_iter()
            .collect(),
            cx,
        ));
        rows.push(
            div()
                .relative()
                .w_full()
                .h(theme.metrics.banner_height / 2.)
                .rounded(theme.radius)
                .bg(theme.muted)
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .veiled(hidden)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(theme.metrics.pad / 2.)
                                .child(Label::new("Design System Showcase").title())
                                .child(
                                    Label::new(
                                        "Every component in every state, for visual inspection.",
                                    )
                                    .text_size(theme.text(Text::Small))
                                    .text_color(theme.muted_foreground),
                                ),
                        ),
                )
                .when(hidden > 0., |box_| {
                    box_.child(
                        div()
                            .absolute()
                            .inset_0()
                            .bg(theme.background)
                            .opacity(hidden),
                    )
                })
                .into_any_element(),
        );

        let keys: Vec<SharedString> = self
            .rows
            .iter()
            .map(|number| SharedString::from(format!("showcase-cascade-{number}")))
            .collect();
        self.cascade.show(keys);
        let cascade_rows: Vec<AnyElement> = self
            .rows
            .iter()
            .map(|number| {
                let key = format!("showcase-cascade-{number}");
                let level = self.cascade.level(&key, window, cx);
                Cascade::surface(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .h(theme.metrics.list_row)
                        .px(theme.metrics.pad)
                        .rounded(theme.radius)
                        .bg(theme.secondary)
                        .w_full()
                        .child(Label::new(SharedString::from(format!("Row {number}")))),
                    level,
                )
                .into_any_element()
            })
            .collect();
        rows.push(row(
            vec![
                Button::new("showcase-motion-add")
                    .secondary()
                    .label("Add row")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.rows.push(this.next_row);
                        this.next_row += 1;
                        cx.notify();
                    })),
                Button::new("showcase-motion-clear")
                    .ghost()
                    .label("Clear")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.rows.clear();
                        this.cascade.clear();
                        cx.notify();
                    })),
            ],
            cx,
        ));
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap(theme.metrics.pad / 2.)
                .w_full()
                .children(cascade_rows)
                .into_any_element(),
        );

        let unfold_body = self.unfold.wrap(
            div()
                .px(theme.metrics.pad)
                .py(theme.metrics.pad / 2.)
                .child(
                    div()
                        .max_w(theme.metrics.poster * 4.)
                        .text_size(theme.text(Text::Small))
                        .text_color(theme.muted_foreground)
                        .child("Collapsible text springs open and shut on a measured height, one frame behind, and stays still when motion is reduced."),
                ),
            !self.unfold_open,
            window,
            cx,
        );
        rows.push(row(
            vec![
                Button::new("showcase-motion-unfold")
                    .ghost()
                    .toggled(self.unfold_open)
                    .label("Toggle description")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.unfold_open = !this.unfold_open;
                        cx.notify();
                    })),
            ]
            .into_iter()
            .collect(),
            cx,
        ));
        rows.push(unfold_body.into_any_element());

        let press_id = ElementId::from("showcase-press");
        let glow_id = ElementId::from("showcase-glow");
        rows.push(row(
            vec![
                div()
                    .id(press_id.clone())
                    .pressing(&press_id, PRESS_SCALE, window, cx)
                    .bg(theme.secondary)
                    .rounded(theme.radius)
                    .h(theme.metrics.control)
                    .px(theme.metrics.pad)
                    .flex()
                    .items_center()
                    .child(Label::new("Hover or focus me"))
                    .into_any_element(),
                div()
                    .id(glow_id)
                    .bg(theme.secondary)
                    .glow(theme.table_hover, window, cx)
                    .rounded(theme.radius)
                    .h(theme.metrics.control)
                    .px(theme.metrics.pad)
                    .flex()
                    .items_center()
                    .child(Label::new("Hover or focus me"))
                    .into_any_element(),
            ],
            cx,
        ));

        let stillness = self.appearance.read(cx).stillness();
        let pace = self.appearance.read(cx).pace();
        rows.push(row(
            vec![
                Label::new("Motion").text_size(theme.text(Text::Small)),
                Label::new(stillness.label()).text_color(theme.muted_foreground),
                Label::new("Animation pace").text_size(theme.text(Text::Small)),
                Label::new(pace.label()).text_color(theme.muted_foreground),
            ],
            cx,
        ));

        section("Motion", rows, cx)
    }

    // -- Menus -------------------------------------------------------------

    /// The menus currently open, drawn over the page.
    fn menus(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut menus = Vec::new();
        if let Some((position, state)) = self.card_menu.clone() {
            menus.push(self.card_menu(position, state, cx));
        }
        if let Some((position, state)) = self.demo_menu.clone() {
            menus.push(self.demo_menu(position, state, cx));
        }
        if let Some((position, _)) = self.search_menu.clone() {
            menus.push(self.search_menu(position, cx));
        }
        menus
    }

    /// The media card's context menu.
    fn card_menu(
        &self,
        position: Point<Pixels>,
        state: SubmenuState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = "Frieren: Beyond Journey's End";
        let close = cx.listener(|this, _: &(), _, cx| {
            this.card_menu = None;
            cx.notify();
        });
        let status_items: Vec<MenuItem> = Status::ALL
            .into_iter()
            .enumerate()
            .map(|(index, status)| {
                let said = status.name();
                MenuItem::new(
                    SharedString::from(format!("showcase-card-status-{index}")),
                    said,
                )
                .checked(status == Status::Current)
                .on_click(cx.listener(move |this, _, _, cx| this.toast(said, cx)))
            })
            .collect();
        let menu = Menu::new("showcase-card-menu")
            .item(
                MenuItem::new("showcase-card-open", format!("Open {title}"))
                    .icon("icons/external-link.svg")
                    .on_click(cx.listener(|this, _, _, cx| this.toast("Plain", cx))),
            )
            .item(MenuItem::new("showcase-card-status", "More").submenu(
                Menu::new("showcase-card-menu-status").items(status_items),
                state,
            ))
            .item(
                MenuItem::new("showcase-card-score", "Score 92 · 2023")
                    .on_click(cx.listener(|this, _, _, cx| this.toast("Info", cx))),
            )
            .item(
                MenuItem::new("showcase-card-pin", "Pin")
                    .icon("icons/pin.svg")
                    .on_click(cx.listener(|this, _, _, cx| this.toast("Plain", cx))),
            )
            .item(MenuItem::separator("showcase-card-sep"))
            .item(
                MenuItem::new("showcase-card-external", "Open menu")
                    .icon("icons/external-link.svg")
                    .on_click(cx.listener(|this, _, _, cx| this.toast("Plain", cx))),
            );
        Popup::new(position, menu)
            .above()
            .on_close(close)
            .into_any_element()
    }

    /// The overlay section's menu demo, with every state an item can be in.
    fn demo_menu(
        &self,
        position: Point<Pixels>,
        state: SubmenuState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let close = cx.listener(|this, _: &(), _, cx| {
            this.demo_menu = None;
            cx.notify();
        });
        let submenu_items: Vec<MenuItem> = (0..RADIO_CHOICES)
            .map(|index| {
                let status = Status::ALL[index];
                let said = status.name();
                MenuItem::new(
                    SharedString::from(format!("showcase-demo-sub-{index}")),
                    said,
                )
                .checked(index == 0)
                .on_click(cx.listener(move |this, _, _, cx| this.toast(said, cx)))
            })
            .collect();
        let menu = Menu::new("showcase-menu")
            .item(
                MenuItem::new("showcase-demo-icon", "Open menu")
                    .icon("icons/external-link.svg")
                    .on_click(cx.listener(|this, _, _, cx| this.toast("Plain", cx))),
            )
            .item(MenuItem::new("showcase-demo-checked", "Accent").checked(true))
            .item(MenuItem::new("showcase-demo-selected", "Overview").selected(true))
            .item(MenuItem::new("showcase-demo-disabled", "Nothing here yet").disabled())
            .item(MenuItem::separator("showcase-demo-sep"))
            .item(
                MenuItem::new("showcase-demo-submenu", "More")
                    .submenu(Menu::new("showcase-menu-sub").items(submenu_items), state),
            );
        Popup::new(position, menu)
            .above()
            .on_close(close)
            .into_any_element()
    }

    /// The searchable menu demo, whose field filters its items while it is open.
    fn search_menu(&self, position: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let close = cx.listener(|this, _: &(), _, cx| {
            this.search_menu = None;
            cx.notify();
        });
        let items: Vec<MenuItem> = TAB_KEYS
            .into_iter()
            .enumerate()
            .map(|(index, key)| {
                let said = key;
                MenuItem::new(
                    SharedString::from(format!("showcase-search-item-{index}")),
                    said,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toast(said, cx)))
            })
            .collect();
        let menu = Menu::new("showcase-search-menu")
            .search(self.menu_search.clone())
            .items(items);
        Popup::new(position, menu)
            .above()
            .on_close(close)
            .into_any_element()
    }
}

/// A section: its name as a heading over a rule, and its rows under them.
fn section(name: &'static str, rows: Vec<AnyElement>, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .id(SharedString::from(format!("showcase-section-{name}")))
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .child(
            div()
                .id(SharedString::from(format!("showcase-heading-{name}")))
                .role(Role::Heading)
                .aria_label(name)
                .flex()
                .items_center()
                .gap(theme.metrics.pad)
                .child(Label::new(name).eyebrow().font_weight(FontWeight::MEDIUM))
                .child(Separator::horizontal().flex_1()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(theme.metrics.pad * 2.)
                .pt(theme.metrics.pad)
                .children(rows),
        )
        .into_any_element()
}

/// One wrapped row of a section's content.
fn row<E: IntoElement>(items: Vec<E>, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(cx.theme().metrics.pad)
        .children(items)
        .into_any_element()
}

impl Render for ShowcaseView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let page = Chrome::page(window, cx);

        let sections = vec![
            self.theme_section(cx),
            self.typography_section(cx),
            self.buttons_section(cx),
            self.inputs_section(cx),
            self.selection_section(cx),
            self.cards_section(cx),
            self.overlays_section(cx),
            self.tabs_section(cx),
            self.scroll_section(cx),
            self.empty_section(cx),
            self.motion_section(window, cx),
        ];

        let menus = self.menus(cx);

        div()
            .id("showcase-root")
            .role(Role::Main)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .text_color(theme.foreground)
            .child(
                Scroller::new("showcase", &self.scrollbar)
                    .size_full()
                    .fade_scrolled(theme.metrics.inset)
                    .fade_remaining(theme.metrics.inset)
                    .child(
                        div().flex().flex_col().items_center().w_full().child(
                            div()
                                .w(page)
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .px(theme.metrics.inset)
                                .pt(theme.metrics.pad)
                                .pb(theme.metrics.pad * 3.)
                                .child(PageHeader::new("Design System Showcase").detail(
                                    "Every component in every state, for visual inspection.",
                                ))
                                .children(sections),
                        ),
                    ),
            )
            .children(menus)
    }
}
