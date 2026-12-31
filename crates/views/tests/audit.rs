//! Production-readiness audit harness: the functional rows the audit matrix
//! adds on top of the group A auth harness (`tests/auth.rs`) — restart
//! persistence over a caller-owned directory, the detached sign-out
//! cleanup, the offline restore leg and the dead-token restore leg, all
//! driven through the real [`Session`] via [`state::testkit`].
//!
//! Same rules as the auth harness: hermetic (the fixture's file-store
//! vault, a stubbed transport, no live network, no global tracing
//! subscriber), and every asynchronous outcome is polled with [`until`] —
//! never sleep-assumed, because FX2's cleanup runs detached from the state
//! flip. PNGs land under `/tmp/opencode/` (never in the repository).

mod support;

use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;
use support::HeadlessAppContext;

use gpui::{App, AppContext as _, WindowHandle};
use image::RgbaImage;
use state::{Session, SessionState};
use ui::ActiveTheme as _;

/// The output folder mandated by the plan — outside the repository.
const OUT_DIR: &str = "/tmp/opencode";
/// The window size the harness renders at.
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;
/// The dev client id for fixtures that configure the browser flow.
const DEV_CLIENT: &str = "dev-client";
/// The dev client secret paired with [`DEV_CLIENT`].
const DEV_SECRET: &str = "dev-secret";
/// The user id the testkit's viewer body and stub token carry.
const TEST_USER: u32 = 210948;
/// The kv markers a real sign-in leaves behind. `state` keeps the key
/// constants crate-private, so the harness asserts on the documented key
/// strings.
const ACTIVE_USER_KEY: &str = "auth.active_user";
const STORAGE_KIND_KEY: &str = "auth.storage";

/// Row: Application restart / Token persistence. A paste sign-in writes the
/// records a real sign-in does (vault file-store token, `auth.active_user`,
/// `auth.storage`, the cached viewer); the whole app context is dropped —
/// which IS the shutdown — and a fresh context over the SAME directory
/// restores SignedIn with the same viewer. Then a sign-out, polled to every
/// record gone, drops the app again, and a third start stays SignedOut:
/// the cleanup survived the shutdown too.
#[test]
fn a_signed_in_session_survives_a_restart_and_sign_out_persists() {
    // Caller-owned directory: the fixtures point their storage at it and
    // delete nothing; only this test decides when the records go away.
    let dir = tempfile::TempDir::new().expect("audit: restart dir");
    let path = dir.path().to_owned();

    // First life: sign in, verify every persisted record is on disk, then
    // shut the app down by dropping it.
    let first_name = {
        let mut cx = context();
        let fixture = open_session(
            &mut cx,
            state::testkit::Setup {
                client_id: Some(DEV_CLIENT.into()),
                client_secret: Some(DEV_SECRET.into()),
                ..Default::default()
            },
            &path,
        );
        until(&mut cx, "the first start to settle signed out", |app| {
            matches!(session_state(app), SessionState::SignedOut)
        });

        cx.update(|app| {
            Session::global(app).update(app, |session, cx| {
                session.sign_in_with_pasted(state::testkit::token_uri(), cx)
            })
        });
        until(&mut cx, "the paste sign-in to establish", |app| {
            matches!(session_state(app), SessionState::SignedIn(_))
        });
        // The state flip only applies after establish() finished every
        // write, so the records are complete exactly when SignedIn shows.
        assert!(
            fixture.token_record_present(TEST_USER),
            "the sign-in persisted the token record"
        );
        assert_eq!(
            fixture.kv_get(ACTIVE_USER_KEY).as_deref(),
            Some(TEST_USER.to_string()).as_deref(),
            "the sign-in persisted the active-user marker"
        );
        assert!(
            fixture.kv_get(STORAGE_KIND_KEY).is_some(),
            "the sign-in persisted the storage-kind marker"
        );
        assert!(
            fixture.viewer_cache_present(TEST_USER),
            "the sign-in cached the viewer"
        );
        let name = cx.update(|app| {
            Session::global(app)
                .read(app)
                .viewer()
                .expect("signed in")
                .user
                .name
                .clone()
        });
        // Dropping the context (and the fixture) here is the shutdown.
        name
    };

    // Second life: a fresh app context over the same directory restores
    // the same account.
    let second_name = {
        let mut cx = context();
        let fixture = open_session(
            &mut cx,
            state::testkit::Setup {
                client_id: Some(DEV_CLIENT.into()),
                client_secret: Some(DEV_SECRET.into()),
                ..Default::default()
            },
            &path,
        );
        until(
            &mut cx,
            "the restart to restore the signed-in session",
            |app| matches!(session_state(app), SessionState::SignedIn(_)),
        );
        let name = cx.update(|app| {
            Session::global(app)
                .read(app)
                .viewer()
                .expect("restored signed in")
                .user
                .name
                .clone()
        });

        // Sign out here and wait for every record to go, so the third
        // start can prove the cleanup persisted. The cleanup is detached
        // from the state flip: poll, never assume.
        cx.update(|app| Session::global(app).update(app, |session, cx| session.sign_out(cx)));
        until(
            &mut cx,
            "the sign-out cleanup to erase every record",
            |app| {
                matches!(session_state(app), SessionState::SignedOut)
                    && !fixture.token_record_present(TEST_USER)
                    && fixture.kv_get(ACTIVE_USER_KEY).is_none()
                    && fixture.kv_get(STORAGE_KIND_KEY).is_none()
                    && !fixture.viewer_cache_present(TEST_USER)
            },
        );
        name
    };
    assert_eq!(
        second_name, first_name,
        "the restart restored the same viewer the first life signed in as"
    );

    // Third life: the records the second life erased stay erased across a
    // shutdown — the gate stays put.
    {
        let mut cx = context();
        let _fixture = open_session(
            &mut cx,
            state::testkit::Setup {
                client_id: Some(DEV_CLIENT.into()),
                client_secret: Some(DEV_SECRET.into()),
                ..Default::default()
            },
            &path,
        );
        until(&mut cx, "the final restart to stay signed out", |app| {
            matches!(session_state(app), SessionState::SignedOut)
        });
        assert_eq!(
            cx.update(|app| views::start_destination(app)),
            router::Destination::SignIn,
            "after a persisted sign-out a restart opens the gate"
        );
    }
}

/// Row: Login/logout (sign-out cleanup). From a seeded SignedIn session
/// every record a real sign-in leaves behind is present; after sign-out a
/// poll (5 s budget) waits for the DETACHED cleanup to erase all of them,
/// and the trail is reset to the gate with no history. The trail reset
/// itself is covered in depth by the auth harness
/// (`signing_out_resets_the_trail_to_the_gate`).
#[test]
fn signing_out_leaves_no_trace() {
    let mut cx = context();
    let (handle, fixture) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            account: Some(TEST_USER),
            ..Default::default()
        },
        None,
        router::Destination::SignIn,
    );
    wait_signed_in(&mut cx);

    // Before: the whole trail of a signed-in session is on disk.
    assert!(
        fixture.token_record_present(TEST_USER),
        "the signed-in session keeps its token record"
    );
    assert_eq!(
        fixture.kv_get(ACTIVE_USER_KEY).as_deref(),
        Some(TEST_USER.to_string()).as_deref(),
        "the signed-in session keeps the active-user marker"
    );
    assert!(
        fixture.viewer_cache_present(TEST_USER),
        "the restore cached the viewer"
    );

    // Walk somewhere first, so the reset has a trail to clear.
    cx.update(|app| router::navigate(router::Destination::Discover(router::MediaKind::Anime), app));
    settle(&mut cx, handle);
    assert!(cx.update(can_go_back), "navigating left a trail to clear");

    cx.update(|app| Session::global(app).update(app, |session, cx| session.sign_out(cx)));
    until(
        &mut cx,
        "the sign-out cleanup to erase every record",
        |app| {
            matches!(session_state(app), SessionState::SignedOut)
                && !fixture.token_record_present(TEST_USER)
                && fixture.kv_get(ACTIVE_USER_KEY).is_none()
                && fixture.kv_get(STORAGE_KIND_KEY).is_none()
                && !fixture.viewer_cache_present(TEST_USER)
        },
    );

    let (current, back, forward) =
        cx.update(|app| (trail_current(app), can_go_back(app), can_go_forward(app)));
    assert_eq!(
        current,
        router::Destination::SignIn,
        "the trail resets to the gate"
    );
    assert!(!back, "back is unavailable after sign-out");
    assert!(!forward, "forward is unavailable after sign-out");

    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "after signout clean: {:?}",
        save(&frame, "signin-after-signout-clean.png")
    );
}

/// Row: Network disconnection. A seeded account restored against an
/// unreachable API has no cached viewer, so the restore FAILS rather than
/// faking a sign-in — and, because the failure is a connectivity loss, the
/// whole-app offline state (`state::Network`) is marked: FX2's threading
/// makes that observable here for the first time. The gate renders the
/// failed arm with the reason (captured for inspection).
#[test]
fn an_unreachable_api_at_restore_marks_the_app_offline() {
    let mut cx = context();
    let (handle, _fixture) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            account: Some(TEST_USER),
            network: state::testkit::NetworkStub::Unreachable,
            ..Default::default()
        },
        None,
        router::Destination::SignIn,
    );
    until(
        &mut cx,
        "the restore to fail on the unreachable API",
        |app| matches!(session_state(app), SessionState::Failed(_)),
    );
    let reason = match cx.update(session_state) {
        SessionState::Failed(reason) => reason,
        other => panic!("expected Failed after an unreachable restore, got {other:?}"),
    };
    assert!(
        reason.contains("unreachable"),
        "the failure names the connectivity problem: {reason}"
    );
    assert!(
        cx.update(|app| state::Network::lost(app)),
        "an unreachable API at restore puts the whole app offline"
    );
    assert!(
        !cx.update(can_go_back) && !cx.update(can_go_forward),
        "a failed restore leaves no trail to wander"
    );

    settle(&mut cx, handle);
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "restore unreachable: {:?}",
        save(&frame, "signin-restore-unreachable.png")
    );
}

/// Row: API errors. A seeded account whose token the API rejects with
/// `401 Unauthorized` — an authentication failure, NOT a connectivity
/// loss — restores to SignedOut through the `AuthInvalid` path: the
/// session is dropped, the credentials are torn down (detached — polled),
/// and the trail is reset to the gate with no history.
#[test]
fn a_rejected_token_at_restore_signs_out_and_cleans_up() {
    let mut cx = context();
    let (handle, fixture) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            account: Some(TEST_USER),
            network: state::testkit::NetworkStub::Unauthorized,
            ..Default::default()
        },
        None,
        router::Destination::SignIn,
    );
    until(
        &mut cx,
        "the restore to reject the dead token into SignedOut",
        |app| matches!(session_state(app), SessionState::SignedOut),
    );
    let state = cx.update(session_state);
    assert_eq!(
        state,
        SessionState::SignedOut,
        "a 401 at restore ends signed out, not failed or signed in"
    );

    let (current, back, forward) =
        cx.update(|app| (trail_current(app), can_go_back(app), can_go_forward(app)));
    assert_eq!(
        current,
        router::Destination::SignIn,
        "the trail lands on the gate"
    );
    assert!(!back, "a rejected restore leaves no back history");
    assert!(!forward, "a rejected restore leaves no forward history");

    // The teardown runs detached from the state flip: poll until the token
    // record and the account markers are gone for good.
    until(
        &mut cx,
        "the detached cleanup to erase the rejected credentials",
        |_app| {
            !fixture.token_record_present(TEST_USER)
                && fixture.kv_get(ACTIVE_USER_KEY).is_none()
                && fixture.kv_get(STORAGE_KIND_KEY).is_none()
        },
    );
    assert!(
        !fixture.viewer_cache_present(TEST_USER),
        "the rejected account's cached viewer is wiped too"
    );

    settle(&mut cx, handle);
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "restore unauthorized: {:?}",
        save(&frame, "signin-restore-unauthorized.png")
    );
}

// --------------------------------------------------------------------- helpers

/// Runs `state::testkit::init_in` on the headless app context — no window:
/// the restart rows assert on session state and persisted records only,
/// and a window would only cost render time.
fn open_session(
    cx: &mut HeadlessAppContext,
    setup: state::testkit::Setup,
    dir: &Path,
) -> state::testkit::Fixture {
    cx.update(|app| state::testkit::init_in(app, dir, setup))
}

/// The session's current state.
fn session_state(app: &mut App) -> SessionState {
    Session::global(app).read(app).state().clone()
}

/// The trail's current destination.
fn trail_current(app: &mut App) -> router::Destination {
    router::trail(app).read(app).current()
}

/// Whether the trail can go back.
fn can_go_back(app: &mut App) -> bool {
    router::trail(app).read(app).can_go_back()
}

/// Whether the trail can go forward.
fn can_go_forward(app: &mut App) -> bool {
    router::trail(app).read(app).can_go_forward()
}

/// Opens the shell at `start` with the fixture's storage in a private temp
/// dir (`dir`), or in `dir` when given (caller-owned, restart reuse).
fn open(
    cx: &mut HeadlessAppContext,
    setup: state::testkit::Setup,
    dir: Option<&Path>,
    start: router::Destination,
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
    let handle: WindowHandle<views::Root> = cx
        .open_window(
            gpui::size(gpui::px(WIDTH), gpui::px(HEIGHT)),
            |window, cx| {
                ui::Theme::init(ui::Look::default(), &Default::default(), cx);
                router::init(start, cx);
                window.set_rem_size(cx.theme().font_size);
                let built = match dir {
                    Some(dir) => state::testkit::init_in(cx, dir, setup),
                    None => state::testkit::init(cx, setup),
                };
                fixture = Some(built);
                support::pin_motion(cx, true);
                cx.new(|cx| views::Root::new(window, cx))
            },
        )
        .expect("headless window opens");
    cx.simulate_window_scale_factor_change(handle.into(), 1.0);
    (handle, fixture.expect("the fixture"))
}

/// Advances the scheduler and forces one more draw, so the captured scene
/// includes anything flushed after the last mutation.
fn settle(cx: &mut HeadlessAppContext, handle: WindowHandle<views::Root>) {
    cx.run_until_parked();
    cx.update(|app| {
        app.update_window(handle.into(), |_, window, _| window.refresh())
            .ok();
    });
    cx.run_until_parked();
}

/// Waits for the session to reach `SignedIn` (restore or sign-in) and lets
/// the scheduler drain, so views have caught up.
fn wait_signed_in(cx: &mut HeadlessAppContext) {
    until(cx, "the session to sign in", |app| {
        matches!(session_state(app), SessionState::SignedIn(_))
    });
    cx.run_until_parked();
}

/// Polls the scheduler and the wall clock until `pred` holds, failing
/// loudly on a 5 s timeout — the same contract as the auth harness.
fn until(cx: &mut HeadlessAppContext, what: &str, mut pred: impl FnMut(&mut App) -> bool) {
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

/// Writes the frame under [`OUT_DIR`] and answers its path.
fn save(frame: &RgbaImage, name: &str) -> String {
    std::fs::create_dir_all(OUT_DIR).expect("create the screenshot output directory");
    let path = Path::new(OUT_DIR).join(name);
    frame
        .save(&path)
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
    path.display().to_string()
}

/// A headless context with the real platform text system, the icon assets
/// and the wgpu headless renderer, failing LOUDLY when the adapter is
/// unavailable (auth harness precedent).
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
        match std::fs::read(&path) {
            Ok(bytes) => fonts.push(Cow::Owned(bytes)),
            Err(error) => println!("audit harness: {} missing ({error})", path.display()),
        }
    }
    fonts
}
