//! Motion/interaction audit harness (motion audit, Dec 2026).
//!
//! Headless frame tests for the motion fixes landed in M1/M2: the navigation entrance,
//! the reduce-motion landings (navigation, sidebar, showcase demo), the 200 ms sidebar
//! slide, the cramped overlay placement, the theme crossfade gate, and resize reflow.
//!
//! Differences from the sibling harnesses (`auth.rs`, `showcase.rs`):
//! - **Motion stays ON** except in the tests that exercise the reduced-motion rule.
//!   The existing harnesses freeze `set_reduce_motion(true)`; that would blind these.
//! - Frames advance on the **wall clock**: `Entrance`, `Sprung`, `Cascade` and `Linger`
//!   time themselves with `std::time::Instant`, which `HeadlessAppContext::advance_clock`
//!   does NOT move (it drives only scheduler timers). So every "pump" here is real
//!   `sleep + run_until_parked + refresh` looping. `advance_clock` is used where the
//!   target is a scheduler timer (the transition cleanup task).
//! - PNGs land under `/tmp/opencode/` like the sibling harnesses; assertions are
//!   luminance/region diffs, never pixel-exact baselines.

mod support;

use std::borrow::Cow;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use support::HeadlessAppContext;

use gpui::{App, AppContext as _, WindowHandle};
use image::RgbaImage;
use ui::ActiveTheme as _;

const OUT_DIR: &str = "/tmp/opencode";
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;
/// The signed-in account the fixture seeds, same as the sibling harnesses.
const TEST_USER: u32 = 210948;

/// Navigation entrance frames: the scrim-down frame just after navigate → sampled frames
/// of the veil lifting → the settled landing, stable across captures → still stable after
/// the cleanup timer is flushed. The veil is sampled rather than timed to a fixed offset:
/// headless draws cost real milliseconds and the suite runs in parallel, so a fixed
/// "mid at 45 ms" assertion is flaky; a frame strictly between the covered and landed
/// states is not.
#[test]
fn navigation_entrance_fades_over_frames() {
    let mut cx = context();
    let (handle, _fixture) = open_shell(&mut cx, router::Destination::Home, false);

    // The landing target is the rich showcase page, so the scrim over it reads as a
    // strong frame difference at full opacity and a weaker one as it lifts.
    cx.update(|app| router::navigate(router::Destination::Showcase, app));
    let start = capture(&mut cx, handle, "motion-a-t0.png");
    pump(&mut cx, handle, 400);
    let end = capture(&mut cx, handle, "motion-a-end.png");
    pump(&mut cx, handle, 90);
    let end2 = capture(&mut cx, handle, "motion-a-end2.png");
    assert_close(&end, &end2, "post-entrance frames");

    // The full entrance pass must be visibly different from its landing…
    let d_start_end = whole_shift(&start, &end);
    // …and the veil lift must be observable as at least one intermediate frame. Re-run
    // the navigation (Home → Showcase) and sample the lift every ~10 ms of real time.
    cx.update(|app| router::navigate(router::Destination::Home, app));
    cx.update(|app| router::navigate(router::Destination::Showcase, app));
    let mut samples = Vec::new();
    for i in 0..10 {
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
        cx.update(|app| {
            app.update_window(handle.into(), |_, window, _| window.refresh())
                .ok();
        });
        let frame = capture(&mut cx, handle, &format!("motion-a-lift{i}.png"));
        let between = is_between(&frame, &start, &end);
        samples.push((i, mean_rgb(&frame), whole_shift(&frame, &end), between));
        if whole_shift(&frame, &end) < 0.3 {
            break; // landed
        }
    }
    for (i, mean, shift, between) in &samples {
        println!("lift sample {i}: mean {mean:.1} shift-to-end {shift:.2} between {between}");
    }
    println!("entrance start→end shift: {d_start_end:.2}");
    assert!(
        d_start_end > 4.0,
        "the scrim-down frame differs markedly from the settled page: {d_start_end:.2}"
    );
    assert!(
        samples.iter().any(|(_, _, _, between)| *between),
        "no sampled frame shows the veil half-lifted — the entrance either never started \
         or runs all in one frame"
    );
    // The landing after the sampled pass, and the cleanup timer, change nothing.
    pump(&mut cx, handle, 200);
    let end3 = capture(&mut cx, handle, "motion-a-end3.png");
    assert_close(&end, &end3, "frames after the sampled entrance pass");
    cx.advance_clock(ui::entrance_span());
    pump(&mut cx, handle, 30);
    let end4 = capture(&mut cx, handle, "motion-a-end4.png");
    assert_close(
        &end,
        &end4,
        "frames after flushing the transition cleanup timer",
    );
}

/// Reduce-motion landings: with `reduce_motion` on, a navigation, a sidebar toggle and
/// the showcase motion demo must all rest at their landing frame immediately.
#[test]
fn reduced_motion_lands_at_once() {
    let mut cx = context();
    let (handle, _fixture) = open_shell(&mut cx, router::Destination::Home, false);
    cx.update(|app| app.set_reduce_motion(true));
    pump(&mut cx, handle, 40);

    // Navigation: the landing frame stands the moment the move draws. The
    // showcase is static, so async page content cannot shift the later frame.
    cx.update(|app| router::navigate(router::Destination::Showcase, app));
    let landed = capture(&mut cx, handle, "motion-b-nav-landed.png");
    pump(&mut cx, handle, 350);
    let later = capture(&mut cx, handle, "motion-b-nav-later.png");
    assert_close(&landed, &later, "reduced-motion navigation");

    // Sidebar toggle: the slide spring lands at once, before and after match. The
    // showcase page is content-rich, so the panel's withdrawal is unmistakable in the
    // frames; the placeholder page was too flat to read the difference.
    cx.update(|app| router::navigate(router::Destination::Showcase, app));
    pump(&mut cx, handle, 60);
    let open = capture(&mut cx, handle, "motion-b-sidebar-open.png");
    toggle_sidebar(&mut cx, handle);
    let closed = capture(&mut cx, handle, "motion-b-sidebar-closed.png");
    pump(&mut cx, handle, 350);
    let settled = capture(&mut cx, handle, "motion-b-sidebar-settled.png");
    assert_close(&closed, &settled, "reduced-motion sidebar toggle");
    // (The toggle itself changed the page — the closed frame differs from the open one.)
    let toggle_shift = whole_shift(&open, &closed);
    println!("reduced-motion toggle shift: {toggle_shift:.2}");
    assert!(
        toggle_shift > 2.0,
        "the toggle still moves the sidebar under reduced motion, it only skips the \
         slide: whole-frame shift {toggle_shift:.2}"
    );

    // The showcase motion demo: the entrance replay and cascade rest still.
    cx.update(|app| router::navigate(router::Destination::Showcase, app));
    pump(&mut cx, handle, 60);
    let demo_a = capture(&mut cx, handle, "motion-b-demo-a.png");
    pump(&mut cx, handle, 120);
    let demo_b = capture(&mut cx, handle, "motion-b-demo-b.png");
    assert_close(
        &demo_a,
        &demo_b,
        "reduced-motion showcase demo frames 120 ms apart",
    );
}

/// Sidebar slide frames under the 200 ms spring: settled open, one draw at ~35 ms, one
/// at ~80 ms, then the landing. The mid frames must still differ from the settled frame
/// by a real margin — a 120 ms spring would be ~95 % settled at 35 ms — and the landing
/// must be stable across captures.
#[test]
fn sidebar_slide_passes_through_a_mid_frame() {
    let mut cx = context();
    let (handle, _fixture) = open_shell(&mut cx, router::Destination::Showcase, false);

    let before = capture(&mut cx, handle, "motion-c-before.png");
    toggle_sidebar(&mut cx, handle);
    // One draw at ~35 ms and one at ~80 ms: a 200 ms critically damped spring is at ~70 %
    // and ~30 % of the way out — a 120 ms spring would already sit at ~5 % / ~0.5 %. The
    // single-frame cadence avoids the multi-draw timing jitter of a plain pump.
    let at35 = single_frame(&mut cx, handle, 35, "motion-c-at35.png");
    let at80 = single_frame(&mut cx, handle, 45, "motion-c-at80.png");
    pump(&mut cx, handle, 400);
    let end = capture(&mut cx, handle, "motion-c-end.png");
    pump(&mut cx, handle, 80);
    let end2 = capture(&mut cx, handle, "motion-c-end2.png");

    // The band across the panel's 200 px default extent: bright showcase content slides in
    // as the panel withdraws, so its mean climbs monotonically towards the landing value.
    let band = |frame: &RgbaImage| region_mean(frame, 0., 200., 60., 700.);
    println!(
        "panel band means: before {:.1} at35 {:.1} at80 {:.1} end {:.1}; shifts: 35→end {:.2}, \
         80→end {:.2}",
        band(&before),
        band(&at35),
        band(&at80),
        band(&end),
        whole_shift(&at35, &end),
        whole_shift(&at80, &end),
    );
    assert!(
        whole_shift(&before, &at35) > 1.0,
        "the panel starts moving right away: before→35 ms shift {:.2}",
        whole_shift(&before, &at35)
    );
    assert!(
        (band(&at35) - band(&end)).abs() > 3.0,
        "at ~35 ms a 200 ms spring is only ~70 % out, so the band must be far from the landing \
         (a 120 ms spring would be ~95 % settled): {:.1} vs {:.1}",
        band(&at35),
        band(&end)
    );
    assert!(
        whole_shift(&at35, &end) > 4.0,
        "the ~35 ms frame must still be far from the landing (the page re-flows every frame \
         of the slide): shift {:.2}",
        whole_shift(&at35, &end)
    );
    assert!(
        whole_shift(&at80, &end) > 4.0,
        "at ~80 ms the slide is still a clearly different frame from the landing (a 120 ms \
         spring would be nearly settled): shift {:.2}",
        whole_shift(&at80, &end)
    );
    assert!(
        band(&at35) < band(&at80) && band(&at80) < band(&end) + 0.5,
        "the band mean moves monotonically towards the landing"
    );
    assert_close(&end, &end2, "sidebar frames after the slide landed");
}

/// The cramped overlay placement fix: under SNUG (420) + rail the sidebar overlays, and
/// the page must keep its full width and its place — the old `.ml(overlay_width)`-only
/// layout pushed and re-flowed the page as the panel slid.
#[test]
fn cramped_overlay_leaves_the_page_still() {
    let mut cx = context();
    let (handle, _fixture) = open_shell(&mut cx, router::Destination::Home, false);
    // Cross into cramped: at 440 px the open sidebar folds to an overlay, so the settled
    // state there is a full-width page with the panel closed.
    resize(&mut cx, handle, 440., 760.);
    pump(&mut cx, handle, 400);

    let closed = capture(&mut cx, handle, "motion-d-closed.png");
    toggle_sidebar(&mut cx, handle);
    // A single draw ~60 ms into the slide. (Under cramped width the saved sidebar has been
    // clamped to the 160 px ceiling, so the panel rests at 160 px, not its old 400.)
    let slid = single_frame(&mut cx, handle, 60, "motion-d-slid.png");
    pump(&mut cx, handle, 400);
    let open = capture(&mut cx, handle, "motion-d-open.png");

    // The panel slid over the left: an in-flight frame sits strictly between the closed and
    // the fully overlaid frames in the panel's own territory.
    let left = |frame: &RgbaImage| region_mean(frame, 10., 150., 60., 340.);
    let (l_closed, l_slid, l_open) = (left(&closed), left(&slid), left(&open));
    println!("d left means: closed {l_closed:.1} slid {l_slid:.1} open {l_open:.1}");
    assert!(
        l_open < l_slid && l_slid < l_closed,
        "the mid-overlay frame is genuinely in transit: {l_open:.1} < {l_slid:.1} < {l_closed:.1}"
    );
    assert!(
        (l_closed - l_slid).abs() > 0.5 && (l_slid - l_open).abs() > 0.5,
        "both margins around the in-flight frame are real: {l_closed:.1} / {l_slid:.1} / {l_open:.1}"
    );

    // The page right of where the panel reaches at ~60 ms (~70 % of 160 ≈ 115) kept its
    // exact pixels from the closed frame: laid out at the full width the whole time, not
    // shifted right by the panel. Pre-fix, `.ml(overlay_width)` moved the page ~45 px here.
    let right_band = |frame: &RgbaImage| region(frame, 170., 430., 100., 700.);
    assert_close(
        &right_band(&closed),
        &right_band(&slid),
        "the page strip right of the sliding overlay panel",
    );

    // At the landing the strip right of the panel still matches the closed frame there:
    // the page never re-flowed under the overlay.
    let rest_band = |frame: &RgbaImage| region(frame, 170., 430., 100., 700.);
    assert_close(
        &rest_band(&closed),
        &rest_band(&open),
        "the page strip right of the landed overlay panel",
    );
}

/// Theme crossfade stillness: with motion on, `Theme::fade` starts at the old look, is
/// strictly between the looks mid-flight, and lands on the new one; with reduce-motion
/// on it snaps to the target at once. (Note: the fade times itself on the wall clock —
/// the frames below come from real-time pumping, not `advance_clock`.)
#[test]
fn theme_fade_moves_then_lands_and_snaps_when_stilled() {
    let mut cx = context();
    let (handle, _fixture) = open_shell(&mut cx, router::Destination::Home, false);

    let dark = background(&mut cx);
    cx.update(|app| {
        ui::Theme::fade(
            ui::Look {
                kind: ui::ThemeKind::Light,
                ..Default::default()
            },
            &Default::default(),
            app,
        )
    });
    let at_start = background(&mut cx);
    pump_real(&mut cx, handle, 160);
    let mid = background(&mut cx);
    pump_real(&mut cx, handle, 260);
    let final_bg = background(&mut cx);
    pump(&mut cx, handle, 80);
    let after = background(&mut cx);

    let lum = |c: gpui::Hsla| c.l;
    println!(
        "theme fade lightness: dark {:.4} start {:.4} mid {:.4} final {:.4} after {:.4}",
        lum(dark),
        lum(at_start),
        lum(mid),
        lum(final_bg),
        lum(after)
    );
    assert!(
        (lum(at_start) - lum(dark)).abs() < 0.01,
        "the fade starts from the Dark background, not past it"
    );
    assert!(
        lum(mid) > lum(dark) + 0.03 && lum(mid) < lum(final_bg) - 0.03,
        "mid-fade the background sits strictly between the looks: \
         dark {:.3} mid {:.3} final {:.3}",
        lum(dark),
        lum(mid),
        lum(final_bg)
    );
    assert!(
        (lum(after) - lum(final_bg)).abs() < 0.005,
        "after the span the background rests on the Light value"
    );
    assert!(
        lum(final_bg) - lum(dark) > 0.2,
        "dark → light is a big lightness move"
    );

    // Reduce-motion: the same call snaps — no intermediate global at all.
    cx.update(|app| app.set_reduce_motion(true));
    cx.update(|app| {
        ui::Theme::fade(
            ui::Look {
                kind: ui::ThemeKind::Dark,
                ..Default::default()
            },
            &Default::default(),
            app,
        )
    });
    let snapped = background(&mut cx);
    assert!(
        (lum(snapped) - lum(dark)).abs() < 0.01,
        "under reduced motion Theme::fade lands immediately: {:.4} vs dark {:.4}",
        lum(snapped),
        lum(dark)
    );
    // One forced draw first: the capture replays the last rendered scene, and the snap
    // changes only the theme global, so the frame needs one refresh to show the target.
    pump(&mut cx, handle, 30);
    let frame_a = capture(&mut cx, handle, "motion-e-snapped.png");
    pump(&mut cx, handle, 120);
    let frame_b = capture(&mut cx, handle, "motion-e-snapped2.png");
    assert_close(&frame_a, &frame_b, "no fade runs under reduced motion");
}

/// Resize reflow: a cached page must re-lay-out at the new `Chrome::page` width — the
/// captured frame follows the window, never replaying the old wide page — and crossing
/// the cramped threshold re-engages the overlay placement over a still page.
#[test]
fn resize_reflows_the_cached_page_and_crosses_into_overlay() {
    let mut cx = context();
    let (handle, _fixture) = open_shell(&mut cx, router::Destination::Showcase, false);
    let wide = capture(&mut cx, handle, "motion-f-wide.png");

    resize(&mut cx, handle, 900., 700.);
    pump(&mut cx, handle, 80);
    let narrow = cx
        .capture_screenshot(handle.into())
        .expect("resized frame captures");
    assert_eq!(
        narrow.dimensions(),
        (900, 700),
        "the frame follows the window size, not a stale 1280×800 scene"
    );
    let narrow_path = save(&narrow, "motion-f-narrow.png");
    println!("resized frame: {narrow_path}");
    // The page re-flowed: a full-width content band is not the same picture as the wide one.
    let wide_band = region(&wide, 0., 880., 60., 660.);
    let narrow_band = region(&narrow, 0., 880., 60., 660.);
    let shift = whole_shift(&wide_band, &narrow_band);
    println!("reflow band shift after resize: {shift:.2}");
    assert!(
        shift > 1.0,
        "the cached showcase re-flowed to the new Chrome::page width (band shift {shift:.2})"
    );

    // Cross the cramped threshold (440 − rail < SNUG 420) with the sidebar open: it
    // folds into an overlay, and the page underneath keeps its pixels.
    resize(&mut cx, handle, 440., 700.);
    pump(&mut cx, handle, 400);
    let cramped_closed = capture(&mut cx, handle, "motion-f-cramped-closed.png");
    toggle_sidebar(&mut cx, handle);
    let cramped_slid = single_frame(&mut cx, handle, 40, "motion-f-cramped-slid.png");

    // Overlay engaged: the panel is drawing over the left of the page…
    let left = |frame: &RgbaImage| region_mean(frame, 20., 240., 150., 650.);
    assert!(
        (left(&cramped_closed) - left(&cramped_slid)).abs() > 3.,
        "the sidebar overlays the page after crossing into cramped: {} vs {}",
        left(&cramped_closed),
        left(&cramped_slid)
    );
    // …and the page strip right of the mid-slide panel kept its pixels: the content
    // marker sits under the overlay, not shifted by it. A 1 px rounding shift is
    // tolerated; a reflow would move the strip by tens of pixels.
    let right_band = |frame: &RgbaImage| region(frame, 340., 430., 150., 660.);
    let right_shift = whole_shift(&right_band(&cramped_closed), &right_band(&cramped_slid));
    assert!(
        right_shift < 3.0,
        "the page strip right of the overlay after the cramped resize shifted {right_shift:.2}"
    );
}

/// Focus fallback (best effort): after a navigation the window holds the workspace
/// focus and `FocusFallback` points at it; the keyboard survives a sidebar toggle.
/// Real focus-ring rendering and tab traversal are on the manual checklist.
#[test]
fn focus_fallback_holds_the_shell_after_navigation() {
    let mut cx = context();
    let (handle, _fixture) = open_shell(&mut cx, router::Destination::Home, false);

    let (focused, fallback) = focus_state(&mut cx, handle);
    assert!(
        focused && fallback,
        "after landing on a page the window holds a focus and the fallback points somewhere"
    );

    cx.update(|app| {
        router::navigate(
            router::Destination::Settings(router::SettingsPage::General),
            app,
        )
    });
    pump(&mut cx, handle, 60);
    let (focused, fallback) = focus_state(&mut cx, handle);
    assert!(
        focused && fallback,
        "the focus and its fallback survive a navigation"
    );

    toggle_sidebar(&mut cx, handle);
    pump(&mut cx, handle, 60);
    let (focused, _) = focus_state(&mut cx, handle);
    assert!(focused, "the sidebar toggle does not strand the keyboard");
    capture(&mut cx, handle, "motion-g-focus.png");
}

// ------------------------------------------------------------------------ harness

/// Opens the signed-in shell at `start` with motion ON by default (the sibling
/// harnesses freeze it; motion tests must not).
fn open_shell(
    cx: &mut HeadlessAppContext,
    start: router::Destination,
    reduce: bool,
) -> (WindowHandle<views::Root>, state::testkit::Fixture) {
    open_sized(cx, start, WIDTH, HEIGHT, reduce)
}

fn open_sized(
    cx: &mut HeadlessAppContext,
    start: router::Destination,
    width: f32,
    height: f32,
    reduce: bool,
) -> (WindowHandle<views::Root>, state::testkit::Fixture) {
    let fonts = bundled_fonts();
    assert!(
        !fonts.is_empty(),
        "no bundled fonts found under assets/fonts — R4 (missing assets) applies"
    );
    cx.text_system()
        .add_fonts(fonts)
        .expect("bundled Inter fonts load into the text system");
    cx.update(|app| app.set_reduce_motion(reduce));

    let requested = start.clone();
    let mut fixture = None;
    let handle: WindowHandle<views::Root> = cx
        .open_window(
            gpui::size(gpui::px(width), gpui::px(height)),
            |window, cx| {
                ui::Theme::init(ui::Look::default(), &Default::default(), cx);
                router::init(start, cx);
                window.set_rem_size(cx.theme().font_size);
                fixture = Some(state::testkit::init(
                    cx,
                    state::testkit::Setup {
                        client_id: Some("dev-client".into()),
                        account: Some(TEST_USER),
                        ..Default::default()
                    },
                ));
                support::pin_motion(cx, reduce);
                cx.new(|cx| views::Root::new(window, cx))
            },
        )
        .expect("headless window opens");
    let fixture = fixture.expect("the session fixture");
    until(cx, "the session to sign in", |app| {
        matches!(
            state::Session::global(app).read(app).state(),
            state::SessionState::SignedIn(_)
        )
    });
    cx.update(|app| router::replace(requested, app));
    cx.simulate_window_scale_factor_change(handle.into(), 1.0);
    settle(cx, handle);
    (handle, fixture)
}

/// Advances the scheduler and forces one more draw (sibling-harness pattern).
fn settle(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>) {
    cx.run_until_parked();
    cx.update(|app| {
        app.update_window(handle.into(), |_, window, _| window.refresh())
            .ok();
    });
    cx.run_until_parked();
}

/// Real-time pumping: the motion clocks are wall-clock `Instant`s, so frames are
/// advanced by sleeping between drains and forced draws (audit brief §CONTEXT FACTS).
fn pump(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        cx.run_until_parked();
        cx.update(|app| {
            app.update_window(handle.into(), |_, window, _| window.refresh())
                .ok();
        });
        if Instant::now() >= end {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.run_until_parked();
}

/// Advance real time, then take exactly one forced draw of the window: a deterministic
/// motion frame at a known wall-clock offset from the last draw.
fn single_frame(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<views::Root>,
    ms: u64,
    name: &str,
) -> RgbaImage {
    std::thread::sleep(Duration::from_millis(ms));
    cx.run_tasks();
    cx.update(|app| {
        app.update_window(handle.into(), |_, window, _| window.refresh())
            .ok();
    });
    capture(cx, handle, name)
}

/// Real-time pumping with scheduler-clock nudges: for motion timed on the fake clock
/// but progressing on wall-clock deltas (the theme fade), the scheduler clock must be
/// advanced explicitly while real time passes alongside it.
fn pump_real(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        cx.advance_clock(Duration::from_millis(25));
        cx.run_until_parked();
        cx.update(|app| {
            app.update_window(handle.into(), |_, window, _| window.refresh())
                .ok();
        });
        std::thread::sleep(Duration::from_millis(25));
    }
    cx.run_until_parked();
}

fn toggle_sidebar(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_action(Box::new(input::ToggleSidebar), cx)
    })
    .ok();
    cx.run_until_parked();
}

/// Resizes the headless window and tells it its bounds changed (the test platform
/// fires no resize callback of its own), then forces a redraw of the new viewport.
fn resize(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>, w: f32, h: f32) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.resize(gpui::size(gpui::px(w), gpui::px(h)));
        window.bounds_changed(cx);
    })
    .ok();
    settle(cx, handle);
}

/// Whether the window holds a focus, and whether the `FocusFallback` global is set.
fn focus_state(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>) -> (bool, bool) {
    cx.update(|app| {
        let focused = app
            .update_window(handle.into(), |_, window, cx| window.focused(cx).is_some())
            .unwrap_or(false);
        (focused, app.try_global::<ui::FocusFallback>().is_some())
    })
}

/// The theme's current window background (the fade's headline colour).
fn background(cx: &mut HeadlessAppContext) -> gpui::Hsla {
    cx.update(|app: &mut App| app.global::<ui::Theme>().background)
}

fn capture(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<views::Root>,
    name: &str,
) -> RgbaImage {
    let frame = cx
        .capture_screenshot(handle.into())
        .expect("motion frame captures");
    let path = save(&frame, name);
    println!("{name}: {path} (mean {:.1})", mean_rgb(&frame));
    frame
}

fn context() -> HeadlessAppContext {
    match gpui_platform::current_headless_renderer() {
        Ok(Some(_)) => {}
        Ok(None) => panic!(
            "HEADLESS RENDERER UNAVAILABLE: gpui_platform::current_headless_renderer() \
             returned Ok(None); the manual `import -window root` fallback is required"
        ),
        Err(error) => panic!(
            "HEADLESS RENDERER UNAVAILABLE: gpui_platform::current_headless_renderer() \
             failed: {error:#}; the manual `import -window root` fallback is required"
        ),
    }
    let text_system = gpui_platform::current_platform(true).text_system();
    HeadlessAppContext::with_platform(text_system, Arc::new(icons::Assets), || {
        gpui_platform::current_headless_renderer()
    })
}

fn bundled_fonts() -> Vec<Cow<'static, [u8]>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
    let mut fonts = Vec::new();
    for face in [
        "Inter-Regular.ttf",
        "Inter-Medium.ttf",
        "Inter-SemiBold.ttf",
        "Inter-Bold.ttf",
        "Inter-Italic.ttf",
    ] {
        let path = folder.join(face);
        match fs::read(&path) {
            Ok(bytes) => fonts.push(Cow::Owned(bytes)),
            Err(error) => println!("motion harness: {} missing ({error})", path.display()),
        }
    }
    fonts
}

fn save(frame: &RgbaImage, name: &str) -> String {
    std::fs::create_dir_all(OUT_DIR).expect("create the screenshot output directory");
    let path = Path::new(OUT_DIR).join(name);
    frame
        .save(&path)
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
    path.display().to_string()
}

/// The mean channel value over a decimated sample of the whole frame.
fn mean_rgb(frame: &RgbaImage) -> f64 {
    region_mean(frame, 0., frame.width() as f64, 0., frame.height() as f64)
}

/// The mean channel value of a frame's rectangle, in device pixels.
fn region_mean(frame: &RgbaImage, x0: f64, x1: f64, y0: f64, y1: f64) -> f64 {
    let (w, h) = (frame.width() as f64, frame.height() as f64);
    let (x0, x1) = ((x0.max(0.)) as u32, (x1.min(w)) as u32);
    let (y0, y1) = ((y0.max(0.)) as u32, (y1.min(h)) as u32);
    let mut total = 0f64;
    let mut count = 0f64;
    for y in y0..y1 {
        for x in x0..x1 {
            if !(x + y * 3).is_multiple_of(7) {
                continue;
            }
            let p = frame.get_pixel(x, y);
            total += (p[0] as f64 + p[1] as f64 + p[2] as f64) / 3.;
            count += 1.;
        }
    }
    if count == 0. {
        return 0.;
    }
    total / count
}

/// Crops a rectangle out of a frame for band comparisons.
fn region(frame: &RgbaImage, x0: f64, x1: f64, y0: f64, y1: f64) -> RgbaImage {
    let (w, h) = (frame.width() as f64, frame.height() as f64);
    let (x0, x1) = ((x0.max(0.)) as u32, x1.min(w).ceil() as u32);
    let (y0, y1) = ((y0.max(0.)) as u32, y1.min(h).ceil() as u32);
    let mut out = RgbaImage::new(x1.saturating_sub(x0), y1.saturating_sub(y0));
    for (ox, oy, pixel) in out.enumerate_pixels_mut() {
        *pixel = *frame.get_pixel(x0 + ox, y0 + oy);
    }
    out
}

/// A frame is "between" two others when its mean brightness sits strictly inside their
/// range (past 15 % of the gap on both sides) — the observable veil lift.
fn is_between(frame: &RgbaImage, low: &RgbaImage, high: &RgbaImage) -> bool {
    let (f, a, b) = (mean_rgb(frame), mean_rgb(low), mean_rgb(high));
    let (lo, hi) = (a.min(b), a.max(b));
    f > lo + (hi - lo) * 0.15 && f < hi - (hi - lo) * 0.15
}

/// The mean absolute per-pixel difference between two equal-size frames.
fn whole_shift(a: &RgbaImage, b: &RgbaImage) -> f64 {
    assert_eq!(
        a.dimensions(),
        b.dimensions(),
        "compared frames share a size"
    );
    let mut total = 0f64;
    let mut count = 0f64;
    for (index, (pixel, other)) in a.pixels().zip(b.pixels()).enumerate() {
        if !(index as u64).is_multiple_of(7) {
            continue;
        }
        let d = (0..3)
            .map(|c| (pixel[c] as f64 - other[c] as f64).abs())
            .sum::<f64>()
            / 3.;
        total += d;
        count += 1.;
    }
    total / count.max(1.)
}

/// A frame pair counts as still when the mean absolute pixel difference is tiny
/// (no pixel-exact baselines; see the header note).
fn assert_close(a: &RgbaImage, b: &RgbaImage, what: &str) {
    let shift = whole_shift(a, b);
    println!("{what}: mean abs diff {shift:.3}");
    assert!(
        shift < 2.0,
        "{what} must be at rest, but frames moved by {shift:.2}"
    );
}

fn until(cx: &mut HeadlessAppContext, what: &str, mut pred: impl FnMut(&mut App) -> bool) {
    let budget = Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        if cx.update(|app| pred(app)) {
            return;
        }
        if Instant::now() >= budget {
            panic!("timed out waiting for {what}");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
