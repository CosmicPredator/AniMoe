//! Native, theme-driven charts for statistics panels: vertical bars, ranked
//! horizontal bars, ring charts and line/area charts, drawn with GPUI layout
//! and canvas paths.
//!
//! Every colour comes from the active theme: bars use the theme's accent, ring
//! slices fall back to [`series_palette`], and the text, surfaces and radii use
//! the same tokens as the rest of the design system.

use std::f32::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    App, ClickEvent, FontWeight, Hsla, IntoElement, PathBuilder, Pixels, Point, RenderOnce,
    SharedString, TextAlign, Window, canvas, div, point, px, relative,
};

use crate::metrics::Text;
use crate::motion::mix;
use crate::theme::{ActiveTheme as _, Theme};
use crate::time::tabular;
use crate::tooltip::{Perch, Tipped as _};

/// The plot height of a vertical bar or line chart.
const PLOT_HEIGHT: Pixels = px(128.);
/// Room kept above a vertical bar for its value label.
const VALUE_ROOM: Pixels = px(18.);
/// The most a vertical bar grows.
const MAX_BAR_WIDTH: Pixels = px(48.);
/// The thickness of a ranked bar's track.
const BAR_HEIGHT: Pixels = px(6.);
/// The gap between adjacent bars.
const BAR_GAP: Pixels = px(2.);
/// The outer size of a ring chart.
const DONUT_SIZE: Pixels = px(116.);
/// The hole radius as a share of the outer radius.
const DONUT_INNER: f32 = 0.64;
/// How much of a slice is left open between neighbours so slices read apart.
const SLICE_GAP: f32 = 0.018;
/// How many segments a full circle is drawn with.
const CIRCLE_STEPS: f32 = 96.;
/// The padding above and below a line plot.
const LINE_TOP: Pixels = px(18.);
const LINE_BOTTOM: Pixels = px(8.);
/// The line's stroke width and the radius of its point markers.
const LINE_STROKE: Pixels = px(2.);
const POINT_RADIUS: Pixels = px(3.5);
/// The gap between a point marker and its value label.
const VALUE_GAP: Pixels = px(2.);

/// One datum a chart plots. `label` names the bucket, `value` sizes it, `note`
/// carries a secondary value such as a mean score, and `color` overrides the
/// chart's default fill.
#[derive(Clone, Debug)]
pub struct ChartDatum {
    pub label: SharedString,
    pub value: u32,
    pub note: Option<SharedString>,
    pub color: Option<Hsla>,
}

impl ChartDatum {
    pub fn new(label: impl Into<SharedString>, value: u32) -> Self {
        Self {
            label: label.into(),
            value,
            note: None,
            color: None,
        }
    }

    /// Adds a secondary note shown in tooltips.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Gives this datum a fill of its own, overriding the chart's tint or palette.
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
}

/// A click handler a ranked bar can carry, such as opening a staff page.
pub type ChartClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A chart series palette derived from the active theme tokens. The first
/// colours are the accent and the status hues; the rest are mixes of those
/// tokens, so every theme and tint stays coherent without fixed colours.
pub fn series_palette(theme: &Theme) -> [Hsla; 8] {
    [
        theme.selection,
        theme.status_success,
        theme.status_warning,
        theme.status_error,
        theme.status_info,
        mix(theme.selection, theme.status_success, 0.5),
        mix(theme.selection, theme.status_error, 0.5),
        mix(theme.status_warning, theme.status_success, 0.5),
    ]
}

/// A vertical bar chart: each datum is a bar with its value above and its
/// label below. Values are scaled to the largest datum; zero and empty data
/// draw nothing.
#[derive(IntoElement)]
pub struct BarChart {
    id: SharedString,
    points: Vec<ChartDatum>,
    tint: Option<Hsla>,
}

impl BarChart {
    pub fn new(id: impl Into<SharedString>, points: Vec<ChartDatum>) -> Self {
        Self {
            id: id.into(),
            points,
            tint: None,
        }
    }

    /// Fills the bars with `color` instead of the theme's accent.
    pub fn tint(mut self, color: Hsla) -> Self {
        self.tint = Some(color);
        self
    }
}

impl RenderOnce for BarChart {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *cx.theme();
        let Self { id, points, tint } = self;
        if points.is_empty() {
            return div().into_any_element();
        }
        let max = points
            .iter()
            .map(|point| point.value)
            .max()
            .unwrap_or(0)
            .max(1);
        let tint = tint.unwrap_or(theme.selection);
        let show_values = points.len() <= 16;
        let stride = label_stride(points.len(), 10);
        let bars = points.iter().enumerate().map(|(index, datum)| {
            let fraction = datum.value as f32 / max as f32;
            let bar_height = match datum.value {
                0 => px(0.),
                _ => ((PLOT_HEIGHT - VALUE_ROOM) * fraction).max(px(2.)),
            };
            let fill = datum.color.unwrap_or(tint);
            div()
                .id(format!("{id}-{index}"))
                .flex()
                .flex_1()
                .min_w_0()
                .h(PLOT_HEIGHT)
                .flex_col()
                .items_center()
                .justify_end()
                .rounded(theme.radius)
                .hover(|style| style.bg(theme.table_hover))
                .tip(tooltip_text(datum), Perch::Above)
                .child(
                    div()
                        .h(VALUE_ROOM)
                        .flex()
                        .items_end()
                        .justify_center()
                        .font_features(tabular())
                        .text_size(theme.text(Text::Tiny))
                        .text_color(theme.muted_foreground)
                        .when(show_values, |cell| cell.child(datum.value.to_string())),
                )
                .child(
                    div()
                        .w(relative(0.62))
                        .max_w(MAX_BAR_WIDTH)
                        .h(bar_height)
                        .rounded_t(theme.radius)
                        .bg(fill),
                )
        });
        let labels = points.iter().enumerate().map(|(index, datum)| {
            let shown = stride == 1 || index.is_multiple_of(stride) || index + 1 == points.len();
            div()
                .flex_1()
                .min_w_0()
                .w_full()
                .truncate()
                .text_align(TextAlign::Center)
                .text_size(theme.text(Text::Tiny))
                .text_color(theme.muted_foreground)
                .child(match shown {
                    true => datum.label.clone(),
                    false => SharedString::default(),
                })
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_end()
                    .w_full()
                    .gap_x(BAR_GAP)
                    .children(bars),
            )
            .child(div().w_full().h(px(1.)).bg(theme.border))
            .child(div().flex().w_full().gap_x(BAR_GAP).children(labels))
            .into_any_element()
    }
}

/// One row of a [`RankedBars`] chart: a label, a bar scaled to the largest row,
/// the count and an optional note such as a mean score. A row with a click
/// handler is a button and opens its target.
#[derive(Clone)]
pub struct RankedBar {
    label: SharedString,
    value: u32,
    note: Option<SharedString>,
    color: Option<Hsla>,
    aria_label: Option<SharedString>,
    on_click: Option<ChartClick>,
}

impl RankedBar {
    pub fn new(label: impl Into<SharedString>, value: u32) -> Self {
        Self {
            label: label.into(),
            value,
            note: None,
            color: None,
            aria_label: None,
            on_click: None,
        }
    }

    /// Shows `note` beside the count, such as a mean score.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Fills the bar with `color` instead of the theme's accent.
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    /// Makes the row clickable, with `aria_label` read by screen readers.
    pub fn on_click(
        mut self,
        aria_label: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.aria_label = Some(aria_label.into());
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// A ranked horizontal bar chart: one row per datum, each with its label over
/// a proportional track, the count and an optional mean score at the end.
#[derive(IntoElement)]
pub struct RankedBars {
    id: SharedString,
    rows: Vec<RankedBar>,
    tint: Option<Hsla>,
}

impl RankedBars {
    pub fn new(id: impl Into<SharedString>, rows: Vec<RankedBar>) -> Self {
        Self {
            id: id.into(),
            rows,
            tint: None,
        }
    }

    /// Fills the rows with `color` instead of the theme's accent.
    pub fn tint(mut self, color: Hsla) -> Self {
        self.tint = Some(color);
        self
    }
}

impl RenderOnce for RankedBars {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *cx.theme();
        let Self { id, rows, tint } = self;
        if rows.is_empty() {
            return div().into_any_element();
        }
        let max = rows.iter().map(|row| row.value).max().unwrap_or(0).max(1);
        let tint = tint.unwrap_or(theme.selection);
        let rendered = rows.into_iter().enumerate().map(|(index, row)| {
            let RankedBar {
                label,
                value,
                note,
                color,
                aria_label,
                on_click,
            } = row;
            let fraction = value as f32 / max as f32;
            let mut element = div()
                .id(format!("{id}-{index}"))
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap_1()
                .px(theme.metrics.pad / 2.)
                .py(theme.metrics.pad / 2.)
                .rounded(theme.radius)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.text(Text::Small))
                                .child(label),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap_2()
                                .font_features(tabular())
                                .child(
                                    div()
                                        .text_size(theme.text(Text::Tiny))
                                        .text_color(theme.muted_foreground)
                                        .child(value.to_string()),
                                )
                                .when_some(note, |values, note| {
                                    values.child(
                                        div()
                                            .text_size(theme.text(Text::Small))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(note),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(BAR_HEIGHT)
                        .rounded_full()
                        .bg(theme.secondary)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(fraction))
                                .rounded_full()
                                .bg(color.unwrap_or(tint)),
                        ),
                );
            if let Some(handler) = on_click {
                element = element
                    .role(Role::Button)
                    .when_some(aria_label, |row, label| row.aria_label(label))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.table_hover))
                    .on_click(move |event, window, cx| handler(event, window, cx));
            }
            element
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .children(rendered)
            .into_any_element()
    }
}

/// A ring (doughnut) chart with a legend. Slices keep the order given and use
/// each datum's own colour, falling back to [`series_palette`]. The centre
/// shows the total, with an optional caption underneath.
#[derive(IntoElement)]
pub struct DonutChart {
    id: SharedString,
    data: Vec<ChartDatum>,
    center_caption: Option<SharedString>,
}

impl DonutChart {
    pub fn new(id: impl Into<SharedString>, data: Vec<ChartDatum>) -> Self {
        Self {
            id: id.into(),
            data,
            center_caption: None,
        }
    }

    /// Names the total under the number in the middle of the ring.
    pub fn center_caption(mut self, caption: impl Into<SharedString>) -> Self {
        self.center_caption = Some(caption.into());
        self
    }
}

#[derive(Clone, Copy)]
struct RingSlice {
    value: u32,
    color: Hsla,
}

impl RenderOnce for DonutChart {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *cx.theme();
        let Self {
            id,
            data,
            center_caption,
        } = self;
        let palette = series_palette(&theme);
        let slices: Vec<RingSlice> = data
            .iter()
            .enumerate()
            .filter(|(_, datum)| datum.value > 0)
            .map(|(index, datum)| RingSlice {
                value: datum.value,
                color: datum.color.unwrap_or(palette[index % palette.len()]),
            })
            .collect();
        let total: u32 = slices.iter().map(|slice| slice.value).sum();
        if total == 0 {
            return div().into_any_element();
        }
        let ring = div()
            .relative()
            .size(DONUT_SIZE)
            .flex_none()
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| paint_ring(bounds, &slices, total, window),
                )
                .size(DONUT_SIZE),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .font_features(tabular())
                    .child(
                        div()
                            .text_size(theme.text(Text::Heading))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(total.to_string()),
                    )
                    .when_some(center_caption, |center, caption| {
                        center.child(
                            div()
                                .text_size(theme.text(Text::Tiny))
                                .text_color(theme.muted_foreground)
                                .child(caption),
                        )
                    }),
            );
        let legend = div().flex().flex_1().flex_col().min_w(px(110.)).gap_1();
        let rows = data
            .iter()
            .enumerate()
            .filter(|(_, datum)| datum.value > 0)
            .map(|(index, datum)| {
                let color = datum.color.unwrap_or(palette[index % palette.len()]);
                let percent = ((datum.value as f32 / total as f32) * 100.).round() as u32;
                let mut tooltip = format!("{}: {} ({percent}%)", datum.label, datum.value);
                if let Some(note) = datum.note.as_ref() {
                    tooltip.push_str(" · ");
                    tooltip.push_str(note);
                }
                div()
                    .id(format!("{id}-legend-{index}"))
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .min_w_0()
                    .tip(SharedString::from(tooltip), Perch::Above)
                    .child(
                        div()
                            .flex_none()
                            .size(theme.text(Text::Tiny))
                            .rounded_full()
                            .bg(color),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.text(Text::Small))
                            .child(datum.label.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .font_features(tabular())
                            .child(
                                div()
                                    .text_size(theme.text(Text::Tiny))
                                    .text_color(theme.muted_foreground)
                                    .child(datum.value.to_string()),
                            )
                            .child(
                                div()
                                    .text_size(theme.text(Text::Tiny))
                                    .text_color(theme.muted_foreground)
                                    .child(format!("{percent}%")),
                            ),
                    )
            });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .w_full()
            .min_w_0()
            .gap(theme.metrics.pad * 2.)
            .child(ring)
            .child(legend.children(rows))
            .into_any_element()
    }
}

/// A line and area chart over ordered buckets, such as years. Points are spaced
/// evenly across the width, with value labels above sparse points and a label
/// row below. A single point shows its marker and value.
#[derive(IntoElement)]
pub struct LineChart {
    id: SharedString,
    points: Vec<ChartDatum>,
    tint: Option<Hsla>,
}

impl LineChart {
    pub fn new(id: impl Into<SharedString>, points: Vec<ChartDatum>) -> Self {
        Self {
            id: id.into(),
            points,
            tint: None,
        }
    }

    /// Colours the line, area and markers with `color` instead of the accent.
    pub fn tint(mut self, color: Hsla) -> Self {
        self.tint = Some(color);
        self
    }
}

#[derive(Clone)]
struct PlotPoint {
    label: SharedString,
    value: u32,
    note: Option<SharedString>,
    fraction: f32,
}

impl RenderOnce for LineChart {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *cx.theme();
        let Self { id, points, tint } = self;
        if points.is_empty() {
            return div().into_any_element();
        }
        let max = points
            .iter()
            .map(|point| point.value)
            .max()
            .unwrap_or(0)
            .max(1);
        let tint = tint.unwrap_or(theme.selection);
        let plotted: Vec<PlotPoint> = points
            .iter()
            .map(|datum| PlotPoint {
                label: datum.label.clone(),
                value: datum.value,
                note: datum.note.clone(),
                fraction: datum.value as f32 / max as f32,
            })
            .collect();
        let painted = plotted.clone();
        let grid = theme.border;
        let area = match tint.a {
            0. => tint,
            _ => Hsla {
                a: tint.a * 0.18,
                ..tint
            },
        };
        let line = tint;
        let show_values = plotted.len() <= 10;
        let stride = label_stride(plotted.len(), 8);
        let plot_height = PLOT_HEIGHT;
        let plot_area = PLOT_HEIGHT - LINE_TOP - LINE_BOTTOM;
        let columns = plotted.iter().enumerate().map(|(index, point)| {
            let point_top = LINE_TOP + plot_area * (1. - point.fraction);
            let label_bottom = plot_height - point_top + POINT_RADIUS + VALUE_GAP;
            let mut tooltip = format!("{}: {}", point.label, point.value);
            if let Some(note) = point.note.as_ref() {
                tooltip.push_str(" · ");
                tooltip.push_str(note);
            }
            div()
                .id(format!("{id}-{index}"))
                .relative()
                .flex()
                .flex_1()
                .min_w_0()
                .h(plot_height)
                .justify_center()
                .tip(SharedString::from(tooltip), Perch::Above)
                .when(show_values, |column| {
                    column.child(
                        div()
                            .absolute()
                            .bottom(label_bottom)
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .font_features(tabular())
                            .text_size(theme.text(Text::Tiny))
                            .text_color(theme.muted_foreground)
                            .child(point.value.to_string()),
                    )
                })
        });
        let labels = plotted.iter().enumerate().map(|(index, point)| {
            let shown = stride == 1 || index.is_multiple_of(stride) || index + 1 == plotted.len();
            div()
                .flex_1()
                .min_w_0()
                .w_full()
                .truncate()
                .text_align(TextAlign::Center)
                .text_size(theme.text(Text::Tiny))
                .text_color(theme.muted_foreground)
                .child(match shown {
                    true => point.label.clone(),
                    false => SharedString::default(),
                })
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap_1()
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(PLOT_HEIGHT)
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                paint_line(bounds, &painted, grid, area, line, window);
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .flex()
                            .children(columns),
                    ),
            )
            .child(div().flex().w_full().gap_x(BAR_GAP).children(labels))
            .into_any_element()
    }
}

/// How many positions apart x-axis labels sit so they stay readable.
fn label_stride(len: usize, room: usize) -> usize {
    if len <= room { 1 } else { len.div_ceil(room) }
}

/// The text a hovered datum shows.
fn tooltip_text(datum: &ChartDatum) -> SharedString {
    match datum.note.as_ref() {
        Some(note) => SharedString::from(format!("{}: {} · {}", datum.label, datum.value, note)),
        None => SharedString::from(format!("{}: {}", datum.label, datum.value)),
    }
}

fn fill_polygon(points: &[Point<Pixels>], color: Hsla, window: &mut Window) {
    if points.len() < 3 || color.a <= 0. {
        return;
    }
    let mut path = PathBuilder::fill();
    path.add_polygon(points, true);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn stroke_polyline(points: &[Point<Pixels>], width: Pixels, color: Hsla, window: &mut Window) {
    if points.len() < 2 || color.a <= 0. {
        return;
    }
    let mut path = PathBuilder::stroke(width);
    path.add_polygon(points, false);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn fill_dot(center: Point<Pixels>, radius: Pixels, color: Hsla, window: &mut Window) {
    if color.a <= 0. {
        return;
    }
    let steps = 20usize;
    let points: Vec<Point<Pixels>> = (0..steps)
        .map(|step| {
            let angle = step as f32 / steps as f32 * TAU;
            point(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            )
        })
        .collect();
    fill_polygon(&points, color, window);
}

fn paint_ring(bounds: gpui::Bounds<Pixels>, slices: &[RingSlice], total: u32, window: &mut Window) {
    if total == 0 || slices.is_empty() {
        return;
    }
    let center = point(
        bounds.origin.x + bounds.size.width / 2.,
        bounds.origin.y + bounds.size.height / 2.,
    );
    let outer = bounds.size.width.min(bounds.size.height) / 2.;
    let inner = outer * DONUT_INNER;
    if slices.len() == 1 {
        paint_full_ring(center, outer, inner, slices[0].color, window);
        return;
    }
    let mut start = -FRAC_PI_2;
    for slice in slices {
        let sweep = slice.value as f32 / total as f32 * TAU;
        let gap = SLICE_GAP.min(sweep * 0.4);
        let from = start + gap / 2.;
        let to = start + sweep - gap / 2.;
        if to > from {
            paint_ring_slice(center, outer, inner, from, to - from, slice.color, window);
        }
        start += sweep;
    }
}

fn paint_full_ring(
    center: Point<Pixels>,
    outer: Pixels,
    inner: Pixels,
    color: Hsla,
    window: &mut Window,
) {
    if color.a <= 0. {
        return;
    }
    let mid = (outer + inner) / 2.;
    let width = outer - inner;
    let steps = CIRCLE_STEPS as usize;
    let points: Vec<Point<Pixels>> = (0..steps)
        .map(|step| {
            let angle = step as f32 / steps as f32 * TAU;
            point(center.x + mid * angle.cos(), center.y + mid * angle.sin())
        })
        .collect();
    let mut path = PathBuilder::stroke(width);
    path.add_polygon(&points, true);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn paint_ring_slice(
    center: Point<Pixels>,
    outer: Pixels,
    inner: Pixels,
    start: f32,
    sweep: f32,
    color: Hsla,
    window: &mut Window,
) {
    let steps = ((sweep / TAU) * CIRCLE_STEPS).ceil().max(2.) as usize;
    let mut points = Vec::with_capacity((steps + 1) * 2);
    for step in 0..=steps {
        let angle = start + sweep * step as f32 / steps as f32;
        points.push(point(
            center.x + outer * angle.cos(),
            center.y + outer * angle.sin(),
        ));
    }
    for step in (0..=steps).rev() {
        let angle = start + sweep * step as f32 / steps as f32;
        points.push(point(
            center.x + inner * angle.cos(),
            center.y + inner * angle.sin(),
        ));
    }
    fill_polygon(&points, color, window);
}

fn paint_line(
    bounds: gpui::Bounds<Pixels>,
    points: &[PlotPoint],
    grid: Hsla,
    area: Hsla,
    line: Hsla,
    window: &mut Window,
) {
    if points.is_empty() {
        return;
    }
    let left = bounds.origin.x;
    let right = bounds.origin.x + bounds.size.width;
    let top = bounds.origin.y + LINE_TOP;
    let bottom = bounds.origin.y + bounds.size.height - LINE_BOTTOM;
    let span = bottom - top;
    let y_at = |fraction: f32| bottom - span * fraction;
    for fraction in [0.0f32, 0.5, 1.0] {
        let y = y_at(fraction);
        stroke_polyline(&[point(left, y), point(right, y)], px(1.), grid, window);
    }
    let coords: Vec<Point<Pixels>> = points
        .iter()
        .enumerate()
        .map(|(index, plotted)| {
            let x = left + bounds.size.width * ((index as f32 + 0.5) / points.len() as f32);
            point(x, y_at(plotted.fraction))
        })
        .collect();
    if let (Some(first), Some(last)) = (coords.first(), coords.last()) {
        if coords.len() > 1 {
            let mut shape = coords.clone();
            shape.push(point(last.x, bottom));
            shape.push(point(first.x, bottom));
            fill_polygon(&shape, area, window);
            stroke_polyline(&coords, LINE_STROKE, line, window);
        }
        for coord in &coords {
            fill_dot(*coord, POINT_RADIUS, line, window);
        }
    }
}
