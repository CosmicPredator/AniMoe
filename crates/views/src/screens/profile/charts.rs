//! Chart panels for the profile statistics: each `StatBlock` breakdown becomes
//! a native chart, matching the vocabulary of AniList's stats page — vertical
//! bars for score and length distributions, rings for status and format
//! shares, a line/area trend for release and start years, and ranked
//! horizontal bars for genres, tags, studios, staff and voice actors.

use std::cmp::Reverse;

use gpui::prelude::*;
use gpui::{AnyElement, App, SharedString, div};
use router::{Destination, MediaKind, navigate};
use state::{
    FormatStat, GenreStat, LengthStat, MediaListStatus, Score, ScoreStat, StaffStat, StatBlock,
    StudioStat, TagStat, VoiceActorStat,
};
use ui::chart::{
    BarChart, ChartDatum, DonutChart, LineChart, RankedBar, RankedBars, series_palette,
};
use ui::{ActiveTheme as _, Label, Text};

use crate::shared::status::Status;

/// How many entries each ranked statistics chart lists; the API keeps many,
/// the page shows the head of each ranking.
const BREAKDOWN_SHOWN: usize = 6;

/// Whether the block has anything worth drawing at all, so a block the API
/// returned with only zeroed fields leaves no empty group behind.
pub(super) fn has_content(block: &StatBlock) -> bool {
    block.count > 0
        || !block.statuses.is_empty()
        || !block.genres.is_empty()
        || !block.tags.is_empty()
        || !block.voice_actors.is_empty()
        || !block.studios.is_empty()
        || !block.staff.is_empty()
        || !block.formats.is_empty()
        || !block.scores.is_empty()
        || !block.release_years.is_empty()
        || !block.start_years.is_empty()
        || !block.lengths.is_empty()
}

/// All the charts for one statistics block, wrapping into a responsive grid.
/// Breakdowns with no data are omitted rather than shown empty.
pub(super) fn stat_charts(block: &StatBlock, kind: &'static str, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let mut panels: Vec<AnyElement> = Vec::new();
    if let Some(panel) = score_chart(block, kind, cx) {
        panels.push(panel);
    }
    if let Some(panel) = status_chart(block, kind, cx) {
        panels.push(panel);
    }
    if let Some(panel) = format_chart(block, kind, cx) {
        panels.push(panel);
    }
    if let Some(panel) = length_chart(block, kind, cx) {
        panels.push(panel);
    }
    let release_years: Vec<(Option<i32>, u32, f32)> = block
        .release_years
        .iter()
        .filter(|entry| entry.count > 0)
        .map(|entry| (entry.release_year, entry.count, entry.mean_score))
        .collect();
    if let Some(panel) = year_chart(kind, "release-years", "Release years", release_years, cx) {
        panels.push(panel);
    }
    let start_years: Vec<(Option<i32>, u32, f32)> = block
        .start_years
        .iter()
        .filter(|entry| entry.count > 0)
        .map(|entry| (entry.start_year, entry.count, entry.mean_score))
        .collect();
    if let Some(panel) = year_chart(kind, "start-years", "Start years", start_years, cx) {
        panels.push(panel);
    }
    if let Some(panel) = genre_chart(block, kind, cx) {
        panels.push(panel);
    }
    if let Some(panel) = tag_chart(block, kind, cx) {
        panels.push(panel);
    }
    if let Some(panel) = studio_chart(block, kind, cx) {
        panels.push(panel);
    }
    if let Some(panel) = staff_chart(block, kind, cx) {
        panels.push(panel);
    }
    if let Some(panel) = voice_actor_chart(block, kind, cx) {
        panels.push(panel);
    }
    if panels.is_empty() {
        return div().into_any_element();
    }
    div()
        .flex()
        .flex_wrap()
        .w_full()
        .gap(theme.metrics.pad * 2.)
        .children(panels)
        .into_any_element()
}

/// One chart card: a heading over the chart body, sized like the old breakdown
/// panels and widening for charts that need more horizontal room.
fn panel(
    kind: &'static str,
    key: &'static str,
    title: &'static str,
    wide: bool,
    body: AnyElement,
    cx: &App,
) -> AnyElement {
    let theme = *cx.theme();
    let id = format!("profile-stat-{kind}-{key}");
    let min_width = match wide {
        true => theme.metrics.poster * 2.75,
        false => theme.metrics.poster * 2.,
    };
    div()
        .id(format!("profile-chart-{kind}-{key}"))
        .flex()
        .flex_1()
        .flex_col()
        .min_w(min_width)
        .gap(theme.metrics.pad)
        .px(theme.metrics.pad * 1.5)
        .py(theme.metrics.pad * 1.5)
        .rounded(theme.radius)
        .bg(theme.muted)
        .child(
            Label::new(title)
                .eyebrow()
                .heading(format!("{id}-title"), 3),
        )
        .child(body)
        .into_any_element()
}

/// The theme media kind `kind` names, for status wording that differs between
/// watching and reading.
fn media_kind(kind: &'static str) -> MediaKind {
    match kind {
        "anime" => MediaKind::Anime,
        _ => MediaKind::Manga,
    }
}

/// The view-side status a wire status names, or `None` for the unknown one.
fn status_of(status: MediaListStatus) -> Option<Status> {
    Some(match status {
        MediaListStatus::Current => Status::Current,
        MediaListStatus::Planning => Status::Planning,
        MediaListStatus::Completed => Status::Completed,
        MediaListStatus::Paused => Status::Paused,
        MediaListStatus::Dropped => Status::Dropped,
        MediaListStatus::Repeating => Status::Repeating,
        MediaListStatus::Unknown => return None,
    })
}

/// A mean score as a ranked row's note, when it is known.
fn mean_note(score: f32) -> Option<SharedString> {
    match score > 0. {
        true => Some(SharedString::from(format!("{score:.1}"))),
        false => None,
    }
}

/// A note for a chart tooltip, when the mean score is known.
fn mean_tooltip(score: f32) -> Option<SharedString> {
    match score > 0. {
        true => Some(SharedString::from(format!("mean {score:.1}"))),
        false => None,
    }
}

/// A datum with its optional mean-score note.
fn datum(label: impl Into<SharedString>, value: u32, mean_score: f32) -> ChartDatum {
    let datum = ChartDatum::new(label, value);
    match mean_tooltip(mean_score) {
        Some(note) => datum.note(note),
        None => datum,
    }
}

fn score_chart(block: &StatBlock, kind: &'static str, cx: &App) -> Option<AnyElement> {
    let format = state::score_format(cx);
    let mut entries: Vec<&ScoreStat> = block
        .scores
        .iter()
        .filter(|entry| entry.count > 0)
        .collect();
    entries.sort_by_key(|entry| (entry.score.is_none(), entry.score.unwrap_or(0)));
    if entries.is_empty() {
        return None;
    }
    let points: Vec<ChartDatum> = entries
        .into_iter()
        .map(|entry| {
            let label = match entry.score {
                Some(score) => {
                    SharedString::from(state::score_label(format, Score(f32::from(score))))
                }
                None => SharedString::from("Unscored"),
            };
            datum(label, entry.count, entry.mean_score)
        })
        .collect();
    let chart = BarChart::new(format!("profile-stat-{kind}-scores"), points);
    Some(panel(
        kind,
        "scores",
        "Score distribution",
        false,
        chart.into_any_element(),
        cx,
    ))
}

fn status_chart(block: &StatBlock, kind: &'static str, cx: &App) -> Option<AnyElement> {
    let mut entries: Vec<(Status, u32)> = block
        .statuses
        .iter()
        .filter_map(|entry| status_of(entry.status).map(|status| (status, entry.count)))
        .filter(|(_, count)| *count > 0)
        .collect();
    entries.sort_by_key(|entry| Reverse(entry.1));
    if entries.is_empty() {
        return None;
    }
    let kind_of_list = media_kind(kind);
    let points: Vec<ChartDatum> = entries
        .into_iter()
        .map(|(status, count)| {
            ChartDatum::new(status.name_on(kind_of_list), count).color(status.color(cx))
        })
        .collect();
    let chart =
        DonutChart::new(format!("profile-stat-{kind}-statuses"), points).center_caption("entries");
    Some(panel(
        kind,
        "statuses",
        "Status distribution",
        false,
        chart.into_any_element(),
        cx,
    ))
}

fn format_chart(block: &StatBlock, kind: &'static str, cx: &App) -> Option<AnyElement> {
    let theme = *cx.theme();
    let palette = series_palette(&theme);
    let mut entries: Vec<&FormatStat> = block
        .formats
        .iter()
        .filter(|entry| entry.count > 0)
        .collect();
    entries.sort_by_key(|entry| Reverse(entry.count));
    if entries.is_empty() {
        return None;
    }
    let points: Vec<ChartDatum> = entries
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            datum(
                super::format_name(entry.format),
                entry.count,
                entry.mean_score,
            )
            .color(palette[index % palette.len()])
        })
        .collect();
    let chart =
        DonutChart::new(format!("profile-stat-{kind}-formats"), points).center_caption("entries");
    Some(panel(
        kind,
        "formats",
        "Format distribution",
        false,
        chart.into_any_element(),
        cx,
    ))
}

fn length_chart(block: &StatBlock, kind: &'static str, cx: &App) -> Option<AnyElement> {
    let mut entries: Vec<(i64, SharedString, u32, f32)> = block
        .lengths
        .iter()
        .filter(|entry| entry.count > 0)
        .map(length_entry)
        .collect();
    entries.sort_by_key(|entry| entry.0);
    if entries.is_empty() {
        return None;
    }
    let points: Vec<ChartDatum> = entries
        .into_iter()
        .map(|(_, label, count, mean_score)| datum(label, count, mean_score))
        .collect();
    let chart = BarChart::new(format!("profile-stat-{kind}-lengths"), points);
    Some(panel(
        kind,
        "lengths",
        "Lengths",
        false,
        chart.into_any_element(),
        cx,
    ))
}

/// One length bucket with the numeric order AniList sorts them by: the
/// leading digits of the bucket's name, with named buckets such as "Unknown"
/// last.
fn length_entry(entry: &LengthStat) -> (i64, SharedString, u32, f32) {
    let digits: String = entry
        .length
        .trim()
        .chars()
        .take_while(|digit| digit.is_ascii_digit())
        .collect();
    let order = digits.parse::<i64>().unwrap_or(i64::MAX);
    (
        order,
        super::non_empty(&entry.length, "Unknown length"),
        entry.count,
        entry.mean_score,
    )
}

fn year_chart(
    kind: &'static str,
    key: &'static str,
    title: &'static str,
    entries: Vec<(Option<i32>, u32, f32)>,
    cx: &App,
) -> Option<AnyElement> {
    let theme = *cx.theme();
    let mut known: Vec<(i32, u32, f32)> = entries
        .iter()
        .filter_map(|&(year, count, mean)| year.map(|year| (year, count, mean)))
        .collect();
    known.sort_by_key(|entry| entry.0);
    let unknown: u32 = entries
        .iter()
        .filter(|(year, _, _)| year.is_none())
        .map(|(_, count, _)| *count)
        .sum();
    if known.is_empty() && unknown == 0 {
        return None;
    }
    if known.is_empty() {
        let points = vec![ChartDatum::new("Unknown", unknown)];
        let chart = BarChart::new(format!("profile-stat-{kind}-{key}"), points);
        return Some(panel(kind, key, title, false, chart.into_any_element(), cx));
    }
    let points: Vec<ChartDatum> = known
        .iter()
        .map(|&(year, count, mean_score)| datum(year.to_string(), count, mean_score))
        .collect();
    let chart = LineChart::new(format!("profile-stat-{kind}-{key}"), points);
    let body = div()
        .flex()
        .flex_col()
        .w_full()
        .gap_1()
        .child(chart)
        .when(unknown > 0, |column| {
            column.child(
                Label::new(format!("Unknown year · {unknown}"))
                    .text_size(theme.text(Text::Tiny))
                    .text_color(theme.muted_foreground),
            )
        })
        .into_any_element();
    Some(panel(kind, key, title, true, body, cx))
}

fn ranked_panel(
    kind: &'static str,
    key: &'static str,
    title: &'static str,
    rows: Vec<RankedBar>,
    cx: &App,
) -> Option<AnyElement> {
    if rows.is_empty() {
        return None;
    }
    let chart = RankedBars::new(format!("profile-stat-{kind}-{key}"), rows);
    Some(panel(kind, key, title, false, chart.into_any_element(), cx))
}

fn genre_chart(block: &StatBlock, kind: &'static str, cx: &App) -> Option<AnyElement> {
    let mut entries: Vec<&GenreStat> = block
        .genres
        .iter()
        .filter(|entry| entry.count > 0)
        .collect();
    entries.sort_by_key(|entry| Reverse(entry.count));
    let rows: Vec<RankedBar> = entries
        .into_iter()
        .take(BREAKDOWN_SHOWN)
        .map(|entry| {
            let mut row =
                RankedBar::new(super::non_empty(&entry.genre, "Unknown genre"), entry.count);
            if let Some(note) = mean_note(entry.mean_score) {
                row = row.note(note);
            }
            row
        })
        .collect();
    ranked_panel(kind, "genres", "Top genres", rows, cx)
}

fn tag_chart(block: &StatBlock, kind: &'static str, cx: &App) -> Option<AnyElement> {
    let mut entries: Vec<&TagStat> = block.tags.iter().filter(|entry| entry.count > 0).collect();
    entries.sort_by_key(|entry| Reverse(entry.count));
    let rows: Vec<RankedBar> = entries
        .into_iter()
        .take(BREAKDOWN_SHOWN)
        .map(|entry| {
            let mut row = RankedBar::new(super::non_empty(&entry.tag, "Unknown tag"), entry.count);
            if let Some(note) = mean_note(entry.mean_score) {
                row = row.note(note);
            }
            row
        })
        .collect();
    ranked_panel(kind, "tags", "Top tags", rows, cx)
}

fn studio_chart(block: &StatBlock, kind: &'static str, cx: &App) -> Option<AnyElement> {
    let mut entries: Vec<&StudioStat> = block
        .studios
        .iter()
        .filter(|entry| entry.count > 0)
        .collect();
    entries.sort_by_key(|entry| Reverse(entry.count));
    let rows: Vec<RankedBar> = entries
        .into_iter()
        .take(BREAKDOWN_SHOWN)
        .map(|entry| {
            let mut row = RankedBar::new(
                super::non_empty(&entry.studio_name, "Unknown studio"),
                entry.count,
            );
            if let Some(note) = mean_note(entry.mean_score) {
                row = row.note(note);
            }
            row
        })
        .collect();
    ranked_panel(kind, "studios", "Studios", rows, cx)
}

fn staff_chart(block: &StatBlock, kind: &'static str, cx: &App) -> Option<AnyElement> {
    let mut entries: Vec<&StaffStat> = block.staff.iter().filter(|entry| entry.count > 0).collect();
    entries.sort_by_key(|entry| Reverse(entry.count));
    let rows: Vec<RankedBar> = entries
        .into_iter()
        .take(BREAKDOWN_SHOWN)
        .map(|entry| {
            let label = super::staff_name(&entry.staff_name);
            let mut row = RankedBar::new(label.clone(), entry.count);
            if let Some(note) = mean_note(entry.mean_score) {
                row = row.note(note);
            }
            if let Some(staff_id) = entry.staff_id {
                let destination =
                    Destination::Staff(SharedString::from(staff_id.get().to_string()));
                row = row.on_click(
                    SharedString::from(format!("Open {label}")),
                    move |_, _, cx| navigate(destination.clone(), cx),
                );
            }
            row
        })
        .collect();
    ranked_panel(kind, "staff", "Staff", rows, cx)
}

fn voice_actor_chart(block: &StatBlock, kind: &'static str, cx: &App) -> Option<AnyElement> {
    let mut entries: Vec<&VoiceActorStat> = block
        .voice_actors
        .iter()
        .filter(|entry| entry.count > 0)
        .collect();
    entries.sort_by_key(|entry| Reverse(entry.count));
    let rows: Vec<RankedBar> = entries
        .into_iter()
        .take(BREAKDOWN_SHOWN)
        .map(|entry| {
            let label = super::staff_name(&entry.voice_actor_name);
            let mut row = RankedBar::new(label.clone(), entry.count);
            if let Some(note) = mean_note(entry.mean_score) {
                row = row.note(note);
            }
            if let Some(voice_actor_id) = entry.voice_actor_id {
                let destination =
                    Destination::Staff(SharedString::from(voice_actor_id.get().to_string()));
                row = row.on_click(
                    SharedString::from(format!("Open {label}")),
                    move |_, _, cx| navigate(destination.clone(), cx),
                );
            }
            row
        })
        .collect();
    ranked_panel(kind, "voice-actors", "Top voice actors", rows, cx)
}
