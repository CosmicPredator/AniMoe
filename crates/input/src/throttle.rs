//! Shortcuts that open or close a screen, panel or window state act on every deliberate press,
//! but a held key repeats them at most once per the throttle's span, so holding one does not
//! flicker the screen open and shut.

use std::any::TypeId;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{Action, App, DispatchPhase, Global, MouseDownEvent, canvas};

use crate::{Refresh, ToggleSidebar, ToggleWindowFullscreen};

/// When each throttled action last acted, kept only while no key was released and no mouse
/// button pressed since, which is what tells a held key's repeat from a new press. An action
/// throttled with two spans keeps a clock per span.
#[derive(Default)]
struct Presses(HashMap<(TypeId, Duration), Instant>);

impl Global for Presses {}

impl Presses {
    /// Answers whether a press of `action` at `now` goes through. Only a press that goes
    /// through starts the quiet time, so a held key acts once per `span` rather than once.
    fn press(&mut self, action: TypeId, span: Duration, now: Instant) -> bool {
        let passes = self
            .0
            .get(&(action, span))
            .is_none_or(|last| now.saturating_duration_since(*last) >= span);
        if passes {
            self.0.insert((action, span), now);
        }
        passes
    }

    /// Forgets every toggle's last press, so the next press of any of them is a new one.
    fn release(&mut self) {
        self.0.clear();
    }
}

/// Throttles the toggle and refresh actions for everything under an element, which is the
/// window's root.
pub trait Throttle: InteractiveElement + ParentElement + Sized {
    /// Drops a key repeat of sidebar, window fullscreen or refresh that comes within `span`
    /// of the last press that acted. Actions carry no repeat flag and run before key
    /// listeners, so a press counts as a repeat when no key went up and no mouse button went
    /// down since that action last acted. It listens in the capture phase, so it sees each
    /// press before any view that handles it. Mouse buttons are heard for the whole window,
    /// since a listener on the element misses presses on chrome that occludes it, such as the
    /// title bar.
    fn throttle(self, span: Duration) -> Self {
        self.capture_key_up(|_, _, cx| cx.default_global::<Presses>().release())
            .child(
                canvas(
                    |_, _, _| {},
                    |_, _, window, _| {
                        window.on_mouse_event(|_: &MouseDownEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                cx.default_global::<Presses>().release();
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
            .capture_action(move |_: &Refresh, _, cx| gate::<Refresh>(span, cx))
            .capture_action(move |_: &ToggleSidebar, _, cx| gate::<ToggleSidebar>(span, cx))
            .capture_action(move |_: &ToggleWindowFullscreen, _, cx| {
                gate::<ToggleWindowFullscreen>(span, cx)
            })
    }
}

impl<E: InteractiveElement + ParentElement> Throttle for E {}

/// Stops a repeat of `A` that comes too soon after the last press that acted.
fn gate<A: Action>(span: Duration, cx: &mut App) {
    if !cx
        .default_global::<Presses>()
        .press(TypeId::of::<A>(), span, Instant::now())
    {
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_key_acts_once_per_span() {
        let mut presses = Presses::default();
        let toggle = TypeId::of::<ToggleSidebar>();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);

        // A held key repeats every 33 ms or so, and the presses it drops never push the next
        // one back.
        let acted: Vec<u64> = (0..20)
            .map(|n| n * 33)
            .filter(|&ms| presses.press(toggle, QUIET_TEST, at(ms)))
            .collect();
        assert_eq!(acted, [0, 330]);
        // Another action keeps its own clock.
        assert!(presses.press(TypeId::of::<Refresh>(), QUIET_TEST, at(33)));
    }

    #[test]
    fn every_released_press_acts() {
        let mut presses = Presses::default();
        let toggle = TypeId::of::<ToggleSidebar>();
        let start = Instant::now();

        // Fast taps, each with its key going up before the next, all go through.
        for ms in [0, 40, 80, 120] {
            assert!(presses.press(toggle, QUIET_TEST, start + Duration::from_millis(ms)));
            presses.release();
        }
    }

    #[test]
    fn spans_keep_their_own_clocks() {
        let mut presses = Presses::default();
        let toggle = TypeId::of::<ToggleSidebar>();
        let start = Instant::now();

        assert!(presses.press(toggle, Duration::from_millis(100), start));
        // The same action under a longer span does not inherit the short span's press.
        assert!(presses.press(toggle, Duration::from_millis(500), start));
        // ... and the short span's quiet time still gates its own press.
        assert!(!presses.press(toggle, Duration::from_millis(100), start));
    }

    /// The span the tests throttle with: the default the window root asks for.
    const QUIET_TEST: Duration = Duration::from_millis(300);
}
