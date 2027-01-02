//! The sign-in state machine.
//!
//! One GPUI entity owns everything session-shaped: restore at startup,
//! browser/paste sign-in, sign-out, expiry notices. All network and storage
//! work runs on [`Io`]; results apply on the entity's thread through the
//! canonical [`Io::load`] pattern, with the task stored so a new action
//! cancels the previous one.
//!
//! The token source lives on the [`AniList`] client; Session sets and clears
//! it (`api.token()`), so every operation sees the current token without a
//! second copy of the secret here.

use std::sync::Arc;
use std::time::Duration;

use anilist::auth::{AuthFlow, PastedAuth, TokenBundle};
use anilist::cache::Cache;
use anilist::error::ApiError;
use anilist::model::ids::UserId;
use anilist::model::user::Viewer;
use anilist::token::{StoreKind, TokenRecord};
use anilist::{AniList, TokenSource, TokenVault, UserOps};
use gpui::{App, Context, Entity, EventEmitter, Task};
use storage::Database;
use tracing as log;

use crate::AniListApp;
use crate::io::{Io, blocking, unix_now};
use crate::network::Network;
use crate::startup::StartupPrefetch;

/// `app_state.kv` key holding the signed-in user's id as text.
pub(crate) const ACTIVE_USER_KEY: &str = "auth.active_user";
/// `app_state.kv` key recording which token backend the vault picked.
pub(crate) const STORAGE_KIND_KEY: &str = "auth.storage";
/// AniList tokens live one year; warn this long before expiry.
const EXPIRY_WINDOW: u64 = 14 * 24 * 60 * 60;
/// How often the expiry watcher re-checks the clock.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// How old the cached viewer may be for the offline restore fallback
/// (`docs/database-schema.md` §5: viewer/profile TTL is 12 h). A cached
/// profile older than this is refused: the restore fails instead of
/// presenting an identity (and its statistics) the user may have outgrown
/// weeks ago.
const VIEWER_CACHE_TTL: Duration = Duration::from_secs(12 * 60 * 60);

/// Which sign-in path is under way. `SignedIn` boxes the viewer
/// so the tiny signed-out/authorizing variants do not carry its size.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionState {
    /// No account; nothing is under way.
    SignedOut,
    /// Startup restore under way.
    Restoring,
    /// A browser or paste sign-in is under way.
    Authorizing(Authorization),
    /// Signed in, holding the viewer profile.
    SignedIn(Box<Viewer>),
    /// The last action failed for this reason.
    Failed(String),
}

/// The sign-in path a [`SessionState::Authorizing`] screen should present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authorization {
    /// The authorize page was (or should have been) opened in the browser;
    /// the loopback relay completes it with an authorization code, which
    /// the session exchanges for a token.
    Browser,
    /// A pasted access token or authorization code is being validated
    /// against the API.
    Paste,
}

/// Events a screen can subscribe to; the future toast seam.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    SignedIn,
    SignedOut,
    /// The token expires within [`EXPIRY_WINDOW`]; emitted once per token.
    ExpiringSoon {
        days: i64,
    },
    /// The token expired and the session was dropped.
    Expired,
    /// The API rejected our credentials; the session was dropped.
    AuthFailed {
        reason: String,
    },
    /// Startup restore could not reach the API and had no cached viewer.
    RestoreFailed {
        reason: String,
    },
}

/// Pure expiry policy, testable without GPUI: what should the session do
/// about a token expiring at `expires_at`, checked at `now`?
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpiryNotice {
    /// No action.
    None,
    /// Warn once; `days` is whole days remaining.
    ExpiringSoon { days: i64 },
    /// Expired; sign out.
    Expired,
}

pub fn expiry_notice(expires_at: u64, now: u64) -> ExpiryNotice {
    if expires_at <= now {
        return ExpiryNotice::Expired;
    }
    let remaining = expires_at - now;
    if remaining <= EXPIRY_WINDOW {
        ExpiryNotice::ExpiringSoon {
            days: (remaining / (24 * 60 * 60)) as i64,
        }
    } else {
        ExpiryNotice::None
    }
}

/// What the restore work concluded, applied on the entity's thread.
enum Restored {
    SignedOut,
    SignedIn {
        user: UserId,
        viewer: Viewer,
        expires_at: u64,
        startup: Box<anilist::StartupBundle>,
    },
    /// Offline fallback: a cached viewer is good enough while the network is
    /// down, and `Network` explains why the app is offline.
    Offline {
        user: UserId,
        viewer: Viewer,
        reason: String,
        expires_at: u64,
    },
    /// The stored token is dead; everything about it must go.
    AuthInvalid {
        user: UserId,
        reason: String,
    },
    /// The restore failed. `connectivity` marks a failure the user can
    /// plausibly recover by waiting for the network (the API was
    /// unreachable); it drives [`Network::failed_reason`] on apply.
    Failed {
        reason: String,
        connectivity: bool,
    },
}

/// What a sign-in (browser or paste) concluded.
enum Established {
    SignedIn {
        user: UserId,
        viewer: Box<Viewer>,
        expires_at: u64,
    },
    AuthFailed {
        reason: String,
    },
    /// The sign-in failed. `connectivity` marks an unreachable API (vs. a
    /// local failure) and drives [`Network::failed_reason`] on apply.
    Failed {
        reason: String,
        connectivity: bool,
    },
}

/// The browser sign-in under way: the authorize URL to open and the exact
/// redirect URI the authorization code must come back to. Read-only
/// through [`Session::authorize_url`] and
/// [`Session::authorize_redirect_uri`]; cleared when the sign-in ends.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingAuth {
    url: String,
    redirect_uri: String,
}

pub struct Session {
    io: Io,
    db: Database,
    api: Arc<AniList>,
    /// Clone of `api.token()`; Session owns the sign-in/sign-out writes.
    token: TokenSource,
    auth: AuthFlow,
    tokens: Arc<TokenVault>,
    cache: Arc<dyn Cache>,
    state: SessionState,
    user: Option<UserId>,
    expires_at: Option<u64>,
    expiry_warned: bool,
    /// The browser sign-in under way, if any; cleared when it ends.
    pending: Option<PendingAuth>,
    /// The current load or sign-in; dropping it cancels both.
    task: Option<Task<()>>,
    /// The in-flight viewer refresh; its own task, so it can never cancel
    /// a sign-in or restore.
    viewer_task: Option<Task<()>>,
    /// The daily expiry watcher; dropping it stops the checks.
    expiry_task: Option<Task<()>>,
    /// The combined startup response waiting for each store to consume its
    /// share on `SignedIn`; empty when loading individually.
    startup: StartupPrefetch,
}

impl EventEmitter<SessionEvent> for Session {}

impl Session {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        io: Io,
        db: Database,
        api: Arc<AniList>,
        auth: AuthFlow,
        tokens: Arc<TokenVault>,
        cache: Arc<dyn Cache>,
        cx: &mut Context<Self>,
    ) -> Self {
        let token = api.token();
        let mut this = Self {
            io,
            db,
            api,
            token,
            auth,
            tokens,
            cache,
            state: SessionState::SignedOut,
            user: None,
            expires_at: None,
            expiry_warned: false,
            pending: None,
            task: None,
            viewer_task: None,
            expiry_task: None,
            startup: StartupPrefetch::default(),
        };
        this.restore(cx);
        this
    }

    pub fn global(cx: &App) -> Entity<Self> {
        AniListApp::global(cx).session.clone()
    }

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    /// True when a browser sign-in can start, i.e. a client id and a
    /// client secret are configured. The paste path needs neither and
    /// always works.
    pub fn can_sign_in(&self) -> bool {
        self.auth.configured()
    }

    /// The authorize URL of the browser sign-in under way, for the caller
    /// to open or a harness to inspect; `None` while no browser sign-in
    /// runs.
    pub fn authorize_url(&self) -> Option<&str> {
        self.pending.as_ref().map(|pending| pending.url.as_str())
    }

    /// The redirect URI the pending browser sign-in expects the
    /// authorization code on; `None` while no browser sign-in runs.
    pub fn authorize_redirect_uri(&self) -> Option<&str> {
        self.pending
            .as_ref()
            .map(|pending| pending.redirect_uri.as_str())
    }

    pub fn viewer(&self) -> Option<&Viewer> {
        match &self.state {
            SessionState::SignedIn(viewer) => Some(viewer),
            _ => None,
        }
    }

    /// The prefetched anime/manga collection waiting from the combined
    /// startup request, if any. Each store consumes its own slot once.
    pub(crate) fn take_prefetched_collection(
        &self,
        kind: crate::library::MediaKind,
    ) -> Option<anilist::model::list::MediaListCollection> {
        self.startup.take_collection(kind)
    }

    pub(crate) fn take_prefetched_notifications(
        &self,
    ) -> Option<anilist::model::paging::Paged<Vec<anilist::model::notify::Notification>>> {
        self.startup.take_notifications()
    }

    pub(crate) fn take_prefetched_activity(
        &self,
    ) -> Option<anilist::model::paging::Paged<Vec<anilist::model::activity::Activity>>> {
        self.startup.take_activity()
    }

    pub(crate) fn take_prefetched_trending(
        &self,
    ) -> Option<(
        Vec<anilist::model::media::Media>,
        Vec<anilist::model::media::Media>,
    )> {
        self.startup.take_trending()
    }

    /// Rewrites the signed-in viewer in place, as an account-options save
    /// applies its change locally (or reverts one that failed). A no-op
    /// while signed out.
    pub fn update_viewer(&mut self, apply: impl FnOnce(&mut Viewer), cx: &mut Context<Self>) {
        if let SessionState::SignedIn(viewer) = &mut self.state {
            apply(viewer);
            cx.notify();
        }
    }

    /// Re-fetches the signed-in viewer and applies its unread-notification
    /// count in place, so the bell's badge tracks the API between sign-ins.
    /// Runs on its own task — never the sign-in task — so a refresh in
    /// flight cannot cancel a sign-in or restore, and a late reply lands
    /// only while still signed in. Signed out, a no-op; a failure is only
    /// noted to [`Network`] and the badge keeps its last value.
    pub fn refresh_viewer(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.state, SessionState::SignedIn(_)) {
            return;
        }
        let api = self.api.clone();
        self.viewer_task = Some(self.io.load(
            async move { Ok::<Result<Viewer, ApiError>, anyhow::Error>(api.viewer().await) },
            |this, result, cx| this.apply_viewer_count(result, cx),
            cx,
        ));
    }

    /// Applies one viewer refresh: only the live field the badge reads is
    /// copied over, leaving the locally applied options (and everything
    /// else) exactly as they stand.
    fn apply_viewer_count(
        &mut self,
        result: anyhow::Result<Result<Viewer, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        self.viewer_task = None;
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(viewer) => {
                Network::reached(cx);
                let count = viewer.user.unread_notification_count;
                self.update_viewer(|viewer| viewer.user.unread_notification_count = count, cx);
            }
            Err(error) => crate::noted(&error, cx),
        }
    }

    /// Restores the stored account: reads the active user, loads its token,
    /// validates against the API and falls back to the cached viewer when
    /// only the network is down.
    pub fn restore(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.pending = None;
        self.state = SessionState::Restoring;
        cx.notify();

        let io = self.io.clone();
        let db = self.db.clone();
        let api = self.api.clone();
        let tokens = self.tokens.clone();
        let cache = self.cache.clone();
        let load_io = io.clone();
        self.task = Some(load_io.load(
            async move { Ok(restore_work(io, db, api, tokens, cache).await) },
            |this, result, cx| this.apply_restore(result, cx),
            cx,
        ));
    }

    /// Starts the browser sign-in: builds the authorize URL (binding the
    /// loopback relay when the redirect is loopback), records it as the
    /// pending sign-in — readable through [`Session::authorize_url`] —
    /// and waits for the redirect on the task. The relay answers the
    /// browser with an authorization code; the code is exchanged for a
    /// token and the session establishes itself with it.
    ///
    /// A missing client id or client secret fails cleanly into
    /// [`SessionState::Failed`] — the app runs fine without sign-in; it
    /// just cannot start one.
    pub fn sign_in(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, SessionState::Authorizing(_)) {
            return;
        }
        let begin = match self.auth.begin() {
            Ok(begin) => begin,
            Err(error) => {
                log::warn!(%error, "sign-in could not start");
                self.state = SessionState::Failed(error.to_string());
                cx.notify();
                return;
            }
        };
        self.pending = Some(PendingAuth {
            url: begin.url.clone(),
            redirect_uri: begin.redirect_uri.clone(),
        });
        self.state = SessionState::Authorizing(Authorization::Browser);
        cx.notify();

        // Android has no xdg-open: hand the URL to the platform's browser
        // intent. Desktop keeps the existing open::that path below.
        #[cfg(target_os = "android")]
        if begin.relay.is_some() {
            cx.open_url(&begin.url);
        }

        let auth = self.auth.clone();
        let io = self.io.clone();
        let db = self.db.clone();
        let api = self.api.clone();
        let tokens = self.tokens.clone();
        let cache = self.cache.clone();
        let load_io = io.clone();
        self.task = Some(load_io.load(
            async move {
                #[cfg(not(target_os = "android"))]
                if begin.relay.is_some() {
                    let url = begin.url.clone();
                    let open_io = io.clone();
                    if let Err(error) = blocking(&open_io, move || {
                        open::that(&url).map_err(|error| anyhow::anyhow!("{error}"))
                    })
                    .await
                    {
                        log::warn!(%error, "opening the browser failed");
                    }
                }
                let authorization = begin
                    .wait()
                    .await
                    .map_err(|error| anyhow::anyhow!("{error}"))?;
                let bundle = auth
                    .exchange(&authorization)
                    .await
                    .map_err(|error| anyhow::anyhow!("{error}"))?;
                Ok(establish(&io, &db, &api, &tokens, cache.as_ref(), bundle).await)
            },
            |this, result, cx| this.apply_established(result, cx),
            cx,
        ));
    }

    /// Completes the paste flow: a pasted access token establishes the
    /// session directly; a pasted authorization code is exchanged for a
    /// token first. Either way the result is validated against the API
    /// exactly as in the browser flow.
    pub fn sign_in_with_pasted(&mut self, input: String, cx: &mut Context<Self>) {
        if matches!(self.state, SessionState::Authorizing(_)) {
            return;
        }
        let pasted = match self.auth.parse_pasted(&input) {
            Ok(pasted) => pasted,
            Err(error) => {
                self.state = SessionState::Failed(error.to_string());
                cx.notify();
                return;
            }
        };
        self.state = SessionState::Authorizing(Authorization::Paste);
        cx.notify();

        let auth = self.auth.clone();
        let io = self.io.clone();
        let db = self.db.clone();
        let api = self.api.clone();
        let tokens = self.tokens.clone();
        let cache = self.cache.clone();
        let load_io = io.clone();
        self.task = Some(load_io.load(
            async move {
                let bundle = match pasted {
                    PastedAuth::Token(bundle) => bundle,
                    PastedAuth::Code(code) => auth
                        .exchange(&code)
                        .await
                        .map_err(|error| anyhow::anyhow!("{error}"))?,
                };
                Ok(establish(&io, &db, &api, &tokens, cache.as_ref(), bundle).await)
            },
            |this, result, cx| this.apply_established(result, cx),
            cx,
        ));
    }

    /// Abandons a sign-in under way. Dropping the task drops the relay's
    /// future, closing its listener, and cancels an in-flight exchange;
    /// an authorization code is single-use, so a cancelled sign-in voids
    /// the code the browser delivered.
    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.state, SessionState::Authorizing(_)) {
            return;
        }
        self.task = None;
        self.pending = None;
        self.state = SessionState::SignedOut;
        cx.notify();
    }

    /// Signs out: drops the token on every backend, clears the token
    /// source, clears the viewer-side cache rows and forgets the active
    /// account. The deletes run off-thread; the state flips immediately so
    /// the UI does not wait on the keyring.
    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.viewer_task = None;
        self.pending = None;
        let user = self.user.take();
        self.startup.clear();
        self.clear_credentials(user);
        self.state = SessionState::SignedOut;
        cx.emit(SessionEvent::SignedOut);
        cx.notify();
    }

    /// The API rejected our credentials. Same teardown as sign-out, plus an
    /// `AuthFailed` event so a screen can explain the difference.
    pub fn auth_failed(&mut self, reason: String, cx: &mut Context<Self>) {
        self.task = None;
        self.viewer_task = None;
        self.pending = None;
        let user = self.user.take();
        self.startup.clear();
        self.clear_credentials(user);
        self.state = SessionState::SignedOut;
        cx.emit(SessionEvent::AuthFailed { reason });
        cx.emit(SessionEvent::SignedOut);
        cx.notify();
    }

    /// Checks the token clock. Called at sign-in/restore and daily by the
    /// watcher. An expired token signs out; a token inside the window warns
    /// once.
    pub fn check_expiry(&mut self, now_unix: u64, cx: &mut Context<Self>) {
        let Some(expires_at) = self.expires_at else {
            return;
        };
        match expiry_notice(expires_at, now_unix) {
            ExpiryNotice::Expired => {
                cx.emit(SessionEvent::Expired);
                self.sign_out(cx);
            }
            ExpiryNotice::ExpiringSoon { days } => {
                if !self.expiry_warned {
                    self.expiry_warned = true;
                    cx.emit(SessionEvent::ExpiringSoon { days });
                    cx.notify();
                }
            }
            ExpiryNotice::None => {}
        }
    }

    // -------------------------------------------------------------- internals

    /// Shared tail of every successful restore or sign-in.
    fn finish_signed_in(&mut self, viewer: Box<Viewer>, expires_at: u64, cx: &mut Context<Self>) {
        self.expires_at = Some(expires_at);
        self.expiry_warned = false;
        // A token can expire while the app was closed; drop it before
        // anything reads the signed-in state.
        if expiry_notice(expires_at, unix_now()) == ExpiryNotice::Expired {
            cx.emit(SessionEvent::Expired);
            self.sign_out(cx);
            return;
        }
        self.state = SessionState::SignedIn(viewer);
        self.start_expiry_watcher(cx);
        self.check_expiry(unix_now(), cx);
        cx.emit(SessionEvent::SignedIn);
        cx.notify();
    }

    fn apply_restore(&mut self, result: anyhow::Result<Restored>, cx: &mut Context<Self>) {
        // An error from the task itself (a cancelled or crashed load) is a
        // local failure; only typed connectivity conclusions mark Network.
        let restored = result.unwrap_or_else(|error| Restored::Failed {
            reason: format!("{error:#}"),
            connectivity: false,
        });
        self.startup.clear();
        match restored {
            Restored::SignedOut => {
                self.state = SessionState::SignedOut;
                cx.notify();
            }
            Restored::SignedIn {
                user,
                viewer,
                expires_at,
                startup,
            } => {
                self.user = Some(user);
                self.startup.install(*startup);
                self.finish_signed_in(Box::new(viewer), expires_at, cx);
            }
            Restored::Offline {
                user,
                viewer,
                reason,
                expires_at,
            } => {
                self.user = Some(user);
                self.expires_at = Some(expires_at);
                self.expiry_warned = false;
                self.state = SessionState::SignedIn(Box::new(viewer));
                Network::failed_reason(&reason, cx);
                self.start_expiry_watcher(cx);
                cx.emit(SessionEvent::SignedIn);
                cx.notify();
            }
            Restored::AuthInvalid { user, reason } => {
                self.user = Some(user);
                self.auth_failed(reason, cx);
            }
            Restored::Failed {
                reason,
                connectivity,
            } => {
                // An outage at startup marks Network so the offline gate and
                // the reconnect-triggered retry can act on it.
                if connectivity {
                    Network::failed_reason(&reason, cx);
                }
                self.state = SessionState::Failed(reason.clone());
                cx.emit(SessionEvent::RestoreFailed { reason });
                cx.notify();
            }
        }
    }

    fn apply_established(&mut self, result: anyhow::Result<Established>, cx: &mut Context<Self>) {
        // The sign-in has concluded either way; the pending authorize URL
        // goes with it.
        self.pending = None;
        // An error from the task itself is a local failure; only a typed
        // connectivity conclusion marks Network.
        let established = result.unwrap_or_else(|error| Established::Failed {
            reason: format!("{error:#}"),
            connectivity: false,
        });
        self.startup.clear();
        match established {
            Established::SignedIn {
                user,
                viewer,
                expires_at,
            } => {
                self.user = Some(user);
                self.finish_signed_in(viewer, expires_at, cx);
            }
            Established::AuthFailed { reason } => {
                log::warn!(%reason, "sign-in rejected by API");
                self.auth_failed(reason, cx);
            }
            Established::Failed {
                reason,
                connectivity,
            } => {
                log::warn!(%reason, connectivity, "sign-in failed");
                // A sign-in that ran into an outage marks Network, like any
                // other load that could not reach the API.
                if connectivity {
                    Network::failed_reason(&reason, cx);
                }
                self.state = SessionState::Failed(reason);
                cx.notify();
            }
        }
    }

    /// Runs the daily expiry watcher until the entity is gone or the
    /// session is dropped.
    fn start_expiry_watcher(&mut self, cx: &mut Context<Self>) {
        self.expiry_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(DAY).await;
                if this
                    .update(cx, |this, cx| this.check_expiry(unix_now(), cx))
                    .is_err()
                {
                    return;
                }
            }
        }));
    }

    /// Tears credentials down off-thread: token on every backend, viewer
    /// cache rows, active-account kv and the account metadata row.
    fn clear_credentials(&mut self, user: Option<UserId>) {
        self.token.set(None);
        self.expires_at = None;
        self.expiry_warned = false;
        self.expiry_task = None;
        self.state = SessionState::SignedOut;

        let io = self.io.clone();
        let db = self.db.clone();
        let tokens = self.tokens.clone();
        self.io.spawn(async move {
            if let Some(user) = user
                && let Err(error) = tokens.delete(user).await
            {
                log::warn!(%error, "token deletion failed");
            }
            let cache_db = db.clone();
            if let Err(error) = blocking(&io, move || cache_db.cache().clear_viewer_data()).await {
                log::warn!(%error, "viewer cache clear failed");
            }
            let state_db = db.clone();
            let kv_user = user;
            if let Err(error) = blocking(&io, move || {
                state_db.state().kv_delete(ACTIVE_USER_KEY)?;
                state_db.state().kv_delete(STORAGE_KIND_KEY)?;
                if let Some(user) = kv_user {
                    state_db.state().remove_account(user.get() as i64)?;
                }
                anyhow::Ok(())
            })
            .await
            {
                log::warn!(%error, "account state clear failed");
            }
        });
    }
}

/// Restore work, run wholly on the [`Io`] runtime; the result applies on the
/// entity's thread.
async fn restore_work(
    io: Io,
    db: Database,
    api: Arc<AniList>,
    tokens: Arc<TokenVault>,
    cache: Arc<dyn Cache>,
) -> Restored {
    let active = {
        let db = db.clone();
        blocking(&io, move || db.state().kv_get(ACTIVE_USER_KEY)).await
    };
    let active = match active {
        Ok(active) => active,
        Err(error) => {
            return Restored::Failed {
                reason: format!("{error:#}"),
                // A local database problem, not an outage.
                connectivity: false,
            };
        }
    };
    let Some(active) = active else {
        return Restored::SignedOut;
    };
    let Ok(user_id) = active.trim().parse::<u32>() else {
        // A stale or corrupt marker is as good as none; drop it.
        let db = db.clone();
        let _ = blocking(&io, move || db.state().kv_delete(ACTIVE_USER_KEY)).await;
        return Restored::SignedOut;
    };
    let user = UserId(user_id);

    // Honour the backend chosen at sign-in: the vault starts on the
    // persisted `auth.storage` preference instead of always trying the
    // keyring first. A missing or unknown value means the keyring default.
    let kind = {
        let db = db.clone();
        blocking(&io, move || db.state().kv_get(STORAGE_KIND_KEY)).await
    };
    let kind = match kind {
        Ok(Some(value)) => parse_store_kind(&value),
        _ => None,
    };
    tokens.set_preferred(kind.unwrap_or(StoreKind::Keyring));

    let record = match tokens.load(user).await {
        Ok(Some(record)) => record,
        Ok(None) => {
            let db = db.clone();
            let _ = blocking(&io, move || db.state().kv_delete(ACTIVE_USER_KEY)).await;
            return Restored::SignedOut;
        }
        Err(error) => {
            return Restored::Failed {
                reason: format!("the token store is unavailable: {error}"),
                // A token-store failure is local (keyring, file
                // permissions); the connection may be fine.
                connectivity: false,
            };
        }
    };

    api.token().set(Some(record.access_token.clone()));
    match api.startup(user).await {
        Ok(bundle) => {
            let viewer = bundle.viewer.clone();
            let now = unix_now();
            if let Err(error) = cache.put_viewer(user, &viewer, now).await {
                log::warn!(%error, "viewer cache write failed during restore");
            }
            let account_db = db.clone();
            let name = viewer.user.name.clone();
            let stamp = now as i64;
            if let Err(error) = blocking(&io, move || {
                account_db
                    .state()
                    .kv_set(ACTIVE_USER_KEY, &user.get().to_string())?;
                account_db
                    .state()
                    .upsert_account(user.get() as i64, &name, "{}", stamp)
            })
            .await
            {
                log::warn!(%error, "account metadata write failed during restore");
            }
            Restored::SignedIn {
                user,
                viewer,
                expires_at: record.expires_at,
                startup: Box::new(bundle),
            }
        }
        Err(error) if error.is_auth() => Restored::AuthInvalid {
            user,
            reason: error.to_string(),
        },
        Err(error) if error.is_connectivity() => {
            let cached = match cache.viewer(user).await {
                Ok(cached) => cached,
                Err(cache_error) => {
                    log::warn!(%cache_error, "viewer cache read failed during restore");
                    None
                }
            };
            match cached {
                // The offline fallback only accepts a viewer inside the
                // documented 12 h TTL: an ancient cached profile is refused
                // rather than presented as the signed-in identity.
                Some(cached) if viewer_cache_fresh(cached.saved_at, unix_now()) => {
                    Restored::Offline {
                        user,
                        viewer: cached.value,
                        reason: error.to_string(),
                        expires_at: record.expires_at,
                    }
                }
                Some(cached) => {
                    log::warn!(
                        user = user.get(),
                        saved_at = cached.saved_at,
                        ttl_secs = VIEWER_CACHE_TTL.as_secs(),
                        "the cached viewer is older than the offline TTL; refusing the offline restore"
                    );
                    Restored::Failed {
                        reason: error.to_string(),
                        connectivity: true,
                    }
                }
                None => Restored::Failed {
                    reason: error.to_string(),
                    connectivity: true,
                },
            }
        }
        Err(error) => Restored::Failed {
            reason: error.to_string(),
            // Server refusals and parse/config errors are not outages.
            connectivity: false,
        },
    }
}

/// Whether a cached row stamped at `saved_at` (unix seconds) is fresh enough
/// for the offline restore fallback, measured against [`VIEWER_CACHE_TTL`].
/// A stamp in the future (clock skew) counts as fresh.
fn viewer_cache_fresh(saved_at: u64, now: u64) -> bool {
    now.saturating_sub(saved_at) <= VIEWER_CACHE_TTL.as_secs()
}

/// Validation + storage tail shared by the browser and paste flows: put the
/// token in the source, confirm it with `viewer()`, then persist everything.
async fn establish(
    io: &Io,
    db: &Database,
    api: &AniList,
    tokens: &TokenVault,
    cache: &dyn Cache,
    bundle: TokenBundle,
) -> Established {
    api.token().set(Some(bundle.access_token.clone()));
    match api.viewer().await {
        Ok(viewer) => {
            let user = viewer.user.id;
            let now = unix_now();
            if let Err(error) = cache.put_viewer(user, &viewer, now).await {
                log::warn!(%error, "viewer cache write failed during sign-in");
            }
            let record = TokenRecord {
                access_token: bundle.access_token.clone(),
                expires_at: bundle.expires_at,
                account_name: Some(viewer.user.name.clone()),
                saved_at: now,
            };
            // The token record is what makes the session survive a restart:
            // if saving it fails, the active-account markers must NOT be
            // written, or the next start would restore a user whose token
            // does not exist and flip straight to AuthInvalid. The session
            // stays alive in memory; only the persistence is skipped.
            let token_saved = tokens.save(user, &record).await;
            if let Err(error) = &token_saved {
                log::warn!(
                    %error,
                    "token save failed during sign-in: the session will not survive restart; the active-account markers were not written"
                );
            }
            if token_saved.is_ok() {
                let io = io.clone();
                let db = db.clone();
                let name = viewer.user.name.clone();
                let stamp = now as i64;
                let kind = kind_name(tokens.storage_kind());
                if let Err(error) = blocking(&io, move || {
                    db.state()
                        .kv_set(ACTIVE_USER_KEY, &user.get().to_string())?;
                    db.state().kv_set(STORAGE_KIND_KEY, kind)?;
                    db.state()
                        .upsert_account(user.get() as i64, &name, "{}", stamp)
                })
                .await
                {
                    log::warn!(%error, "account metadata write failed during sign-in");
                }
            }
            Established::SignedIn {
                user,
                viewer: Box::new(viewer),
                expires_at: bundle.expires_at,
            }
        }
        Err(error) if error.is_auth() => Established::AuthFailed {
            reason: error.to_string(),
        },
        Err(error) => {
            // A sign-in that ran into an outage marks Network on apply, so
            // the offline UI reacts to it like to any other load.
            let connectivity = error.is_connectivity();
            Established::Failed {
                reason: error.to_string(),
                connectivity,
            }
        }
    }
}

fn kind_name(kind: anilist::token::StoreKind) -> &'static str {
    match kind {
        anilist::token::StoreKind::Keyring => "keyring",
        anilist::token::StoreKind::File => "file",
    }
}

/// Parses the `auth.storage` kv value written at sign-in into a
/// [`StoreKind`]; `None` (unknown or absent) falls back to the keyring.
fn parse_store_kind(value: &str) -> Option<StoreKind> {
    match value.trim().to_ascii_lowercase().as_str() {
        "keyring" => Some(StoreKind::Keyring),
        "file" => Some(StoreKind::File),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::CacheBridge;
    use anilist::model::user::{User, UserAvatar, ViewerOptions};
    use anilist::token::{FileStore, KeyringStore, SecretToken};
    use anilist::transport::{HttpRequest, HttpResponse, Transport, TransportError};
    use anilist::{Config as ApiConfig, RateLimitConfig, RateLimiter};

    const DAY: u64 = 24 * 60 * 60;
    const HOUR: u64 = 60 * 60;

    #[test]
    fn parse_store_kind_values() {
        assert_eq!(parse_store_kind("keyring"), Some(StoreKind::Keyring));
        assert_eq!(parse_store_kind("file"), Some(StoreKind::File));
        // Whitespace and case from a hand-edited value still parse.
        assert_eq!(parse_store_kind(" Keyring "), Some(StoreKind::Keyring));
        assert_eq!(parse_store_kind("FILE"), Some(StoreKind::File));
        // Unknown values mean the keyring default, not an error.
        assert_eq!(parse_store_kind(""), None);
        assert_eq!(parse_store_kind("vault"), None);
    }

    #[test]
    fn expiry_notice_not_yet() {
        let now = 1_000_000;
        // Far from the window: nothing to do.
        assert_eq!(expiry_notice(now + 100 * DAY, now), ExpiryNotice::None);
        // Just outside the window: still nothing.
        assert_eq!(expiry_notice(now + 14 * DAY + 1, now), ExpiryNotice::None);
    }

    #[test]
    fn expiry_notice_window_boundaries() {
        let now = 2_000_000;
        // Exactly at the window edge: warn, counting whole days.
        assert_eq!(
            expiry_notice(now + 14 * DAY, now),
            ExpiryNotice::ExpiringSoon { days: 14 }
        );
        // One second short of a full day counts as zero whole days left.
        assert_eq!(
            expiry_notice(now + DAY - 1, now),
            ExpiryNotice::ExpiringSoon { days: 0 }
        );
    }

    #[test]
    fn expiry_notice_expired() {
        let now = 3_000_000;
        assert_eq!(expiry_notice(now, now), ExpiryNotice::Expired);
        assert_eq!(expiry_notice(now - 1, now), ExpiryNotice::Expired);
    }

    // -------------------------------------------------- offline viewer TTL

    #[test]
    fn viewer_cache_freshness_window() {
        let now = 1_800_000_000u64;
        // Fresh: well inside the 12 h TTL.
        assert!(viewer_cache_fresh(now - 60, now));
        // Exactly at the TTL edge counts as fresh (<=).
        assert!(viewer_cache_fresh(now - VIEWER_CACHE_TTL.as_secs(), now));
        // One second past the TTL is stale.
        assert!(!viewer_cache_fresh(
            now - VIEWER_CACHE_TTL.as_secs() - 1,
            now
        ));
        // A stamp in the future (clock skew) counts as fresh.
        assert!(viewer_cache_fresh(now + 60, now));
    }

    // --------------------------------------------------- restore plumbing

    /// One runtime per test binary (see `cache.rs`): a tokio runtime must
    /// never drop inside an async context.
    fn test_io() -> Io {
        static IO: std::sync::OnceLock<Io> = std::sync::OnceLock::new();
        IO.get_or_init(|| Io::new().expect("io")).clone()
    }

    /// What the stub transport answers the GraphQL call with.
    #[derive(Clone, Copy)]
    enum Stub {
        /// A minimal `Viewer` envelope, as the real API would.
        Viewer,
        /// HTTP 500: an API refusal, not an outage.
        ServerError,
        /// The connection cannot be established: a connectivity loss.
        Unreachable,
    }

    const VIEWER_BODY: &str = r#"{"data":{"Viewer":{"id":210948,"name":"FrierenFan","about":"I post about elves.","siteUrl":"https://anilist.co/user/FrierenFan","unreadNotificationCount":0,"avatar":{"large":"https://s4.anilist.co/avatar-l.png","medium":"https://s4.anilist.co/avatar-m.png"}}}}"#;

    struct StubTransport(Stub);

    #[async_trait::async_trait]
    impl Transport for StubTransport {
        async fn send(&self, _request: HttpRequest) -> Result<HttpResponse, TransportError> {
            match self.0 {
                Stub::Viewer => Ok(HttpResponse {
                    status: 200,
                    headers: vec![("content-type".into(), "application/json".into())],
                    body: VIEWER_BODY.as_bytes().to_vec(),
                }),
                Stub::ServerError => Ok(HttpResponse {
                    status: 500,
                    headers: vec![],
                    body: b"{}".to_vec(),
                }),
                Stub::Unreachable => Err(TransportError::Connect(
                    "stub: the network is unreachable".to_owned(),
                )),
            }
        }
    }

    fn api_with(stub: Stub) -> Arc<AniList> {
        let transport: Arc<dyn Transport> = Arc::new(StubTransport(stub));
        let throttle = Arc::new(RateLimiter::new(RateLimitConfig::default()));
        Arc::new(AniList::new(ApiConfig::new(
            transport,
            TokenSource::new(None),
            throttle,
        )))
    }

    /// A vault pinned to its own temp-dir file store, so no test touches the
    /// OS keyring.
    fn test_vault(path: std::path::PathBuf) -> TokenVault {
        let vault = TokenVault::new(
            KeyringStore::new("anilist-desktop-session-test"),
            FileStore::new(path),
        );
        vault.set_preferred(StoreKind::File);
        vault
    }

    fn token_record() -> TokenRecord {
        TokenRecord {
            access_token: SecretToken::new("stub-access-token".into()),
            expires_at: unix_now() + 90 * DAY,
            account_name: Some("FrierenFan".into()),
            saved_at: unix_now(),
        }
    }

    fn token_bundle() -> TokenBundle {
        TokenBundle {
            access_token: SecretToken::new("stub-access-token".into()),
            expires_at: unix_now() + 90 * DAY,
            token_type: None,
            user_id: None,
        }
    }

    fn sample_viewer() -> Viewer {
        Viewer {
            user: User {
                id: UserId(7),
                name: "cosmic".into(),
                avatar: UserAvatar::default(),
                banner_image: None,
                about: None,
                statistics: None,
                favourites: vec![],
                favourite_characters: vec![],
                favourite_staff: vec![],
                is_following: None,
                is_follower: None,
                site_url: "https://anilist.co/user/cosmic".into(),
                unread_notification_count: Some(0),
                donator_tier: None,
                donator_badge: None,
                created_at: None,
                updated_at: None,
            },
            options: ViewerOptions::default(),
        }
    }

    /// Seeds a temp-dir database the way a real sign-in leaves it: the
    /// active-account markers and a saved token for user 7.
    async fn seeded_restore() -> (
        tempfile::TempDir,
        Database,
        Io,
        Arc<TokenVault>,
        Arc<CacheBridge>,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open_in(dir.path()).expect("database");
        let io = test_io();
        let vault = Arc::new(test_vault(dir.path().join("token.bin")));
        db.state()
            .kv_set(ACTIVE_USER_KEY, "7")
            .expect("active user seed");
        db.state()
            .kv_set(STORAGE_KIND_KEY, "file")
            .expect("storage kind seed");
        vault
            .save(UserId(7), &token_record())
            .await
            .expect("token seed");
        let bridge = Arc::new(CacheBridge::new(db.clone(), io.clone()));
        (dir, db, io, vault, bridge)
    }

    #[tokio::test]
    async fn restore_offline_uses_a_fresh_cached_viewer() {
        let (_dir, db, io, tokens, bridge) = seeded_restore().await;
        let user = UserId(7);
        bridge
            .put_viewer(user, &sample_viewer(), unix_now() - 60)
            .await
            .expect("viewer cache seed");

        let restored =
            restore_work(io, db.clone(), api_with(Stub::Unreachable), tokens, bridge).await;
        let Restored::Offline {
            user: restored_user,
            reason,
            ..
        } = restored
        else {
            panic!("a fresh cached viewer must restore offline");
        };
        assert_eq!(restored_user, user);
        assert!(!reason.is_empty());
    }

    #[tokio::test]
    async fn restore_refuses_a_stale_cached_viewer() {
        let (_dir, db, io, tokens, bridge) = seeded_restore().await;
        let user = UserId(7);
        bridge
            .put_viewer(user, &sample_viewer(), unix_now() - 13 * HOUR)
            .await
            .expect("viewer cache seed");

        let restored = restore_work(io, db, api_with(Stub::Unreachable), tokens, bridge).await;
        let Restored::Failed {
            reason,
            connectivity,
        } = restored
        else {
            panic!("a viewer older than the TTL must not restore offline");
        };
        assert!(connectivity, "the underlying failure was an outage");
        assert!(!reason.is_empty());
    }

    #[tokio::test]
    async fn restore_offline_without_a_cached_viewer_marks_connectivity() {
        let (_dir, db, io, tokens, bridge) = seeded_restore().await;
        let restored = restore_work(io, db, api_with(Stub::Unreachable), tokens, bridge).await;
        let Restored::Failed { connectivity, .. } = restored else {
            panic!("an outage without a cached viewer must fail the restore");
        };
        assert!(connectivity);
    }

    #[tokio::test]
    async fn restore_server_error_is_not_connectivity() {
        let (_dir, db, io, tokens, bridge) = seeded_restore().await;
        let restored = restore_work(io, db, api_with(Stub::ServerError), tokens, bridge).await;
        let Restored::Failed { connectivity, .. } = restored else {
            panic!("a server refusal must fail the restore");
        };
        assert!(!connectivity, "an HTTP 500 is not a lost connection");
    }

    // -------------------------------------------------- establish plumbing

    #[tokio::test]
    async fn establish_outage_marks_connectivity() {
        let io = test_io();
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open_in(dir.path()).expect("database");
        let vault = test_vault(dir.path().join("token.bin"));
        let bridge = Arc::new(CacheBridge::new(db.clone(), io.clone()));

        let established = establish(
            &io,
            &db,
            &api_with(Stub::Unreachable),
            &vault,
            bridge.as_ref(),
            token_bundle(),
        )
        .await;
        let Established::Failed {
            reason,
            connectivity,
        } = established
        else {
            panic!("an outage must fail the sign-in");
        };
        assert!(connectivity);
        assert!(!reason.is_empty());
        // Nothing was signed in, nothing was persisted.
        assert_eq!(db.state().kv_get(ACTIVE_USER_KEY).expect("kv"), None);
    }

    #[tokio::test]
    async fn establish_server_error_is_not_connectivity() {
        let io = test_io();
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open_in(dir.path()).expect("database");
        let vault = test_vault(dir.path().join("token.bin"));
        let bridge = Arc::new(CacheBridge::new(db.clone(), io.clone()));

        let established = establish(
            &io,
            &db,
            &api_with(Stub::ServerError),
            &vault,
            bridge.as_ref(),
            token_bundle(),
        )
        .await;
        let Established::Failed { connectivity, .. } = established else {
            panic!("a server refusal must fail the sign-in");
        };
        assert!(!connectivity, "an HTTP 500 is not a lost connection");
    }

    /// A token save that fails must leave the session alive in memory but
    /// write no persistence markers, so a restart is predictably SignedOut
    /// instead of restoring a token that does not exist.
    #[tokio::test]
    async fn failed_token_save_leaves_no_active_account_markers() {
        let io = test_io();
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open_in(dir.path()).expect("database");
        // A file store inside a path that can never be a directory: every
        // save fails.
        let blocked = dir.path().join("blocked");
        std::fs::write(&blocked, b"not a directory").expect("block the path");
        let vault = test_vault(blocked.join("token.bin"));
        let bridge = Arc::new(CacheBridge::new(db.clone(), io.clone()));

        let established = establish(
            &io,
            &db,
            &api_with(Stub::Viewer),
            &vault,
            bridge.as_ref(),
            token_bundle(),
        )
        .await;
        // The session survives in memory: the viewer validated fine.
        let Established::SignedIn { user, .. } = established else {
            panic!("a failed token save must not fail the sign-in");
        };
        assert_eq!(user.get(), 210_948);
        // But nothing was persisted.
        assert_eq!(db.state().kv_get(ACTIVE_USER_KEY).expect("kv"), None);
        assert_eq!(db.state().kv_get(STORAGE_KIND_KEY).expect("kv"), None);
        assert!(db.state().accounts().expect("accounts").is_empty());
    }
}
