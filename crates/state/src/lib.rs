//! Application state: GPUI entities holding reactive data and orchestrating
//! asynchronous work.
//!
//! - [`Io`] — the shared tokio runtime and the canonical load pattern.
//! - [`Session`] — the sign-in state machine (restore, sign-in, sign-out,
//!   expiry), emitting [`SessionEvent`]s.
//! - [`Network`] — whole-app offline state, raising [`Reconnected`].
//! - [`Library`] — the signed-in user's collection as reactive state,
//!   driven by the session and the network.
//! - [`CacheBridge`] — implements `anilist::cache::Cache` over `storage`.
//! - [`AniListApp`] / [`init`] — the registry wiring it all together.
//!
//! Layering: `state` may depend on `anilist` and `storage` but never on
//! reqwest, views, or ui. API failures are [`ApiError`]s; helpers here turn
//! them into reasons and drive [`Network`].

mod account;
mod activity;
mod appearance;
mod cache;
mod character_details;
mod cover;
mod display;
mod explore;
mod explore_search;
mod fonts;
mod io;
mod library;
mod library_filter;
mod media_details;
mod media_link_preview;
mod network;
mod notifications;
mod profile;
mod review_store;
mod score;
mod search;
mod session;
mod staff_details;
mod start_page;
mod startup;
mod storage_info;
mod tracker;
mod tray;
mod trending;

#[cfg(feature = "testkit")]
pub mod testkit;

use anilist::error::ApiError;
use gpui::{App, AppContext as _, Entity, Global};

pub use cache::CacheBridge;
pub use cover::{cover_url, file_name, save as save_cover, site_url};
pub use io::Io;
// The domain vocabulary a view may name. Views are anilist-free: the wire
// model types flow through `state` (see the dependency-matrix record in
// docs/architecture.md §16).
pub use library::{
    EntryEdit, FuzzyDate, Library, LibraryData, LibraryEvent, LibraryList, LibrarySort,
    LibraryState, LibraryViewMode, MediaId, MediaKind, MediaListEntry, MediaListStatus, Patch,
    SaveFailure, Score, SortOrder, compare,
};
pub use library_filter::{
    COUNTRIES, FORMATS, FilterOptions, Flag, LibraryFilter, MEDIA_STATUSES, MediaFormat,
    MediaSeason, MediaStatus, ProgressState, SCORE_STEP, SEASONS, step_score_max, step_score_min,
    toggle_in,
};
// The detail-page vocabulary a view may name: the store, its lifecycle, and
// the media model types a details page reads (`MediaFormat`, `MediaSeason`
// and `MediaStatus` already flow through `library_filter`).
pub use anilist::model::airing::NextAiring;
pub use anilist::model::date::FuzzyDateInt;
pub use anilist::model::ids::{CharacterId, ReviewId, StaffId, UserId};
pub use anilist::model::media::{
    CharacterEdge, CharacterImage, CharacterName, CharacterRole, CountryCode, ExternalLink,
    MEDIA_GENRES, Media, MediaAdvancedQuery, MediaRelation, MediaSearchFilters, MediaSort,
    MediaSource, MediaStats, MediaTag, Review, ReviewFull, ReviewMedia, ScoreDistribution,
    StaffEdge, StaffImage, StaffName, StatusDistribution, Studio, Trailer,
};
// The character/staff page vocabulary: summaries, detail models with their
// credits, the two details stores and their lifecycles.
pub use anilist::model::people::{
    Character, CharacterMediaCredit, CharacterSummary, Staff, StaffCharacterCredit,
    StaffMediaCredit, StaffSummary,
};
pub use character_details::{CharacterDetails, CharacterDetailsEvent};
pub use media_details::{DetailsState, MediaDetails, MediaDetailsEvent};
pub use media_link_preview::{MediaLinkPreview, MediaPreview, MediaPreviewStatus};
pub use network::{Network, Reconnected};
pub use review_store::{ReviewState, ReviewStore};
pub use staff_details::{StaffDetails, StaffDetailsEvent};
// The profile-page vocabulary a view may name: the store, its lifecycle and
// the user/activity model types a profile page reads.
pub use anilist::model::activity::Activity;
pub use anilist::model::user::{
    FormatStat, GenreStat, LengthStat, ReleaseYearStat, ScoreStat, StaffStat, StartYearStat,
    StatBlock, StatusCount, StudioStat, TagStat, User, UserAvatar, UserStatistics, Viewer,
    VoiceActorStat,
};
pub use profile::{ME, Profile, ProfileEvent, ProfilePage, ProfileState};
pub use session::{
    Authorization, ExpiryNotice, Session, SessionEvent, SessionState, expiry_notice,
};
// The corner-panel vocabulary a view may name: the two feed stores, their
// lifecycle, and the domain types their panels read.
pub use activity::{
    ActivityEvent, ActivityFeed, ActivityFeedState, ActivityScope, MediaActivity,
    activity_interactions, activity_permalink,
};
pub use anilist::model::activity::UserSummary;
pub use anilist::model::ids::ActivityId;
pub use anilist::model::notify::{Notification, NotificationKind};
pub use notifications::{
    FeedState, NOTIFICATION_POLL, NotificationPrefs, Notifications, NotificationsEvent, POPUP_CAP,
    notification_action, notification_context, notification_heading, notification_summary,
};
// The Home page's trending shelf: the store and the lifecycle its section reads.
pub use trending::{Trending, TrendingState};
// The Search screen's results: the store, its lifecycle, its scopes and
// channels, and the query the title bar drives it with.
pub use search::{Search, SearchChannel, SearchScope, SearchState};
// The Explore page's shelves: the store, its bucket names and the lifecycle
// its sections read.
pub use explore::{ExploreShelf, Shelf, ShelfState};
// The Explore page's in-page search: the store and the kind its results
// answer for.
pub use explore_search::{ExploreKind, ExploreSearch};
// The Accounts pane's save store, and the options vocabulary it writes.
pub use account::{AccountEvent, AccountSettings};
pub use anilist::model::user::{ScoreFormat, UserOptionsPatch, UserTitleLanguage};
// Score display and the storage facts the Settings panes read.
pub use display::{display_title, title_language};
pub use score::{score_format, score_from_input, score_hint, score_label};
pub use storage_info::{
    CACHE_DB, STATE_DB, clear_image_cache, data_dir, dir_size, dir_size_async, file_size,
    image_cache_files, image_cache_root, size_label,
};
// The playback-tracker vocabulary a view may name: the store, its
// configuration and the recognition state the indicator reads.
pub use tracker::{
    CandidateSearch, DEFAULT_EPISODE_MINUTES, MPV_SOCKET_DEFAULT_FILE, MpvConfig, Sample,
    THRESHOLD_DEFAULT, THRESHOLD_MAX, THRESHOLD_MIN, THRESHOLD_STEP, TitleCandidate, Tracker,
    TrackerConfig, TrackerEvent, Tracking, Unmatched, default_socket_path,
};
// The start-page preference a signed-in session opens on, and the store the
// Settings pane's picker writes it through.
pub use start_page::{StartPage, StartPageStore};
// The font preference the Appearance pane's picker writes and the shell reads.
pub use fonts::{FontPrefs, FontStore};
// The persisted window appearance the Settings pane writes and the shell applies at launch.
pub use appearance::{
    AppearancePace, AppearancePrefs, AppearanceRounding, AppearanceRows, AppearanceStillness,
    AppearanceStore, AppearanceTheme, AppearanceTint,
};
// The system-tray vocabulary the app shell and the Settings pane read: the
// persisted "close to tray" preference and the now-playing label the tray's
// menu shares with the tracker chip.
pub use tray::{TraySetting, TraySettingStore, tracker_status_label};

/// Dependencies `state::init` needs, constructed once by the app before the
/// window opens.
pub struct StateDeps {
    pub io: Io,
    pub db: storage::Database,
    pub api: std::sync::Arc<anilist::AniList>,
    pub auth: anilist::auth::AuthFlow,
    pub tokens: std::sync::Arc<anilist::TokenVault>,
    /// The app's data directory: what the Storage pane reports (database and
    /// image-cache sizes) and where its clear-cache action empties.
    pub data_dir: std::path::PathBuf,
}

/// The registry: every Phase 1 entity reachable from one global.
pub struct AniListApp {
    pub io: Io,
    pub db: storage::Database,
    pub api: std::sync::Arc<anilist::AniList>,
    pub cache: std::sync::Arc<CacheBridge>,
    pub session: Entity<Session>,
    pub network: Entity<Network>,
    /// The signed-in user's collections: one [`Library`] per media kind, both
    /// built at start-up so a page's counts and filters are warm on arrival.
    pub anime: Entity<Library>,
    pub manga: Entity<Library>,
    /// The media details store behind every media page.
    pub media_details: Entity<MediaDetails>,
    /// The review store behind every review page.
    pub review_store: Entity<ReviewStore>,
    /// The playback tracker behind the workspace's indicator chip.
    pub tracker: Entity<Tracker>,
    /// The start page a signed-in session opens on, loaded from storage at
    /// start-up and written back by the Settings pane.
    pub start_page: Entity<StartPageStore>,
    /// The system tray's persisted preference: whether closing the window
    /// keeps the app running in the tray. Written back by the Settings pane.
    pub tray_settings: Entity<TraySettingStore>,
    /// The UI font family and custom font file preference, loaded from
    /// storage at start-up and written back by the Settings pane.
    pub fonts: Entity<FontStore>,
    /// The persisted window appearance, loaded synchronously at start-up so
    /// the first frame wears the saved theme.
    pub appearance: Entity<AppearanceStore>,
    /// The app's data directory, handed in at init (see [`StateDeps`]).
    pub data_dir: std::path::PathBuf,
}

impl Global for AniListApp {}

impl AniListApp {
    pub fn global(cx: &App) -> &Self {
        cx.global()
    }
}

/// Builds the entities, starts the restore and wires the recovery
/// subscription. Call once from the app closure, before the window opens.
pub fn init(cx: &mut App, deps: StateDeps) {
    cx.set_global(deps.io.clone());
    let cache = std::sync::Arc::new(CacheBridge::new(deps.db.clone(), deps.io.clone()));
    let session = cx.new(|cx| {
        Session::new(
            deps.io.clone(),
            deps.db.clone(),
            deps.api.clone(),
            deps.auth,
            deps.tokens,
            cache.clone(),
            cx,
        )
    });
    let network = cx.new(|cx| Network::new(cx));
    // A run that could not reach the API at startup (no cached viewer) is
    // tried again the moment anything reaches the network.
    session.update(cx, |_, cx| {
        cx.subscribe(&network, |this, _, _: &Reconnected, cx| {
            if matches!(this.state(), SessionState::Failed(_)) {
                this.restore(cx);
            }
        })
        .detach();
    });
    // The libraries ride on the session's events: signed in loads, signed
    // out tears down, a reconnect retries a failed load. One entity per
    // media kind, both loaded eagerly at sign-in so the pages' counts and
    // offline filters are ready when the listener reaches them.
    let anime = cx.new(|cx| {
        Library::new(
            deps.io.clone(),
            deps.api.clone(),
            session.clone(),
            network.clone(),
            anilist::MediaKind::Anime,
            cx,
        )
    });
    let manga = cx.new(|cx| {
        Library::new(
            deps.io.clone(),
            deps.api.clone(),
            session.clone(),
            network.clone(),
            anilist::MediaKind::Manga,
            cx,
        )
    });
    // The details store starts empty: a media page shows only when the shell
    // asks for its id.
    let media_details = cx.new(|cx| MediaDetails::new(deps.io.clone(), deps.api.clone(), cx));
    // The review store starts empty too: a review page shows only when the
    // shell asks for its id.
    let review_store = cx.new(|cx| ReviewStore::new(deps.io.clone(), deps.api.clone(), cx));
    // The tracker polls the user's players only while a session is signed in;
    // until then it answers "nothing playing". It saves through the anime
    // library entity only — desktop players play video.
    let tracker = cx.new(|cx| {
        Tracker::new(
            deps.io.clone(),
            deps.db.clone(),
            deps.api.clone(),
            session.clone(),
            anime.clone(),
            cx,
        )
    });
    // The start-page preference loads in the background, like the tracker's
    // configuration, so the sign-in landing reads a warm value.
    let start_page =
        cx.new(|cx| start_page::StartPageStore::new(deps.io.clone(), deps.db.clone(), cx));
    // The tray preference loads in the background, like the start page, so a
    // window closing soon after start-up reads a warm value.
    let tray_settings =
        cx.new(|cx| tray::TraySettingStore::new(deps.io.clone(), deps.db.clone(), cx));
    // The font preference loads in the background; a saved custom font file
    // is registered before the store publishes its family.
    let fonts = cx.new(|cx| fonts::FontStore::new(deps.io.clone(), deps.db.clone(), cx));
    // The appearance is read synchronously so the first frame starts in the
    // saved theme instead of flashing the default.
    let appearance =
        cx.new(|cx| appearance::AppearanceStore::new(deps.io.clone(), deps.db.clone(), cx));
    let data_dir = deps.data_dir.clone();
    cx.set_global(AniListApp {
        io: deps.io,
        db: deps.db,
        api: deps.api,
        cache,
        session,
        network,
        anime,
        manga,
        media_details,
        review_store,
        tracker,
        start_page,
        tray_settings,
        fonts,
        appearance,
        data_dir,
    });
    // The notifications store is built eagerly, not on the title bar's first
    // render, so its three-minute poll loop runs from start-up on.
    notifications::Notifications::global(cx);
}

/// Flattens a failed call's reason and tells [`Network`] about it, so one
/// screen's failure puts the whole app offline rather than only its own
/// page.
pub fn blamed(error: &ApiError, cx: &mut App) -> String {
    let reason = error.to_string();
    Network::failed(error, cx);
    reason
}

/// Tells [`Network`] about a failure a caller only logs. An outage is then
/// noticed at the first call that runs into it, rather than the first one
/// that happens to put its reason on a page.
pub fn noted(error: &ApiError, cx: &mut App) {
    Network::failed(error, cx);
}

/// Reports a network call's outcome to [`Network`] and turns its failure
/// into the reason a screen stores. A success is what puts the app back
/// online the moment one load gets through.
pub fn settled<T>(result: Result<T, ApiError>, cx: &mut App) -> Result<T, String> {
    match result {
        Ok(value) => {
            Network::reached(cx);
            Ok(value)
        }
        Err(error) => Err(blamed(&error, cx)),
    }
}
