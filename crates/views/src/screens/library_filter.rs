//! The Library's filter control: the header button with the count of criteria
//! in force, the dialog that edits a draft of the offline filters, and the
//! vacancy a filter that matches nothing shows. The filter itself lives in
//! `state`; the screen holds the draft, and this file lays it out and writes
//! each choice to it.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, FontWeight, SharedString, Window,
    div,
};
use icons::path;
use state::{
    COUNTRIES, FORMATS, MEDIA_STATUSES, MediaFormat, MediaSeason, MediaStatus, ProgressState,
    SCORE_STEP, SEASONS, toggle_in,
};
use state::{FilterOptions, Flag, Library, LibraryFilter};
use ui::{
    ActiveTheme as _, Badge, Button, Checkbox, Label, Modal, MultiOption, MultiSelect, Popovers,
    RangeSlider, Text, Vacancy, summary, tabular,
};

use super::library::LibraryView;

/// How many covers wide the filter dialog is. It is wider than the editor, so
/// the chip rows wrap into fewer lines.
const WIDTH: f32 = 3.75;

/// The header control: a labelled trigger that shows how many criteria are in
/// force as a badge, and opens the filter dialog.
pub(super) fn control(
    library: &Entity<Library>,
    open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Button {
    let active = library.read(cx).filter().active_count();
    let mut button = Button::new("library-filter-button")
        .small()
        .outline()
        .icon(path("icons/funnel.svg"))
        .label("Filters")
        .selected(active > 0)
        .on_click(open);
    if active > 0 {
        button = button.aside(Badge::text(active.to_string()));
    }
    button
}

/// The vacancy for a status whose entries all fall outside the search and/or
/// the filter, with the action that clears whichever is narrowing the list.
pub(super) fn no_matches(library: &Entity<Library>, name: SharedString, cx: &App) -> AnyElement {
    let (search, filters) = {
        let library = library.read(cx);
        (
            library.search().trim().to_owned(),
            library.filter().active_count() > 0,
        )
    };
    let searching = !search.is_empty();
    let library = library.clone();
    let (title, detail, icon, spoken, action_label, action_id) = match (searching, filters) {
        (true, true) => (
            format!("Nothing in {name} matches your search and filters"),
            format!("Change or clear the search and filters to see more of {name}."),
            "icons/search.svg",
            "library-search-filter-vacancy",
            "Clear search and filters",
            "library-search-filter-clear-all",
        ),
        (true, false) => (
            format!("Nothing in {name} matches '{search}'"),
            format!("Try a different search or clear it to see more of {name}."),
            "icons/search.svg",
            "library-search-vacancy",
            "Clear search",
            "library-search-clear-all",
        ),
        (false, _) => (
            format!("Nothing in {name} matches these filters"),
            format!("Change or clear the filters to see more of {name}."),
            "icons/funnel.svg",
            "library-filter-vacancy",
            "Clear filters",
            "library-filter-clear-all",
        ),
    };
    let clear = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
        library.update(cx, |library, cx| {
            if searching {
                library.set_search(String::new(), cx);
            }
            if filters {
                library.set_filter(LibraryFilter::default(), cx);
            }
        });
    };
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .child(
            Vacancy::new(title)
                .detail(detail)
                .icon(path(icon))
                .spoken(spoken)
                .action(
                    Button::new(action_id)
                        .secondary()
                        .label(action_label)
                        .on_click(clear),
                ),
        )
        .into_any_element()
}

/// The filter dialog over the page. It edits a draft of the filter, which the
/// screen applies on Apply and discards on Cancel, Escape, the backdrop or
/// navigation. Every control writes to the draft through the screen, so the
/// dialog redraws from the draft alone. The multi-selects share the screen's
/// popover group, so one open combo closes the others.
pub(super) fn dialog(
    draft: &LibraryFilter,
    options: &FilterOptions,
    focus: &FocusHandle,
    popovers: &Popovers,
    cx: &mut Context<LibraryView>,
) -> Modal {
    let theme = *cx.theme();
    let active = draft.active_count();
    let detail = match active {
        0 => "No filters set".into(),
        count => SharedString::from(format!("{count} active")),
    };

    // The media fields the collection answers with, as searchable combos in
    // two columns; a group with no choices to offer shows nothing.
    let mut media = vec![
        group(
            "Format",
            combo(
                "library-filter-format",
                "Format",
                FORMATS
                    .into_iter()
                    .map(|format| (format, format_label(format))),
                &draft.formats,
                |f| &mut f.formats,
                popovers,
                cx,
            ),
            cx,
        ),
        group(
            "Media status",
            combo(
                "library-filter-status",
                "Media status",
                MEDIA_STATUSES
                    .into_iter()
                    .map(|status| (status, status_label(status))),
                &draft.statuses,
                |f| &mut f.statuses,
                popovers,
                cx,
            ),
            cx,
        ),
    ];
    if !options.genres.is_empty() {
        media.push(group(
            "Genre",
            combo(
                "library-filter-genre",
                "Genre",
                options
                    .genres
                    .iter()
                    .map(|genre| (genre.clone(), SharedString::from(genre.clone()))),
                &draft.genres,
                |f| &mut f.genres,
                popovers,
                cx,
            ),
            cx,
        ));
    }
    if !options.tags.is_empty() {
        media.push(group(
            "Tags",
            combo(
                "library-filter-tags",
                "Tags",
                options
                    .tags
                    .iter()
                    .map(|tag| (tag.clone(), SharedString::from(tag.clone()))),
                &draft.tags,
                |f| &mut f.tags,
                popovers,
                cx,
            ),
            cx,
        ));
    }

    let mut title_groups = vec![
        columns(media, cx),
        columns(
            vec![
                group(
                    "Country",
                    combo(
                        "library-filter-country",
                        "Country",
                        COUNTRIES
                            .into_iter()
                            .map(|code| (code.to_owned(), country_label(code))),
                        &draft.countries,
                        |f| &mut f.countries,
                        popovers,
                        cx,
                    ),
                    cx,
                ),
                group(
                    "Season",
                    chips(
                        "library-filter-season",
                        SEASONS
                            .into_iter()
                            .map(|season| (season, season_label(season))),
                        &draft.seasons,
                        |f| &mut f.seasons,
                        cx,
                    ),
                    cx,
                ),
            ],
            cx,
        ),
    ];
    if !options.years.is_empty() {
        title_groups.push(group("Year", years(draft, options, cx), cx));
    }
    let titles = section("Titles", title_groups, cx);

    let mut list_row = Vec::new();
    if !options.custom_lists.is_empty() {
        list_row.push(group(
            "Custom list",
            checks(
                "library-filter-custom-list",
                2,
                options
                    .custom_lists
                    .iter()
                    .map(|name| (name.clone(), SharedString::from(name.clone()))),
                &draft.custom_lists,
                |f| &mut f.custom_lists,
                cx,
            ),
            cx,
        ));
    }
    list_row.push(group(
        "Progress",
        chips(
            "library-filter-progress",
            ProgressState::ALL
                .into_iter()
                .map(|progress| (progress, progress_label(progress))),
            &draft.progress,
            |f| &mut f.progress,
            cx,
        ),
        cx,
    ));
    let lists = section(
        "Your list",
        vec![columns(list_row, cx), group("Score", score(draft, cx), cx)],
        cx,
    );

    let privacy = section(
        "Privacy",
        vec![columns(
            vec![
                group(
                    "Private",
                    flags(
                        "library-filter-private",
                        draft.private,
                        |f, flag| f.private = flag,
                        cx,
                    ),
                    cx,
                ),
                group(
                    "Hidden from status lists",
                    flags(
                        "library-filter-hidden",
                        draft.hidden,
                        |f, flag| f.hidden = flag,
                        cx,
                    ),
                    cx,
                ),
            ],
            cx,
        )],
        cx,
    );

    let clear = edit(cx, |f| *f = LibraryFilter::default());
    let cancel = cx.listener(|this, _: &ClickEvent, window, cx| this.close_filter(window, cx));
    let apply = cx.listener(|this, _: &ClickEvent, window, cx| this.apply_filter(window, cx));
    let dismiss = cx.listener(|this, _: &(), window, cx| this.close_filter(window, cx));
    let submit = cx.listener(|this, _: &(), window, cx| this.apply_filter(window, cx));

    Modal::new("library-filter", "Filters")
        .detail(detail)
        .w(theme.metrics.poster * WIDTH)
        .child(titles)
        .child(lists)
        .child(privacy)
        .aside(
            Button::new("library-filter-clear")
                .ghost()
                .label("Clear all")
                .disabled(active == 0)
                .on_click(clear),
        )
        .action(
            Button::new("library-filter-cancel")
                .ghost()
                .label("Cancel")
                .on_click(cancel),
        )
        .action(
            Button::new("library-filter-apply")
                .primary()
                .label("Apply")
                .on_click(apply),
        )
        .close_button()
        .focus(focus)
        .on_dismiss(dismiss)
        .on_submit(submit)
}

/// A click handler that edits the filter draft through the screen, which
/// redraws the dialog.
fn edit(
    cx: &mut Context<LibraryView>,
    change: impl Fn(&mut LibraryFilter) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, _: &ClickEvent, _, cx| this.edit_filter(&change, cx))
}

/// A dialog section: its title in body type over the groups it holds.
pub(crate) fn section(
    title: impl Into<SharedString>,
    groups: Vec<AnyElement>,
    cx: &App,
) -> AnyElement {
    let title = title.into();
    let theme = *cx.theme();
    let body = theme.text(Text::Body);
    div()
        .flex()
        .flex_col()
        .gap(theme.metrics.pad * 1.5)
        .child(
            div()
                .text_size(body)
                .line_height(body)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(title),
        )
        .children(groups)
        .into_any_element()
}

/// A group within a section: its name in small faint type over its control.
pub(crate) fn group(
    label: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_col()
        .gap(theme.metrics.pad / 2.)
        .child(Label::new(label).eyebrow())
        .child(control)
        .into_any_element()
}

/// Two groups (or two pairs of them) side by side, in the dialog's
/// two-column rhythm.
pub(crate) fn columns(groups: Vec<AnyElement>, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .grid()
        .grid_cols(match ui::compact_app(cx) {
            true => 1,
            false => 2,
        })
        .gap(theme.metrics.pad)
        .children(groups)
        .into_any_element()
}

/// A multi-select combobox for one filter group: the choices `all` offers, the
/// draft's `chosen` among them checked, and a clear row that empties the
/// group. Values within a group still mean OR.
fn combo<T: Clone + PartialEq + 'static>(
    id: &'static str,
    label: impl Into<SharedString>,
    all: impl IntoIterator<Item = (T, SharedString)>,
    chosen: &[T],
    field: fn(&mut LibraryFilter) -> &mut Vec<T>,
    popovers: &Popovers,
    cx: &mut Context<LibraryView>,
) -> MultiSelect {
    let all: Vec<(T, SharedString)> = all.into_iter().collect();
    let said = match chosen.first() {
        Some(first) => summary(
            chosen.len(),
            all.iter()
                .find(|(value, _)| value == first)
                .map(|(_, said)| said.clone()),
        ),
        None => summary(0, None),
    };
    let options = all.into_iter().map(|(value, said)| {
        let on = chosen.contains(&value);
        MultiOption::new(
            said,
            on,
            Some(std::rc::Rc::new(edit(cx, move |f| {
                toggle_in(field(f), value.clone())
            }))),
        )
    });
    MultiSelect::new(id, popovers, label, said)
        .options(options)
        .clear("Clear", edit(cx, move |f| field(f).clear()))
}

/// The season-year range: a two-thumb slider over the years the loaded
/// collection spans, whole years only, with the range's ends as numbers at
/// the slider's sides. Empty ends mean no bound.
fn years(
    draft: &LibraryFilter,
    options: &FilterOptions,
    cx: &mut Context<LibraryView>,
) -> AnyElement {
    let Some(max) = options.years.first().copied() else {
        return div().into_any_element();
    };
    let Some(min) = options.years.last().copied() else {
        return div().into_any_element();
    };
    let weak = cx.entity().downgrade();
    let change =
        move |lo: Option<i32>, hi: Option<i32>, _: &mut gpui::Window, cx: &mut gpui::App| {
            let Some(view) = weak.upgrade() else {
                return;
            };
            view.update(cx, |view, cx| {
                view.edit_filter(
                    move |f| {
                        f.year_min = lo;
                        f.year_max = hi;
                    },
                    cx,
                );
            });
        };
    range_row(
        "library-filter-year",
        "Year",
        draft.year_min,
        draft.year_max,
        min,
        max,
        1,
        change,
        cx,
    )
}

/// The score range: a two-thumb slider over the raw 0–100 score in steps of
/// [`SCORE_STEP`], with the range's ends as numbers at the slider's sides.
/// Empty ends mean any score; a set end excludes unscored entries.
fn score(draft: &LibraryFilter, cx: &mut Context<LibraryView>) -> AnyElement {
    let weak = cx.entity().downgrade();
    let change =
        move |lo: Option<i32>, hi: Option<i32>, _: &mut gpui::Window, cx: &mut gpui::App| {
            let Some(view) = weak.upgrade() else {
                return;
            };
            view.update(cx, |view, cx| {
                view.edit_filter(
                    move |f| {
                        f.score_min = lo.map(|value| value.max(0) as u32);
                        f.score_max = hi.map(|value| value.max(0) as u32);
                    },
                    cx,
                );
            });
        };
    range_row(
        "library-filter-score",
        "Score",
        draft.score_min.map(|value| value as i32),
        draft.score_max.map(|value| value as i32),
        0,
        100,
        SCORE_STEP as i32,
        change,
        cx,
    )
}

/// A slider row for an inclusive range: the start number left of the slider,
/// the end number right of it. An open end shows its own limit in muted type,
/// so the full range reads honestly.
#[allow(clippy::too_many_arguments)]
pub(crate) fn range_row(
    id: &'static str,
    label: impl Into<SharedString>,
    lo: Option<i32>,
    hi: Option<i32>,
    min: i32,
    max: i32,
    stride: i32,
    change: impl Fn(Option<i32>, Option<i32>, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .items_center()
        .gap(theme.metrics.pad)
        .child(end_number(lo, min, true, cx))
        .child(
            RangeSlider::new(id, lo, hi, min, max)
                .step(stride)
                .name(label)
                .on_change(change),
        )
        .child(end_number(hi, max, false, cx))
        .into_any_element()
}

/// One end's number beside a slider: the bound's value, or the open end's own
/// limit in muted type. `left` hugs the slider from the left, `!left` from the
/// right.
pub(crate) fn end_number(said: Option<i32>, open: i32, left: bool, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let (text, colour) = match said {
        Some(value) => (SharedString::from(value.to_string()), theme.foreground),
        None => (SharedString::from(open.to_string()), theme.muted_foreground),
    };
    div()
        .flex_none()
        .min_w(theme.metrics.control * 1.5)
        .flex()
        .when(left, |this| this.justify_end())
        .when(!left, |this| this.justify_start())
        .font_features(tabular())
        .text_color(colour)
        .child(text)
        .into_any_element()
}

/// A row of toggle chips, one per option, that wraps as it grows. A chip
/// takes its choice in and out of the field it names.
fn chips<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: impl IntoIterator<Item = (T, SharedString)>,
    chosen: &[T],
    field: fn(&mut LibraryFilter) -> &mut Vec<T>,
    cx: &mut Context<LibraryView>,
) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_wrap()
        .gap(theme.metrics.pad / 2.)
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (value, label))| {
                    let on = chosen.contains(&value);
                    let chip = Button::new((id, index)).small().toggled(on).label(label);
                    let chip = match on {
                        true => chip.primary(),
                        false => chip.outline(),
                    };
                    chip.on_click(edit(cx, move |f| toggle_in(field(f), value)))
                }),
        )
        .into_any_element()
}

/// A grid of checkboxes, one per option, in `columns` columns.
fn checks<T: Clone + PartialEq + 'static>(
    id: &'static str,
    columns: u16,
    options: impl IntoIterator<Item = (T, SharedString)>,
    chosen: &[T],
    field: fn(&mut LibraryFilter) -> &mut Vec<T>,
    cx: &mut Context<LibraryView>,
) -> AnyElement {
    let theme = *cx.theme();
    div()
        .grid()
        .grid_cols(columns)
        .gap(theme.metrics.pad)
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (value, label))| {
                    let on = chosen.contains(&value);
                    Checkbox::new((id, index), on)
                        .label(label)
                        .on_click(edit(cx, move |f| toggle_in(field(f), value.clone())))
                }),
        )
        .into_any_element()
}

/// A flag as three chips, one chosen at a time: Any, On or Off.
fn flags(
    id: &'static str,
    chosen: Flag,
    apply: fn(&mut LibraryFilter, Flag),
    cx: &mut Context<LibraryView>,
) -> AnyElement {
    let theme = *cx.theme();
    let options = [(Flag::Any, "Any"), (Flag::On, "On"), (Flag::Off, "Off")];
    div()
        .flex()
        .flex_wrap()
        .gap(theme.metrics.pad / 2.)
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (flag, label))| {
                    let on = chosen == flag;
                    let chip = Button::new((id, index)).small().toggled(on).label(label);
                    let chip = match on {
                        true => chip.primary(),
                        false => chip.outline(),
                    };
                    chip.on_click(edit(cx, move |f| apply(f, flag)))
                }),
        )
        .into_any_element()
}

pub(crate) fn format_label(format: MediaFormat) -> SharedString {
    match format {
        MediaFormat::Tv => "TV",
        MediaFormat::TvShort => "TV Short",
        MediaFormat::Movie => "Movie",
        MediaFormat::Special => "Special",
        MediaFormat::Ova => "OVA",
        MediaFormat::Ona => "ONA",
        MediaFormat::Music => "Music",
        _ => "Unknown",
    }
    .into()
}

pub(crate) fn season_label(season: MediaSeason) -> SharedString {
    match season {
        MediaSeason::Winter => "Winter",
        MediaSeason::Spring => "Spring",
        MediaSeason::Summer => "Summer",
        MediaSeason::Fall => "Fall",
        MediaSeason::Unknown => "Unknown",
    }
    .into()
}

pub(crate) fn status_label(status: MediaStatus) -> SharedString {
    match status {
        MediaStatus::Finished => "Finished",
        MediaStatus::Releasing => "Releasing",
        MediaStatus::NotYetReleased => "Not yet released",
        MediaStatus::Cancelled => "Cancelled",
        MediaStatus::Hiatus => "Hiatus",
        MediaStatus::Unknown => "Unknown",
    }
    .into()
}

pub(crate) fn country_label(code: &str) -> SharedString {
    match code {
        "JP" => "Japan",
        "KR" => "South Korea",
        "CN" => "China",
        "TW" => "Taiwan",
        _ => "Unknown",
    }
    .into()
}

fn progress_label(progress: ProgressState) -> SharedString {
    match progress {
        ProgressState::NotStarted => "Not started",
        ProgressState::InProgress => "In progress",
        ProgressState::Completed => "Completed",
    }
    .into()
}
