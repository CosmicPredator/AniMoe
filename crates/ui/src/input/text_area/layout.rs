//! The laid-out text of a [`TextArea`]: each paragraph shaped and wrapped to the width the
//! field gives it, and the caret, selection and hit-testing read back from that layout.

use std::ops::Range;

use gpui::{
    App, AvailableSpace, Bounds, ContentMask, DispatchPhase, Element, ElementInputHandler, Entity,
    GlobalElementId, InspectorElementId, LayoutId, MouseMoveEvent, PaintQuad, Pixels, Point,
    ShapedLine, Style, TextAlign, TextRun, TextStyle, Window, WrappedLine, fill, point, relative,
    size,
};

use super::{MAX_ROWS, MIN_ROWS, TextArea};
use crate::input::{CARET, CARET_LINES};
use crate::theme::ActiveTheme as _;

/// One paragraph of the text: the run of it between two line breaks, shaped as wrapped rows.
#[derive(Clone, Default)]
struct Paragraph {
    /// Where the paragraph starts in the text, in bytes.
    start: usize,
    line: WrappedLine,
}

/// The rows a paragraph takes up: one for the text, one more for each place it wraps.
fn rows_of(paragraph: &Paragraph) -> usize {
    paragraph.line.wrap_boundaries.len() + 1
}

/// The text laid out paragraph by paragraph, each row `line_height` tall.
#[derive(Clone, Default)]
pub(super) struct Lines {
    pub(super) line_height: Pixels,
    paragraphs: Vec<Paragraph>,
}

impl Lines {
    /// Shapes `text` wrapped to `width`, one paragraph for each line break in it.
    pub(super) fn shape(
        text: &str,
        style: &TextStyle,
        width: Option<Pixels>,
        line_height: Pixels,
        window: &Window,
    ) -> Self {
        let font_size = style.font_size.to_pixels(window.rem_size());
        let mut start = 0;
        let paragraphs = text
            .split('\n')
            .map(|text| {
                let paragraph = Paragraph {
                    start,
                    line: shape_paragraph(text, style, font_size, width, window),
                };
                start += text.len() + 1;
                paragraph
            })
            .collect();
        Self {
            line_height,
            paragraphs,
        }
    }

    /// The rows the text takes up, at least one.
    pub(super) fn rows(&self) -> usize {
        self.paragraphs.iter().map(rows_of).sum::<usize>().max(1)
    }

    /// The height of every row of the text.
    pub(super) fn height(&self) -> Pixels {
        self.line_height * self.rows() as f32
    }

    /// Where paragraph `index` starts from the top of the text.
    fn top(&self, index: usize) -> Pixels {
        self.line_height * self.paragraphs[..index].iter().map(rows_of).sum::<usize>() as f32
    }

    /// The paragraph that holds `offset`, which is the last one starting at or before it.
    fn paragraph_at(&self, offset: usize) -> usize {
        self.paragraphs
            .partition_point(|paragraph| paragraph.start <= offset)
            .saturating_sub(1)
    }

    /// Where the caret sits for `offset`, from the top left of the text.
    pub(super) fn position(&self, offset: usize) -> Point<Pixels> {
        let index = self.paragraph_at(offset);
        let Some(paragraph) = self.paragraphs.get(index) else {
            return Point::default();
        };
        let local = offset
            .saturating_sub(paragraph.start)
            .min(paragraph.line.len());
        let at = paragraph
            .line
            .position_for_index(local, self.line_height)
            .unwrap_or_default();
        point(at.x, self.top(index) + at.y)
    }

    /// The offset of the text under `at`, which is from the top left of the text. A point below
    /// the last row lands at the end of the text.
    pub(super) fn offset_at(&self, at: Point<Pixels>) -> usize {
        let last = self.paragraphs.len().saturating_sub(1);
        let mut top = Pixels::ZERO;
        for (index, paragraph) in self.paragraphs.iter().enumerate() {
            let height = self.line_height * rows_of(paragraph) as f32;
            if at.y < top + height || index == last {
                let local = point(at.x, (at.y - top).max(Pixels::ZERO));
                let within = paragraph
                    .line
                    .closest_index_for_position(local, self.line_height)
                    .unwrap_or_else(|index| index);
                return paragraph.start + within.min(paragraph.line.len());
            }
            top += height;
        }
        0
    }

    /// The rectangles `range` covers, from the top left of the text, each as wide as `width` at
    /// most. A line break inside the range is not drawn.
    pub(super) fn selection(&self, range: &Range<usize>, width: Pixels) -> Vec<Bounds<Pixels>> {
        let mut quads = Vec::new();
        for paragraph in &self.paragraphs {
            let end = paragraph.start + paragraph.line.len();
            let from = range.start.max(paragraph.start);
            let to = range.end.min(end);
            if from >= to {
                continue;
            }
            let first = self.position(from);
            let last = self.position(to);
            let rows = ((last.y - first.y) / self.line_height).round() as usize;
            for row in 0..=rows {
                let y = first.y + self.line_height * row as f32;
                let left = match row == 0 {
                    true => first.x,
                    false => Pixels::ZERO,
                };
                let right = match row == rows {
                    true => last.x,
                    false => width,
                };
                if right > left {
                    quads.push(Bounds::from_corners(
                        point(left, y),
                        point(right, y + self.line_height),
                    ));
                }
            }
        }
        quads
    }

    /// Paints every paragraph from `origin`, which is where the text's top left lands.
    fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let mut top = Pixels::ZERO;
        for paragraph in &self.paragraphs {
            paragraph
                .line
                .paint(
                    point(origin.x, origin.y + top),
                    self.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
            top += self.line_height * rows_of(paragraph) as f32;
        }
    }
}

/// One paragraph shaped and wrapped to `width`. Empty text has no shaped row, so it takes the
/// default, which is one empty row.
fn shape_paragraph(
    text: &str,
    style: &TextStyle,
    font_size: Pixels,
    width: Option<Pixels>,
    window: &Window,
) -> WrappedLine {
    let run = TextRun {
        len: text.len(),
        font: style.font(),
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_text(text.to_owned().into(), font_size, &[run], width, None)
        .ok()
        .and_then(|lines| lines.into_iter().next())
        .unwrap_or_default()
}

/// The element that lays the text out, paints it and takes the keyboard for its field.
pub(super) struct Text {
    pub(super) area: Entity<TextArea>,
}

pub(super) struct Painted {
    lines: Lines,
    /// Where the text's top left lands, which is above the field's top by the scroll.
    origin: Point<Pixels>,
    caret: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
    placeholder: Option<ShapedLine>,
}

impl Element for Text {
    type RequestLayoutState = ();
    type PrepaintState = Painted;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    /// The field takes the width it is given, and as many rows as its text wants, kept between
    /// the rows it rests at and the most it grows to.
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let area = self.area.read(cx);
        let text = area.content.clone();
        let style = window.text_style();
        let line_height = window.line_height();
        let mut layout = Style::default();
        layout.size.width = relative(1.).into();
        let id = window.request_measured_layout(layout, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let rows = Lines::shape(&text, &style, width, line_height, window)
                .rows()
                .clamp(MIN_ROWS, MAX_ROWS);
            size(width.unwrap_or_default(), line_height * rows as f32)
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let theme = *cx.theme();
        let area = self.area.read(cx);
        let style = window.text_style();
        let line_height = window.line_height();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let lines = Lines::shape(
            &area.content,
            &style,
            Some(bounds.size.width),
            line_height,
            window,
        );
        let selected = area.selected_range.clone();
        let cursor = match area.selection_reversed {
            true => area.selected_range.start,
            false => area.selected_range.end,
        };
        let placeholder = area.placeholder();
        let focused = area.focus_handle.is_focused(window);
        let scroll = scroll_for(
            area.scroll,
            lines.position(cursor).y,
            line_height,
            lines.height(),
            bounds.size.height,
        );
        let origin = point(bounds.left(), bounds.top() - scroll);
        let at = lines.position(cursor);

        let empty = area.content.is_empty();
        let (selection, caret) = match (focused, selected.is_empty()) {
            (true, false) => (
                lines
                    .selection(&selected, bounds.size.width)
                    .into_iter()
                    .map(|rect| {
                        fill(
                            Bounds::new(
                                point(origin.x + rect.origin.x, origin.y + rect.origin.y),
                                rect.size,
                            ),
                            theme.selection.opacity(0.4),
                        )
                    })
                    .collect(),
                None,
            ),
            (true, true) => (
                Vec::new(),
                Some(fill(
                    Bounds::new(
                        point(
                            origin.x + at.x,
                            origin.y + at.y + (line_height - font_size * CARET_LINES) / 2.,
                        ),
                        size(CARET, font_size * CARET_LINES),
                    ),
                    theme.foreground,
                )),
            ),
            (false, _) => (Vec::new(), None),
        };
        let placeholder = (empty && !placeholder.is_empty()).then(|| {
            let run = TextRun {
                len: placeholder.len(),
                font: style.font(),
                color: theme.muted_foreground,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(placeholder, font_size, &[run], None)
        });

        self.area.update(cx, |area, _| area.scroll = scroll);
        Painted {
            lines,
            origin,
            caret,
            selection,
            placeholder,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        painted: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.area.read(cx).focus_handle.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.area.clone()),
            cx,
        );

        let focused = focus.is_focused(window);
        // Text scrolled out of the field is cut at its edges, so the rows above and below it stay
        // clear of the field's border.
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(placeholder) = painted.placeholder.take() {
                placeholder
                    .paint(
                        bounds.origin,
                        window.line_height(),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
            }
            if focused {
                for quad in painted.selection.drain(..) {
                    window.paint_quad(quad);
                }
            }
            painted.lines.paint(painted.origin, window, cx);
            if focused && let Some(caret) = painted.caret.take() {
                window.paint_quad(caret);
            }
        });

        // A drag that began in the field follows the pointer anywhere in the window until the
        // button comes up, so the selection can run past the field's edges, as in `Input`.
        let area = self.area.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && event.dragging() {
                area.update(cx, |area, cx| area.drag_to(event.position, cx));
            }
        });

        let lines = std::mem::take(&mut painted.lines);
        self.area.update(cx, |area, _| {
            area.lines = lines;
            area.bounds = Some(bounds);
        });
    }
}

/// The scroll that keeps the caret's row in the field: unchanged while the row is in view, and
/// otherwise the least that brings it in, never past the text's end.
fn scroll_for(
    scroll: Pixels,
    caret_y: Pixels,
    line_height: Pixels,
    content: Pixels,
    visible: Pixels,
) -> Pixels {
    let max = (content - visible).max(Pixels::ZERO);
    let mut scroll = scroll.min(max);
    if caret_y < scroll {
        scroll = caret_y;
    }
    if caret_y + line_height > scroll + visible {
        scroll = caret_y + line_height - visible;
    }
    scroll.min(max).max(Pixels::ZERO)
}
