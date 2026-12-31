//! A multi-line text field. It edits and selects as [`Input`] does, over text that wraps onto
//! several rows: it shows a few rows at rest, grows to a few more, and then scrolls to keep the
//! caret in sight. Enter starts a new paragraph. Tab is left to the form that holds the field, so
//! it moves on to the next control.

mod layout;

use std::ops::Range;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Bounds, BoxShadow, ClipboardItem, ClipboardKind, Context, CursorStyle, EntityInputHandler,
    FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    SharedString, Task, UTF16Selection, Window, div, point, size,
};

use super::element::{FOCUS_EDGE, FOCUS_RING, GAP, INSET, RING_WIDTH};
use super::{
    Backspace, BackspaceWord, CARET, Copy, Cut, Delete, DeleteWord, End, Home, INPUT_CONTEXT,
    Input, Left, Motion, Paste, Right, SelectAll, SelectEnd, SelectHome, SelectLeft, SelectRight,
    SelectWordLeft, SelectWordRight, Space, WordLeft, WordRight, clamp_offset, clamp_range,
    next_boundary, next_word, offset_from_utf16, offset_to_utf16, previous_boundary, previous_word,
    word_at,
};
use crate::form::Submit;
use crate::menu::{Menu, MenuItem};
use crate::motion::{animates, mix};
use crate::popup::Popup;
use crate::theme::ActiveTheme as _;
use layout::Lines;

/// The rows the field shows at rest, and the most it grows to before it scrolls.
const MIN_ROWS: usize = 3;
const MAX_ROWS: usize = 6;

pub struct TextArea {
    focus_handle: FocusHandle,
    hint: SharedString,
    /// What a screen reader calls the field, when that differs from its hint.
    name: Option<SharedString>,
    content: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    /// The text as last painted, which maps offsets to where they sit on screen.
    lines: Lines,
    /// Where the field's box lay when it was last painted.
    bounds: Option<Bounds<Pixels>>,
    /// How far the text is scrolled up under the field.
    scroll: Pixels,
    selecting: bool,
    /// Where the edit menu is open, when it is.
    context_menu: Option<Point<Pixels>>,
    /// The pending touch long-press that opens the edit menu.
    long_press: Option<Task<()>>,
    /// When the focus ring last came or went, so the render can fade it between the two.
    ring: crate::motion::Movement,
}

impl TextArea {
    pub fn new(hint: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            hint: hint.into(),
            name: None,
            content: SharedString::default(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            lines: Lines::default(),
            bounds: None,
            scroll: Pixels::ZERO,
            selecting: false,
            context_menu: None,
            long_press: None,
            ring: crate::motion::Movement::new(false),
        }
    }

    /// Names the field for screen readers, as [`Input::name`].
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.content = text.into();
        self.selected_range = self.content.len()..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle, cx);
    }

    fn placeholder(&self) -> SharedString {
        self.hint.clone()
    }

    fn cursor(&self) -> usize {
        match self.selection_reversed {
            true => self.selected_range.start,
            false => self.selected_range.end,
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = clamp_offset(&self.content, offset);
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = clamp_offset(&self.content, offset);
        match self.selection_reversed {
            true => self.selected_range.start = offset,
            false => self.selected_range.end = offset,
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify();
    }

    /// Moves the caret by `motion`, or, with a selection, collapses it to the side `backward`
    /// names, as [`Input`] does.
    fn step(&mut self, motion: Motion, backward: bool, cx: &mut Context<Self>) {
        let offset = match (self.selected_range.is_empty(), backward) {
            (true, _) => motion(&self.content, self.cursor()),
            (false, true) => self.selected_range.start,
            (false, false) => self.selected_range.end,
        };
        self.move_to(offset, cx);
    }

    fn extend(&mut self, motion: Motion, cx: &mut Context<Self>) {
        self.select_to(motion(&self.content, self.cursor()), cx);
    }

    fn erase(&mut self, motion: Motion, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.extend(motion, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.step(previous_boundary, true, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.step(next_boundary, false, cx);
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.step(previous_word, true, cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.step(next_word, false, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.extend(previous_boundary, cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.extend(next_boundary, cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.extend(previous_word, cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.extend(next_word, cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_everything(cx);
    }

    fn select_everything(&mut self, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx);
    }

    /// Home and End go to the start and end of the paragraph the caret is in.
    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(line_start(&self.content, self.cursor()), cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(line_end(&self.content, self.cursor()), cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(line_start(&self.content, self.cursor()), cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(line_end(&self.content, self.cursor()), cx);
    }

    fn space(&mut self, _: &Space, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, " ", window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.erase(previous_boundary, window, cx);
    }

    fn backspace_word(&mut self, _: &BackspaceWord, window: &mut Window, cx: &mut Context<Self>) {
        self.erase(previous_word, window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        self.erase(next_boundary, window, cx);
    }

    fn delete_word(&mut self, _: &DeleteWord, window: &mut Window, cx: &mut Context<Self>) {
        self.erase(next_word, window, cx);
    }

    fn write_selection(&self, cx: &mut Context<Self>) -> bool {
        let range = clamp_range(&self.content, &self.selected_range);
        if range.is_empty() {
            return false;
        }
        cx.write_clipboard(
            ClipboardKind::Standard,
            ClipboardItem::new_string(self.content[range].to_owned()),
        );
        true
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        self.write_selection(cx);
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.write_selection(cx) {
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    /// Pastes the clipboard over the selection, keeping its line breaks.
    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pasted) = cx
            .read_clipboard(ClipboardKind::Standard)
            .and_then(|item| item.text())
        else {
            return;
        };
        let pasted = pasted.replace("\r\n", "\n").replace('\r', "\n");
        self.replace_text_in_range(None, &pasted, window, cx);
    }

    /// Enter inside a form arrives as the form's Submit, which the field answers with a new
    /// paragraph before the form can submit. Ctrl, Alt or Cmd never reach it, so Ctrl+Enter does
    /// not submit.
    fn submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, "\n", window, cx);
        cx.stop_propagation();
    }

    /// Up and Down move the caret between rows, and Enter starts a paragraph where no form
    /// claims it. The keys with Ctrl, Alt or Cmd are left alone.
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = event.keystroke.modifiers;
        if keys.control || keys.alt || keys.platform || keys.function {
            return;
        }
        match event.keystroke.key.as_str() {
            "enter" => self.replace_text_in_range(None, "\n", window, cx),
            "up" => self.vertical(false, keys.shift, cx),
            "down" => self.vertical(true, keys.shift, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Moves the caret one row up or down, keeping its column where the row allows. Above the
    /// first row it goes to the start of the text, and below the last to the end.
    fn vertical(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let at = self.lines.position(self.cursor());
        let line_height = self.lines.line_height;
        let y = match down {
            true => at.y + line_height,
            false => at.y - line_height,
        };
        let offset = match (y < Pixels::ZERO, y >= self.lines.height()) {
            (true, _) => 0,
            (_, true) => self.content.len(),
            _ => self.lines.offset_at(point(at.x, y)),
        };
        match extend {
            true => self.select_to(offset, cx),
            false => self.move_to(offset, cx),
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.focus(window, cx);
        self.context_menu = None;
        self.long_press = None;
        self.selecting = true;
        if crate::layout::compact_app(cx) {
            let weak = cx.weak_entity();
            let at = event.position;
            self.long_press = Some(cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;
                weak.update(cx, |this, cx| {
                    if this.selecting && this.context_menu.is_none() {
                        this.selecting = false;
                        this.context_menu = Some(at);
                        cx.notify();
                    }
                })
                .ok();
            }));
        }
        let offset = self.offset_for(event.position);
        match (event.click_count, event.modifiers.shift) {
            (0 | 1, true) => self.select_to(offset, cx),
            (0 | 1, false) => self.move_to(offset, cx),
            (2, _) => {
                let word = word_at(&self.content, offset);
                self.move_to(word.start, cx);
                self.select_to(word.end, cx);
            }
            _ => self.select_everything(cx),
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
        self.long_press = None;
    }

    /// Extends a drag selection to the text under `position`, which may lie outside the field.
    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.selecting {
            self.long_press = None;
            let offset = self.offset_for(position);
            self.select_to(offset, cx);
        }
    }

    /// The offset of the text nearest to `position` on screen, as of the last paint.
    fn offset_for(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.bounds else {
            return 0;
        };
        let at = point(
            position.x - bounds.left(),
            position.y - bounds.top() + self.scroll,
        );
        clamp_offset(&self.content, self.lines.offset_at(at))
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let range = clamp_range(&self.content, range);
        offset_to_utf16(&self.content, range.start)..offset_to_utf16(&self.content, range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let start = offset_from_utf16(&self.content, range.start);
        start..offset_from_utf16(&self.content, range.end).max(start)
    }

    fn edited_range(&self, range_utf16: Option<&Range<usize>>) -> Range<usize> {
        let range = range_utf16
            .map(|range| self.range_from_utf16(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        clamp_range(&self.content, &range)
    }

    fn splice(&mut self, range: &Range<usize>, text: &str) {
        self.content =
            (self.content[..range.start].to_owned() + text + &self.content[range.end..]).into();
    }
}

/// The offset where the paragraph holding `offset` starts.
fn line_start(text: &str, offset: usize) -> usize {
    text[..clamp_offset(text, offset)]
        .rfind('\n')
        .map_or(0, |index| index + 1)
}

/// The offset where the paragraph holding `offset` ends, before its line break.
fn line_end(text: &str, offset: usize) -> usize {
    let offset = clamp_offset(text, offset);
    text[offset..]
        .find('\n')
        .map_or(text.len(), |index| offset + index)
}

impl Focusable for TextArea {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TextArea {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = clamp_range(&self.content, &self.range_from_utf16(&range_utf16));
        actual.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.edited_range(range_utf16.as_ref());
        self.splice(&range, text);

        let caret = range.start + text.len();
        self.selected_range = caret..caret;
        self.selection_reversed = false;
        self.marked_range.take();
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.edited_range(range_utf16.as_ref());
        self.splice(&range, text);

        let caret = range.start + text.len();
        self.marked_range = (!text.is_empty()).then_some(range.start..caret);
        let selected = selected
            .map(|utf16| {
                range.start + offset_from_utf16(text, utf16.start)
                    ..range.start + offset_from_utf16(text, utf16.end)
            })
            .unwrap_or(caret..caret);
        self.selected_range = clamp_range(&self.content, &selected);
        self.selection_reversed = false;
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = clamp_range(&self.content, &self.range_from_utf16(&range_utf16));
        let at = self.lines.position(range.start);
        let origin = point(bounds.left() + at.x, bounds.top() + at.y - self.scroll);
        Some(Bounds::new(origin, size(CARET, self.lines.line_height)))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(offset_to_utf16(&self.content, self.offset_for(position)))
    }
}

impl Render for TextArea {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let focused = self.focus_handle.is_focused(window);
        // The focus ring and the edge fade as the field takes or lets go of the focus, drawn frame
        // by frame here as `Input` draws its own, so the field keeps its role for screen readers.
        let turned = self.ring.turning(focused);
        let shown = match self.ring.progress().filter(|_| animates(cx) && turned) {
            Some(t) => {
                window.request_animation_frame();
                match focused {
                    true => t,
                    false => 1. - t,
                }
            }
            None => f32::from(u8::from(focused)),
        };
        let edge = mix(theme.border, theme.primary.opacity(FOCUS_EDGE), shown);
        let context_menu = self.context_menu.map(|position| {
            let paste = cx
                .read_clipboard(ClipboardKind::Standard)
                .and_then(|item| item.text())
                .is_some();
            let empty = self.selected_range.is_empty();
            Popup::new(
                position,
                Menu::new("textarea-context-menu")
                    .item(
                        MenuItem::new("textarea-cut", "Cut")
                            .icon("icons/scissors.svg")
                            .when(empty, MenuItem::disabled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.cut(&Cut, window, cx);
                                this.context_menu = None;
                                cx.notify();
                            })),
                    )
                    .item(
                        MenuItem::new("textarea-copy", "Copy")
                            .icon("icons/copy.svg")
                            .when(empty, MenuItem::disabled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.copy(&Copy, window, cx);
                                this.context_menu = None;
                                cx.notify();
                            })),
                    )
                    .item(
                        MenuItem::new("textarea-paste", "Paste")
                            .icon("icons/clipboard-paste.svg")
                            .when(!paste, MenuItem::disabled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.paste(&Paste, window, cx);
                                this.context_menu = None;
                                cx.notify();
                            })),
                    )
                    .item(
                        MenuItem::new("textarea-select-all", "Select all")
                            .icon("icons/text-select.svg")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.select_all(&SelectAll, window, cx);
                                this.context_menu = None;
                                cx.notify();
                            })),
                    ),
            )
            .on_close(cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                cx.notify();
            }))
        });
        let ring = (shown > 0.).then(|| BoxShadow {
            color: theme.primary.opacity(FOCUS_RING * shown),
            offset: point(Pixels::ZERO, Pixels::ZERO),
            blur_radius: Pixels::ZERO,
            spread_radius: RING_WIDTH * shown,
            inset: false,
        });

        div()
            .id(&self.focus_handle)
            .role(gpui::accesskit::Role::MultilineTextInput)
            .map(|this| match self.name.as_ref() {
                Some(name) => this.aria_label(name.clone()),
                None => this.when(!self.hint.is_empty(), |this| {
                    this.aria_label(self.placeholder())
                }),
            })
            .w_full()
            .when(crate::layout::compact(window), |this| {
                this.min_h(crate::layout::TOUCH)
            })
            .px(gpui::rems(INSET))
            .py(gpui::rems(GAP))
            .rounded(theme.radius)
            .bg(Input::fill(cx))
            .border_1()
            .border_color(edge)
            .when_some(ring, |this, ring| this.shadow(vec![ring]))
            .overflow_hidden()
            .key_context(INPUT_CONTEXT)
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::backspace_word))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::space))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::submit))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.focus(window, cx);
                    this.long_press = None;
                    this.context_menu = Some(event.position);
                    cx.notify();
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(layout::Text { area: cx.entity() })
            .when_some(context_menu, |this, menu| this.child(menu))
    }
}
