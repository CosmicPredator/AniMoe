//! The Explore advanced filter control and dialog: the header Filters button
//! with its active-criteria count, and the modal that edits a draft of the
//! [`MediaSearchFilters`] over the active Anime/Manga search. The draft is
//! applied on Apply and discarded on Cancel, Escape, the backdrop or
//! navigation, mirroring the Library's filter dialog.
//!
//! Sections group the full verified `Page.media` argument set: ordering and
//! identity (sort, format, status, country, source, adult/licensed/on-list
//! tri-states), season and air dates (season, season year, start/end date
//! pickers), genres and tags (included/excluded genres, searchable
//! included/excluded tags, tag categories, minimum tag rank) and length &
//! scores (episode, duration, chapter, volume, average score, weighted score
//! and popularity ranges).

use gpui::prelude::*;
use gpui::{AnyElement, App, ClickEvent, Context, Entity, FocusHandle, SharedString, Window, div};
use icons::path;
use state::{
    CountryCode, ExploreSearch, FuzzyDate, FuzzyDateInt, MEDIA_GENRES, MediaFormat,
    MediaSearchFilters, MediaSeason, MediaSort, MediaSource, MediaStatus, MediaTag, toggle_in,
};
use ui::{
    ActiveTheme as _, Badge, Button, Date, DatePicker, MenuItem, Modal, MultiOption, MultiSelect,
    Picker, Popovers, Text, summary, tabular,
};

use super::library_filter::{columns, group, range_row, section};
use crate::screens::explore::ExploreView;

/// How many covers wide the dialog is: wide enough for two columns of
/// pickers and date pairs without overflowing the window.
const WIDTH: f32 = 5.5;
/// The oldest season year the year picker offers.
const MIN_YEAR: i32 = 1917;
/// Range ceilings shown by the length and score sliders.
const EPISODES_MAX: i32 = 2_000;
const DURATION_MAX: i32 = 300;
const CHAPTERS_MAX: i32 = 2_000;
const VOLUMES_MAX: i32 = 500;
const SCORE_MAX: i32 = 100;
const POPULARITY_MAX: i32 = 500_000;
const POPULARITY_STEP: i32 = 1_000;

/// The header control: a field-height outline button with the funnel icon,
/// "Filters" label and an active-criteria badge, opening the filter dialog.
pub(super) fn control(
    search: &Entity<ExploreSearch>,
    open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Button {
    let active = search.read(cx).active_filter_count();
    let mut button = Button::new("explore-filter-button")
        // Field height (36 px), matching the search field and category switch.
        .large()
        .outline()
        .icon(path("icons/funnel.svg"))
        .label("Filters")
        .name("Advanced filters")
        .selected(active > 0)
        .on_click(open);
    if active > 0 {
        button = button.aside(Badge::text(active.to_string()));
    }
    button
}

/// The advanced filter dialog: edits `draft`, shows the active count and
/// offers Clear all, Cancel and Apply. The date pickers are the screen's
/// entities kept in step with the draft's FuzzyDateInt bounds.
#[allow(clippy::too_many_arguments)]
pub(super) fn dialog(
    draft: &MediaSearchFilters,
    tags: &[MediaTag],
    tags_loading: bool,
    tags_failed: bool,
    date_pickers: &[Entity<DatePicker>; 4],
    focus: &FocusHandle,
    popovers: &Popovers,
    cx: &mut Context<ExploreView>,
) -> Modal {
    let theme = *cx.theme();
    let active = draft.active_count();
    let detail = match active {
        0 => "No filters set".into(),
        count => SharedString::from(format!("{count} active")),
    };

    // ---- Sorting, format and identity -----------------------------------
    let sort_current = draft
        .sort
        .map(|sort| SharedString::from(sort.name()))
        .unwrap_or_else(|| "Default".into());
    let sort_items = std::iter::once(
        MenuItem::new("explore-filter-sort-default", "Default")
            .checked(draft.sort.is_none())
            .on_click(edit(cx, |f| f.sort = None)),
    )
    .chain(MediaSort::ALL.into_iter().enumerate().map(|(index, sort)| {
        MenuItem::new(("explore-filter-sort", index), sort.name())
            .checked(draft.sort == Some(sort))
            .on_click(edit(cx, move |f| f.sort = Some(sort)))
    }));
    let sort_picker = Picker::new("explore-filter-sort", popovers, sort_current)
        .scroll_after(theme.metrics.control * 8.)
        .items(sort_items);

    let format = combo(
        "explore-filter-format",
        "Format",
        MediaFormat::ALL
            .into_iter()
            .map(|format| (format, SharedString::from(format.name()))),
        &draft.formats,
        |f| &mut f.formats,
        popovers,
        cx,
    );
    let status = combo(
        "explore-filter-status",
        "Status",
        MediaStatus::ALL
            .into_iter()
            .map(|status| (status, SharedString::from(status.name()))),
        &draft.statuses,
        |f| &mut f.statuses,
        popovers,
        cx,
    );
    let country = combo(
        "explore-filter-country",
        "Country",
        CountryCode::ALL
            .into_iter()
            .map(|code| (code, SharedString::from(code.name()))),
        &draft.countries,
        |f| &mut f.countries,
        popovers,
        cx,
    );
    let source = combo(
        "explore-filter-source",
        "Source",
        MediaSource::ALL
            .into_iter()
            .map(|source| (source, SharedString::from(source.name()))),
        &draft.sources,
        |f| &mut f.sources,
        popovers,
        cx,
    );

    let identity = section(
        "Format & order",
        vec![columns(
            vec![
                group("Sort", sort_picker, cx),
                group("Format", format, cx),
                group("Status", status, cx),
                group("Country", country, cx),
                group("Source", source, cx),
                group(
                    "Adult content",
                    tri_state(
                        "explore-filter-adult",
                        draft.is_adult,
                        |f, value| f.is_adult = value,
                        cx,
                    ),
                    cx,
                ),
                group(
                    "Licensed",
                    tri_state(
                        "explore-filter-licensed",
                        draft.is_licensed,
                        |f, value| f.is_licensed = value,
                        cx,
                    ),
                    cx,
                ),
                group(
                    "On a list",
                    tri_state(
                        "explore-filter-on-list",
                        draft.on_list,
                        |f, value| f.on_list = value,
                        cx,
                    ),
                    cx,
                ),
            ],
            cx,
        )],
        cx,
    );

    // ---- Season and air dates -------------------------------------------
    let season_current = draft
        .season
        .map(|season| SharedString::from(season.name()))
        .unwrap_or_else(|| "Any".into());
    let season_items = std::iter::once(
        MenuItem::new(("explore-filter-season", 0usize), "Any")
            .checked(draft.season.is_none())
            .on_click(edit(cx, |f| f.season = None)),
    )
    .chain(
        MediaSeason::ALL
            .into_iter()
            .enumerate()
            .map(|(index, season)| {
                MenuItem::new(("explore-filter-season", index + 1), season.name())
                    .checked(draft.season == Some(season))
                    .on_click(edit(cx, move |f| f.season = Some(season)))
            }),
    );
    let season_picker =
        Picker::new("explore-filter-season", popovers, season_current).items(season_items);

    let year_current = draft
        .season_year
        .map(|year| SharedString::from(year.to_string()))
        .unwrap_or_else(|| "Any".into());
    let last_year = current_year() + 1;
    let year_items = std::iter::once(
        MenuItem::new(("explore-filter-year", 0usize), "Any")
            .checked(draft.season_year.is_none())
            .on_click(edit(cx, |f| f.season_year = None)),
    )
    .chain(
        (MIN_YEAR..=last_year)
            .rev()
            .enumerate()
            .map(|(index, year)| {
                MenuItem::new(("explore-filter-year", index + 1), year.to_string())
                    .checked(draft.season_year == Some(year))
                    .on_click(edit(cx, move |f| f.season_year = Some(year)))
            }),
    );
    let year_picker = Picker::new("explore-filter-year", popovers, year_current)
        .scroll_after(theme.metrics.control * 8.)
        .items(year_items);

    let season_and_dates = section(
        "Season & air dates",
        vec![columns(
            vec![
                group("Season", season_picker, cx),
                group("Season year", year_picker, cx),
                date_pair_group("Start date", &date_pickers[0], &date_pickers[1], cx),
                date_pair_group("End date", &date_pickers[2], &date_pickers[3], cx),
            ],
            cx,
        )],
        cx,
    );

    // ---- Genres and tags ------------------------------------------------
    let mut tag_names: Vec<String> = tags
        .iter()
        .map(|tag| tag.name.clone())
        .filter(|name| !name.is_empty())
        .collect();
    tag_names.sort();
    tag_names.dedup();
    let mut categories: Vec<String> = tags
        .iter()
        .filter_map(|tag| tag.category.clone())
        .filter(|category| !category.is_empty())
        .collect();
    categories.sort();
    categories.dedup();

    let genre_options = || {
        MEDIA_GENRES
            .into_iter()
            .map(|genre| (genre.to_owned(), SharedString::from(genre)))
    };
    let mut tag_groups = vec![
        group(
            "Include genres",
            combo(
                "explore-filter-genres",
                "Include genres",
                genre_options(),
                &draft.genres,
                |f| &mut f.genres,
                popovers,
                cx,
            ),
            cx,
        ),
        group(
            "Exclude genres",
            combo(
                "explore-filter-excluded-genres",
                "Exclude genres",
                genre_options(),
                &draft.excluded_genres,
                |f| &mut f.excluded_genres,
                popovers,
                cx,
            ),
            cx,
        ),
        group(
            "Include tags",
            combo(
                "explore-filter-tags",
                "Include tags",
                tag_names
                    .iter()
                    .map(|name| (name.clone(), SharedString::from(name.clone()))),
                &draft.tags,
                |f| &mut f.tags,
                popovers,
                cx,
            ),
            cx,
        ),
        group(
            "Exclude tags",
            combo(
                "explore-filter-excluded-tags",
                "Exclude tags",
                tag_names
                    .iter()
                    .map(|name| (name.clone(), SharedString::from(name.clone()))),
                &draft.excluded_tags,
                |f| &mut f.excluded_tags,
                popovers,
                cx,
            ),
            cx,
        ),
    ];
    if !categories.is_empty() {
        tag_groups.push(group(
            "Tag categories",
            combo(
                "explore-filter-tag-categories",
                "Tag categories",
                categories
                    .iter()
                    .map(|category| (category.clone(), SharedString::from(category.clone()))),
                &draft.tag_categories,
                |f| &mut f.tag_categories,
                popovers,
                cx,
            ),
            cx,
        ));
    }
    tag_groups.push(group("Minimum tag rank", tag_rank_stepper(draft, cx), cx));

    let mut tag_parts = vec![columns(tag_groups, cx)];
    if tags_loading {
        tag_parts.push(tag_note("Loading tags…", cx));
    } else if tags_failed {
        tag_parts.push(tag_note(
            "Full tag list unavailable — showing common tags.",
            cx,
        ));
    } else if tag_names.is_empty() {
        tag_parts.push(tag_note("No tags available.", cx));
    }
    let genres_and_tags = section("Genres & tags", tag_parts, cx);

    // ---- Length and scores ----------------------------------------------
    let ranges = section(
        "Length & scores",
        vec![columns(
            vec![
                group(
                    "Episodes",
                    range_control(
                        "explore-filter-episodes",
                        "Episodes",
                        draft.episodes_min,
                        draft.episodes_max,
                        0,
                        EPISODES_MAX,
                        1,
                        |f| &mut f.episodes_min,
                        |f| &mut f.episodes_max,
                        cx,
                    ),
                    cx,
                ),
                group(
                    "Duration (minutes)",
                    range_control(
                        "explore-filter-duration",
                        "Duration",
                        draft.duration_min,
                        draft.duration_max,
                        0,
                        DURATION_MAX,
                        1,
                        |f| &mut f.duration_min,
                        |f| &mut f.duration_max,
                        cx,
                    ),
                    cx,
                ),
                group(
                    "Chapters",
                    range_control(
                        "explore-filter-chapters",
                        "Chapters",
                        draft.chapters_min,
                        draft.chapters_max,
                        0,
                        CHAPTERS_MAX,
                        1,
                        |f| &mut f.chapters_min,
                        |f| &mut f.chapters_max,
                        cx,
                    ),
                    cx,
                ),
                group(
                    "Volumes",
                    range_control(
                        "explore-filter-volumes",
                        "Volumes",
                        draft.volumes_min,
                        draft.volumes_max,
                        0,
                        VOLUMES_MAX,
                        1,
                        |f| &mut f.volumes_min,
                        |f| &mut f.volumes_max,
                        cx,
                    ),
                    cx,
                ),
                group(
                    "Average score",
                    range_control(
                        "explore-filter-score",
                        "Average score",
                        draft.average_score_min,
                        draft.average_score_max,
                        0,
                        SCORE_MAX,
                        1,
                        |f| &mut f.average_score_min,
                        |f| &mut f.average_score_max,
                        cx,
                    ),
                    cx,
                ),
                group(
                    "Weighted score",
                    range_control(
                        "explore-filter-weighted-score",
                        "Weighted score",
                        draft.weighted_score_min,
                        draft.weighted_score_max,
                        0,
                        SCORE_MAX,
                        1,
                        |f| &mut f.weighted_score_min,
                        |f| &mut f.weighted_score_max,
                        cx,
                    ),
                    cx,
                ),
                group(
                    "Popularity",
                    range_control(
                        "explore-filter-popularity",
                        "Popularity",
                        draft.popularity_min,
                        draft.popularity_max,
                        0,
                        POPULARITY_MAX,
                        POPULARITY_STEP,
                        |f| &mut f.popularity_min,
                        |f| &mut f.popularity_max,
                        cx,
                    ),
                    cx,
                ),
            ],
            cx,
        )],
        cx,
    );

    let clear = edit(cx, |f| *f = MediaSearchFilters::default());
    let cancel = cx.listener(|this, _: &ClickEvent, window, cx| this.close_filter(window, cx));
    let apply = cx.listener(|this, _: &ClickEvent, window, cx| this.apply_filter(window, cx));
    let dismiss = cx.listener(|this, _: &(), window, cx| this.close_filter(window, cx));
    let submit = cx.listener(|this, _: &(), window, cx| this.apply_filter(window, cx));

    Modal::new("explore-filters", "Advanced filters")
        .detail(detail)
        .w(theme.metrics.poster * WIDTH)
        .child(identity)
        .child(season_and_dates)
        .child(genres_and_tags)
        .child(ranges)
        .aside(
            div().flex().w_full().justify_start().child(
                Button::new("explore-filter-clear")
                    .ghost()
                    .label("Clear all")
                    .disabled(active == 0)
                    .on_click(clear),
            ),
        )
        .action(
            Button::new("explore-filter-cancel")
                .ghost()
                .label("Cancel")
                .on_click(cancel),
        )
        .action(
            Button::new("explore-filter-apply")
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
    cx: &mut Context<ExploreView>,
    change: impl Fn(&mut MediaSearchFilters) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, _: &ClickEvent, _, cx| this.edit_filter(&change, cx))
}

/// A multi-select combobox for one filter group, the same interaction as the
/// Library filter dialog: a trigger with the selection summary, a searchable
/// list of checkable rows and a clear row.
fn combo<T: Clone + PartialEq + 'static>(
    id: &'static str,
    label: impl Into<SharedString>,
    all: impl IntoIterator<Item = (T, SharedString)>,
    chosen: &[T],
    field: fn(&mut MediaSearchFilters) -> &mut Vec<T>,
    popovers: &Popovers,
    cx: &mut Context<ExploreView>,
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

/// A tri-state flag as Any / Yes / No chips: `None` omits the GraphQL
/// variable, `Some(true)` and `Some(false)` send it.
fn tri_state(
    id: &'static str,
    chosen: Option<bool>,
    apply: fn(&mut MediaSearchFilters, Option<bool>),
    cx: &mut Context<ExploreView>,
) -> AnyElement {
    let theme = *cx.theme();
    let options = [(None, "Any"), (Some(true), "Yes"), (Some(false), "No")];
    div()
        .flex()
        .flex_wrap()
        .gap(theme.metrics.pad / 2.)
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (value, label))| {
                    let on = chosen == value;
                    let chip = Button::new((id, index)).small().toggled(on).label(label);
                    let chip = match on {
                        true => chip.primary(),
                        false => chip.outline(),
                    };
                    chip.on_click(edit(cx, move |f| apply(f, value)))
                }),
        )
        .into_any_element()
}

/// A pair of date pickers for one air-date bound (from/to), labelled `label`.
fn date_pair_group(
    label: impl Into<SharedString>,
    from: &Entity<DatePicker>,
    to: &Entity<DatePicker>,
    cx: &App,
) -> AnyElement {
    let theme = *cx.theme();
    group(
        label,
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.metrics.pad / 2.)
            .child(from.clone())
            .child(
                div()
                    .text_size(theme.text(Text::Small))
                    .text_color(theme.muted_foreground)
                    .child("to"),
            )
            .child(to.clone()),
        cx,
    )
}

/// A range slider row for an inclusive length/score bound mapped to a pair
/// of `*_min`/`*_max` filter fields. Empty ends mean no bound.
#[allow(clippy::too_many_arguments)]
fn range_control(
    id: &'static str,
    label: &'static str,
    lo: Option<u32>,
    hi: Option<u32>,
    min: i32,
    max: i32,
    stride: i32,
    lo_field: fn(&mut MediaSearchFilters) -> &mut Option<u32>,
    hi_field: fn(&mut MediaSearchFilters) -> &mut Option<u32>,
    cx: &mut Context<ExploreView>,
) -> AnyElement {
    let weak = cx.entity().downgrade();
    let change = move |lo: Option<i32>, hi: Option<i32>, _: &mut Window, cx: &mut App| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        view.update(cx, |view, cx| {
            view.edit_filter(
                move |f| {
                    *lo_field(f) = lo.map(|value| value.max(0) as u32);
                    *hi_field(f) = hi.map(|value| value.max(0) as u32);
                },
                cx,
            );
        });
    };
    range_row(
        id,
        label,
        lo.map(|value| value as i32),
        hi.map(|value| value as i32),
        min,
        max,
        stride,
        change,
        cx,
    )
}

/// The minimum tag rank stepper: Any (unset) or 10–100 in steps of ten.
fn tag_rank_stepper(draft: &MediaSearchFilters, cx: &mut Context<ExploreView>) -> AnyElement {
    let theme = *cx.theme();
    let value = draft.minimum_tag_rank;
    let readout: SharedString = match value {
        Some(value) => SharedString::from(format!("{value}%")),
        None => SharedString::from("Any"),
    };
    div()
        .flex()
        .items_center()
        .gap(theme.metrics.pad / 2.)
        .child(
            Button::new("explore-filter-tag-rank-clear")
                .small()
                .ghost()
                .label("Any")
                .disabled(value.is_none())
                .on_click(edit(cx, |f| f.minimum_tag_rank = None)),
        )
        .child(
            Button::new("explore-filter-tag-rank-down")
                .small()
                .outline()
                .icon(path("icons/minus.svg"))
                .name("Lower minimum tag rank")
                .on_click(edit(cx, |f| {
                    f.minimum_tag_rank = match f.minimum_tag_rank {
                        None | Some(0) => None,
                        Some(value) => Some(value.saturating_sub(10)),
                    };
                })),
        )
        .child(
            div()
                .flex()
                .min_w(theme.metrics.control * 1.5)
                .justify_center()
                .font_features(tabular())
                .text_size(theme.text(Text::Small))
                .text_color(theme.foreground)
                .child(readout),
        )
        .child(
            Button::new("explore-filter-tag-rank-up")
                .small()
                .outline()
                .icon(path("icons/plus.svg"))
                .name("Raise minimum tag rank")
                .on_click(edit(cx, |f| {
                    f.minimum_tag_rank = match f.minimum_tag_rank {
                        None => Some(10),
                        Some(value) => Some((value + 10).min(100)),
                    };
                })),
        )
        .into_any_element()
}

/// A muted note line under the tag selectors for loading and fallback state.
fn tag_note(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .text_size(theme.text(Text::Small))
        .text_color(theme.muted_foreground)
        .child(text.into())
        .into_any_element()
}

/// The current UTC calendar year, for the season-year picker's upper bound.
fn current_year() -> i32 {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or_default();
    let days = seconds / 86_400 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    (year_of_era + era * 400 + i64::from(month <= 2)) as i32
}

/// A picked [`Date`] as AniList's 8-digit [`FuzzyDateInt`]; `None` when no
/// part is known.
pub(super) fn date_to_int(date: Option<Date>) -> Option<FuzzyDateInt> {
    let date = date?;
    if date.year.is_none() && date.month.is_none() && date.day.is_none() {
        return None;
    }
    Some(
        FuzzyDate {
            year: date.year,
            month: date.month,
            day: date.day,
        }
        .to_int(),
    )
}

/// An AniList [`FuzzyDateInt`] back as the date picker's [`Date`].
pub(super) fn int_to_date(value: Option<FuzzyDateInt>) -> Option<Date> {
    let date = FuzzyDate::from_int(value?)?;
    Some(Date {
        year: date.year,
        month: date.month,
        day: date.day,
    })
}
