//! Feature-gated headless fixtures for the screen harnesses.
//!
//! `init` wires the real `state::init` stack — tokio runtime, SQLite in a
//! private temp dir (or a caller-supplied directory via `Setup::dir` /
//! `init_in`, which is what makes across-restart tests possible), the real
//! session state machine — behind a stubbed `anilist::transport::Transport`,
//! so tests drive the live `Session` (and, through it, the `Library`) and
//! never fake UI state. Seeding an account means: a token in the vault's
//! file store plus the `auth.active_user` / `auth.storage` keys the restore
//! reads, exactly the records a real sign-in leaves behind.
//!
//! Routing. One stub serves both URLs the auth flow touches — the GraphQL
//! [`anilist::ENDPOINT`] and the OAuth token exchange
//! [`anilist::auth::TOKEN_URL`] — with every request recorded for the
//! harness to assert on. The token exchange is routed on the URL alone.
//! GraphQL is routed on the request BODY: a `mutation SaveEntry` goes to
//! the [`SaveStub`], a `query Collection` to the [`CollectionStub`], and
//! anything else to the [`NetworkStub`] logic the viewer flow uses.
//! [`NetworkStub::Unreachable`] and [`NetworkStub::Hang`] govern every
//! GraphQL operation first, so an outage takes the collection and saves
//! down with it; [`NetworkStub::Unauthorized`] and
//! [`NetworkStub::ExchangeRejected`] keep answering the viewer-shaped
//! operations as before. [`CollectionStub::Seeded`] answers with
//! [`Setup::collection_body`] or the bundled
//! `testkit_collection.json` fixture. The recorded [`RecordedRequest`]
//! carries the raw exchange body (which holds the client secret and the
//! code): this type is testkit-only and must never feed a log sink.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anilist::model::ids::UserId;
use anilist::token::{FileStore, KeyringStore, SecretToken, StoreKind, TokenRecord, TokenVault};
use anilist::transport::{HttpRequest, HttpResponse, Transport, TransportError};
use anilist::{
    AniList, AuthConfig, AuthFlow, ClientSecret, Config as ApiConfig, ENDPOINT, RateLimitConfig,
    RateLimiter, RedirectMode, TokenSource,
};
use gpui::{App, Entity};
use serde_json::Value;
use storage::Database;

use crate::session::{ACTIVE_USER_KEY, STORAGE_KIND_KEY};
use crate::{Session, StateDeps};

/// How long the loopback relay waits for a callback in fixtures. Fixtures
/// deliver the callback themselves within milliseconds; the timeout only
/// bounds the wait — and bounds how long a cancelled sign-in's detached
/// relay task keeps the port bound (see the harness's
/// `wait_relay_released`).
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(5);

/// Which answer the stubbed transport gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkStub {
    /// GraphQL gets a minimal `Viewer` body; the token exchange gets the
    /// documented token object.
    AnswerViewer,
    /// Every call fails to connect.
    Unreachable,
    /// Every call never answers, for holding an `Authorizing` state open.
    Hang,
    /// The token exchange is rejected with the upstream `invalid_grant`
    /// shape; GraphQL is rejected the same way.
    ExchangeRejected,
    /// GraphQL is answered `401 Unauthorized` — the shape the client maps
    /// to an authentication failure (invalid/expired token) — so a restore
    /// can be driven into the dead-token path. The token exchange answers
    /// `401` the same way.
    Unauthorized,
}

/// How the collection query is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectionStub {
    /// The seeded collection body: [`Setup::collection_body`] when set,
    /// else the bundled `testkit_collection.json` fixture.
    Seeded,
    /// An empty collection (`hasNextChunk: false`, no lists).
    Empty,
    /// HTTP 500: a server refusal, not an outage.
    ServerError,
    /// The connection cannot be established: a connectivity loss.
    Unreachable,
    /// The query never answers, for holding a load open.
    Hang,
}

/// How a `SaveMediaListEntry` mutation is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveStub {
    /// The save lands: the request's variables are overlaid onto a copy of
    /// the matching entry of the active collection body (by entry id, else
    /// synthesized from the media id), `updatedAt` is bumped and
    /// `media { id type }` only is echoed, exactly what the save query
    /// selects — so the response's display fields are absent and a library
    /// merge keeps the local ones.
    Accept,
    /// HTTP 200 with a GraphQL error envelope: the save is refused.
    Reject,
    /// The connection cannot be established: a connectivity loss.
    Unreachable,
    /// The mutation never answers, for holding a save in flight.
    Hang,
}

/// How the media details query is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaStub {
    /// Falls through to the [`NetworkStub`] logic, the pre-details behaviour:
    /// a media query is answered like a viewer query.
    Default,
    /// The details body: [`Setup::media_body`] when set, else the bundled
    /// `testkit_media.json` fixture.
    Seeded,
    /// The connection cannot be established, for the details query only —
    /// so a signed-in session can hold a failed media page while everything
    /// else keeps answering.
    Unreachable,
}

/// How the fixture is set up.
#[derive(Debug)]
pub struct Setup {
    /// `None` leaves the client id unset: the unconfigured gate.
    pub client_id: Option<String>,
    /// The redirect mode for the browser flow. Defaults to the registered
    /// fixed URI (`http://localhost:2013/callback`).
    pub redirect: RedirectMode,
    /// The client secret for the code-exchange flow; `None` leaves it
    /// unset (paste-only).
    pub client_secret: Option<String>,
    /// A user id to seed, or `None` for a signed-out gate.
    pub account: Option<u32>,
    pub network: NetworkStub,
    /// How the collection query is answered.
    pub collection: CollectionStub,
    /// How the save mutation is answered.
    pub save: SaveStub,
    /// How the media details query is answered.
    pub media: MediaStub,
    /// The collection body [`CollectionStub::Seeded`] answers with; `None`
    /// selects the bundled `testkit_collection.json` fixture.
    pub collection_body: Option<String>,
    /// The collection body the MANGA collection query answers with when the
    /// harness set one; `None` (the default) answers every kind with
    /// [`Setup::collection_body`], exactly as before this field existed.
    pub manga_collection_body: Option<String>,
    /// The details body [`MediaStub::Seeded`] answers with; `None` selects
    /// the bundled `testkit_media.json` fixture.
    pub media_body: Option<String>,
    /// The `query Character` detail body; `None` selects the bundled
    /// `testkit_character.json` fixture.
    pub character_body: Option<String>,
    /// The `query Staff` detail body; `None` selects the bundled
    /// `testkit_staff.json` fixture.
    pub staff_body: Option<String>,
    /// The `query User` profile body; `None` selects the bundled
    /// `testkit_user.json` fixture.
    pub user_body: Option<String>,
    /// The `query MediaAdvanced` body; `None` selects the seeded advanced
    /// search fixture.
    pub advanced_search_body: Option<String>,
    /// The `query MediaTagCollection` body; `None` selects the seeded tag
    /// catalogue fixture.
    pub tag_collection_body: Option<String>,
    /// The `query CharacterSearch` body; `None` selects the bundled
    /// `testkit_character_search.json` fixture.
    pub character_search_body: Option<String>,
    /// The `query StaffSearch` body; `None` selects the bundled
    /// `testkit_staff_search.json` fixture.
    pub staff_search_body: Option<String>,
    /// The `query UserSearch` body; `None` selects the bundled
    /// `testkit_user_search.json` fixture.
    pub user_search_body: Option<String>,
    /// The body a VLC `requests/status.xml` GET is answered with while set —
    /// the tracker's one non-AniList GET, routed through the stub's `get`.
    /// `None` leaves `get` unsupported, as before.
    pub vlc_body: Option<String>,
    /// Where storage opens. `None` creates a private temp dir the fixture
    /// owns and deletes on drop (the hermetic default); `Some` opens
    /// storage in the caller's directory instead — the caller then owns the
    /// directory's lifetime, which is what lets a restart test drop the
    /// whole app and re-open the same records. `init_in` is the shorthand
    /// for setting this.
    pub dir: Option<std::path::PathBuf>,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            client_id: None,
            redirect: RedirectMode::default(),
            client_secret: None,
            account: None,
            network: NetworkStub::AnswerViewer,
            collection: CollectionStub::Seeded,
            save: SaveStub::Accept,
            media: MediaStub::Default,
            collection_body: None,
            manga_collection_body: None,
            media_body: None,
            character_body: None,
            staff_body: None,
            user_body: None,
            advanced_search_body: None,
            tag_collection_body: None,
            character_search_body: None,
            staff_search_body: None,
            user_search_body: None,
            vlc_body: None,
            dir: None,
        }
    }
}

/// The mutable stub answers, shared between the fixture and its transport.
#[derive(Debug)]
struct StubConfig {
    network: NetworkStub,
    collection: CollectionStub,
    save: SaveStub,
    media: MediaStub,
    collection_body: Option<String>,
    manga_collection_body: Option<String>,
    media_body: Option<String>,
    /// The `query Notifications` answer; `None` selects the seeded fixture.
    notifications_body: Option<String>,
    /// The `query ActivityFeed` answer; `None` selects the seeded fixture.
    activity_body: Option<String>,
    /// The `query Trending` answer; `None` selects the seeded fixture.
    trending_body: Option<String>,
    /// The `query Search` answer; `None` selects the seeded fixture.
    search_body: Option<String>,
    /// The `query MediaAdvanced` answer; `None` selects the seeded fixture.
    advanced_search_body: Option<String>,
    /// The `query MediaTagCollection` answer; `None` selects the seeded fixture.
    tag_collection_body: Option<String>,
    /// The `query Character` detail answer; `None` selects the bundled fixture.
    character_body: Option<String>,
    /// The `query Staff` detail answer; `None` selects the bundled fixture.
    staff_body: Option<String>,
    /// The `query User` profile answer; `None` selects the bundled fixture.
    user_body: Option<String>,
    /// The `query CharacterSearch` answer; `None` selects the bundled fixture.
    character_search_body: Option<String>,
    /// The `query StaffSearch` answer; `None` selects the bundled fixture.
    staff_search_body: Option<String>,
    /// The `query UserSearch` answer; `None` selects the bundled fixture.
    user_search_body: Option<String>,
    /// The VLC `status.xml` body, when the harness set one.
    vlc_body: Option<String>,
    /// The ids the stub's `ToggleLike` has toggled on, so a like followed
    /// by an unlike round-trips. Seeded with the fixture rows the viewer
    /// already liked.
    liked_activities: std::collections::HashSet<i64>,
    /// When set, the like mutation answers a connectivity error, driving
    /// the store's revert-and-toast path.
    like_error: bool,
}

/// One HTTP request the stubbed transport saw. Deliberately unredacted —
/// the harness asserts on the exchange body, which carries the client
/// secret and the authorization code, so this type must never reach a
/// log sink.
#[derive(Clone, Debug)]
pub struct RecordedRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// A running fixture: the signed-in-or-out [`Session`] global plus the
/// directory everything under it lives in.
pub struct Fixture {
    pub session: Entity<Session>,
    /// The storage directory when the fixture OWNS it — the temp-dir
    /// default — so dropping the fixture removes it. `None` when
    /// `Setup::dir` / [`init_in`] pointed the fixture at a caller-owned
    /// directory: nothing is deleted, and the caller may open another app
    /// context over the same records.
    pub dir: Option<tempfile::TempDir>,
    io: crate::Io,
    db: Database,
    tokens: Arc<TokenVault>,
    record: Arc<Mutex<Vec<RecordedRequest>>>,
    stub: Arc<Mutex<StubConfig>>,
}

impl Fixture {
    /// The recorded token-exchange request (the [`TOKEN_URL`](anilist::auth::TOKEN_URL)
    /// call), if one was made.
    pub fn exchange_request(&self) -> Option<RecordedRequest> {
        let record = self.record.lock().ok()?;
        record
            .iter()
            .find(|request| request.url == anilist::auth::TOKEN_URL)
            .cloned()
    }

    /// Every recorded GraphQL ([`ENDPOINT`]) request, in order — the
    /// harness asserts on the queries and mutation variables the app sent.
    pub fn graphql_requests(&self) -> Vec<RecordedRequest> {
        self.record
            .lock()
            .map(|record| {
                record
                    .iter()
                    .filter(|request| request.url == ENDPOINT)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// How many GraphQL requests ([`ENDPOINT`]) the stub saw.
    pub fn graphql_request_count(&self) -> usize {
        self.graphql_requests().len()
    }

    /// Flips how the collection query is answered, mid-test.
    pub fn set_collection(&self, stub: CollectionStub) {
        if let Ok(mut config) = self.stub.lock() {
            config.collection = stub;
        }
    }

    /// Flips how the save mutation is answered, mid-test.
    pub fn set_save(&self, stub: SaveStub) {
        if let Ok(mut config) = self.stub.lock() {
            config.save = stub;
        }
    }

    /// Sets the `query Notifications` answer body; `None` returns the stub
    /// to its seeded fixture.
    pub fn set_notifications_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.notifications_body = body;
        }
    }

    /// Sets the `query ActivityFeed` answer body; `None` returns the stub
    /// to its seeded fixture.
    pub fn set_activity_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.activity_body = body;
        }
    }

    /// When set, the like mutation answers a connectivity loss, driving the
    /// store's revert-and-toast path instead of its echo.
    pub fn set_like_error(&self, on: bool) {
        if let Ok(mut config) = self.stub.lock() {
            config.like_error = on;
        }
    }

    /// Sets the `query Trending` answer body; `None` returns the stub to
    /// its seeded fixture.
    pub fn set_trending_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.trending_body = body;
        }
    }

    /// Sets the `query Search` answer body; `None` returns the stub to
    /// its seeded fixture.
    pub fn set_search_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.search_body = body;
        }
    }

    /// Sets the `query MediaAdvanced` answer body; `None` returns the stub
    /// to its seeded advanced search fixture.
    pub fn set_advanced_search_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.advanced_search_body = body;
        }
    }

    /// Sets the `query MediaTagCollection` answer body; `None` returns the
    /// stub to its seeded tag catalogue fixture.
    pub fn set_tag_collection_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.tag_collection_body = body;
        }
    }

    /// Sets the `query Character` detail answer body; `None` returns the
    /// stub to its bundled `testkit_character.json` fixture.
    pub fn set_character_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.character_body = body;
        }
    }

    /// Sets the `query Staff` detail answer body; `None` returns the stub to
    /// its bundled `testkit_staff.json` fixture.
    pub fn set_staff_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.staff_body = body;
        }
    }

    /// Sets the `query User` profile answer body; `None` returns the stub to
    /// its bundled `testkit_user.json` fixture.
    pub fn set_user_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.user_body = body;
        }
    }

    /// Sets the `query CharacterSearch` answer body; `None` returns the stub
    /// to its bundled `testkit_character_search.json` fixture.
    pub fn set_character_search_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.character_search_body = body;
        }
    }

    /// Sets the `query StaffSearch` answer body; `None` returns the stub to
    /// its bundled `testkit_staff_search.json` fixture.
    pub fn set_staff_search_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.staff_search_body = body;
        }
    }

    /// Sets the `query UserSearch` answer body; `None` returns the stub to
    /// its bundled `testkit_user_search.json` fixture.
    pub fn set_user_search_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.user_search_body = body;
        }
    }

    /// Sets the VLC `status.xml` body the stub's `get` answers with; `None`
    /// returns `get` to "unsupported", so the tracker reads VLC as off.
    pub fn set_vlc_body(&self, body: Option<String>) {
        if let Ok(mut config) = self.stub.lock() {
            config.vlc_body = body;
        }
    }

    /// The `expires_at` the sign-in persisted in the vault's preferred
    /// store for `user`, if a record exists. This is what a real exchange
    /// leaves behind: `now + expires_in` from the token response.
    pub fn persisted_expires_at(&self, user: u32) -> Option<u64> {
        let record = self
            .io
            .handle()
            .block_on(self.tokens.load(UserId(user)))
            .ok()
            .flatten()?;
        Some(record.expires_at)
    }

    /// Whether a token record for `user` still exists in the vault's file
    /// store — the record a real sign-in leaves behind and a real sign-out
    /// erases. The fixture vault is pinned to the file store, so this never
    /// touches the OS keyring.
    pub fn token_record_present(&self, user: u32) -> bool {
        self.io
            .handle()
            .block_on(self.tokens.load(UserId(user)))
            .ok()
            .flatten()
            .is_some()
    }

    /// One `app_state.kv` value as the restore and sign-out read and write
    /// it: `Some` while the marker stands (e.g. `auth.active_user`),
    /// `None` once it is gone.
    pub fn kv_get(&self, key: &str) -> Option<String> {
        self.db.state().kv_get(key).ok().flatten()
    }

    /// Whether a cached viewer row for `user` exists — what restore writes
    /// on success (the offline fallback reads it back) and sign-out wipes.
    pub fn viewer_cache_present(&self, user: u32) -> bool {
        self.db
            .cache()
            .get_viewer(i64::from(user))
            .ok()
            .flatten()
            .is_some()
    }
}

/// Builds the whole `state` stack behind a stubbed transport. Call once per
/// app context, before anything reads `Session::global`.
///
/// Storage opens in `setup.dir` when set (caller-owned; nothing is deleted),
/// else in a private temp dir the fixture owns and removes on drop.
pub fn init(cx: &mut App, setup: Setup) -> Fixture {
    if let Some(dir) = setup.dir.clone() {
        build(cx, Dir::At(dir), setup)
    } else {
        let temp = tempfile::TempDir::new().expect("testkit: temp dir");
        build(cx, Dir::Owned(temp), setup)
    }
}

/// [`init`] with storage opened in the caller's `dir`: the caller owns the
/// directory's lifetime, so an app context can be dropped and rebuilt over
/// the same records — the restart-persistence shape.
pub fn init_in(cx: &mut App, dir: &std::path::Path, setup: Setup) -> Fixture {
    let mut setup = setup;
    setup.dir = Some(dir.to_owned());
    init(cx, setup)
}

/// Where the fixture's storage directory comes from.
enum Dir {
    /// The fixture created a temp dir and owns its lifetime.
    Owned(tempfile::TempDir),
    /// The caller supplied the directory and owns its lifetime.
    At(std::path::PathBuf),
}

impl Dir {
    fn path(&self) -> &std::path::Path {
        match self {
            Dir::Owned(temp) => temp.path(),
            Dir::At(path) => path,
        }
    }

    /// The part the fixture keeps: its own temp dir, or nothing for a
    /// caller-owned directory.
    fn owned(self) -> Option<tempfile::TempDir> {
        match self {
            Dir::Owned(temp) => Some(temp),
            Dir::At(_) => None,
        }
    }
}

fn build(cx: &mut App, dir: Dir, setup: Setup) -> Fixture {
    let path = dir.path().to_owned();
    let io = crate::Io::new().expect("testkit: io runtime");
    let db = Database::open_in(&path).expect("testkit: database");

    let record: Arc<Mutex<Vec<RecordedRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let stub = Arc::new(Mutex::new(StubConfig {
        network: setup.network,
        collection: setup.collection,
        save: setup.save,
        media: setup.media,
        collection_body: setup.collection_body,
        manga_collection_body: setup.manga_collection_body,
        media_body: setup.media_body,
        notifications_body: None,
        activity_body: None,
        trending_body: None,
        search_body: None,
        advanced_search_body: setup.advanced_search_body,
        tag_collection_body: setup.tag_collection_body,
        character_body: setup.character_body,
        staff_body: setup.staff_body,
        user_body: setup.user_body,
        character_search_body: setup.character_search_body,
        staff_search_body: setup.staff_search_body,
        user_search_body: setup.user_search_body,
        vlc_body: setup.vlc_body,
        liked_activities: std::collections::HashSet::from([12]),
        like_error: false,
    }));
    let transport: Arc<dyn Transport> = Arc::new(StubTransport {
        stub: stub.clone(),
        record: record.clone(),
    });
    let throttle = Arc::new(RateLimiter::new(RateLimitConfig {
        // A fixture serves a whole app at once — the viewer, both
        // collections, the feed, notifications, the tracker's tick and
        // whatever page opened — so the burst must hold all of it. The
        // production limiter's 25/min budget would leave later loads
        // (a media page, say) waiting seconds behind the start-up burst.
        capacity: 60.0,
        refill_per_second: 90.0 / 60.0,
        ..RateLimitConfig::default()
    }));
    let api = Arc::new(AniList::new(ApiConfig::new(
        transport.clone(),
        TokenSource::new(None),
        throttle,
    )));
    let auth = AuthFlow::new(
        AuthConfig {
            client_id: setup.client_id.unwrap_or_default(),
            client_secret: ClientSecret::new(setup.client_secret.unwrap_or_default()),
            redirect: setup.redirect,
            callback_timeout: CALLBACK_TIMEOUT,
        },
        transport,
    );
    let tokens = Arc::new(TokenVault::new(
        KeyringStore::new("anilist-desktop-testkit"),
        FileStore::new(path.join("token.bin")),
    ));
    // Hermetic token storage: the fixture vault always starts on its own
    // file store — the fixture's private temp dir by default, the
    // caller-supplied directory for `Setup::dir` / `init_in`, which is
    // exactly what makes the file store re-openable across a restart. The
    // vault's default preferred backend is the OS keyring, and the service
    // name above is shared by every fixture and every test run — a
    // paste-flow sign-in in one test (whose bundle expiry is the stub JWT's
    // 2100 `exp`) can overwrite the shared `token/{user}` entry between
    // another test's save and its persisted-expiry read. Pinning the file
    // store keeps each fixture's records private and keeps dbus out of the
    // tests.
    tokens.set_preferred(StoreKind::File);

    if let Some(account) = setup.account {
        let user = UserId(account);
        db.state()
            .kv_set(ACTIVE_USER_KEY, &account.to_string())
            .expect("testkit: active user seed");
        db.state()
            .kv_set(STORAGE_KIND_KEY, "file")
            .expect("testkit: storage kind seed");
        let saved_at = unix_now();
        io.handle()
            .block_on(tokens.save(
                user,
                &TokenRecord {
                    access_token: SecretToken::new(token_uri()),
                    expires_at: TOKEN_EXPIRES_AT,
                    account_name: Some(VIEWER_NAME.to_owned()),
                    saved_at,
                },
            ))
            .expect("testkit: token seed");
    }

    crate::init(
        cx,
        StateDeps {
            io: io.clone(),
            db: db.clone(),
            api,
            auth,
            tokens: tokens.clone(),
            data_dir: path,
        },
    );
    let session = Session::global(cx);
    Fixture {
        session,
        dir: dir.owned(),
        io,
        db,
        tokens,
        record,
        stub,
    }
}

/// A synthetic paste token for the paste flow — and the `access_token` the
/// stub's token-exchange answer carries: header declares `alg: none`, the
/// payload holds `exp` in 2100 and `sub` 210948, and the `.sig` tail is
/// never verified (client-side OAuth flow reads claims only).
pub fn token_uri() -> String {
    "eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.eyJleHAiOjQxMDI0NDQ4MDAsInN1YiI6IjIxMDk0OCJ9.sig"
        .to_owned()
}

/// `exp` of [`token_uri`]: 2100-01-01, far beyond any test's lifetime.
const TOKEN_EXPIRES_AT: u64 = 4102444800;
/// The name the stub's `Viewer` carries; matches the fixture in `crates/anilist`.
const VIEWER_NAME: &str = "FrierenFan";
/// The signed-in viewer's id, as the stub's `Viewer` body carries it.
const VIEWER_ID: i64 = 210_948;

/// The minimal `{"data":{"Viewer":…}}` body the stub answers with: the
/// fields `convert::viewer_from_wire` reads and nothing else.
const VIEWER_BODY: &str = r#"{"data":{"Viewer":{"id":210948,"name":"FrierenFan","about":"I post about elves.","siteUrl":"https://anilist.co/user/FrierenFan","unreadNotificationCount":0,"avatar":{"large":"https://s4.anilist.co/avatar-l.png","medium":"https://s4.anilist.co/avatar-m.png"},"mediaListOptions":{"animeList":{"customLists":["Rewatch","Honoured"]}}}}}"#;

/// The documented token object the stub answers an exchange with. The JWT's
/// own `exp` claim says 2100; `expires_in` must win (expiry precedence).
const TOKEN_BODY: &str = r#"{"access_token":"eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.eyJleHAiOjQxMDI0NDQ4MDAsInN1YiI6IjIxMDk0OCJ9.sig","token_type":"Bearer","expires_in":31536000}"#;

/// The upstream `invalid_grant` rejection the stub answers a doomed
/// exchange with.
const EXCHANGE_REJECTED_BODY: &str =
    r#"{"error":"invalid_grant","error_description":"The authorization code is invalid"}"#;

/// The bundled seeded collection: [`testkit_collection.json`], one level up
/// from the docs' wire fixture. Status lists Current 3 / Planning 2 /
/// Completed 2 / Paused 1 / Dropped 1 / Repeating 0 (All = 9), plus a
/// custom list duplicating a Current entry and a split-completed group
/// duplicating a Completed entry — both collapse in the library's
/// derivation.
const SEEDED_COLLECTION_BODY: &str = include_str!("testkit_collection.json");

/// The bundled seeded media details: [`testkit_media.json`], a rich anime
/// (banner, countdown, trailer, tags with ranks, characters with Japanese
/// voice actors, staff, relations, external links).
const SEEDED_MEDIA_BODY: &str = include_str!("testkit_media.json");

/// The bundled seeded character detail: [`testkit_character.json`], with
/// media appearances and Japanese/English voice actors.
const SEEDED_CHARACTER_BODY: &str = include_str!("testkit_character.json");

/// The bundled seeded staff detail: [`testkit_staff.json`], with staff
/// media credits and voiced character credits.
const SEEDED_STAFF_BODY: &str = include_str!("testkit_staff.json");

/// The bundled seeded user profile: [`testkit_user.json`], with the
/// expanded selection (statistics breakdowns, favourite characters/staff,
/// donation fields and timestamps).
const SEEDED_USER_BODY: &str = include_str!("testkit_user.json");

/// The bundled seeded character search page: [`testkit_character_search.json`].
const SEEDED_CHARACTER_SEARCH_BODY: &str = include_str!("testkit_character_search.json");

/// The bundled seeded staff search page: [`testkit_staff_search.json`].
const SEEDED_STAFF_SEARCH_BODY: &str = include_str!("testkit_staff_search.json");

/// The bundled seeded user search page: [`testkit_user_search.json`].
const SEEDED_USER_SEARCH_BODY: &str = include_str!("testkit_user_search.json");

/// The bundled seeded media activity: [`testkit_media_activity.json`], the
/// list activities the Social tab shows for the seeded media.
const SEEDED_MEDIA_ACTIVITY_BODY: &str = include_str!("testkit_media_activity.json");

/// The seeded `query Notifications` answer: three recent notifications with
/// now-relative stamps, so a panel shows "just now", minutes and days. A
/// custom body replaces it through [`Fixture::set_notifications_body`].
fn seed_notifications_body() -> String {
    let now = unix_now();
    serde_json::json!({
        "data": { "Page": {
            "pageInfo": { "total": 9, "perPage": 25, "currentPage": 1, "lastPage": 1, "hasNextPage": false },
            "notifications": [
                { "__typename": "ActivityLikeNotification", "id": 1, "type": "ACTIVITY_LIKE",
                  "createdAt": now - 90,
                  "user": { "id": 55, "name": "Josh", "avatar": { "large": "https://s4.anilist.co/file/anilistcdn/user/avatars/large/55.png" } },
                  "context": "liked your activity." },
                { "__typename": "AiringNotification", "id": 7_000_000_000_001u64, "type": "AIRING",
                  "createdAt": now - 300, "episode": 5,
                  "media": { "title": { "userPreferred": "Frieren" },
                             "coverImage": { "medium": "https://s4.anilist.co/file/anilistcdn/media/anime/cover/large/frieren.jpg" } },
                  "contexts": ["Episode 5 of Frieren aired"] },
                { "__typename": "ActivityReplySubscribedNotification", "id": 2, "type": "ACTIVITY_REPLY_SUBSCRIBED",
                  "createdAt": now - 900,
                  "user": { "id": 71, "name": "Majin", "avatar": { "large": null } },
                  "context": "commented in your subscribed for..." },
                { "__typename": "RelatedMediaAdditionNotification", "id": 4, "type": "RELATED_MEDIA_ADDITION",
                  "createdAt": now - 1_800,
                  "media": { "title": { "userPreferred": "Frieren: Sousetsu" },
                             "coverImage": { "medium": "https://s4.anilist.co/file/anilistcdn/media/anime/cover/large/sousetsu.jpg" } },
                  "context": "was recently added to the site." },
                { "__typename": "MediaDeletionNotification", "id": 5, "type": "MEDIA_DELETION",
                  "createdAt": now - 3_600, "deletedMediaTitle": "Abandoned Series",
                  "context": "was deleted from the site." },
                { "__typename": "MediaMergeNotification", "id": 6, "type": "MEDIA_MERGE",
                  "createdAt": now - 7_200,
                  "media": { "title": { "userPreferred": "One Piece" },
                             "coverImage": { "medium": "https://s4.anilist.co/file/anilistcdn/media/anime/cover/large/onepiece.jpg" } },
                  "context": "was merged into another media entry." },
                { "__typename": "MediaSubmissionUpdateNotification", "id": 7, "type": "MEDIA_SUBMISSION_UPDATE",
                  "createdAt": now - 43_200,
                  "contexts": ["The media submission was accepted."] },
                { "__typename": "FollowingNotification", "id": 3, "type": "FOLLOWING",
                  "createdAt": now - 90_000,
                  "user": { "id": 88, "name": "NewFollower", "avatar": { "large": null } },
                  "context": "followed you." },
                { "__typename": "FutureNotification", "id": 9, "type": "FUTURE_TYPE",
                  "createdAt": now - 172_800, "context": "Something new." }
            ]
        } }
    })
    .to_string()
}

/// The like count the seeded activity fixture carries for the activity
/// `id`, so the stub's like echo lands a row on its base count ± 1.
fn seeded_like_count(id: i64) -> u32 {
    let body: Value = serde_json::from_str(&seed_activity_body())
        .expect("testkit: the activity fixture is not valid JSON");
    body.pointer("/data/Page/activities")
        .and_then(Value::as_array)
        .and_then(|activities| {
            activities
                .iter()
                .find(|activity| activity.get("id").and_then(Value::as_i64) == Some(id))
        })
        .and_then(|activity| activity.get("likeCount"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32
}

/// The seeded `query ActivityFeed` answer: the signed-in user's two most
/// recent entries, a list activity with its media and a text activity, with
/// now-relative stamps. A custom body replaces it through
/// [`Fixture::set_activity_body`].
fn seed_activity_body() -> String {
    let now = unix_now();
    serde_json::json!({
        "data": { "Page": {
            "pageInfo": { "total": 4, "perPage": 25, "currentPage": 1, "lastPage": 1, "hasNextPage": false },
            "activities": [
                { "__typename": "ListActivity", "id": 11, "type": "ANIME_LIST", "userId": 55,
                  "status": "watched episode", "progress": "1 - 2", "createdAt": now - 240,
                  "replyCount": 3, "likeCount": 12, "isLiked": false, "isPinned": false,
                  "isLocked": false, "isSubscribed": true,
                  "siteUrl": "https://anilist.co/activity/11",
                  "user": { "id": 55, "name": "AnimeFan88",
                            "avatar": { "large": "https://s4.anilist.co/file/anilistcdn/user/avatars/large/55.png", "medium": null } },
                  "media": { "id": 21, "type": "ANIME", "format": "TV",
                             "title": { "romaji": "Overgeared", "english": "Overgeared", "native": null, "userPreferred": "Overgeared" },
                             "coverImage": { "medium": "https://s4.anilist.co/file/anilistcdn/media/anime/cover/large/overgeared.jpg" },
                             "siteUrl": "https://anilist.co/anime/21" } },
                { "__typename": "TextActivity", "id": 12, "type": "TEXT", "userId": 71,
                  "text": "The new chapter is out and it is glorious.",
                  "createdAt": now - 900, "replyCount": 2, "likeCount": 8, "isLiked": true,
                  "isPinned": false, "isLocked": false, "isSubscribed": false,
                  "siteUrl": "https://anilist.co/activity/12",
                  "user": { "id": 71, "name": "MangaMongoose", "avatar": { "large": null, "medium": null } } },
                { "__typename": "ListActivity", "id": 13, "type": "ANIME_LIST", "userId": 96,
                  "status": "watched episode", "progress": "9", "createdAt": now - 2_400,
                  "replyCount": 0, "likeCount": 0, "isLiked": false, "isPinned": false,
                  "isLocked": false, "isSubscribed": false,
                  "siteUrl": "https://anilist.co/activity/13",
                  "user": { "id": 96, "name": "WeeklyWatcher", "avatar": { "large": null, "medium": null } },
                  "media": { "id": 22, "type": "ANIME", "format": "TV",
                             "title": { "romaji": "Dan Da Dan", "english": "Dan Da Dan", "native": null, "userPreferred": "Dan Da Dan" },
                             "coverImage": { "medium": null },
                             "siteUrl": "https://anilist.co/anime/22" } },
                { "__typename": "TextActivity", "id": 14, "type": "TEXT", "userId": 104,
                  "text": "Marathoned twelve episodes of Frieren today.",
                  "createdAt": now - 5_400, "replyCount": 0, "likeCount": 5, "isLiked": false,
                  "isPinned": false, "isLocked": false, "isSubscribed": false,
                  "siteUrl": "https://anilist.co/activity/14",
                  "user": { "id": 104, "name": "BingeBracket", "avatar": { "large": null, "medium": null } } }
            ]
        } }
    })
    .to_string()
}

struct StubTransport {
    stub: Arc<Mutex<StubConfig>>,
    record: Arc<Mutex<Vec<RecordedRequest>>>,
}

/// The seeded `query Trending` answer: three entries of `kind`, the shape a
/// `Page.media(sort: [TRENDING_DESC])` call answers with. A custom body
/// replaces it through [`Fixture::set_trending_body`].
fn seed_trending_body(kind: &str) -> String {
    let media = |id: u32, romaji: &str, score: u32, year: u32| {
        serde_json::json!({
            "id": id, "type": kind,
            "format": if kind == "ANIME" { "TV" } else { "MANGA" },
            "status": "RELEASING",
            "title": { "romaji": romaji, "english": null, "native": null, "userPreferred": romaji },
            "coverImage": { "large": format!("https://s4.anilist.co/trending-{id}-l.png") },
            "bannerImage": null, "averageScore": score, "meanScore": null,
            "popularity": 300_000, "favourites": 10_000, "genres": [],
            "season": "WINTER", "seasonYear": year,
            "episodes": if kind == "ANIME" { serde_json::json!(12) } else { serde_json::Value::Null },
            "chapters": if kind == "ANIME" { serde_json::Value::Null } else { serde_json::json!(80) },
            "volumes": null,
            "duration": 24, "isAdult": false,
            "siteUrl": format!("https://anilist.co/{kind}/{id}"),
        })
    };
    let items = match kind {
        "ANIME" => vec![
            media(154_587, "Frieren", 96, 2026),
            media(16_498, "Release That Witch", 78, 2026),
            media(101_922, "Frieren: Season 2", 97, 2026),
        ],
        _ => vec![
            media(21, "One Piece", 92, 2026),
            media(30_642, "Frieren Manga", 94, 2026),
            media(10_696, "Frieren Novel", 88, 2026),
        ],
    };
    serde_json::json!({
        "data": { "Page": {
            "pageInfo": { "total": 3, "perPage": 5, "currentPage": 1, "lastPage": 1, "hasNextPage": false },
            "media": items,
        } }
    })
    .to_string()
}

/// The seeded `query Search` answer: a couple of pages' worth of the shape
/// a `Page.media(search: …)` call answers with, covers left unset so the
/// harness renders the kind's fallback glyph. A custom body replaces it
/// through [`Fixture::set_search_body`].
fn seed_search_body() -> String {
    let media = |id: u32,
                 kind: &str,
                 romaji: &str,
                 score: u32,
                 year: u32,
                 format: &str,
                 status: &str,
                 episodes: serde_json::Value| {
        serde_json::json!({
            "id": id, "type": kind,
            "format": format,
            "status": status,
            "title": { "romaji": romaji, "english": null, "native": null, "userPreferred": romaji },
            "coverImage": { "extraLarge": null, "large": null, "medium": null },
            "bannerImage": null, "averageScore": score, "meanScore": null,
            "popularity": 300_000, "favourites": 10_000, "genres": [],
            "season": "WINTER", "seasonYear": year,
            "episodes": episodes,
            "chapters": if kind == "ANIME" { serde_json::Value::Null } else { serde_json::json!(80) },
            "volumes": null,
            "duration": 24, "isAdult": false,
            "siteUrl": format!("https://anilist.co/{kind}/{id}"),
        })
    };
    let items: Vec<serde_json::Value> = (0..24usize)
        .map(|index| {
            let id = 200_000 + index as u32;
            if index % 2 == 0 {
                media(
                    id,
                    "ANIME",
                    &format!("Frieren {index}"),
                    90,
                    2023,
                    "TV",
                    "FINISHED",
                    serde_json::json!(28),
                )
            } else {
                media(
                    id,
                    "MANGA",
                    &format!("Frieren Manga {index}"),
                    88,
                    2020,
                    "MANGA",
                    "RELEASING",
                    serde_json::Value::Null,
                )
            }
        })
        .collect();
    serde_json::json!({
        "data": { "Page": {
            "pageInfo": { "total": 24, "perPage": 24, "currentPage": 1, "lastPage": 2, "hasNextPage": true },
            "media": items,
        } }
    })
    .to_string()
}

/// The seeded `query MediaAdvanced` answer: a page of 24 entries of the
/// requested kind, the shape `Page.media(...)` with the full filter set
/// answers with. The recorded request body carries the variables so a probe
/// checks every filter mapping. A custom body replaces it through
/// [`Fixture::set_advanced_search_body`].
fn seed_advanced_body(kind: &str) -> String {
    let anime = kind == "ANIME";
    let items: Vec<serde_json::Value> = (0..24usize)
        .map(|index| {
            let id = 300_000 + index as u32;
            let title = format!("Filtered Result {index}");
            serde_json::json!({
                "id": id,
                "type": kind,
                "format": if anime { "TV" } else { "MANGA" },
                "status": if anime { "FINISHED" } else { "RELEASING" },
                "title": { "romaji": title, "english": null, "native": null, "userPreferred": title },
                "coverImage": { "extraLarge": null, "large": null, "medium": null },
                "bannerImage": null,
                "averageScore": 85,
                "meanScore": null,
                "popularity": 120_000,
                "favourites": 6_000,
                "genres": ["Action", "Adventure"],
                "season": "FALL",
                "seasonYear": 2023,
                "episodes": if anime { serde_json::json!(24) } else { serde_json::Value::Null },
                "chapters": if anime { serde_json::Value::Null } else { serde_json::json!(80) },
                "volumes": if anime { serde_json::Value::Null } else { serde_json::json!(8) },
                "duration": 24,
                "isAdult": false,
                "siteUrl": format!("https://anilist.co/{}/{id}", if anime { "anime" } else { "manga" }),
            })
        })
        .collect();
    serde_json::json!({
        "data": { "Page": {
            "pageInfo": { "total": 48, "perPage": 24, "currentPage": 1, "lastPage": 2, "hasNextPage": true },
            "media": items,
        } }
    })
    .to_string()
}

/// The seeded `query MediaTagCollection` answer: a small curated catalogue
/// with categories, ranks and spoiler flags across the tag picker's groups.
const SEEDED_TAG_COLLECTION_BODY: &str = r#"{"data":{"MediaTagCollection":[
{"name":"Magic","description":"Contains magic or magical elements.","category":"Theme-Fantasy","rank":85,"isGeneralSpoiler":false,"isMediaSpoiler":false,"isAdult":false},
{"name":"Isekai","description":"Transportation to another world.","category":"Setting-Universe","rank":82,"isGeneralSpoiler":false,"isMediaSpoiler":false,"isAdult":false},
{"name":"Time Skip","description":"The story skips forward in time.","category":"Setting-Time","rank":75,"isGeneralSpoiler":false,"isMediaSpoiler":true,"isAdult":false},
{"name":"School","description":"Set in or around a school.","category":"Setting-Scene","rank":88,"isGeneralSpoiler":false,"isMediaSpoiler":false,"isAdult":false},
{"name":"Military","description":"Features military organisations.","category":"Theme-Action","rank":80,"isGeneralSpoiler":false,"isMediaSpoiler":false,"isAdult":false},
{"name":"Romance","description":"Contains a romantic storyline.","category":"Theme-Romance","rank":90,"isGeneralSpoiler":false,"isMediaSpoiler":false,"isAdult":false},
{"name":"Super Power","description":"Characters wield supernatural powers.","category":"Theme-Action","rank":86,"isGeneralSpoiler":false,"isMediaSpoiler":false,"isAdult":false},
{"name":"Demons","description":"Contains demons.","category":"Theme-Fantasy","rank":78,"isGeneralSpoiler":false,"isMediaSpoiler":false,"isAdult":false},
{"name":"Psychological","description":"Explores mental and emotional states.","category":"Theme-Drama","rank":76,"isGeneralSpoiler":false,"isMediaSpoiler":false,"isAdult":false},
{"name":"Coming of Age","description":"Follows characters growing up.","category":"Theme-Drama","rank":74,"isGeneralSpoiler":false,"isMediaSpoiler":false,"isAdult":false},
{"name":"Tragedy","description":"Contains tragic events.","category":"Theme-Drama","rank":72,"isGeneralSpoiler":true,"isMediaSpoiler":false,"isAdult":false},
{"name":"Female Protagonist","description":"Led by a female character.","category":"Cast-Main Cast","rank":84,"isGeneralSpoiler":false,"isMediaSpoiler":false,"isAdult":false}
]}}"#;

/// The stub config, snapshot for one request. A poisoned lock fails the
/// request instead of answering with a half-updated fixture.
#[derive(Clone)]
struct StubSnapshot {
    network: NetworkStub,
    collection: CollectionStub,
    save: SaveStub,
    media: MediaStub,
    collection_body: Option<String>,
    manga_collection_body: Option<String>,
    media_body: Option<String>,
    notifications_body: Option<String>,
    activity_body: Option<String>,
    trending_body: Option<String>,
    search_body: Option<String>,
    advanced_search_body: Option<String>,
    tag_collection_body: Option<String>,
    character_body: Option<String>,
    staff_body: Option<String>,
    user_body: Option<String>,
    character_search_body: Option<String>,
    staff_search_body: Option<String>,
    user_search_body: Option<String>,
}

fn snapshot(stub: &Mutex<StubConfig>) -> Option<StubSnapshot> {
    stub.lock().ok().map(|config| StubSnapshot {
        network: config.network,
        collection: config.collection,
        save: config.save,
        media: config.media,
        collection_body: config.collection_body.clone(),
        manga_collection_body: config.manga_collection_body.clone(),
        media_body: config.media_body.clone(),
        notifications_body: config.notifications_body.clone(),
        activity_body: config.activity_body.clone(),
        trending_body: config.trending_body.clone(),
        search_body: config.search_body.clone(),
        advanced_search_body: config.advanced_search_body.clone(),
        tag_collection_body: config.tag_collection_body.clone(),
        character_body: config.character_body.clone(),
        staff_body: config.staff_body.clone(),
        user_body: config.user_body.clone(),
        character_search_body: config.character_search_body.clone(),
        staff_search_body: config.staff_search_body.clone(),
        user_search_body: config.user_search_body.clone(),
    })
}

/// A JSON HTTP answer.
fn response(status: u16, body: &str) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("content-type".into(), "application/json".into())],
        body: body.as_bytes().to_vec(),
    }
}

fn connect_error() -> TransportError {
    TransportError::Connect("testkit: the stub network is unreachable".to_owned())
}

/// The `{"data":{"MediaListCollection":…}}` body with no lists at all.
const EMPTY_COLLECTION_BODY: &str =
    r#"{"data":{"MediaListCollection":{"hasNextChunk":false,"lists":[]}}}"#;

/// The GraphQL error envelope [`SaveStub::Reject`] answers with: HTTP 200,
/// data `null`, errors present — the shape the client maps to
/// [`anilist::ApiError::Graphql`].
const SAVE_REJECTED_BODY: &str = r#"{"errors":[{"message":"stub: save rejected"}]}"#;

impl StubTransport {
    /// Answers one GraphQL request. [`NetworkStub::Unreachable`] and
    /// [`NetworkStub::Hang`] govern every operation first; then the request
    /// body routes a save to the [`SaveStub`] and a collection query to the
    /// [`CollectionStub`]; anything else follows the [`NetworkStub`] logic
    /// the viewer flow uses.
    async fn graphql(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let Some(config) = snapshot(&self.stub) else {
            return Err(connect_error());
        };
        let StubSnapshot {
            network,
            collection,
            save,
            media,
            collection_body,
            manga_collection_body,
            media_body,
            notifications_body,
            activity_body,
            trending_body,
            search_body,
            advanced_search_body,
            tag_collection_body,
            character_body,
            staff_body,
            user_body,
            character_search_body,
            staff_search_body,
            user_search_body,
        } = config;
        match network {
            NetworkStub::Unreachable => return Err(connect_error()),
            NetworkStub::Hang => return std::future::pending().await,
            NetworkStub::AnswerViewer
            | NetworkStub::ExchangeRejected
            | NetworkStub::Unauthorized => {}
        }
        let query = String::from_utf8_lossy(&request.body);
        if query.contains("mutation SaveEntry") {
            return self.answer_save(save, &request.body, collection_body).await;
        }
        if query.contains("query Collection") {
            // A harness-set manga body answers the MANGA kind's own query;
            // every other kind keeps the shared body, as before.
            let body = match query.contains("\"type\":\"MANGA\"") {
                true => manga_collection_body.or(collection_body),
                false => collection_body,
            };
            return self.answer_collection(collection, body).await;
        }
        if query.contains("query MediaDetails") {
            return match media {
                MediaStub::Unreachable => Err(connect_error()),
                MediaStub::Seeded => Ok(response(
                    200,
                    &media_body.unwrap_or_else(|| SEEDED_MEDIA_BODY.to_owned()),
                )),
                // The pre-details behaviour: a media query is answered like
                // a viewer query.
                MediaStub::Default => Ok(response(200, VIEWER_BODY)),
            };
        }
        if query.contains("query Notifications") {
            return Ok(response(
                200,
                &notifications_body.unwrap_or_else(seed_notifications_body),
            ));
        }
        if query.contains("query ActivityFeed") {
            return Ok(response(
                200,
                &activity_body.unwrap_or_else(seed_activity_body),
            ));
        }
        if query.contains("query Trending")
            || query.contains("query Popular")
            || query.contains("query Upcoming")
            || query.contains("query TopRated")
        {
            // Every media-page shelf carries its `type` variable; each kind
            // gets its own fixture, the way the live API answers per kind.
            // The Trending body serves the other shelves too: the same
            // `Page { pageInfo, media }` shape, and a harness-set body
            // replaces it for all four at once.
            let kind = if query.contains("\"type\":\"ANIME\"") {
                "ANIME"
            } else {
                "MANGA"
            };
            return Ok(response(
                200,
                &trending_body.unwrap_or_else(|| seed_trending_body(kind)),
            ));
        }
        if query.contains("query MediaAdvanced") {
            let kind = if query.contains("\"type\":\"ANIME\"") {
                "ANIME"
            } else {
                "MANGA"
            };
            return Ok(response(
                200,
                &advanced_search_body.unwrap_or_else(|| seed_advanced_body(kind)),
            ));
        }
        if query.contains("query MediaTagCollection") {
            return Ok(response(
                200,
                &tag_collection_body.unwrap_or_else(|| SEEDED_TAG_COLLECTION_BODY.to_owned()),
            ));
        }
        if query.contains("query Search") {
            return Ok(response(200, &search_body.unwrap_or_else(seed_search_body)));
        }
        // People searches before the detail queries: `query CharacterSearch`
        // and `query StaffSearch` share a prefix with `query Character(` and
        // `query Staff(`; likewise `query UserSearch` with `query User(`.
        if query.contains("query CharacterSearch") {
            return Ok(response(
                200,
                &character_search_body.unwrap_or_else(|| SEEDED_CHARACTER_SEARCH_BODY.to_owned()),
            ));
        }
        if query.contains("query StaffSearch") {
            return Ok(response(
                200,
                &staff_search_body.unwrap_or_else(|| SEEDED_STAFF_SEARCH_BODY.to_owned()),
            ));
        }
        if query.contains("query UserSearch") {
            return Ok(response(
                200,
                &user_search_body.unwrap_or_else(|| SEEDED_USER_SEARCH_BODY.to_owned()),
            ));
        }
        if query.contains("query Character(") {
            return Ok(response(
                200,
                &character_body.unwrap_or_else(|| SEEDED_CHARACTER_BODY.to_owned()),
            ));
        }
        if query.contains("query Staff(") {
            return Ok(response(
                200,
                &staff_body.unwrap_or_else(|| SEEDED_STAFF_BODY.to_owned()),
            ));
        }
        if query.contains("query User(") {
            return Ok(response(
                200,
                &user_body.unwrap_or_else(|| SEEDED_USER_BODY.to_owned()),
            ));
        }
        if query.contains("query MediaActivity") {
            return Ok(response(200, SEEDED_MEDIA_ACTIVITY_BODY));
        }
        if query.contains("mutation UpdateUser") {
            // The echo confirms the change: the id plus the options blocks.
            return Ok(response(
                200,
                r#"{"data":{"UpdateUser":{"id":210948,"options":{"titleLanguage":"ENGLISH","displayAdultContent":false,"airingNotifications":false,"timezone":"-05:00"},"mediaListOptions":{"scoreFormat":"POINT_10_DECIMAL"}}}}"#,
            ));
        }
        if query.contains("mutation ToggleLike") {
            // The likers echo, with real toggle semantics: the stub flips
            // the activity in its liked set and echoes a list of the row's
            // new count, the viewer included exactly when now-liked. When
            // the harness set the error stub, the call fails with a
            // connectivity loss instead, driving the revert-and-toast path.
            let body: Value = match serde_json::from_slice(&request.body) {
                Ok(body) => body,
                Err(error) => panic!("testkit: the like request was not valid JSON: {error}"),
            };
            let id = body
                .pointer("/variables/id")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let Ok(mut config) = self.stub.lock() else {
                return Err(connect_error());
            };
            if config.like_error {
                return Err(connect_error());
            }
            let now_liked = !config.liked_activities.contains(&id);
            if now_liked {
                config.liked_activities.insert(id);
            } else {
                config.liked_activities.remove(&id);
            }
            // The row's seeded count, ±1 for this toggle, as the list's
            // length; the viewer stands first in it exactly when now-liked.
            let base = seeded_like_count(id);
            let len = base + u32::from(now_liked);
            let mut likers = Vec::with_capacity(len as usize);
            if now_liked {
                likers.push(serde_json::json!({
                    "id": VIEWER_ID, "name": VIEWER_NAME,
                }));
            }
            for index in 0..(len - u32::from(now_liked)) {
                likers.push(serde_json::json!({
                    "id": 900_000 + i64::from(index), "name": format!("Liker {index}"),
                }));
            }
            drop(config);
            return Ok(response(
                200,
                &serde_json::json!({ "data": { "ToggleLike": likers } }).to_string(),
            ));
        }
        match network {
            NetworkStub::AnswerViewer => Ok(response(200, VIEWER_BODY)),
            NetworkStub::Unauthorized => Ok(response(401, VIEWER_BODY)),
            NetworkStub::ExchangeRejected => Ok(response(400, EXCHANGE_REJECTED_BODY)),
            // Governed every operation above already.
            NetworkStub::Unreachable | NetworkStub::Hang => unreachable!(),
        }
    }

    /// Answers the collection query per [`CollectionStub`].
    async fn answer_collection(
        &self,
        stub: CollectionStub,
        collection_body: Option<String>,
    ) -> Result<HttpResponse, TransportError> {
        match stub {
            CollectionStub::Seeded => Ok(response(
                200,
                &collection_body.unwrap_or_else(|| SEEDED_COLLECTION_BODY.to_owned()),
            )),
            CollectionStub::Empty => Ok(response(200, EMPTY_COLLECTION_BODY)),
            CollectionStub::ServerError => Ok(HttpResponse {
                status: 500,
                headers: vec![],
                body: b"{}".to_vec(),
            }),
            CollectionStub::Unreachable => Err(connect_error()),
            CollectionStub::Hang => std::future::pending().await,
        }
    }

    /// Answers the save mutation per [`SaveStub`].
    async fn answer_save(
        &self,
        stub: SaveStub,
        request_body: &[u8],
        collection_body: Option<String>,
    ) -> Result<HttpResponse, TransportError> {
        match stub {
            SaveStub::Reject => Ok(response(200, SAVE_REJECTED_BODY)),
            SaveStub::Unreachable => Err(connect_error()),
            SaveStub::Hang => std::future::pending().await,
            SaveStub::Accept => {
                let body: Value = match serde_json::from_slice(request_body) {
                    Ok(body) => body,
                    Err(error) => panic!("testkit: the save request was not valid JSON: {error}"),
                };
                let variables = body
                    .get("variables")
                    .cloned()
                    .unwrap_or_else(|| Value::Object(Default::default()));
                let collection_body =
                    collection_body.unwrap_or_else(|| SEEDED_COLLECTION_BODY.to_owned());
                Ok(response(200, &save_response(&variables, &collection_body)))
            }
        }
    }

    /// Answers the token exchange per [`NetworkStub`], unchanged.
    async fn exchange(&self) -> Result<HttpResponse, TransportError> {
        let Some(config) = snapshot(&self.stub) else {
            return Err(connect_error());
        };
        match config.network {
            NetworkStub::AnswerViewer => Ok(response(200, TOKEN_BODY)),
            NetworkStub::Unauthorized => Ok(response(401, VIEWER_BODY)),
            NetworkStub::ExchangeRejected => Ok(response(400, EXCHANGE_REJECTED_BODY)),
            NetworkStub::Unreachable => Err(connect_error()),
            NetworkStub::Hang => std::future::pending().await,
        }
    }
}

#[async_trait::async_trait]
impl Transport for StubTransport {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        if let Ok(mut record) = self.record.lock() {
            record.push(RecordedRequest {
                url: request.url.clone(),
                headers: request.headers.clone(),
                body: request.body.clone(),
            });
        }
        match request.url.as_str() {
            ENDPOINT => self.graphql(&request).await,
            anilist::auth::TOKEN_URL => self.exchange().await,
            other => panic!("unexpected request url: {other}"),
        }
    }

    /// The tracker's plain GET (VLC's `status.xml`): answered from
    /// `vlc_body` while the harness set one, refused otherwise, and recorded
    /// either way. Never a panic — a poll must read as "not running".
    async fn get(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        if let Ok(mut record) = self.record.lock() {
            record.push(RecordedRequest {
                url: request.url.clone(),
                headers: request.headers.clone(),
                body: request.body,
            });
        }
        let body = self.stub.lock().ok().and_then(|stub| stub.vlc_body.clone());
        match body {
            Some(body) => Ok(response(200, &body)),
            None => Err(TransportError::Other(
                "testkit: no VLC fixture set".to_owned(),
            )),
        }
    }
}

/// Builds the `SaveMediaListEntry` answer: the saved entry from the active
/// collection body (found by entry id, else synthesized from the media id)
/// with the request's `status`, `progress` and `scoreRaw` overlaid,
/// `updatedAt` bumped, and `media { id type }` only — exactly what the save
/// query selects, and what makes `MediaListEntry.media` `None` so a library
/// merge keeps the local display fields.
fn save_response(variables: &Value, collection_body: &str) -> String {
    let root: Value = serde_json::from_str(collection_body)
        .expect("testkit: the active collection body is not valid JSON");
    let id = variables.get("id").and_then(Value::as_i64);
    let media_id = variables.get("mediaId").and_then(Value::as_i64);
    let mut entry = match find_entry(&root, id) {
        Some(entry) => entry,
        None => synthesized_entry(variables, media_id),
    };
    if let Some(status) = variables.get("status").and_then(Value::as_str) {
        entry["status"] = Value::String(status.to_owned());
    }
    if let Some(progress) = variables.get("progress").and_then(Value::as_i64) {
        entry["progress"] = Value::from(progress);
    }
    if let Some(score) = variables.get("scoreRaw").and_then(Value::as_i64) {
        entry["score"] = Value::from(score);
    }
    let updated_at = entry.get("updatedAt").and_then(Value::as_i64).unwrap_or(0);
    entry["updatedAt"] = Value::from(updated_at + 1);
    // The save query selects `media { id type }` only.
    let media_id = entry.get("mediaId").cloned().unwrap_or(Value::Null);
    let media_type = entry
        .pointer("/media/type")
        .cloned()
        .unwrap_or_else(|| Value::String("ANIME".to_owned()));
    let mut media = serde_json::Map::new();
    media.insert("id".to_owned(), media_id);
    media.insert("type".to_owned(), media_type);
    entry["media"] = Value::Object(media);
    serde_json::json!({ "data": { "SaveMediaListEntry": entry } }).to_string()
}

/// The entry of the active collection body whose id is `id`, if any.
fn find_entry(root: &Value, id: Option<i64>) -> Option<Value> {
    let lists = root
        .pointer("/data/MediaListCollection/lists")?
        .as_array()?;
    lists
        .iter()
        .filter_map(|list| list.get("entries").and_then(Value::as_array))
        .flatten()
        .find(|entry| entry.get("id").and_then(Value::as_i64) == id)
        .cloned()
}

/// A fresh entry for a media the collection does not hold yet: the shape a
/// first save gets back, with the request's own values already applied.
fn synthesized_entry(variables: &Value, media_id: Option<i64>) -> Value {
    let now = unix_now() as i64;
    let mut entry = serde_json::json!({
        "id": variables.get("id").cloned().unwrap_or(Value::Null),
        "userId": 210_948,
        "mediaId": media_id.unwrap_or(0),
        "status": "CURRENT",
        "score": Value::Null,
        "progress": 0,
        "progressVolumes": Value::Null,
        "repeat": 0,
        "private": false,
        "notes": Value::Null,
        "hiddenFromStatusLists": false,
        "customLists": [],
        "startedAt": Value::Null,
        "completedAt": Value::Null,
        "updatedAt": now,
        "createdAt": now,
        "media": { "id": media_id.unwrap_or(0), "type": "ANIME" },
    });
    if let Some(status) = variables.get("status").and_then(Value::as_str) {
        entry["status"] = Value::String(status.to_owned());
    }
    if let Some(progress) = variables.get("progress").and_then(Value::as_i64) {
        entry["progress"] = Value::from(progress);
    }
    if let Some(score) = variables.get("scoreRaw").and_then(Value::as_i64) {
        entry["score"] = Value::from(score);
    }
    entry
}

/// Builds a synthetic collection body with `entries` entries spread across
/// the six statuses, for performance-scale harnesses. Entry ids, media ids
/// and titles are unique; every media carries `episodes: 12`.
pub fn generated_collection(entries: usize) -> String {
    const STATUSES: [&str; 6] = [
        "CURRENT",
        "PLANNING",
        "COMPLETED",
        "PAUSED",
        "DROPPED",
        "REPEATING",
    ];
    let mut lists = Vec::with_capacity(STATUSES.len());
    let mut next = 0usize;
    for (list_index, status) in STATUSES.iter().enumerate() {
        let count = entries / STATUSES.len() + usize::from(list_index < entries % STATUSES.len());
        let list_entries: Vec<Value> = (0..count)
            .map(|_| {
                let n = next;
                next += 1;
                serde_json::json!({
                    "id": 950_000i64 + n as i64,
                    "userId": 210_948,
                    "mediaId": 100_000i64 + n as i64,
                    "status": status,
                    "score": ((n % 11) * 10) as i64,
                    "progress": (n % 12) as i64,
                    "progressVolumes": Value::Null,
                    "repeat": 0,
                    "private": false,
                    "notes": Value::Null,
                    "hiddenFromStatusLists": false,
                    "customLists": [],
                    "startedAt": Value::Null,
                    "completedAt": Value::Null,
                    "updatedAt": 1_760_000_000i64 + n as i64,
                    "createdAt": 1_750_000_000i64 + n as i64,
                    "media": {
                        "id": 100_000i64 + n as i64,
                        "type": "ANIME",
                        "episodes": 12,
                        "chapters": Value::Null,
                        "volumes": Value::Null,
                        "title": { "romaji": format!("Perf Entry {n}"), "english": Value::Null },
                        "coverImage": {
                            "medium": format!("https://s4.anilist.co/perf-{n}.png")
                        }
                    },
                })
            })
            .collect();
        lists.push(serde_json::json!({
            "name": format!("Perf {status}"),
            "isCustomList": false,
            "isSplitCompletedList": false,
            "status": status,
            "entries": list_entries,
        }));
    }
    serde_json::json!({ "data": { "MediaListCollection": {
        "hasNextChunk": false,
        "lists": lists,
    } } })
    .to_string()
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// The per-status counts the bundled fixture promises: Current 3,
    /// Planning 2, Completed 2, Paused 1, Dropped 1, Repeating 0 — with the
    /// custom-list and split-completed duplicates excluded, All = 9.
    #[test]
    fn seeded_fixture_counts() {
        let value: Value =
            serde_json::from_str(SEEDED_COLLECTION_BODY).expect("the fixture is valid JSON");
        let lists = value
            .pointer("/data/MediaListCollection/lists")
            .and_then(Value::as_array)
            .expect("lists");
        let count = |status: &str| {
            lists
                .iter()
                .filter(|list| {
                    !list["isCustomList"].as_bool().unwrap_or(true)
                        && !list["isSplitCompletedList"].as_bool().unwrap_or(true)
                        && list["status"].as_str() == Some(status)
                })
                .map(|list| list["entries"].as_array().map_or(0, Vec::len))
                .sum::<usize>()
        };
        assert_eq!(count("CURRENT"), 3);
        assert_eq!(count("PLANNING"), 2);
        assert_eq!(count("COMPLETED"), 2);
        assert_eq!(count("PAUSED"), 1);
        assert_eq!(count("DROPPED"), 1);
        assert_eq!(count("REPEATING"), 0);
        let all: usize = lists
            .iter()
            .filter(|list| {
                !list["isCustomList"].as_bool().unwrap_or(true)
                    && !list["isSplitCompletedList"].as_bool().unwrap_or(true)
            })
            .map(|list| list["entries"].as_array().map_or(0, Vec::len))
            .sum();
        assert_eq!(all, 9);
        // The duplicates carry the same entry ids as the status-list
        // originals, so the derivation's id dedupe collapses them.
        let duplicate_ids: Vec<i64> = lists
            .iter()
            .filter(|list| {
                list["isCustomList"].as_bool().unwrap_or(false)
                    || list["isSplitCompletedList"].as_bool().unwrap_or(false)
            })
            .filter_map(|list| list["entries"].as_array())
            .flatten()
            .filter_map(|entry| entry["id"].as_i64())
            .collect();
        assert_eq!(duplicate_ids, vec![912_001, 912_021]);
    }

    /// The save stub's Accept arm: variables overlay the matching seeded
    /// entry, `updatedAt` bumps and the media selection shrinks to
    /// `media { id type }`.
    #[test]
    fn save_accept_overlays_the_matching_entry() {
        let variables = serde_json::json!({
            "id": 912_001i64,
            "status": "COMPLETED",
            "progress": 9i64,
            "scoreRaw": 100i64,
        });
        let answer = save_response(&variables, SEEDED_COLLECTION_BODY);
        let value: Value = serde_json::from_str(&answer).expect("the answer is valid JSON");
        let entry = value
            .pointer("/data/SaveMediaListEntry")
            .expect("the saved entry");
        assert_eq!(entry["id"], 912_001);
        assert_eq!(entry["status"], "COMPLETED");
        assert_eq!(entry["progress"], 9);
        assert_eq!(entry["score"], 100);
        // `updatedAt` bumped past the seeded stamp.
        assert_eq!(entry["updatedAt"], 1_767_225_601i64);
        // The media selection is the save query's `media { id type }`.
        assert_eq!(entry["media"]["id"], 154_587);
        assert_eq!(entry["media"]["type"], "ANIME");
        assert!(entry["media"].get("title").is_none());
    }

    /// A media the collection does not hold yet: the save synthesizes the
    /// entry from the media id.
    #[test]
    fn save_accept_synthesizes_a_new_entry_by_media_id() {
        let variables = serde_json::json!({
            "mediaId": 42i64,
            "status": "PLANNING",
            "scoreRaw": 0i64,
        });
        let answer = save_response(&variables, SEEDED_COLLECTION_BODY);
        let value: Value = serde_json::from_str(&answer).expect("the answer is valid JSON");
        let entry = value
            .pointer("/data/SaveMediaListEntry")
            .expect("the synthesized entry");
        assert!(entry["id"].is_null(), "the server has not numbered it yet");
        assert_eq!(entry["mediaId"], 42);
        assert_eq!(entry["status"], "PLANNING");
        assert_eq!(entry["score"], 0, "a zero score is a real score");
        assert_eq!(entry["media"]["id"], 42);
        assert_eq!(entry["media"]["type"], "ANIME");
        assert!(entry["updatedAt"].as_i64().expect("stamp") > 1_700_000_000);
    }

    #[test]
    fn generated_collection_spreads_statuses() {
        for total in [0usize, 1, 6, 7, 13, 60, 1_000] {
            let value: Value =
                serde_json::from_str(&generated_collection(total)).expect("valid JSON");
            let lists = value
                .pointer("/data/MediaListCollection/lists")
                .and_then(Value::as_array)
                .expect("lists");
            assert_eq!(lists.len(), 6);
            let count: usize = lists
                .iter()
                .map(|list| list["entries"].as_array().map_or(0, Vec::len))
                .sum();
            assert_eq!(count, total, "spread across the six statuses");
            // Unique media ids and every media carries episodes: 12.
            let media_ids: Vec<i64> = lists
                .iter()
                .filter_map(|list| list["entries"].as_array())
                .flatten()
                .filter_map(|entry| entry["media"]["id"].as_i64())
                .collect();
            assert_eq!(media_ids.len(), total);
            assert!(
                media_ids
                    .iter()
                    .collect::<std::collections::HashSet<_>>()
                    .len()
                    == total
            );
            for media_id in &media_ids {
                let entry = lists
                    .iter()
                    .filter_map(|list| list["entries"].as_array())
                    .flatten()
                    .find(|entry| entry["media"]["id"].as_i64() == Some(*media_id))
                    .expect("the entry");
                assert_eq!(entry["media"]["episodes"], 12);
            }
        }
    }
}
