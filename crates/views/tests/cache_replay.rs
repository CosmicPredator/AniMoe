//! Cache-replay audit (auditor A-PMU, Dec 2026): does a `.cached()` view replay while
//! `views/src/shells/workspace.rs` slides, instead of rendering again for every frame?
//!
//! The fork's replay gate (`gpui/src/view.rs`, `prepaint_view`) hands a cached view last
//! frame's output back only when its bounds AND its `content_mask` are equal, beside the
//! text style, rem size, opacity and unrounded layout. A moving clip is part of that mask,
//! so the workspace no longer clips what it moves:
//!
//! - the sidebar lays out cached at its full breadth with no clip at all, and the page
//!   beside it paints over the part that has not slid out yet, with an occluding cover
//!   standing where the clip's mask used to keep the panel's far side out of the pointer;
//! - the overlaid page lays out reached back at its full window width with no clip, and
//!   the panel glides over it.
//!
//! In both shapes the cached element's bounds and mask hold still through the slide, so it
//! replays and only its wrappers re-lay-out per frame. These tests mirror the shipped
//! structures with instrumented views that count their own render passes:
//!
//! ```text
//! div().w(shown)                          // the slide: shown changes per frame, no clip
//!     .child(view.cached(w(breadth)))     // the panel, laid out whole at its breadth
//! // an occluder over [shown, breadth), then an opaque page over [shown, right)
//! ```
//!
//! No `window.refresh()` is used: a refresh sets `refreshing` and would defeat every
//! cache, so each tick is a plain dirty-view frame driven by `cx.notify()` on the rig only.

mod support;

use std::borrow::Cow;
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use support::HeadlessAppContext;

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, IntoElement, Pixels, Render, StyleRefinement, Window, WindowHandle, div,
    px, rgba,
};

/// The subject: counts every render pass that happens while it is shown.
struct Counted {
    renders: Rc<Cell<usize>>,
}

impl Render for Counted {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        div().size_full().bg(rgba(0x204080ff))
    }
}

/// The workspace's `slid()`, mirrored: the panel keeps its full breadth in a wrapper whose
/// width is the slide, and nothing clips it. A wrapper all the way open lays the panel bare,
/// and a zero-width one hides it, as the shipped function does.
fn slid(sidebar: gpui::AnyElement, shown: Pixels, breadth: Pixels) -> gpui::AnyElement {
    if shown >= breadth {
        return sidebar;
    }
    div()
        .h_full()
        .w(shown)
        .when(shown <= Pixels::ZERO, |this| this.hidden())
        .child(sidebar)
        .into_any_element()
}

/// The rig: redraws itself on command while a cached view (A, the `slid()` replica) slides
/// beneath an opaque page stand-in and the pointer cover, while a second cached view sits
/// behind a static clip (B, the control proving replay works at all).
struct Rig {
    slid: Entity<Counted>,
    control: Entity<Counted>,
    shown: Rc<Cell<Pixels>>,
}

impl Render for Rig {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let breadth = px(200.);
        let shown = self.shown.get();
        let panel = self
            .slid
            .clone()
            .cached(StyleRefinement::default().w(breadth).h_full())
            .into_any_element();
        div()
            .size_full()
            .relative()
            // A: the workspace structure — the panel paints whole beneath everything else.
            .child(slid(panel, shown, breadth))
            // The cover that stands where the clip's mask used to, keeping the panel's far
            // side out of the pointer.
            .when(shown > Pixels::ZERO && shown < breadth, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(shown)
                        .w(breadth - shown)
                        .occlude(),
                )
            })
            // The page stand-in: the opaque sheet that covers the panel past the slide and
            // makes the reveal edge.
            .when(shown < breadth, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(shown)
                        .right_0()
                        .bg(rgba(0x303448ff)),
                )
            })
            // B: control — the old shape, but the clip never moves.
            .child(
                div()
                    .absolute()
                    .top(px(300.))
                    .left(px(300.))
                    .h_full()
                    .w(breadth)
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(breadth)
                            .child(
                                self.control
                                    .clone()
                                    .cached(StyleRefinement::default().w(breadth).h_full())
                                    .into_any_element(),
                            ),
                    ),
            )
    }
}

/// The overlay-slide shape: the page column is pushed right by the slide but holds no clip,
/// and the content reaches back left beneath the sliding panel, so the cached page keeps
/// bounds and mask fixed at the window's while the panel — which re-renders every frame by
/// design, as it does in the workspace — glides over its left part.
struct OverlayRig {
    page: Entity<Counted>,
    clip_left: Rc<Cell<Pixels>>,
}

impl Render for OverlayRig {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let left = self.clip_left.get();
        div()
            .size_full()
            .relative()
            .child(
                // The page column, pushed right by the slide, holding no clip.
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(left)
                    .right_0()
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            // The workspace `place` reaches back left by the same amount the
                            // column moved, so the page lays out once at the window's width.
                            .left(-left)
                            .right_0()
                            .child(
                                self.page
                                    .clone()
                                    .cached(StyleRefinement::default().w_full().h_full())
                                    .into_any_element(),
                            ),
                    ),
            )
            // The panel stand-in, gliding over the page's left part: uncached, as the
            // workspace's overlaid sidebar is, since it translates itself every frame.
            .when(left > Pixels::ZERO, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(left - px(200.))
                        .w(px(200.))
                        .bg(rgba(0x303448ff)),
                )
            })
    }
}

fn context() -> HeadlessAppContext {
    let text_system = gpui_platform::current_platform(true).text_system();
    HeadlessAppContext::with_platform(text_system, Arc::new(()), || Ok(None))
}

/// Adds the bundled fonts so text style resolution matches the app harnesses.
fn fonts(cx: &mut HeadlessAppContext) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
    let mut faces = Vec::new();
    for face in [
        "Inter-Regular.ttf",
        "Inter-Medium.ttf",
        "Inter-SemiBold.ttf",
        "Inter-Bold.ttf",
        "Inter-Italic.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(folder.join(face)) {
            faces.push(Cow::Owned(bytes));
        }
    }
    if !faces.is_empty() {
        cx.text_system().add_fonts(faces).ok();
    }
}

/// One natural frame: the rig is already dirty from `step`; this update draws
/// the window once without forcing `refreshing`.
fn frame<V: Render>(cx: &mut HeadlessAppContext, handle: WindowHandle<V>) {
    cx.update_window(handle.into(), |_, _, _| ()).ok();
    cx.run_until_parked();
}

#[test]
fn the_sidebar_slide_never_rebuilds_the_cached_panel() {
    let mut cx = context();
    fonts(&mut cx);
    let shown = Rc::new(Cell::new(px(0.)));
    let slid_renders = Rc::new(Cell::new(0usize));
    let control_renders = Rc::new(Cell::new(0usize));
    let slid_counted = slid_renders.clone();
    let control_counted = control_renders.clone();
    let breadth = px(200.);

    let rig: Entity<Rig> = cx.update(|app: &mut App| {
        let slid = app.new(|_| Counted {
            renders: slid_counted,
        });
        let control = app.new(|_| Counted {
            renders: control_counted,
        });
        app.new(|_| Rig {
            slid,
            control,
            shown: shown.clone(),
        })
    });
    let handle = cx
        .open_window(gpui::size(px(800.), px(600.)), |_, _| rig.clone())
        .expect("window opens");

    // The first frame fills the caches with the panel fully out, the shell's resting
    // open state.
    shown.set(breadth);
    let rig_fill = rig.clone();
    cx.update(|app| rig_fill.update(app, |_, cx| cx.notify()));
    frame(&mut cx, handle);
    let after_fill_slid = slid_renders.get();
    let after_fill_control = control_renders.get();

    // Twenty slide frames: the panel withdraws 10 px at a time to nothing, exactly like
    // the workspace spring closing it.
    for step in 1..=20 {
        shown.set(breadth - px(10. * step as f32));
        let rig_step = rig.clone();
        cx.update(|app| rig_step.update(app, |_, cx| cx.notify()));
        frame(&mut cx, handle);
    }
    let slid_total = slid_renders.get();
    let control_total = control_renders.get();

    println!(
        "CACHE REPLAY AUDIT: after fill slid={after_fill_slid} control={after_fill_control}; \
         after 20 animated frames slid={slid_total} control={control_total}"
    );

    // The control proves the method works: an animated neighbour must not make the
    // static-clip view render, or every view always re-renders anyway.
    assert_eq!(
        control_total, after_fill_control,
        "control cached view re-rendered without anything changing ({after_fill_control} -> \
         {control_total}): the harness never reaches the replay path"
    );
    // The fixed behaviour (workspace.rs `slid()`): the cached panel's bounds and mask hold
    // still through the slide, so it replays and renders no more than the fill pass.
    assert!(
        slid_total <= after_fill_slid + 1,
        "the cached view under the slide re-rendered on the way out (fill={after_fill_slid}, \
         total={slid_total} over 20 frames) — the slide rebuilds what it moves"
    );
}

#[test]
fn the_overlay_slide_never_rebuilds_the_cached_page() {
    let mut cx = context();
    fonts(&mut cx);
    let left = Rc::new(Cell::new(px(0.)));
    let renders = Rc::new(Cell::new(0usize));
    let counted = renders.clone();
    let rig: Entity<OverlayRig> = cx.update(|app| {
        let page = app.new(|_| Counted { renders: counted });
        app.new(|_| OverlayRig {
            page,
            clip_left: left.clone(),
        })
    });
    let handle = cx
        .open_window(gpui::size(px(800.), px(600.)), |_, _| rig.clone())
        .expect("window opens");

    let fill = {
        let rig = rig.clone();
        let left = left.clone();
        cx.update(|app| {
            left.set(px(0.));
            rig.update(app, |_, cx| cx.notify())
        });
        frame(&mut cx, handle);
        renders.get()
    };
    for step in 1..=20 {
        let rig = rig.clone();
        let left = left.clone();
        cx.update(|app| {
            left.set(px(5. * step as f32));
            rig.update(app, |_, cx| cx.notify())
        });
        frame(&mut cx, handle);
    }
    let total = renders.get();
    println!("OVERLAY SLIDE AUDIT: fill={fill}, total after 20 frames={total}");
    assert!(
        total <= fill + 1,
        "the cached page under the overlay slide re-rendered every frame (fill={fill}, \
         total={total}) — the slide rebuilds what it covers"
    );
}
