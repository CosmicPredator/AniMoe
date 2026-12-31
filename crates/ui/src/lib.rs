//! The design system of AniMoe: tokens and components for an anime and manga
//! library. The crate surface is the frozen contract the other crates code
//! against; see `docs/architecture.md`.

/// The product's user-facing name — the single source for every surface that
/// names the app (window title, page chrome, About). Crate/package ids stay
/// independent; see `crates/app` for the lowercase `APP_ID`.
pub const APP_NAME: &str = "AniMoe";

mod arrow_ring;
mod artwork;
mod badge;
mod button;
mod card;
pub mod chart;
mod checkbox;
mod controls;
pub mod date_picker;
mod deck;
mod dropdown;
pub mod form;
mod glass;
mod glide;
mod hint;
mod hold;
mod icon_button;
pub mod input;
mod kbd;
mod label;
mod layout;
mod linger;
mod long_press;
pub mod markdown;
pub mod menu;
mod metrics;
mod modal;
pub mod motion;
mod multi_select;
mod notice;
mod palette;
mod picker;
mod popover;
mod popup;
mod progress;
mod radio;
mod range_slider;
mod scrollbar;
mod scroller;
mod separator;
mod shield;
mod skeleton;
mod spinner;
mod switch;
mod table;
mod tabs;
mod theme;
mod themed;
mod time;
mod toast;
mod tooltip;
mod traffic_light_controls;
mod unfold;
mod vacancy;
mod veil;

pub use arrow_ring::ArrowRing;
pub use artwork::{Artwork, Avatar};
pub use badge::Badge;
pub use button::Side; // local enum defined in button.rs
pub use button::{Button, SMALL_INSET};
pub use card::{CARD_GROUP, Card};
pub use chart::{
    BarChart, ChartClick, ChartDatum, DonutChart, LineChart, RankedBar, RankedBars, series_palette,
};
pub use checkbox::Checkbox;
pub use controls::WindowControls;
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub use controls::WindowFrame;
pub use date_picker::{Date, DatePicker};
pub use deck::Deck;
pub use dropdown::Dropdown;
pub use form::{FORM_CONTEXT, Field, Form, NextField, PreviousField, Submit, step_focus};
pub use glass::{BAR_FILL, GLASS_BLUR, GLASS_FILL, Glass, blurring, pane_fill, popover_fill};
pub use glide::{Glide, ScrollPosition, scrolling};
pub use hint::Hint;
pub use hold::{Held, Hold, held};
pub use icon_button::IconButton;
pub use input::{
    Backspace, BackspaceToStart, BackspaceWord, Copy, Cut, Delete, DeleteToEnd, DeleteWord,
    Dismiss, End, FieldMarks, FocusAfterFrame, FocusFallback, Home, INPUT_CONTEXT, Input, Left,
    Paste, Right, SelectAll, SelectEnd, SelectHome, SelectLeft, SelectRight, SelectWordLeft,
    SelectWordRight, ShowCharacterPalette, Space, TextArea, WordLeft, WordRight,
    refresh_primary_paste, single_line,
};
pub use kbd::Kbd;
pub use label::{Faint, Label, SpokenLabel, Tails};
pub use layout::{
    ALWAYS, COMPACT_WIDTH, GRAND, MIN_CONTENT, ROOMY, Room, SNUG, Steady, TOUCH, VAST, WIDE,
    compact, compact_app, compact_width, publish_compact,
};
pub use linger::{Linger, lingers};
// `long_press.rs` owns only `pub(crate) LongPress`; it exports no `Held`, so there is no
// collision with `hold::Held` and no rename line is needed.
pub use menu::{
    MENU_CONTEXT, Menu, MenuItem, MenuPress, MenuSearch, SelectNext, SelectPrevious, SubmenuState,
};
pub use metrics::{
    BANNER_RATIO, LEADING, MAX_SCALE, MIN_SCALE, Metrics, POSTER_RATIO, Rounding, RowSize,
    SCALE_STEP, Text, snapped, text_width, tucked,
};
pub use modal::{Modal, ModalFocus, corners};
pub use motion::{
    Entrance, Fading, Glow, Glowed, Glowing, HoverFade, Motion, Motioned, PRESS_SCALE,
    PRESS_SCALE_CARD, Pace, Pressing, Rising, Springs, Sprung, Stillness, Veiled, css_ease,
    css_ease_out, dim_span, ease_in_out_cubic, ease_in_out_expo, ease_out_cubic, ease_out_expo,
    ease_out_quad, entrance_span, glow_fill, mix, paced, smoothstep, spring,
};
pub use multi_select::{MultiOption, MultiSelect, summary};
pub use notice::Notice;
pub use palette::CoverPalette;
pub use picker::Picker;
pub use popover::{Popover, Popovers};
pub use popup::Popup;
pub use progress::ProgressBar;
pub use radio::Radio;
pub use range_slider::RangeSlider;

pub use scrollbar::{MiddleScroll, Scrollbar, scrolled};
pub use scroller::{MiddleScrolling, Scroller, perch_room, perched, return_to, return_top};
pub use separator::Separator;
pub use shield::Shield;
pub use skeleton::{Initials, Skeleton};
pub use spinner::{Spin, Spinner};
pub use switch::Switch;
// `SelectNext`/`SelectPrevious` already name the menu's actions at the crate root (the `input`
// crate binds them), so the table's actions of the same name land under a table-prefixed alias.
pub use table::{
    Activate, Cell, ColumnSpec, Deselect, Layout, PageDown, PageUp, Pending, ROW_GROUP, Remove,
    STACKED_LEADING, SelectAllRows, SelectFirst, SelectLast, SelectNext as TableSelectNext,
    SelectPrevious as TableSelectPrevious, Sort, SortAxis, Sorting, TABLE_CONTEXT, Table,
    TableDelegate, TableEvent, TableSource, TableState, Toggle, Viewport, Width, rank, table,
};
pub use tabs::{TabBar, Tabs};
pub use theme::{
    ACCENT, ActiveTheme, BACKDROP_TRANSPARENCY, COMPOSITOR_OPACITY, CoverFill, FONT_FAMILY, Look,
    MAX_FONT, MAX_TRANSPARENCY, MIN_FONT, Theme, ThemeKind, ThemeOverrides, WindowBlur, backdrop,
    contrast, font_family, set_font_family,
};
pub use themed::Themed;
pub use time::tabular;
pub use toast::Toast;
pub use tooltip::{ClippedText, Perch, Tipped, Tooltip};
pub use traffic_light_controls::TrafficLightControls;
pub use unfold::{Cascade, Unfold};
pub use vacancy::Vacancy;
pub use veil::{VeilEdge, VeilRamp, effects, veil};
