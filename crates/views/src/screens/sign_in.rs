//! The sign-in gate. The [`Session`] is this screen's state entity: every
//! arm renders straight from the live [`SessionState`], so the resting gate
//! is only the app title and a single sign-in button. Non-idle states add a
//! brief one-line status beneath the button; the signed-in arm keeps the
//! account view.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, Entity, FocusHandle, FontWeight, Render, SharedString, Styled,
    Window, div, img,
};
use input::SIGNIN_CONTEXT;
use state::{Authorization, Session, SessionState};
use ui::{ActiveTheme as _, Avatar, Button, Dismiss, Text, corners};

/// How many poster widths wide the gate's column stands, the modal's own
/// width precedent (`ui/src/modal.rs`, `poster * WIDTH`).
const COLUMN_WIDTH: f32 = 3.;
/// The space between the gate's blocks, in pads.
const BLOCK_GAP: f32 = 3.;
/// The space inside the gate panel and between its rows, in pads.
const PANEL_GAP: f32 = 2.;

pub(crate) struct SignInView {
    session: Entity<Session>,
    focus: FocusHandle,
}

impl SignInView {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        Self {
            session,
            focus: cx.focus_handle(),
        }
    }

    /// The handle `Root` tracks on the page root, so the gate answers its
    /// own keys once it has the focus.
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Escape: while a sign-in is under way it cancels it; otherwise it hands
    /// the focus back to the page.
    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.session.read(cx).state(), SessionState::Authorizing(_)) {
            self.session
                .update(cx, |session, cx| session.cancel_sign_in(cx));
            return;
        }
        window.focus(&self.focus, cx);
    }

    // ------------------------------------------------------------- arms

    /// The signed-out gate: a centred card with the app title, one primary
    /// sign-in button and, only while relevant, a brief status line.
    fn gate(
        &self,
        can_sign_in: bool,
        busy: bool,
        status: Option<(&'static str, bool)>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let theme = *cx.theme();
        let mut panel = panel(cx)
            .items_center()
            .child(img("icon/dev.animoe-512.png").size(theme.metrics.poster))
            .child(heading("AniMoe for Anilist", Text::Heading, cx))
            .child(
                Button::new("signin-browser")
                    .primary()
                    .label("Sign in")
                    .disabled(!can_sign_in || busy)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.session.update(cx, |session, cx| session.sign_in(cx));
                    })),
            );
        if let Some((text, failed)) = status {
            panel = panel.child(status_line(text, failed, cx));
        }
        column(div().flex().flex_col().w_full().child(panel), cx)
    }

    /// The signed-in arm: the viewer's avatar and name with a real sign
    /// out. Group A's post-auth interim (the plan's §1.1 decision).
    fn account(&self, name: String, avatar: Option<String>, cx: &mut Context<Self>) -> gpui::Div {
        let theme = *cx.theme();
        let stack = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(theme.metrics.pad * 2.)
            .child(Avatar::new(avatar).size(theme.metrics.thumb))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(theme.metrics.pad)
                    .child(heading("You are signed in", Text::Title, cx))
                    .child(muted(format!("Signed in as {name}."), cx)),
            )
            .child(
                Button::new("signin-sign-out")
                    .secondary()
                    .label("Sign Out")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.session.update(cx, |session, cx| session.sign_out(cx));
                    })),
            );
        column(stack, cx)
    }
}

impl Render for SignInView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Owned copies: the arms below mutate through `cx`, so nothing may
        // hold a borrow of the session while they run.
        let state = self.session.read(cx).state().clone();
        let can_sign_in = self.session.read(cx).can_sign_in();

        let (busy, status) = match &state {
            SessionState::Restoring => (true, Some(("Restoring session…", false))),
            SessionState::SignedOut => (false, None),
            SessionState::Authorizing(Authorization::Browser) => {
                (true, Some(("Waiting for browser…", false)))
            }
            SessionState::Authorizing(Authorization::Paste) => (true, Some(("Signing in…", false))),
            SessionState::Failed(_) => (false, Some(("Sign-in failed — try again.", true))),
            SessionState::SignedIn(_) => (false, None),
        };

        let content = match state {
            SessionState::SignedIn(viewer) => {
                let name = viewer.user.name.clone();
                let avatar = viewer.user.avatar.large.clone();
                self.account(name, avatar, cx)
            }
            _ => self.gate(can_sign_in, busy, status, cx),
        };

        div()
            .id("signin")
            .role(Role::Main)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .key_context(SIGNIN_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.dismissed(window, cx)))
            .child(content)
    }
}

/// The gate's column: three poster widths wide, centred by the page root.
fn column(content: gpui::Div, cx: &App) -> gpui::Div {
    let theme = *cx.theme();
    content
        .flex()
        .flex_col()
        .min_w_0()
        .max_w_full()
        .w(theme.metrics.poster * COLUMN_WIDTH)
        .gap(theme.metrics.pad * BLOCK_GAP)
}

/// The panel the gate's blocks stand in.
fn panel(cx: &App) -> gpui::Div {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(theme.metrics.pad * PANEL_GAP)
        .p(theme.metrics.inset)
        .rounded(corners(theme.radius))
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
}

/// A block title at `size`.
fn heading(text: impl Into<SharedString>, size: Text, cx: &App) -> gpui::Div {
    let text = text.into();
    let theme = *cx.theme();
    let size = theme.text(size);
    div()
        .min_w_0()
        .text_size(size)
        .line_height(size)
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

/// A muted detail line.
fn muted(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
    let text = text.into();
    let theme = *cx.theme();
    div()
        .min_w_0()
        .text_size(theme.text(Text::Body))
        .text_color(theme.muted_foreground)
        .child(text)
}

/// The one-line transient status under the sign-in button; failed attempts
/// take the theme's error hue so they read apart from waiting states.
fn status_line(text: impl Into<SharedString>, failed: bool, cx: &App) -> gpui::Div {
    let text = text.into();
    let theme = *cx.theme();
    let size = theme.text(Text::Small);
    div()
        .min_w_0()
        .text_size(size)
        .line_height(size)
        .text_color(if failed {
            theme.status_error
        } else {
            theme.muted_foreground
        })
        .child(text)
}
