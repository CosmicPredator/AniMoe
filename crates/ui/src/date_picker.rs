//! A date picker: a button that shows the date it holds and, when pressed, a month calendar to
//! pick a day from. A date may be partial, a year or a year and a month, as AniList stores
//! them. The button shows a partial date as it is, and a day picked from the calendar replaces
//! it with a complete one. Clear empties the picker.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui::prelude::*;
use gpui::{AnyElement, Context, Render, SharedString, Window, div};

use crate::button::Button;
use crate::icon_button::IconButton;
use crate::menu::{Menu, MenuItem, TRIGGER_GAP};
use crate::metrics::Text;
use crate::popover::{Popover, Popovers};
use crate::theme::ActiveTheme as _;

/// A date as AniList keeps it: any part may be unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: Option<i32>,
    pub month: Option<u8>,
    pub day: Option<u8>,
}

impl Date {
    /// A complete date, as a picked day makes it.
    pub fn new(year: i32, month: u8, day: u8) -> Self {
        Self {
            year: Some(year),
            month: Some(month),
            day: Some(day),
        }
    }

    fn is(self, year: i32, month: u8, day: u8) -> bool {
        self == Self::new(year, month, day)
    }
}

/// The short English month names, `Jan` through `Dec`.
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
/// The short English weekday names, Sunday first, as the header row shows them.
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// The text a date shows as: the full date, the month and year, or the year, whichever parts
/// are known. `None` when the date has no year and no month to show.
pub fn label(date: Date) -> Option<SharedString> {
    match (date.year, date.month, date.day) {
        (Some(year), Some(month), Some(day)) => Some(SharedString::from(format!(
            "{} {day}, {year}",
            month_name(month)
        ))),
        (Some(year), Some(month), None) => Some(month_year(year, month)),
        (Some(year), None, _) => Some(SharedString::from(year.to_string())),
        (None, Some(month), _) => Some(month_name(month)),
        (None, None, _) => None,
    }
}

/// The short English month name, `Jan` through `Dec`.
fn month_name(month: u8) -> SharedString {
    SharedString::from(MONTHS[usize::from(month).clamp(1, 12) - 1])
}

fn month_year(year: i32, month: u8) -> SharedString {
    SharedString::from(format!("{} {year}", month_name(month)))
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The civil date `days` since 1970-01-01 falls on (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    let (next_year, next_month) = match month {
        12 => (year + 1, 1),
        _ => (year, month + 1),
    };
    days_from_civil(next_year, next_month, 1) - days_from_civil(year, month, 1)
}

/// Today's date as `(year, month, day)`, in UTC like the rest of the app's clock readings.
fn today() -> (i32, u8, u8) {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default();
    let (year, month, day) = civil_from_days((seconds / 86_400) as i64);
    (year as i32, month as u8, day as u8)
}

/// The month the calendar opens on for `value`: the value's own year and month when it has them,
/// the current month of the current year otherwise.
fn follows(value: Option<Date>, today: (i32, u8, u8)) -> (i32, u8) {
    let (today_year, today_month, _) = today;
    let year = value.and_then(|date| date.year).unwrap_or(today_year);
    let fallback = match year == today_year {
        true => today_month,
        false => 1,
    };
    let month = value.and_then(|date| date.month).unwrap_or(fallback);
    (year, month)
}

/// A date picker entity. Its popover shares `popovers` with the other popovers of its screen,
/// so opening one closes the others.
pub struct DatePicker {
    key: &'static str,
    popovers: Popovers,
    value: Option<Date>,
    /// The month the calendar shows as the reader moved it, `None` while it follows the value.
    shown: Option<(i32, u8)>,
}

impl DatePicker {
    pub fn new(key: &'static str, popovers: Popovers, value: Option<Date>) -> Self {
        Self {
            key,
            popovers,
            value,
            shown: None,
        }
    }

    pub fn value(&self) -> Option<Date> {
        self.value
    }

    /// Replaces the picker's value from the owner, for a dialog reopening on
    /// a stored draft. Equal values are left untouched.
    pub fn set_value(&mut self, value: Option<Date>, cx: &mut Context<Self>) {
        if self.value == value {
            return;
        }
        self.value = value;
        self.shown = None;
        self.popovers.close();
        cx.notify();
    }

    /// Empties the picker.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.value = None;
        self.shown = None;
        self.popovers.close();
        cx.refresh_windows();
        cx.notify();
    }

    fn pick(&mut self, year: i32, month: u8, day: u8, cx: &mut Context<Self>) {
        self.value = Some(Date::new(year, month, day));
        self.shown = None;
        self.popovers.close();
        cx.refresh_windows();
        cx.notify();
    }

    /// Moves the calendar by `months`, leaving the value as it is.
    fn shift(&mut self, months: i32, cx: &mut Context<Self>) {
        let (year, month) = self.shown.unwrap_or_else(|| follows(self.value, today()));
        let index = i64::from(year) * 12 + i64::from(month) - 1 + i64::from(months);
        let shown = (index.div_euclid(12) as i32, index.rem_euclid(12) as u8 + 1);
        self.shown = Some(shown);
        cx.notify();
    }

    fn calendar(
        &self,
        year: i32,
        month: u8,
        today: (i32, u8, u8),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = *cx.theme();
        let cell = match crate::layout::compact_app(cx) {
            true => crate::layout::TOUCH,
            false => theme.metrics.control,
        };
        let first = days_from_civil(i64::from(year), i64::from(month), 1);
        let leading = (first + 4).rem_euclid(7) as usize;
        let days = days_in_month(i64::from(year), i64::from(month)) as u8;
        let key = self.key;

        let mut slots: Vec<Option<u8>> = vec![None; leading];
        slots.extend((1..=days).map(Some));
        slots.resize(slots.len().next_multiple_of(7), None);
        let mut rows: Vec<AnyElement> = Vec::new();
        for week in slots.chunks(7) {
            let mut cells: Vec<AnyElement> = Vec::with_capacity(7);
            for slot in week {
                cells.push(match *slot {
                    Some(day) => self.day(year, month, day, today, cell, cx),
                    None => blank(cell),
                });
            }
            rows.push(div().flex().children(cells).into_any_element());
        }

        let weekdays = div().flex().children((1..=7).map(|index| {
            div()
                .w(cell)
                .flex()
                .justify_center()
                .text_size(theme.text(Text::Small))
                .text_color(theme.muted_foreground)
                .child(WEEKDAYS[index - 1])
        }));

        let value = self.value;
        let clear = value.map(|_| {
            Button::new(SharedString::from(format!("{key}-clear")))
                .label("Clear")
                .ghost()
                .small()
                .on_click(cx.listener(|this, _, _, cx| this.clear(cx)))
        });

        div()
            .flex()
            .flex_col()
            .gap(theme.metrics.pad)
            .p(theme.metrics.pad)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        IconButton::new(
                            SharedString::from(format!("{key}-previous")),
                            icons::path("icons/chevron-left.svg"),
                        )
                        .small()
                        .ghost()
                        .tooltip("Previous month")
                        .on_click(cx.listener(|this, _, _, cx| this.shift(-1, cx))),
                    )
                    .child(
                        div()
                            .text_size(theme.text(Text::Body))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(month_year(year, month)),
                    )
                    .child(
                        IconButton::new(
                            SharedString::from(format!("{key}-next")),
                            icons::path("icons/chevron-right.svg"),
                        )
                        .small()
                        .ghost()
                        .tooltip("Next month")
                        .on_click(cx.listener(|this, _, _, cx| this.shift(1, cx))),
                    ),
            )
            .child(weekdays)
            .children(rows)
            .when_some(clear, |this, clear| {
                this.child(div().flex().justify_end().child(clear))
            })
            .into_any_element()
    }

    fn day(
        &self,
        year: i32,
        month: u8,
        day: u8,
        today: (i32, u8, u8),
        cell: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = *cx.theme();
        let selected = self.value.is_some_and(|value| value.is(year, month, day));
        let (today_year, today_month, today_day) = today;
        let is_today = (year, month, day) == (today_year, today_month, today_day);
        div()
            .id(SharedString::from(format!("{}-day-{day}", self.key)))
            .w(cell)
            .h(cell)
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme.radius)
            .text_size(theme.text(Text::Body))
            .cursor_pointer()
            .when(selected, |this| {
                this.bg(theme.primary).text_color(theme.primary_foreground)
            })
            .when(!selected, |this| {
                this.text_color(theme.foreground)
                    .hover(|this| this.bg(theme.secondary_hover))
            })
            .when(is_today && !selected, |this| {
                this.border_1().border_color(theme.primary)
            })
            .on_click(cx.listener(move |this, _, _, cx| this.pick(year, month, day, cx)))
            .child(day.to_string())
            .into_any_element()
    }
}

fn blank(cell: gpui::Pixels) -> AnyElement {
    div().w(cell).h(cell).into_any_element()
}

impl Render for DatePicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let today = today();
        let (year, month) = self.shown.unwrap_or_else(|| follows(self.value, today));
        let text = self
            .value
            .and_then(label)
            .unwrap_or_else(|| "Select a date".into());
        let button = Button::new(SharedString::from(format!("{}-trigger", self.key)))
            .label(text)
            .trailing("icons/chevron-down.svg")
            .outline();

        let calendar = self.calendar(year, month, today, cx);
        let content = MenuItem::new(
            SharedString::from(format!("{}-month", self.key)),
            month_year(year, month),
        )
        .content(calendar);
        let menu = Menu::new(SharedString::from(format!("{}-calendar", self.key)))
            .w(theme.metrics.control * 7. + theme.metrics.pad * 4.)
            .item(content)
            .left_0()
            .top(theme.metrics.control + TRIGGER_GAP);

        let entity = cx.entity();
        Popover::new(self.key, self.popovers.clone())
            .button(button)
            .menu(menu)
            .on_open(move |_, _, cx| entity.update(cx, |picker, _| picker.shown = None))
    }
}
