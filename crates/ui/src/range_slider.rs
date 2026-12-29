//! A range slider: a track with two thumbs that picks an inclusive range, such
//! as the season years a collection spans. Each thumb steps by one whole
//! value; an end may be left open, which the owner reads as "any".
//!
//! The control is stateless: `lo`/`hi` (or `None` for an open end) come back
//! from the owner on every frame through `on_change`, which a drag move, a
//! click on the track or an arrow key press runs. The left thumb never passes
//! the right one; a thumb that would overtake clamps against it.
//!
//! Drawn from quads only. Arrows step the thumb the keyboard last touched
//! (Tab reaches the track; the default thumb is the left one), and dragging
//! follows the pointer for as long as the left button is held.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Div, ElementId, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Stateful, StyleRefinement, Window,
    canvas, div, px, relative,
};

use crate::theme::ActiveTheme as _;

/// What a drag, a click or an arrow key did to the range. Either side may be
/// `None`, which reads as an open end ("any").
pub type Change = Rc<dyn Fn(Option<i32>, Option<i32>, &mut Window, &mut App) + 'static>;

/// The diameter of a thumb, and the height the track stands at.
const THUMB: Pixels = px(14.);
/// The thickness of the rail and of the selected span.
const RAIL: Pixels = px(4.);
/// How much taller than the rail the hitbox stands, so a drag that wanders
/// off the rail keeps steering its thumb.
const HIT: Pixels = px(8.);

/// Which thumb a press or the keyboard is working on.
#[derive(Clone, Copy, PartialEq)]
enum Thumb {
    Low,
    High,
}

/// What the control keeps between frames: where the track is, which thumb is
/// held or stepped, and the focus the arrow keys are heard from.
struct SliderState {
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    drag: Rc<Cell<Option<Thumb>>>,
    keyboard: Rc<Cell<Thumb>>,
    focus: FocusHandle,
}

#[derive(IntoElement)]
pub struct RangeSlider {
    base: Div,
    key: ElementId,
    /// The inclusive lower bound, or `None` for an open start.
    lo: Option<i32>,
    /// The inclusive upper bound, or `None` for an open end.
    hi: Option<i32>,
    min: i32,
    max: i32,
    /// How far one arrow press steps a thumb, in whole values. A drag also
    /// lands on this grid, so a thumb only ever stands where the arrows can
    /// step to.
    stride: i32,
    /// What a screen reader calls the control.
    name: SharedString,
    on_change: Option<Change>,
}

impl RangeSlider {
    /// A slider over the whole values `min`..=`max`, whose thumbs sit at `lo`
    /// and `hi` — or at the ends where they are open.
    #[track_caller]
    pub fn new(
        key: impl Into<ElementId>,
        lo: Option<i32>,
        hi: Option<i32>,
        min: i32,
        max: i32,
    ) -> Self {
        let key = key.into();
        Self {
            base: div(),
            key,
            lo,
            hi,
            min: min.min(max),
            max: max.max(min),
            stride: 1,
            name: SharedString::default(),
            on_change: None,
        }
    }

    /// Steps a thumb by `stride` whole values per arrow press, and snaps
    /// drags onto the same grid.
    pub fn step(mut self, stride: i32) -> Self {
        self.stride = stride.max(1);
        self
    }

    /// Names the control for screen readers, after the value it edits.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = name.into();
        self
    }

    /// Runs `change` when a drag, a click on the track or an arrow key moves a
    /// thumb.
    pub fn on_change(
        mut self,
        change: impl Fn(Option<i32>, Option<i32>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(change));
        self
    }
}

impl Styled for RangeSlider {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for RangeSlider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            mut base,
            key,
            lo,
            hi,
            min,
            max,
            stride,
            name,
            on_change,
        } = self;
        let overrides = std::mem::take(base.style());

        let theme = *cx.theme();
        let state = window.use_keyed_state(key.clone(), cx, |_, cx| SliderState {
            bounds: Rc::default(),
            drag: Rc::default(),
            keyboard: Rc::new(Cell::new(Thumb::Low)),
            focus: cx.focus_handle(),
        });
        let state = state.read(cx);

        let open_lo = lo.unwrap_or(min);
        let open_hi = hi.unwrap_or(max);
        let (lo_v, hi_v) = (open_lo.min(open_hi), open_hi.max(open_lo));
        let span = (max - min).max(1);
        let low_at = (lo_v - min) as f32 / span as f32;
        let high_at = (hi_v - min) as f32 / span as f32;

        let bounds = state.bounds.clone();
        let drag = state.drag.clone();
        let keyboard = state.keyboard.clone();
        let focus = state.focus.clone();

        // Steps the keyboard's thumb by one whole value, clamping it against
        // the other one, and hands the range to the owner.
        let step = {
            let on_change = on_change.clone();
            let keyboard = keyboard.clone();
            move |up: bool, window: &mut Window, cx: &mut App| {
                let Some(change) = on_change.as_ref() else {
                    return;
                };
                let delta = match up {
                    true => stride,
                    false => -stride,
                };
                let next = match keyboard.get() {
                    Thumb::Low => Some((lo.unwrap_or(min) + delta).max(min).min(open_hi.max(min))),
                    Thumb::High => Some((hi.unwrap_or(max) + delta).min(max).max(open_lo.min(max))),
                };
                change_with(change, keyboard.get(), next, lo, hi, window, cx);
            }
        };

        // While a thumb is held, moves over the track steer it — the hitbox
        // stands taller than the rail, so a drag that wanders off it keeps
        // working — and a release anywhere ends it.
        let steering = {
            let on_change = on_change.clone();
            let bounds = bounds.clone();
            let drag = drag.clone();
            move |event: &MouseMoveEvent, window: &mut gpui::Window, cx: &mut App| {
                let Some(held) = drag.get() else {
                    return;
                };
                if event.pressed_button != Some(MouseButton::Left) {
                    drag.take();
                    cx.refresh_windows();
                    return;
                }
                let Some(change) = on_change.as_ref() else {
                    return;
                };
                if let Some(value) = value_at(&bounds, event.position, min, max, stride) {
                    let next = match held {
                        Thumb::Low => Some(value.min(open_hi.max(min))),
                        Thumb::High => Some(value.max(open_lo.min(max))),
                    };
                    change_with(change, held, next, lo, hi, window, cx);
                }
            }
        };
        let released = {
            let drag = drag.clone();
            move |_: &MouseUpEvent, _: &mut gpui::Window, cx: &mut App| {
                if drag.take().is_some() {
                    cx.refresh_windows();
                }
            }
        };

        // A press on the track picks the nearer thumb and moves it to the
        // click; holding it then drags that thumb.
        let pressed = {
            let on_change = on_change.clone();
            let bounds = bounds.clone();
            move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                let Some(change) = on_change.as_ref() else {
                    return;
                };
                let Some(value) = value_at(&bounds, event.position, min, max, stride) else {
                    return;
                };
                let to_low = distance(event.position.x, &bounds, min, max, open_lo);
                let to_high = distance(event.position.x, &bounds, min, max, open_hi);
                let thumb = match (to_low, to_high) {
                    (Some(to_low), Some(to_high)) if to_high < to_low => Thumb::High,
                    _ => Thumb::Low,
                };
                keyboard.set(thumb);
                drag.set(Some(thumb));
                let next = match thumb {
                    Thumb::Low => Some(value.min(open_hi.max(min))),
                    Thumb::High => Some(value.max(open_lo.min(max))),
                };
                change_with(change, thumb, next, lo, hi, window, cx);
            }
        };

        let thumb_face = |at: f32| {
            div()
                .absolute()
                .top_0()
                .left(relative(at))
                .size(THUMB)
                .ml(-THUMB / 2.)
                .rounded_full()
                .bg(theme.popover)
                .border_2()
                .border_color(theme.primary)
                .shadow_sm()
                .cursor_pointer()
        };

        let mut track: Stateful<Div> = base
            .id((key, "track"))
            .relative()
            .flex_1()
            .min_w_0()
            .h(THUMB)
            .pt(HIT)
            .pb(HIT)
            .flex()
            .items_center()
            .role(gpui::accesskit::Role::Slider)
            .aria_label(name)
            .aria_description(SharedString::from(format!("{min}–{max}")))
            .track_focus(&focus)
            .on_mouse_down(MouseButton::Left, pressed)
            .on_mouse_move(steering)
            .on_mouse_up(MouseButton::Left, released.clone())
            .on_mouse_up_out(MouseButton::Left, released.clone())
            .on_key_down({
                let step = step.clone();
                move |event: &KeyDownEvent, window, cx| match event.keystroke.key.as_str() {
                    "left" | "down" => {
                        cx.stop_propagation();
                        step(false, window, cx);
                    }
                    "right" | "up" => {
                        cx.stop_propagation();
                        step(true, window, cx);
                    }
                    _ => {}
                }
            })
            .child(
                // The travel row: the geometry every thumb, the span and the
                // click mapping share. Its margins pull it in by half a thumb
                // at each end, so a thumb centred on the rail's end stays
                // inside the track, flush with it, and never overhangs.
                div()
                    .flex_1()
                    .min_w_0()
                    .mx(THUMB / 2.)
                    .h(THUMB)
                    .relative()
                    // An invisible quad stretched over the row, which reports
                    // the row's own bounds; the click and drag mapping reads
                    // the positions off them.
                    .child(
                        canvas(move |found, _, _| bounds.set(Some(found)), |_, _, _, _| {})
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .right_0(),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .w_full()
                            .top((THUMB - RAIL) / 2.)
                            .h(RAIL)
                            .rounded_full()
                            .bg(theme.muted),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(relative(low_at))
                            .w(relative(high_at - low_at))
                            .top((THUMB - RAIL) / 2.)
                            .h(RAIL)
                            .rounded_full()
                            .bg(theme.primary),
                    )
                    .child(thumb_face(low_at))
                    .child(thumb_face(high_at)),
            );
        if focus.is_focused(window) {
            track = track
                .border_1()
                .border_color(theme.border)
                .rounded(theme.radius);
        }
        track.style().refine(&overrides);
        track
    }
}

/// Calls `change` with the range the moved thumb's new value makes, keeping the
/// other side as the owner stored it.
fn change_with(
    change: &Change,
    thumb: Thumb,
    next: Option<i32>,
    lo: Option<i32>,
    hi: Option<i32>,
    window: &mut Window,
    cx: &mut App,
) {
    let (lo, hi) = match thumb {
        Thumb::Low => (next, hi),
        Thumb::High => (lo, next),
    };
    change(lo, hi, window, cx);
}

/// The value the click or drag at `at` picks, from the travel row's bounds the
/// last frame painted — a thumb's centre stands at `row.left + frac·row.width`,
/// so the mapping reads the fraction straight off, snapped onto the stride's
/// grid. `None` before the first paint places the row.
fn value_at(
    bounds: &Cell<Option<Bounds<Pixels>>>,
    at: Point<Pixels>,
    min: i32,
    max: i32,
    stride: i32,
) -> Option<i32> {
    let bounds = bounds.get()?;
    let room = bounds.size.width.max(px(1.));
    let frac = ((at.x - bounds.left()) / room).clamp(0., 1.);
    Some(
        snapped(
            min + ((max - min) as f32 * frac).round() as i32,
            min,
            stride,
        )
        .max(min)
        .min(max),
    )
}

/// Rounds `value` onto the stride's grid, counting from `min`.
fn snapped(value: i32, min: i32, stride: i32) -> i32 {
    min + ((value - min) as f32 / stride as f32).round() as i32 * stride
}

/// How far `x` sits from the centre of the thumb that stands at `value`.
fn distance(
    x: Pixels,
    bounds: &Cell<Option<Bounds<Pixels>>>,
    min: i32,
    max: i32,
    value: i32,
) -> Option<f32> {
    let bounds = bounds.get()?;
    let room = bounds.size.width.max(px(1.));
    let span = (max - min).max(1);
    let at = bounds.left() + room * ((value - min) as f32 / span as f32);
    Some((x - at).abs().into())
}
