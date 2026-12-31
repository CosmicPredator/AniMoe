//! Phase 0 headless screenshot harness (design-system plan §5.3).
//!
//! Builds the whole shell — `views::Root` with its title bar, sidebar and the showcase
//! page — inside `HeadlessAppContext` backed by the wgpu headless renderer, renders
//! it at 1280×800, and saves dark and light frames as PNGs under `/tmp/opencode/` (never
//! into the repository). Assertions per the plan: the frame dimensions, a real luminance
//! difference between the dark and the light frame, and a non-trivial file size for each.
//!
//! Notes:
//! - If the wgpu headless adapter is unavailable the test fails LOUDLY with the adapter
//!   error; the manual fallback (live display + ImageMagick `import`) is a separate,
//!   tester-driven step, not automated here.
//! - Motion is frozen (`set_reduce_motion(true)`) so `run_until_parked` terminates despite
//!   the showcase's repeating spinner animation, and the frames rest at capture. The
//!   dark⇄light *crossfade* itself is verified by code inspection of `Theme::fade` and
//!   `Appearance::retheme`, not by this harness.
//! - The bundled Inter TTFs are registered from `assets/fonts/` so the frames show the
//!   same faces the app does (plan risk R4/R14).

mod support;

use std::borrow::Cow;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use support::HeadlessAppContext;

use gpui::{AppContext as _, WindowHandle};
use image::RgbaImage;
use ui::ActiveTheme as _;

/// The output folder mandated by plan §5.3 — outside the repository.
const OUT_DIR: &str = "/tmp/opencode";
/// The window size the harness renders at.
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;

/// The plan's headline check: the shell renders headlessly, and switching the theme's
/// look from Dark to Light changes the painted frame.
#[test]
fn showcase_renders_headlessly_in_dark_and_light() {
    let mut cx = context();

    // 1. The whole shell, at the plan's size, on the Dark look.
    let mut fixture = None;
    let handle: WindowHandle<views::Root> = cx
        .open_window(
            gpui::size(gpui::px(WIDTH), gpui::px(HEIGHT)),
            |window, cx| {
                ui::Theme::init(ui::Look::default(), &Default::default(), cx);
                router::init(router::Destination::Showcase, cx);
                window.set_rem_size(cx.theme().font_size);
                fixture = Some(sign_in_to_dev_fixture(cx));
                support::pin_motion(cx, true);
                cx.new(|cx| views::Root::new(window, cx))
            },
        )
        .expect("headless window opens");
    let _fixture = fixture.expect("the session fixture");

    settle(&mut cx, handle);
    wait_signed_in(&mut cx);
    cx.update(|app| router::replace(router::Destination::Showcase, app));
    settle(&mut cx, handle);

    // The TestPlatform defaults windows to a 2× scale factor; normalise it so the
    // captured frame is exactly the logical window size.
    cx.simulate_window_scale_factor_change(handle.into(), 1.0);
    settle(&mut cx, handle);

    let dark = cx
        .capture_screenshot(handle.into())
        .expect("dark frame captures");
    assert_eq!(
        dark.dimensions(),
        (WIDTH as u32, HEIGHT as u32),
        "the dark frame is 1280×800 device pixels"
    );
    let dark_path = save(&dark, "showcase-dark.png");
    let dark_mean = mean_rgb(&dark);
    println!("dark frame: {dark_path:?}, mean RGB {dark_mean:.1}");

    // 2. Switch the palette to Light (instant, like Rounding/Rows changes) and recapture.
    cx.update(|app| {
        ui::Theme::set(
            ui::Look {
                kind: ui::ThemeKind::Light,
                ..Default::default()
            },
            &Default::default(),
            app,
        );
    });
    settle(&mut cx, handle);

    let light = cx
        .capture_screenshot(handle.into())
        .expect("light frame captures");
    assert_eq!(
        light.dimensions(),
        (WIDTH as u32, HEIGHT as u32),
        "the light frame is 1280×800 device pixels"
    );
    let light_path = save(&light, "showcase-light.png");
    let light_mean = mean_rgb(&light);
    println!("light frame: {light_path:?}, mean RGB {light_mean:.1}");

    // 3. The two frames must actually differ in overall brightness: this is what proves
    //    the theme switch reaches the render path end-to-end.
    let delta = light_mean - dark_mean;
    assert!(
        delta > 30.,
        "the light frame must be markedly brighter than the dark one \
         (light {light_mean:.1} − dark {dark_mean:.1} = {delta:.1})"
    );
    // Sanity against degenerate frames: neither pure black nor pure white.
    assert!(
        dark_mean < 120. && light_mean > 120.,
        "dark {dark_mean:.1} < 120 < light {light_mean:.1}: a themed page, not a blank frame"
    );

    // 4. Both PNGs are substantive (an empty shell compresses to a few hundred bytes).
    for path in [&dark_path, &light_path] {
        let bytes = fs::metadata(path).expect("the screenshot exists").len();
        assert!(
            bytes > 10_000,
            "{path:?} is only {bytes} bytes — the frame is likely blank or unrendered"
        );
        println!("{path:?}: {bytes} bytes");
    }
}

/// Drives a real navigation through `Root`: the start page is replaced by the placeholder
/// view and the trail's `Back` returns the showcase, so the `NavigationEvent` subscription,
/// `show`, `set_content`, `reveal_content` and the stored transition cleanup all run.
#[test]
fn navigating_to_a_placeholder_and_back_round_trips() {
    let mut cx = context();
    let (handle, _fixture) = open_shell(&mut cx, HEIGHT);
    let before = mean_rgb(
        &cx.capture_screenshot(handle.into())
            .expect("showcase frame"),
    );

    cx.update(|app| router::navigate(router::Destination::Home, app));
    settle(&mut cx, handle);
    let placeholder = cx
        .capture_screenshot(handle.into())
        .expect("placeholder frame captures");
    let path = save(&placeholder, "showcase-placeholder.png");
    println!(
        "placeholder frame: {path:?}, mean RGB {:.1}",
        mean_rgb(&placeholder)
    );
    assert!(
        fs::metadata(&path)
            .expect("placeholder screenshot exists")
            .len()
            > 10_000,
        "the placeholder frame is blank"
    );

    cx.update(router::back);
    settle(&mut cx, handle);
    let returned = cx
        .capture_screenshot(handle.into())
        .expect("returned frame captures");
    let after = mean_rgb(&returned);
    println!("back on showcase: mean RGB {after:.1} (was {before:.1})");
    assert!(
        (after - before).abs() < 15.,
        "going back re-renders the showcase: mean {after:.1} returns near the original {before:.1}"
    );
    assert!(
        frame_shift(&returned, &placeholder) > 1.,
        "the placeholder page and the showcase are different frames"
    );
}

/// Renders the shell at a tall viewport so the sections below the 800 px fold
/// (buttons, inputs, selection, cards, overlays, tabs, scroll, empty, motion) are all
/// on screen at once, and saves the frames for visual inspection.
#[test]
fn showcase_sections_below_the_fold_render() {
    let mut cx = context();
    let (handle, _fixture) = open_shell(&mut cx, 6400.);
    let full = cx
        .capture_screenshot(handle.into())
        .expect("tall dark frame captures");
    let path = save(&full, "showcase-tall-dark.png");
    let bytes = fs::metadata(&path).expect("tall screenshot exists").len();
    println!(
        "tall frame: {path:?}, {bytes} bytes, dimensions {:?}",
        full.dimensions()
    );
    assert_eq!(full.dimensions().0, WIDTH as u32);
    assert!(bytes > 10_000, "the tall frame is blank: {bytes} bytes");

    // And the same tall page under the light palette, to show every section is themed.
    cx.update(|app| {
        ui::Theme::set(
            ui::Look {
                kind: ui::ThemeKind::Light,
                ..Default::default()
            },
            &Default::default(),
            app,
        );
    });
    settle(&mut cx, handle);
    let light = cx
        .capture_screenshot(handle.into())
        .expect("tall light frame captures");
    let path = save(&light, "showcase-tall-light.png");
    println!(
        "tall light frame: {path:?}, mean RGB {:.1}",
        mean_rgb(&light)
    );
    assert!(
        mean_rgb(&light) - mean_rgb(&full) > 30.,
        "the tall light frame is brighter than the tall dark one"
    );
}

/// A headless context with the real platform text system, the icon assets and the wgpu
/// headless renderer, failing LOUDLY when the adapter is unavailable (§5.3 note b).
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

/// Opens the shell at `height`: fonts registered, motion frozen, the Dark look, the
/// showcase route, and the window scale normalised to 1×. The fixture rides along
/// and must be kept alive by the caller.
fn open_shell(
    cx: &mut HeadlessAppContext,
    height: f32,
) -> (WindowHandle<views::Root>, state::testkit::Fixture) {
    let fonts = bundled_fonts();
    assert!(
        !fonts.is_empty(),
        "no bundled fonts found under assets/fonts — R4 (missing assets) applies"
    );
    cx.text_system()
        .add_fonts(fonts)
        .expect("bundled Inter fonts load into the text system");
    cx.update(|app| app.set_reduce_motion(true));

    let mut fixture = None;
    let handle = cx
        .open_window(
            gpui::size(gpui::px(WIDTH), gpui::px(height)),
            |window, cx| {
                ui::Theme::init(ui::Look::default(), &Default::default(), cx);
                router::init(router::Destination::Showcase, cx);
                window.set_rem_size(cx.theme().font_size);
                fixture = Some(sign_in_to_dev_fixture(cx));
                support::pin_motion(cx, true);
                cx.new(|cx| views::Root::new(window, cx))
            },
        )
        .expect("headless window opens");
    let fixture = fixture.expect("the session fixture");
    wait_signed_in(cx);
    cx.update(|app| router::replace(router::Destination::Showcase, app));
    settle(cx, handle);
    cx.simulate_window_scale_factor_change(handle.into(), 1.0);
    settle(cx, handle);
    (handle, fixture)
}

/// Advances the scheduler and forces one more draw, so the captured scene includes
/// deferred overlays (toasts) and any effects flushed after the last mutation.
fn settle(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>) {
    cx.run_until_parked();
    cx.update(|app| {
        app.update_window(handle.into(), |_, window, _| window.refresh())
            .ok();
    });
    cx.run_until_parked();
}

/// The Inter faces bundled with the repository, as owned bytes.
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
            Err(error) => println!("showcase harness: {} missing ({error})", path.display()),
        }
    }
    fonts
}

/// Writes the frame under [`OUT_DIR`] and answers its path.
fn save(frame: &RgbaImage, name: &str) -> String {
    std::fs::create_dir_all(OUT_DIR).expect("create the screenshot output directory");
    let path = Path::new(OUT_DIR).join(name);
    frame
        .save(&path)
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
    path.display().to_string()
}

/// The mean absolute per-pixel difference between two frames, over a decimated sample.
fn frame_shift(a: &RgbaImage, b: &RgbaImage) -> f64 {
    const EVERY: u64 = 7;
    let mut total = 0f64;
    let mut count = 0f64;
    for (index, (p, q)) in a.pixels().zip(b.pixels()).enumerate() {
        if !(index as u64).is_multiple_of(EVERY) {
            continue;
        }
        total += (0..3)
            .map(|c| (p[c] as f64 - q[c] as f64).abs())
            .sum::<f64>()
            / 3.;
        count += 1.;
    }
    total / count.max(1.)
}

/// The mean of the R, G and B channels over a decimated sample of the frame.
fn mean_rgb(frame: &RgbaImage) -> f64 {
    const EVERY: u64 = 7;
    let mut total = 0f64;
    let mut count = 0f64;
    for (index, pixel) in frame.pixels().enumerate() {
        if !(index as u64).is_multiple_of(EVERY) {
            continue;
        }
        total += (pixel[0] as f64 + pixel[1] as f64 + pixel[2] as f64) / 3.;
        count += 1.;
    }
    total / count
}

/// Signs the harness in: a real `Session` global behind the testkit's
/// stubbed transport, so `Root` reads a live signed-in state instead of
/// panicking on a missing one. Returns the fixture, whose temp dir must
/// stay alive for the token file to outlast the run.
fn sign_in_to_dev_fixture(cx: &mut gpui::App) -> state::testkit::Fixture {
    state::testkit::init(
        cx,
        state::testkit::Setup {
            client_id: Some("dev-client".into()),
            account: Some(210948),
            ..Default::default()
        },
    )
}

/// Waits for the session's async restore to settle on the signed-in state.
fn wait_signed_in(cx: &mut HeadlessAppContext) {
    until(cx, "the session to sign in", |app| {
        matches!(
            state::Session::global(app).read(app).state(),
            state::SessionState::SignedIn(_)
        )
    });
}

/// Polls the scheduler and the wall clock until `pred` holds, failing
/// loudly on a 5 s timeout (plan risk R4).
fn until(cx: &mut HeadlessAppContext, what: &str, mut pred: impl FnMut(&mut gpui::App) -> bool) {
    let budget = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        let settled = cx.update(|app| pred(app));
        if settled {
            return;
        }
        if std::time::Instant::now() >= budget {
            panic!("timed out waiting for {what}");
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}
