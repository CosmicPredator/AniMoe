//! Group A headless auth harness (screens plan §1.5, auth-code plan §5).
//!
//! Drives the real [`Session`] through [`state::testkit`] — a stubbed
//! transport, a temp SQLite, a seeded token vault — and captures every
//! sign-in arm the gate renders, plus the browser Authorization Code Grant
//! round trip: the authorize URL shape, a REAL loopback callback on the
//! fixed registered port 2013, the exchange request the session sends, the
//! expiry the response's `expires_in` produces, and the failure legs
//! (state mismatch, rejected exchange) with a leak regression. PNGs land
//! under `/tmp/opencode/` (never in the repository), dark and light for
//! the idle gate, the signed-in arm and the shell.
//!
//! What this harness cannot do is listed in the plan's manual/live
//! checklist: real OAuth, real typing, focus-ring visuals, toasts driven by
//! a token near expiry.

mod support;

use std::borrow::Cow;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};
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
/// The dev client id the fixtures that configure the browser flow carry.
const DEV_CLIENT: &str = "dev-client";
/// The dev client secret paired with [`DEV_CLIENT`].
const DEV_SECRET: &str = "dev-secret";
/// The fixed registered redirect URI (the user's port-2013 decision); the
/// authorize request sends it byte-for-byte and the relay binds its port.
const CALLBACK_REDIRECT: &str = "http://localhost:2013/callback";
/// The port [`CALLBACK_REDIRECT`] binds.
const CALLBACK_PORT: u16 = 2013;
/// The OAuth token endpoint the exchange POSTs to.
const TOKEN_URL: &str = "https://anilist.co/api/v2/oauth/token";
/// The user id the testkit's viewer body and the stub's token JWT carry.
const TEST_USER: u32 = 210948;

// --------------------------------------------------------------------- captures

/// `signin-restoring.png` + `signin-idle(-light).png`: the restore arm right
/// after the window opens, then the settled configured gate.
#[test]
fn gate_renders_restoring_then_the_idle_gate() {
    let mut cx = context();
    let (handle, _dir) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            client_secret: Some(DEV_SECRET.into()),
            ..Default::default()
        },
        router::Destination::SignIn,
    );

    let state = cx.update(session_state);
    assert!(
        matches!(state, SessionState::Restoring),
        "the gate starts on the restore arm, got {state:?}"
    );
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!("restoring: {:?}", save(&frame, "signin-restoring.png"));

    until(&mut cx, "the restore to settle signed out", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });
    assert!(
        cx.update(|app| Session::global(app).read(app).can_sign_in()),
        "a configured client id AND secret let the browser flow start"
    );
    let dark = cx.capture_screenshot(handle.into()).expect("frame");
    println!("idle dark: {:?}", save(&dark, "signin-idle.png"));

    set_light(&mut cx);
    settle(&mut cx, handle);
    let light = cx.capture_screenshot(handle.into()).expect("frame");
    println!("idle light: {:?}", save(&light, "signin-idle-light.png"));
}

/// `signin-unconfigured(-light).png`: with no `ANILIST_CLIENT_ID` the gate
/// says so and disables the browser button; the paste form stays usable.
#[test]
fn the_unconfigured_gate_explains_itself() {
    let mut cx = context();
    let (handle, _dir) = open(
        &mut cx,
        state::testkit::Setup::default(),
        router::Destination::SignIn,
    );
    until(&mut cx, "the restore to settle signed out", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });
    assert!(
        !cx.update(|app| Session::global(app).read(app).can_sign_in()),
        "an unset client id must not allow a browser sign-in"
    );
    let dark = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "unconfigured dark: {:?}",
        save(&dark, "signin-unconfigured.png")
    );

    set_light(&mut cx);
    settle(&mut cx, handle);
    let light = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "unconfigured light: {:?}",
        save(&light, "signin-unconfigured-light.png")
    );
}

/// `signin-unconfigured-secret.png`: with a client id but no
/// `ANILIST_CLIENT_SECRET` the gate must likewise refuse a browser
/// sign-in — the Authorization Code Grant needs both — while the paste
/// form stays usable.
#[test]
fn the_secretless_gate_explains_itself() {
    let mut cx = context();
    let (handle, _dir) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            ..Default::default()
        },
        router::Destination::SignIn,
    );
    until(&mut cx, "the restore to settle signed out", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });
    assert!(
        !cx.update(|app| Session::global(app).read(app).can_sign_in()),
        "an unset client secret must not allow a browser sign-in"
    );
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "unconfigured secret: {:?}",
        save(&frame, "signin-unconfigured-secret.png")
    );
}

/// `signin-failed.png`: a malformed paste lands the session in `Failed`,
/// which the gate explains with a retry of the last method.
#[test]
fn a_malformed_paste_fails_honestly() {
    let mut cx = context();
    let (handle, _dir) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            ..Default::default()
        },
        router::Destination::SignIn,
    );
    until(&mut cx, "the restore to settle signed out", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });

    cx.update(|app| {
        Session::global(app).update(app, |session, cx| {
            session.sign_in_with_pasted("garbage".into(), cx)
        })
    });
    until(&mut cx, "the paste to fail", |app| {
        matches!(session_state(app), SessionState::Failed(_))
    });

    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!("failed: {:?}", save(&frame, "signin-failed.png"));
}

/// `signin-authorizing-paste.png`: a valid pasted token holds the
/// validating arm open against a hanging network, and cancelling returns to
/// the idle gate.
#[test]
fn the_paste_flow_authorizes_and_cancels() {
    let mut cx = context();
    let (handle, _dir) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            network: state::testkit::NetworkStub::Hang,
            ..Default::default()
        },
        router::Destination::SignIn,
    );

    cx.update(|app| {
        Session::global(app).update(app, |session, cx| {
            session.sign_in_with_pasted(state::testkit::token_uri(), cx)
        })
    });
    until(&mut cx, "the paste sign-in to authorize", |app| {
        matches!(session_state(app), SessionState::Authorizing(_))
    });
    let state = cx.update(session_state);
    assert!(
        matches!(state, SessionState::Authorizing(_)),
        "a valid paste authorizes, got {state:?}"
    );
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "authorizing paste: {:?}",
        save(&frame, "signin-authorizing-paste.png")
    );

    cx.update(|app| Session::global(app).update(app, |session, cx| session.cancel_sign_in(cx)));
    until(&mut cx, "the cancel to return to the gate", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });
}

/// `signin-authorizing-browser.png`: the browser flow binds the fixed relay
/// on port 2013 and holds the waiting arm open while the (stubbed,
/// PATH-less) browser launch fails fast; cancelling returns to the gate and
/// closes the relay.
#[test]
fn the_browser_flow_authorizes_and_cancels() {
    // The fixed relay port, and an empty PATH so `open::that` fails fast
    // and cannot launch a real browser from this test process.
    let _guard = browser_guard();
    wait_relay_released();
    let mut cx = context();
    let (handle, _dir) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            client_secret: Some(DEV_SECRET.into()),
            ..Default::default()
        },
        router::Destination::SignIn,
    );
    until(&mut cx, "the restore to settle signed out", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });

    cx.update(|app| Session::global(app).update(app, |session, cx| session.sign_in(cx)));
    until(&mut cx, "the browser sign-in to authorize", |app| {
        matches!(session_state(app), SessionState::Authorizing(_))
    });
    let state = cx.update(session_state);
    assert!(
        matches!(state, SessionState::Authorizing(_)),
        "the browser flow authorizes, got {state:?}"
    );
    assert!(
        cx.update(|app| {
            Session::global(app)
                .read(app)
                .authorize_redirect_uri()
                .is_some_and(|uri| uri == CALLBACK_REDIRECT)
        }),
        "the pending sign-in expects the fixed registered redirect"
    );
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "authorizing browser: {:?}",
        save(&frame, "signin-authorizing-browser.png")
    );

    cx.update(|app| Session::global(app).update(app, |session, cx| session.cancel_sign_in(cx)));
    until(&mut cx, "the cancel to return to the gate", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });

    // Cancelling must release the relay: port 2013 is bindable again
    // shortly after, so a retry (or the next test) can start a sign-in.
    // The sign-in task is dropped with the wrapping one on cancel, so the
    // relay future — and its port — go with it (measured: released in
    // ~0.68 s); `wait_relay_released` guards the handover.
    wait_relay_released();
}

/// `signin-signed-in-from-browser.png`: the full Authorization Code Grant
/// round trip — the authorize URL carries `response_type=code` and the
/// registered redirect byte-for-byte; a REAL TCP connection delivers
/// `code=test-code-123` to the relay on port 2013, which answers a
/// JS-free, no-store page; the session exchanges the code with a JSON body
/// carrying every documented parameter; `expires_in` (1 year) wins over
/// the stub token's own 2100 `exp` claim; the session ends signed in.
#[test]
fn the_browser_flow_signs_in_through_the_relay() {
    let (_port, _path) = browser_guard();
    wait_relay_released();
    let mut cx = context();
    let (handle, fixture) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            client_secret: Some(DEV_SECRET.into()),
            ..Default::default()
        },
        router::Destination::SignIn,
    );
    until(&mut cx, "the restore to settle signed out", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });

    cx.update(|app| Session::global(app).update(app, |session, cx| session.sign_in(cx)));
    until(&mut cx, "the authorize URL to appear", |app| {
        Session::global(app).read(app).authorize_url().is_some()
    });
    let (authorize_url, redirect_uri) = cx.update(|app| {
        let session = Session::global(app).read(app);
        (
            session.authorize_url().expect("authorize url").to_owned(),
            session
                .authorize_redirect_uri()
                .expect("redirect uri")
                .to_owned(),
        )
    });
    assert_eq!(
        redirect_uri, CALLBACK_REDIRECT,
        "the pending sign-in expects the fixed registered redirect"
    );
    let pairs = query_pairs(&authorize_url);
    assert_eq!(
        query_param(&pairs, "response_type"),
        Some("code"),
        "the authorize request asks for the code grant: {authorize_url}"
    );
    assert_eq!(query_param(&pairs, "client_id"), Some(DEV_CLIENT));
    assert_eq!(
        query_param(&pairs, "redirect_uri"),
        Some(CALLBACK_REDIRECT),
        "the authorize request sends the registered URI byte-for-byte: {authorize_url}"
    );
    let state = query_param(&pairs, "state").expect("the authorize URL carries a state");

    // The browser's redirect: a real loopback connection to the fixed port.
    let response = send_callback(&format!("code=test-code-123&state={state}"));
    assert!(
        response.starts_with("HTTP/1.1 200"),
        "the relay answers the good callback with 200: {response}"
    );
    assert!(
        response.contains("You can close this tab."),
        "the relay page tells the user to close the tab: {response}"
    );
    assert!(
        response.contains("Cache-Control: no-store"),
        "the relay page must not be cached: {response}"
    );
    assert!(
        !response.contains("<script"),
        "the callback page must not need JS — the code is in the query: {response}"
    );

    until(&mut cx, "the exchange and establish to sign in", |app| {
        matches!(session_state(app), SessionState::SignedIn(_))
    });

    // The exchange the session sent: the documented token endpoint, a JSON
    // body, and every documented parameter with the registered redirect
    // byte-for-byte.
    let exchange = fixture.exchange_request().expect("the exchange request");
    assert_eq!(
        exchange.url, TOKEN_URL,
        "the code is exchanged at the token endpoint"
    );
    assert_eq!(
        header_value(&exchange.headers, "Content-Type").as_deref(),
        Some("application/json"),
        "the exchange body is JSON: {:?}",
        exchange.headers
    );
    let body = String::from_utf8(exchange.body).expect("the exchange body is utf-8");
    assert!(
        body.contains(r#""grant_type":"authorization_code""#),
        "the exchange asks for the authorization-code grant: {body}"
    );
    assert!(
        body.contains(&format!(r#""client_id":"{DEV_CLIENT}""#)),
        "the exchange carries the client id: {body}"
    );
    assert!(
        body.contains(r#""redirect_uri":"http://localhost:2013/callback""#),
        "the exchange carries the registered redirect byte-for-byte: {body}"
    );
    assert!(
        body.contains(r#""code":"test-code-123""#),
        "the exchange carries the delivered code: {body}"
    );
    let secret = body
        .split(r#""client_secret":""#)
        .nth(1)
        .unwrap_or_default()
        .split('"')
        .next()
        .unwrap_or_default();
    assert!(
        !secret.is_empty(),
        "the exchange carries a non-empty client secret: {body}"
    );

    // `expires_in` (31536000) wins over the stub token's own 2100 `exp`.
    let expires_at = fixture
        .persisted_expires_at(TEST_USER)
        .expect("the sign-in persisted a token record");
    let expected = unix_now() + 31_536_000;
    assert!(
        expires_at.abs_diff(expected) <= 120,
        "the persisted expiry should be now + expires_in: {expires_at} vs {expected}"
    );

    settle(&mut cx, handle);
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "signed in from browser: {:?}",
        save(&frame, "signin-signed-in-from-browser.png")
    );
}

/// `signin-failed-state.png`: a callback whose echoed `state` does not
/// match is refused with a 400 error page and lands the session in
/// `Failed` with the honest reason.
#[test]
fn the_wrong_state_callback_fails_the_sign_in() {
    let (_port, _path) = browser_guard();
    wait_relay_released();
    let mut cx = context();
    let (handle, _dir) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            client_secret: Some(DEV_SECRET.into()),
            ..Default::default()
        },
        router::Destination::SignIn,
    );
    until(&mut cx, "the restore to settle signed out", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });

    cx.update(|app| Session::global(app).update(app, |session, cx| session.sign_in(cx)));
    until(&mut cx, "the authorize URL to appear", |app| {
        Session::global(app).read(app).authorize_url().is_some()
    });

    let response = send_callback("code=test-code-123&state=wrong");
    assert!(
        response.starts_with("HTTP/1.1 400"),
        "a state mismatch is refused with 400: {response}"
    );
    assert!(
        response.contains("Sign-in failed"),
        "the error page explains itself: {response}"
    );
    assert!(
        !response.contains("<script"),
        "the error page must not need JS: {response}"
    );

    until(&mut cx, "the state mismatch to fail the sign-in", |app| {
        matches!(session_state(app), SessionState::Failed(_))
    });
    let reason = match cx.update(session_state) {
        SessionState::Failed(reason) => reason,
        other => panic!("expected Failed after a state mismatch, got {other:?}"),
    };
    assert!(
        reason.contains("state mismatch"),
        "the failure names the state mismatch: {reason}"
    );

    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "failed state: {:?}",
        save(&frame, "signin-failed-state.png")
    );
}

/// The leak regression: an exchange rejected with the upstream
/// `invalid_grant` body lands in `Failed` with the SANITIZED detail — the
/// raw JSON body, the authorization code and the client secret must never
/// surface in the reason the gate renders.
#[test]
fn the_rejected_exchange_fails_without_leaking_secrets() {
    let (_port, _path) = browser_guard();
    wait_relay_released();
    let mut cx = context();
    let (_handle, _dir) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            client_secret: Some(DEV_SECRET.into()),
            network: state::testkit::NetworkStub::ExchangeRejected,
            ..Default::default()
        },
        router::Destination::SignIn,
    );
    until(&mut cx, "the restore to settle signed out", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });

    cx.update(|app| Session::global(app).update(app, |session, cx| session.sign_in(cx)));
    until(&mut cx, "the authorize URL to appear", |app| {
        Session::global(app).read(app).authorize_url().is_some()
    });
    let authorize_url = cx.update(|app| {
        Session::global(app)
            .read(app)
            .authorize_url()
            .expect("authorize url")
            .to_owned()
    });
    let pairs = query_pairs(&authorize_url);
    let state = query_param(&pairs, "state").expect("the authorize URL carries a state");

    // The relay still accepts the good callback; the EXCHANGE is what
    // fails.
    let response = send_callback(&format!("code=test-code-123&state={state}"));
    assert!(
        response.starts_with("HTTP/1.1 200"),
        "the relay accepts the good callback: {response}"
    );

    until(
        &mut cx,
        "the rejected exchange to fail the sign-in",
        |app| matches!(session_state(app), SessionState::Failed(_)),
    );
    let reason = match cx.update(session_state) {
        SessionState::Failed(reason) => reason,
        other => panic!("expected Failed after a rejected exchange, got {other:?}"),
    };
    assert!(
        reason.contains("invalid_grant") && reason.contains("The authorization code is invalid"),
        "the failure carries the sanitized upstream detail: {reason}"
    );
    assert!(
        !reason.contains(DEV_SECRET),
        "the client secret must never surface in a failure: {reason}"
    );
    assert!(
        !reason.contains("test-code-123"),
        "the authorization code must never surface in a failure: {reason}"
    );
    assert!(
        !reason.contains("error_description") && !reason.contains('{'),
        "the raw rejection body must never surface in a failure: {reason}"
    );
}

/// `signin-signed-in(-light).png`: the paste-token flow — which needs
/// neither a client id nor a secret, and so still works with both set —
/// establishes the signed-in arm from the live viewer.
#[test]
fn the_signed_in_arm_shows_the_account() {
    let mut cx = context();
    let (handle, _dir) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            client_secret: Some(DEV_SECRET.into()),
            ..Default::default()
        },
        router::Destination::SignIn,
    );
    until(&mut cx, "the restore to settle signed out", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });

    cx.update(|app| {
        Session::global(app).update(app, |session, cx| {
            session.sign_in_with_pasted(state::testkit::token_uri(), cx)
        })
    });
    wait_signed_in(&mut cx);

    let dark = cx.capture_screenshot(handle.into()).expect("frame");
    println!("signed in dark: {:?}", save(&dark, "signin-signed-in.png"));

    set_light(&mut cx);
    settle(&mut cx, handle);
    let light = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "signed in light: {:?}",
        save(&light, "signin-signed-in-light.png")
    );
}

/// `signin-after-signout.png` + the trail assertion: signing out from a
/// navigated session resets the trail to `[SignIn]` with no history.
#[test]
fn signing_out_resets_the_trail_to_the_gate() {
    let mut cx = context();
    let (handle, _dir) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            account: Some(TEST_USER),
            ..Default::default()
        },
        router::Destination::SignIn,
    );
    wait_signed_in(&mut cx);

    // Walk somewhere first, so the reset has a trail to clear.
    cx.update(|app| router::navigate(router::Destination::Discover(router::MediaKind::Anime), app));
    settle(&mut cx, handle);
    assert!(cx.update(can_go_back), "navigating left a trail to clear");

    cx.update(|app| Session::global(app).update(app, |session, cx| session.sign_out(cx)));
    until(&mut cx, "the sign-out to settle", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });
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
        "after signout: {:?}",
        save(&frame, "signin-after-signout.png")
    );
}

/// `shell-home-placeholder(-light).png`: a signed-in session with sidebar
/// and the honest placeholder for Home, and a working back through the
/// trail afterwards.
#[test]
fn the_signed_in_shell_navigates_and_returns() {
    let mut cx = context();
    let (handle, _dir) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            account: Some(TEST_USER),
            ..Default::default()
        },
        router::Destination::Home,
    );
    wait_signed_in(&mut cx);
    settle(&mut cx, handle);

    let dark = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "shell home dark: {:?}",
        save(&dark, "shell-home-placeholder.png")
    );

    set_light(&mut cx);
    settle(&mut cx, handle);
    let light = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "shell home light: {:?}",
        save(&light, "shell-home-placeholder-light.png")
    );
    set_dark(&mut cx);

    // The trail still works behind the gate: into a Discover page and back.
    cx.update(|app| router::navigate(router::Destination::Discover(router::MediaKind::Anime), app));
    settle(&mut cx, handle);
    assert!(
        cx.update(can_go_back),
        "the Discover page left a trail entry"
    );
    cx.update(router::back);
    settle(&mut cx, handle);
    assert_eq!(
        cx.update(trail_current),
        router::Destination::Home,
        "back returns to Home"
    );
}

/// The gated-shortcut proof: while signed out, `OpenSearch` never moves the
/// trail — the gate catches every destination but its own.
#[test]
fn gated_shortcuts_cannot_move_the_trail_while_signed_out() {
    let mut cx = context();
    let (handle, _dir) = open(
        &mut cx,
        state::testkit::Setup::default(),
        router::Destination::SignIn,
    );
    until(&mut cx, "the restore to settle signed out", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });

    dispatch(&mut cx, handle, Box::new(input::OpenSearch));
    assert_eq!(
        cx.update(trail_current),
        router::Destination::SignIn,
        "OpenSearch stays on the gate while signed out"
    );
    assert!(
        !cx.update(can_go_back),
        "the gated shortcut left no trail entry"
    );

    dispatch(&mut cx, handle, Box::new(input::OpenHome));
    assert_eq!(
        cx.update(trail_current),
        router::Destination::SignIn,
        "OpenHome stays on the gate while signed out"
    );

    dispatch(&mut cx, handle, Box::new(input::OpenSettings));
    assert_eq!(
        cx.update(trail_current),
        router::Destination::SignIn,
        "OpenSettings stays on the gate while signed out"
    );
}

/// Escape cancels: while a paste sign-in is under way, `Dismiss` lands on
/// the gate and returns the session to `SignedOut`.
#[test]
fn escape_cancels_a_sign_in_under_way() {
    let mut cx = context();
    let (handle, _dir) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            network: state::testkit::NetworkStub::Hang,
            ..Default::default()
        },
        router::Destination::SignIn,
    );

    cx.update(|app| {
        Session::global(app).update(app, |session, cx| {
            session.sign_in_with_pasted(state::testkit::token_uri(), cx)
        })
    });
    until(&mut cx, "the paste sign-in to authorize", |app| {
        matches!(session_state(app), SessionState::Authorizing(_))
    });

    dispatch(&mut cx, handle, Box::new(ui::Dismiss));
    until(&mut cx, "escape to cancel the sign-in", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });
}

/// The startup destination resolution (audit row: startup destination):
/// signed out the window opens on the gate; signed in on Home. Two fresh
/// fixtures, one per arm — no restart-directory reuse needed.
#[test]
fn start_destination_follows_the_session_state() {
    let mut cx = context();
    let (_handle, _fixture) = open(
        &mut cx,
        state::testkit::Setup::default(),
        router::Destination::SignIn,
    );
    until(&mut cx, "the restore to settle signed out", |app| {
        matches!(session_state(app), SessionState::SignedOut)
    });
    assert_eq!(
        cx.update(|app| views::start_destination(app)),
        router::Destination::SignIn,
        "a signed-out session starts on the gate"
    );

    let mut cx = context();
    let (_handle, _fixture) = open(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            account: Some(TEST_USER),
            ..Default::default()
        },
        router::Destination::SignIn,
    );
    wait_signed_in(&mut cx);
    assert_eq!(
        cx.update(|app| views::start_destination(app)),
        router::Destination::Home,
        "a signed-in session starts on Home"
    );
}

// --------------------------------------------------------------------- helpers

/// Verifier addition (screens plan §1.6, small-window legibility): the tallest
/// gate arm (unconfigured) and the plain idle gate at 640×480 — the app's own
/// `window_min_size` — captured for visual inspection of truncation and
/// clipping.
#[test]
fn the_gate_stands_up_in_a_small_window() {
    fn open_small(
        cx: &mut HeadlessAppContext,
        setup: state::testkit::Setup,
    ) -> (WindowHandle<views::Root>, state::testkit::Fixture) {
        let fonts = bundled_fonts();
        cx.text_system()
            .add_fonts(fonts)
            .expect("bundled Inter fonts load into the text system");
        cx.update(|app| app.set_reduce_motion(true));
        let mut fixture = None;
        let handle: WindowHandle<views::Root> = cx
            .open_window(gpui::size(gpui::px(640.), gpui::px(480.)), |window, cx| {
                ui::Theme::init(ui::Look::default(), &Default::default(), cx);
                router::init(router::Destination::SignIn, cx);
                window.set_rem_size(cx.theme().font_size);
                let built = state::testkit::init(cx, setup);
                fixture = Some(built);
                support::pin_motion(cx, true);
                cx.new(|cx| views::Root::new(window, cx))
            })
            .expect("headless window opens");
        cx.simulate_window_scale_factor_change(handle.into(), 1.0);
        until(cx, "the restore to settle signed out", |app| {
            matches!(session_state(app), SessionState::SignedOut)
        });
        (handle, fixture.expect("the fixture"))
    }

    let mut cx = context();
    let (handle, _fixture) = open_small(&mut cx, state::testkit::Setup::default());
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "small unconfigured: {:?}",
        save(&frame, "signin-small-window.png")
    );

    let mut cx = context();
    let (handle, _fixture) = open_small(
        &mut cx,
        state::testkit::Setup {
            client_id: Some(DEV_CLIENT.into()),
            ..Default::default()
        },
    );
    let frame = cx.capture_screenshot(handle.into()).expect("frame");
    println!(
        "small idle: {:?}",
        save(&frame, "signin-small-window-idle.png")
    );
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

/// Opens the shell at the fixture's start destination without advancing any
/// task, so the very first arm can be captured before the restore applies.
/// The fixture must be kept alive for the capture's duration.
fn open(
    cx: &mut HeadlessAppContext,
    setup: state::testkit::Setup,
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
                let built = state::testkit::init(cx, setup);
                fixture = Some(built);
                support::pin_motion(cx, true);
                cx.new(|cx| views::Root::new(window, cx))
            },
        )
        .expect("headless window opens");

    // Normalise the TestPlatform's default 2× scale so frames are logical.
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
    settle_after(cx);
}

/// One scheduler drain after a state wait, so views have caught up.
fn settle_after(cx: &mut HeadlessAppContext) {
    cx.run_until_parked();
}

/// Dispatches `action` into the window and lets the scheduler settle.
fn dispatch(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<views::Root>,
    action: Box<dyn gpui::Action>,
) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_action(action, cx)
    })
    .ok();
    cx.run_until_parked();
}

/// Polls the scheduler and the wall clock until `pred` holds, failing
/// loudly on a 5 s timeout (plan risk R4).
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

/// Switches the palette to Light (instant, like the appearance page does).
fn set_light(cx: &mut HeadlessAppContext) {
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
}

/// Switches the palette back to Dark.
fn set_dark(cx: &mut HeadlessAppContext) {
    cx.update(|app| {
        ui::Theme::set(
            ui::Look {
                kind: ui::ThemeKind::Dark,
                ..Default::default()
            },
            &Default::default(),
            app,
        );
    });
}

/// A headless context with the real platform text system, the icon assets
/// and the wgpu headless renderer, failing LOUDLY when the adapter is
/// unavailable (showcase harness precedent).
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
            Err(error) => println!("auth harness: {} missing ({error})", path.display()),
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

/// The unix time in seconds; tolerance anchor for the persisted expiry.
fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
}

/// Splits a URL's query string into decoded key/value pairs (harness-local;
/// the views crate gains no `url` dependency).
fn query_pairs(url: &str) -> Vec<(String, String)> {
    let query = url.split_once('?').map(|(_, query)| query).unwrap_or("");
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key), percent_decode(value))
        })
        .collect()
}

/// One decoded query value, or `None`.
fn query_param<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(pair_key, _)| pair_key == key)
        .map(|(_, value)| value.as_str())
}

/// Percent-decodes a query component (`%XX` and `+`).
fn percent_decode(text: &str) -> String {
    let replaced = text.replace('+', " ");
    let bytes = replaced.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                if let Ok(byte) = u8::from_str_radix(&replaced[index + 1..index + 3], 16) {
                    out.push(byte);
                    index += 3;
                } else {
                    out.push(bytes[index]);
                    index += 1;
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One header value, case-insensitive.
fn header_value(headers: &[(String, String)], name: &str) -> Option<String> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

/// Opens a REAL TCP connection to the fixed loopback relay on port 2013,
/// sends the callback GET, and answers the full response text. The relay
/// is single-use and closes the connection after answering.
fn send_callback(query: &str) -> String {
    use std::io::{Read as _, Write as _};

    let mut stream = std::net::TcpStream::connect(("127.0.0.1", CALLBACK_PORT))
        .expect("the loopback relay is listening on 127.0.0.1:2013");
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .expect("read timeout");
    // Close our write side IMMEDIATELY after the request: the client then
    // owns the TIME_WAIT (on its ephemeral port), and the relay's end on
    // port 2013 reaches CLOSED cleanly. If the relay closed first — as a
    // plain client drop would let it — its socket would sit in TIME_WAIT
    // on port 2013 for a minute, and the next test's relay bind would fail
    // with `EADDRINUSE`. The relay has the whole request (no body) before
    // our FIN arrives, so this changes nothing about the answer.
    let request = format!("GET /callback?{query} HTTP/1.1\r\nHost: localhost\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .expect("the callback request writes");
    stream
        .shutdown(std::net::Shutdown::Write)
        .expect("the callback write side closes");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .expect("the relay answers before the read timeout");
    drop(stream);
    response
}

/// Serializes the browser-flow tests on the fixed relay port and empties
/// `PATH` while held, so no real browser can launch and no parallel test
/// worker fights over port 2013. An occupied port is a loud failure, never
/// probed away. `PORT_LOCK` is always taken before the `PATH` lock — keep
/// that order in every user.
fn browser_guard() -> (MutexGuard<'static, ()>, PathGuard) {
    let port = PORT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    (port, PathGuard::empty())
}

/// Waits until NOTHING is listening on the fixed relay port any more.
///
/// A cancelled sign-in releases its relay by task-drop cancellation: the
/// wrapping task's drop tears the relay future down with it, and the port
/// is free again within about 0.68 s of the cancel. The drain here still
/// stands between a test that cancelled and one that binds, so the two
/// never race over port 2013. A port held by anything else fails loudly;
/// it is never probed away or faked.
fn wait_relay_released() {
    let addr: std::net::SocketAddr = "127.0.0.1:2013".parse().expect("relay addr");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let busy =
            std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(20))
                .is_ok();
        if !busy {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "port 2013 is still occupied; the loopback relay must release it"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

static PORT_LOCK: Mutex<()> = Mutex::new(());

/// Empties `PATH` for the process while held, restoring it on drop. So
/// `open::that` cannot find — and cannot launch — a real browser during the
/// loopback captures. Mutex-guarded: environment variables are process-wide.
struct PathGuard {
    previous: Option<std::ffi::OsString>,
    _lock: MutexGuard<'static, ()>,
}

static PATH_LOCK: Mutex<()> = Mutex::new(());

impl PathGuard {
    fn empty() -> Self {
        // The path only has to fail every lookup; nothing is created there.
        let dir = std::env::temp_dir().join("anilist-desktop-auth-no-path");
        let lock = PATH_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // SAFETY: single-threaded mutation under the process-wide lock, and
        // no other test in this binary reads `PATH`.
        let previous = std::env::var_os("PATH");
        unsafe { std::env::set_var("PATH", dir) };
        Self {
            previous,
            _lock: lock,
        }
    }
}

impl Drop for PathGuard {
    fn drop(&mut self) {
        // SAFETY: same lock-holding single-threaded context as `empty`.
        match self.previous.take() {
            Some(previous) => unsafe { std::env::set_var("PATH", previous) },
            None => unsafe { std::env::remove_var("PATH") },
        }
    }
}
