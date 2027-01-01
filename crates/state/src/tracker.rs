//! The playback tracker: what foreground window is playing an anime right
//! now, which library entry its title belongs to, and when watching long
//! enough means the entry's progress should move on its own.
//!
//! The tracker reads the active window's title and owning app once every
//! couple of seconds, strips the player/browser/site labels around it, and
//! parses the work title, season and episode with Anitomy (the parser Taiga
//! uses, ported to Rust as `anitomy-ng`) before matching against the
//! **anime** library. There is no
//! playback position in a window title, so progress is time-based: while the
//! matched window stays in the foreground, watch time accumulates against
//! the episode's expected runtime (the media's `duration`, or
//! [`DEFAULT_EPISODE_MINUTES`] when the library carries none). Once the
//! watched share reaches the configured threshold, the episode the title
//! names is saved through the library's own save path — never decrementing,
//! never past the clamp, never twice for the same pair.
//!
//! Platform support lives in [`window`]: Win32 on Windows, and X11 plus the
//! wlroots `foreign-toplevel-management` Wayland protocol on Linux. Other
//! targets degrade to "no window detected" without failing the feature.
//!
//! When enabled, mpv is also polled over its JSON IPC socket first. mpv
//! supplies exact playback position, duration and pause state; when it is
//! not answering the foreground window probe takes over seamlessly.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anilist::error::ApiError;
use anilist::model::media::Media;
use anilist::model::paging::Page;
use anilist::{AniList, MediaOps, SearchQuery};
use gpui::{App, Context, Entity, EventEmitter, Task};
use serde::{Deserialize, Serialize};
use tracing as log;

use crate::AniListApp;
use crate::io::Io;
use crate::library::{EntryEdit, Library, MediaId, MediaListStatus};
use crate::library_filter::{MediaFormat, MediaStatus};
use crate::session::{Session, SessionState};

mod window;

/// How often the foreground window and mpv are polled.
const TICK: Duration = Duration::from_secs(2);

/// How long one mpv IPC exchange (connect + commands + replies) may take.
const MPV_TIMEOUT: Duration = Duration::from_millis(750);

/// The default mpv socket name: `mpvsocket`, the name the mpv community
/// standardised on for `--input-ipc-server`. mpv creates a socket only when
/// the user passes the option, so "no such file" means mpv is not running or
/// not configured.
pub const MPV_SOCKET_DEFAULT_FILE: &str = "mpvsocket";

/// The most watch time one tick may add, so a suspended machine or a blocked
/// probe never turns a long gap into minutes of credited watching.
const MAX_STEP: Duration = Duration::from_secs(8);

/// How long a matched session survives while another window is foreground.
/// Returning to the same episode within this window resumes the session;
/// after it, the session is forgotten.
const AWAY_GRACE: Duration = Duration::from_secs(300);

/// The watch-fraction bounds and step of the threshold stepper.
pub const THRESHOLD_MIN: u32 = 50;
pub const THRESHOLD_MAX: u32 = 95;
pub const THRESHOLD_STEP: u32 = 5;
/// The default watch fraction a title must reach before progress moves.
pub const THRESHOLD_DEFAULT: u32 = 85;

/// The fallback episode runtime, in minutes, when the matched library media
/// carries no `duration` field.
pub const DEFAULT_EPISODE_MINUTES: u32 = 24;

/// The storage key the tracker's configuration persists under, next to the
/// other `app_state` records.
const CONFIG_KEY: &str = "tracker.config";

/// The storage key the user's title → media mappings persist under.
const MAPPINGS_KEY: &str = "tracker.mappings";

/// The most candidates one unmatched-title search lists for the user.
const CANDIDATE_LIMIT: u32 = 5;

/// The default mpv endpoint: `mpvsocket` in the system temp dir on Unix, or
/// the equivalent named pipe on Windows.
#[cfg(not(target_os = "windows"))]
pub fn default_socket_path() -> String {
    std::env::temp_dir()
        .join(MPV_SOCKET_DEFAULT_FILE)
        .to_string_lossy()
        .into_owned()
}

/// Windows mpv connects through a named pipe; `--input-ipc-server` takes the
/// `\\.\pipe\...` path form there.
#[cfg(target_os = "windows")]
pub fn default_socket_path() -> String {
    format!(r"\\.\pipe\{MPV_SOCKET_DEFAULT_FILE}")
}

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// The per-player mpv settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MpvConfig {
    /// Whether mpv's JSON IPC socket is polled alongside window detection.
    pub enabled: bool,
    /// The IPC socket path (`--input-ipc-server`): a Unix socket on Unix and a
    /// named pipe (`\\.\pipe\...`) on Windows.
    pub socket_path: String,
}

impl Default for MpvConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            socket_path: default_socket_path(),
        }
    }
}

/// The tracker's configuration, all of it user opt-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackerConfig {
    /// The feature switch. Automatic progress writes never happen while this
    /// is off.
    pub enabled: bool,
    /// The watched share, as a percent between [`THRESHOLD_MIN`] and
    /// [`THRESHOLD_MAX`], a session must reach before its episode is saved.
    pub threshold: u32,
    /// Optional mpv socket source, polled before the foreground window.
    pub mpv: MpvConfig,
}

impl Default for TrackerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold: THRESHOLD_DEFAULT,
            mpv: MpvConfig::default(),
        }
    }
}

impl TrackerConfig {
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "version": 3,
            "enabled": self.enabled,
            "threshold": self.threshold,
            "mpv": {
                "enabled": self.mpv.enabled,
                "socketPath": self.mpv.socket_path,
            },
        })
    }

    /// Reads a persisted configuration back. The older v1 shape with
    /// `vlc`/`mpv` fields keeps the mpv socket settings while VLC is ignored;
    /// unknown or malformed parts fall back to the default field by field.
    fn from_json(value: &serde_json::Value) -> Self {
        let mut config = Self::default();
        let Some(object) = value.as_object() else {
            return config;
        };
        config.enabled = object
            .get("enabled")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(config.enabled);
        config.threshold = object
            .get("threshold")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .map(|value| value.clamp(THRESHOLD_MIN, THRESHOLD_MAX))
            .unwrap_or(config.threshold);
        if let Some(mpv) = object.get("mpv") {
            config.mpv.enabled = mpv
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(config.mpv.enabled);
            if let Some(path) = mpv.get("socketPath").and_then(serde_json::Value::as_str)
                && !path.is_empty()
            {
                config.mpv.socket_path = path.to_owned();
            }
        }
        config
    }
}

// ---------------------------------------------------------------------------
// What one poll found, and what the tracker holds
// ---------------------------------------------------------------------------

/// One playback sample, player-agnostic. `player` is the owning app's display
/// label (for the chip and tray) and `title` is the raw title the parser
/// works on. mpv also supplies exact playback position, duration and pause
/// state; window samples leave those `None` and use active foreground time.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    /// The app's display name: `"mpv"`, `"Chrome"`, `"Firefox"`, ...
    pub player: String,
    pub title: String,
    /// Playback position in seconds, when the source reports it (mpv).
    pub position: Option<f64>,
    /// Media duration in seconds, when the source reports it (mpv).
    pub duration: Option<f64>,
    /// Whether playback is active. Window detection is active whenever the
    /// matched window is in the foreground.
    pub playing: bool,
}

/// What the chip shows for the work being tracked right now. `None` on the
/// tracker means no matching foreground window.
#[derive(Clone, Debug, PartialEq)]
pub struct Tracking {
    pub player: String,
    /// The raw window title the work was recognised from.
    pub file_title: String,
    /// The matched entry's display title.
    pub series: Option<String>,
    /// The matched media's cover art, when known.
    pub cover: Option<String>,
    /// The matched media's release format.
    pub format: MediaFormat,
    /// The matched media's airing/publication status.
    pub media_status: MediaStatus,
    /// The matched media's release year, when known.
    pub year: Option<i32>,
    /// The episode parsed from the window title.
    pub episode: Option<u32>,
    /// The episode the title ends on (a range like `05-06` covers up to here).
    pub episode_end: Option<u32>,
    /// The matched entry.
    pub media_id: Option<MediaId>,
    /// The matched entry's status, for the editor's tab.
    pub status: MediaListStatus,
    /// Whether the mapped media has an entry in the anime library.
    pub in_library: bool,
    /// The entry's progress when the session was recognised or last saved.
    pub entry_progress: u32,
    /// The entry's known total, when the media carries one.
    pub entry_total: Option<u32>,
    /// The watched fraction this instant.
    pub fraction: f32,
    /// Whether the matched window is currently in the foreground.
    pub playing: bool,
    /// Active watch seconds accumulated for this episode.
    pub watched_seconds: f64,
    /// The expected episode runtime in seconds.
    pub episode_seconds: f64,
}

impl Tracking {
    /// The episode the title covers through: the range's end, or the single
    /// episode itself.
    pub fn covers_through(&self) -> Option<u32> {
        self.episode_end.or(self.episode)
    }

    /// The expected episode runtime in minutes, rounded for the popover.
    pub fn episode_minutes(&self) -> u32 {
        (self.episode_seconds / 60.).round().max(1.) as u32
    }
}

/// One AniList search result offered when the parsed title matches nothing
/// in the anime library. Selecting it stores a title mapping so the same
/// window title resolves automatically from then on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitleCandidate {
    pub media_id: MediaId,
    pub title: String,
    pub romaji: Option<String>,
    pub english: Option<String>,
    pub native: Option<String>,
    pub cover: Option<String>,
    pub episodes: Option<u32>,
    pub format: MediaFormat,
    pub media_status: MediaStatus,
    pub year: Option<i32>,
    /// Whether the result is already in the viewer's anime library.
    pub in_library: bool,
}

/// Lifecycle of the AniList fallback search for an unmatched title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CandidateSearch {
    Loading,
    Ready(Vec<TitleCandidate>),
    Failed(String),
}

/// A playing title the tracker parsed but could not match in the library or
/// saved mappings, together with the best AniList matches to choose from.
#[derive(Clone, Debug, PartialEq)]
pub struct Unmatched {
    /// The parsed work title (lowercased by the parser).
    pub title: String,
    pub season: Option<u32>,
    pub player: String,
    pub file_title: String,
    pub episode: Option<u32>,
    pub episode_end: Option<u32>,
    pub playing: bool,
    pub fraction: f32,
    pub watched_seconds: f64,
    pub episode_seconds: f64,
    pub search: CandidateSearch,
}

/// The title → media mapping persisted across runs, keyed by the normalised
/// parsed title (with its season, when the parser found one).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct TitleMapping {
    #[serde(rename = "mediaId")]
    media_id: MediaId,
    title: String,
    #[serde(default)]
    episodes: Option<u32>,
    #[serde(default)]
    cover: Option<String>,
    #[serde(default)]
    format: Option<MediaFormat>,
    #[serde(default)]
    media_status: Option<MediaStatus>,
    #[serde(default)]
    year: Option<i32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct MappingFile {
    version: u32,
    titles: HashMap<String, TitleMapping>,
}

/// The in-flight fallback state for a parsed title that matched nothing.
struct Pending {
    view: Unmatched,
    key: String,
    /// When the previous active tick was applied (or `None` while paused).
    last_active: Option<Instant>,
    /// The search text sent to AniList.
    query: String,
}

/// What the tracker tells its subscribers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackerEvent {
    /// An automatic progress save was handed to the library. `message` is the
    /// toast line ("Progress updated to 5 / 28", or without the total when the
    /// media carries none); the views layer owns the toast itself.
    ProgressSaved { id: MediaId, message: String },
}

// ---------------------------------------------------------------------------
// The entity
// ---------------------------------------------------------------------------

/// Polls the foreground window, keeps the current [`Tracking`], and saves
/// progress through the anime library when a session crosses the threshold.
pub struct Tracker {
    io: Io,
    db: storage::Database,
    api: Arc<AniList>,
    session: Entity<Session>,
    anime: Entity<Library>,
    config: TrackerConfig,
    /// The user's persisted title → media mappings.
    mappings: HashMap<String, TitleMapping>,
    /// What the foreground window is playing, as last parsed and matched.
    /// `None` while no matching window is active or tracking is off.
    current: Option<Tracking>,
    /// A parsed title that matched nothing yet, awaiting the user's pick from
    /// the AniList search results.
    pending: Option<Pending>,
    /// Generation guard for fallback searches; bumped whenever the pending
    /// title changes or is cleared, so a superseded reply never applies.
    search_generation: u64,
    /// The fallback search in flight; replacing it cancels the previous one.
    search_task: Option<Task<()>>,
    /// When the previous active tick was applied, so watch time accumulates
    /// only while the matched window stays in the foreground.
    last_active: Option<Instant>,
    /// When the matched window first left the foreground, so an away trip
    /// past [`AWAY_GRACE`] forgets the session.
    away_since: Option<Instant>,
    /// The last (entry, episode) pair an auto-save was issued for. Reset when
    /// the session changes, so the same episode is never written twice.
    applied: Option<(MediaId, u32)>,
    /// Whether the session is signed in, mirrored at each tick so the views
    /// can hide the chip without their own session read.
    signed_in: bool,
    /// The poll; replacing it cancels the previous one.
    task: Option<Task<()>>,
}

impl EventEmitter<TrackerEvent> for Tracker {}

impl Tracker {
    /// Builds the tracker, loads its persisted configuration in the
    /// background, and starts the tick loop. Polling itself only runs while
    /// the session is signed in and the feature is enabled.
    pub(crate) fn new(
        io: Io,
        db: storage::Database,
        api: Arc<AniList>,
        session: Entity<Session>,
        anime: Entity<Library>,
        cx: &mut Context<Self>,
    ) -> Self {
        let load = io.spawn_blocking({
            let db = db.clone();
            move || db.state().kv_get(CONFIG_KEY)
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(text))) = load.await {
                let config = serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .map(|value| TrackerConfig::from_json(&value))
                    .filter(|config| *config != TrackerConfig::default());
                if let Some(config) = config {
                    this.update(cx, |this, cx| this.set_config(config, cx)).ok();
                }
            }
        })
        .detach();

        // Load the saved title mappings in the background, the configuration's
        // pattern. Any mapping chosen before the load lands wins on merge.
        let mappings_load = io.spawn_blocking({
            let db = db.clone();
            move || db.state().kv_get(MAPPINGS_KEY)
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(text))) = mappings_load.await {
                let mappings = serde_json::from_str::<MappingFile>(&text)
                    .map(|file| file.titles)
                    .unwrap_or_default();
                if !mappings.is_empty() {
                    this.update(cx, |this, cx| {
                        let mut changed = false;
                        for (key, mapping) in mappings {
                            if let std::collections::hash_map::Entry::Vacant(slot) =
                                this.mappings.entry(key)
                            {
                                slot.insert(mapping);
                                changed = true;
                            }
                        }
                        if changed {
                            cx.notify();
                        }
                    })
                    .ok();
                }
            }
        })
        .detach();

        // The tick loop: one poll attempt every [`TICK`], delayed through the
        // io runtime so the wait is real time even on a test executor. The
        // loop dies with the entity.
        let tick_io = io.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let _ = tick_io.sleep(TICK).await;
                if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            io,
            db,
            api,
            session,
            anime,
            config: TrackerConfig::default(),
            mappings: HashMap::new(),
            current: None,
            pending: None,
            search_generation: 0,
            search_task: None,
            last_active: None,
            away_since: None,
            applied: None,
            signed_in: false,
            task: None,
        }
    }

    /// The tracker entity of the running app.
    pub fn global(cx: &App) -> Entity<Self> {
        AniListApp::global(cx).tracker.clone()
    }

    // ---------------------------------------------------------------- config

    /// The configuration in force.
    pub fn config(&self) -> &TrackerConfig {
        &self.config
    }

    /// Whether tracking is on and the session is signed in — the only state
    /// the chip shows itself under.
    pub fn is_active(&self) -> bool {
        self.config.enabled && self.signed_in
    }

    /// What is being tracked right now, if anything.
    pub fn current(&self) -> Option<&Tracking> {
        self.current.as_ref()
    }

    /// The parsed title awaiting the user's choice of an AniList match.
    pub fn unmatched(&self) -> Option<&Unmatched> {
        self.pending.as_ref().map(|pending| &pending.view)
    }

    /// Replaces the configuration and persists it. Toggling the feature
    /// clears the recognition state, so a re-enabled tracker never keeps a
    /// stale session or a stale once-per-pair guard.
    pub fn set_config(&mut self, config: TrackerConfig, cx: &mut Context<Self>) {
        if self.config == config {
            return;
        }
        let feature_toggled = self.config.enabled != config.enabled;
        let mpv_toggled = self.config.mpv != config.mpv;
        self.config = config;
        if feature_toggled || mpv_toggled {
            self.reset_file();
        }
        cx.notify();

        let db = self.db.clone();
        let body = self.config.to_json().to_string();
        // Dropping the handle detaches the write; a failure is logged inside.
        drop(self.io.spawn_blocking(move || {
            if let Err(error) = db.state().kv_set(CONFIG_KEY, &body) {
                log::warn!(%error, "persisting the tracker configuration failed");
            }
        }));
    }

    /// Steps the threshold by `steps * [`THRESHOLD_STEP`]`, clamped, in place.
    pub fn step_threshold(&mut self, steps: i32, cx: &mut Context<Self>) {
        let current = i32::try_from(self.config.threshold).unwrap_or(THRESHOLD_DEFAULT as i32);
        let next = (current + steps * THRESHOLD_STEP as i32)
            .clamp(THRESHOLD_MIN as i32, THRESHOLD_MAX as i32) as u32;
        if next != self.config.threshold {
            let mut config = self.config.clone();
            config.threshold = next;
            self.set_config(config, cx);
        }
    }

    /// Drops the recognition state: the chip goes idle and the once-per-pair
    /// guard forgets, so a later window can be written again.
    fn reset_file(&mut self) {
        self.current = None;
        self.pending = None;
        self.search_task = None;
        self.search_generation = self.search_generation.wrapping_add(1);
        self.last_active = None;
        self.away_since = None;
        self.applied = None;
    }

    /// Clears the unmatched-title search state and invalidates any reply in
    /// flight. Notifies only when there was something to clear.
    fn clear_pending(&mut self, cx: &mut Context<Self>) {
        if self.pending.take().is_some() || self.search_task.take().is_some() {
            self.search_generation = self.search_generation.wrapping_add(1);
            cx.notify();
        }
    }

    // ------------------------------------------------------------------ tick

    /// One tick: without a signed-in session or with the feature off, the
    /// tracker goes idle; otherwise the foreground window is probed on the
    /// blocking pool and the answer is applied on this thread.
    fn tick(&mut self, cx: &mut Context<Self>) {
        let signed_in = matches!(self.session.read(cx).state(), SessionState::SignedIn(_));
        if signed_in != self.signed_in {
            self.signed_in = signed_in;
            // The state the chip reads changed; a sign-out also stops the
            // tracking in flight.
            self.reset_file();
            cx.notify();
        }
        if !self.config.enabled || !signed_in {
            return;
        }
        let io = self.io.clone();
        let mpv = self.config.mpv.clone();
        self.task = Some(self.io.load(
            poll(io, mpv),
            |this, result, cx| this.apply(result, cx),
            cx,
        ));
    }

    /// Applies one poll's answer. Probe failures are "no window", never a
    /// failure state; the title is parsed and matched on every active tick so
    /// a title that changes mid-episode still resolves to the same session.
    fn apply(&mut self, result: anyhow::Result<Option<Sample>>, cx: &mut Context<Self>) {
        let sample = match result {
            Ok(sample) => sample,
            Err(error) => {
                log::debug!(%error, "the tracker window probe did not finish");
                None
            }
        };
        let now = Instant::now();
        let Some(sample) = sample else {
            self.clear_pending(cx);
            self.mark_inactive(now, cx);
            return;
        };
        let Some(parsed) =
            parse::parse_window_title(&sample.title).filter(|parsed| !parsed.title.is_empty())
        else {
            self.clear_pending(cx);
            self.mark_inactive(now, cx);
            return;
        };
        if let Some(tracking) = self.recognize(&sample, &parsed, cx) {
            self.clear_pending(cx);
            self.apply_tracking(sample, tracking, now, cx);
            return;
        }
        self.mark_inactive(now, cx);
        self.update_unmatched(sample, parsed, now, cx);
    }

    /// Applies one recognized session to the tracked state, accumulating
    /// watch time or taking mpv's exact position and duration.
    fn apply_tracking(
        &mut self,
        sample: Sample,
        tracking: Tracking,
        now: Instant,
        cx: &mut Context<Self>,
    ) {
        // mpv reports exact position and duration; window detection supplies
        // only foreground title, so its watch time accumulates per tick.
        let timed = match (sample.position, sample.duration) {
            (Some(position), Some(duration)) if duration > 0. => Some((position.max(0.), duration)),
            _ => None,
        };
        let same_session = self.current.as_ref().is_some_and(|current| {
            current.media_id == tracking.media_id
                && current.episode == tracking.episode
                && current.episode_end == tracking.episode_end
        });
        if same_session {
            let delta = if timed.is_none() && sample.playing {
                self.last_active
                    .map(|last| now.saturating_duration_since(last).min(MAX_STEP))
                    .unwrap_or(Duration::ZERO)
            } else {
                Duration::ZERO
            };
            if let Some(current) = self.current.as_mut() {
                current.player = sample.player.clone();
                current.file_title = sample.title.clone();
                current.playing = sample.playing;
                if let Some((position, duration)) = timed {
                    current.episode_seconds = duration;
                    current.watched_seconds = position.min(duration);
                    current.fraction = (position / duration).clamp(0., 1.) as f32;
                } else if sample.playing {
                    current.watched_seconds = (current.watched_seconds + delta.as_secs_f64())
                        .min(current.episode_seconds.max(1.));
                    current.fraction = (current.watched_seconds / current.episode_seconds.max(1.))
                        .clamp(0., 1.) as f32;
                }
            }
        } else {
            let mut fresh = tracking;
            fresh.playing = sample.playing;
            if let Some((position, duration)) = timed {
                fresh.episode_seconds = duration;
                fresh.watched_seconds = position.min(duration);
                fresh.fraction = (position / duration).clamp(0., 1.) as f32;
            } else {
                fresh.watched_seconds = 0.;
                fresh.fraction = 0.;
            }
            self.current = Some(fresh);
            self.applied = None;
        }
        self.away_since = None;
        self.last_active = match sample.playing {
            true => Some(now),
            false => None,
        };
        self.maybe_save(cx);
        cx.notify();
    }

    /// Records a parsed title that matched nothing and starts the AniList
    /// fallback search when it is new. Repeated ticks on the same title only
    /// update its playback time and pause state.
    fn update_unmatched(
        &mut self,
        sample: Sample,
        parsed: parse::Parsed,
        now: Instant,
        cx: &mut Context<Self>,
    ) {
        let key = mapping_key(&parsed);
        let timed = match (sample.position, sample.duration) {
            (Some(position), Some(duration)) if duration > 0. => Some((position.max(0.), duration)),
            _ => None,
        };
        let same = self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.key == key);
        if same {
            let delta = if timed.is_none() && sample.playing {
                self.pending
                    .as_ref()
                    .and_then(|pending| pending.last_active)
                    .map(|last| now.saturating_duration_since(last).min(MAX_STEP))
                    .unwrap_or(Duration::ZERO)
            } else {
                Duration::ZERO
            };
            if let Some(pending) = self.pending.as_mut() {
                pending.view.player = sample.player;
                pending.view.file_title = sample.title;
                pending.view.playing = sample.playing;
                if let Some((position, duration)) = timed {
                    pending.view.episode_seconds = duration;
                    pending.view.watched_seconds = position.min(duration);
                    pending.view.fraction = (position / duration).clamp(0., 1.) as f32;
                } else if sample.playing {
                    pending.view.watched_seconds = (pending.view.watched_seconds
                        + delta.as_secs_f64())
                    .min(pending.view.episode_seconds.max(1.));
                    pending.view.fraction = (pending.view.watched_seconds
                        / pending.view.episode_seconds.max(1.))
                    .clamp(0., 1.) as f32;
                }
                pending.last_active = match sample.playing {
                    true => Some(now),
                    false => None,
                };
            }
        } else {
            let episode_seconds = f64::from(DEFAULT_EPISODE_MINUTES) * 60.;
            let (watched_seconds, fraction) = match timed {
                Some((position, duration)) => (
                    position.min(duration),
                    (position / duration).clamp(0., 1.) as f32,
                ),
                None => (0., 0.),
            };
            let episode_seconds = timed
                .map(|(_, duration)| duration)
                .unwrap_or(episode_seconds);
            let query = parsed.title.clone();
            self.pending = Some(Pending {
                view: Unmatched {
                    title: parsed.title.clone(),
                    season: parsed.season,
                    player: sample.player,
                    file_title: sample.title,
                    episode: Some(parsed.episode),
                    episode_end: parsed.episode_end,
                    playing: sample.playing,
                    fraction,
                    watched_seconds,
                    episode_seconds,
                    search: CandidateSearch::Loading,
                },
                key: key.clone(),
                last_active: match sample.playing {
                    true => Some(now),
                    false => None,
                },
                query,
            });
            self.start_search(key, cx);
        }
        cx.notify();
    }

    /// Starts (or retries) the AniList search for the pending parsed title.
    fn start_search(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(query) = self.pending.as_ref().map(|pending| pending.query.clone()) else {
            return;
        };
        self.search_generation = self.search_generation.wrapping_add(1);
        let generation = self.search_generation;
        let api = self.api.clone();
        if let Some(pending) = self.pending.as_mut() {
            pending.view.search = CandidateSearch::Loading;
        }
        self.search_task = Some(self.io.load(
            async move {
                Ok::<_, anyhow::Error>(
                    api.search(
                        SearchQuery {
                            text: query,
                            kind: Some(anilist::MediaKind::Anime),
                        },
                        Page::new(1, CANDIDATE_LIMIT),
                    )
                    .await,
                )
            },
            move |this, result, cx| this.apply_search(generation, key, result, cx),
            cx,
        ));
        cx.notify();
    }

    /// Retries the fallback search after it failed.
    pub fn retry_search(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.pending.as_ref().map(|pending| pending.key.clone()) else {
            return;
        };
        self.search_task = None;
        self.start_search(key, cx);
    }

    fn apply_search(
        &mut self,
        generation: u64,
        key: String,
        result: anyhow::Result<Result<anilist::model::paging::Paged<Vec<Media>>, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.search_generation {
            return;
        }
        let matches_pending = self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.key == key);
        if !matches_pending {
            return;
        }
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        let search = match outcome {
            Ok(page) => {
                let library = self.anime.read(cx);
                let candidates = page
                    .items
                    .iter()
                    .map(|media| {
                        let in_library = library.entry(media.id).is_some();
                        candidate_from_media(media, in_library)
                    })
                    .collect();
                CandidateSearch::Ready(candidates)
            }
            Err(error) => {
                crate::noted(&error, cx);
                CandidateSearch::Failed(error.to_string())
            }
        };
        if let Some(pending) = self.pending.as_mut() {
            pending.view.search = search;
        }
        self.search_task = None;
        cx.notify();
    }

    /// Stores the user's chosen match for the pending title mapping and
    /// starts tracking that media immediately. The mapping persists under the
    /// normalised parsed title so future polls resolve without another search.
    pub fn select_candidate(&mut self, media_id: MediaId, cx: &mut Context<Self>) {
        let Some(pending) = self.pending.as_ref() else {
            return;
        };
        let CandidateSearch::Ready(candidates) = &pending.view.search else {
            return;
        };
        let Some(candidate) = candidates
            .iter()
            .find(|candidate| candidate.media_id == media_id)
            .cloned()
        else {
            return;
        };
        let key = pending.key.clone();
        let mapping = TitleMapping {
            media_id,
            title: candidate.title.clone(),
            episodes: candidate.episodes,
            cover: candidate.cover.clone(),
            format: Some(candidate.format),
            media_status: Some(candidate.media_status),
            year: candidate.year,
        };
        self.mappings.insert(key, mapping);
        self.persist_mappings();

        let pending = self.pending.take();
        self.search_task = None;
        self.search_generation = self.search_generation.wrapping_add(1);
        let Some(pending) = pending else {
            return;
        };
        let view = pending.view;
        let entry = self.anime.read(cx).entry(media_id).cloned();
        let status = entry
            .as_ref()
            .map(|entry| entry.status)
            .unwrap_or(MediaListStatus::Unknown);
        let entry_progress = entry.as_ref().map(|entry| entry.progress).unwrap_or(0);
        let entry_total = entry
            .as_ref()
            .and_then(|entry| entry.media.as_ref().and_then(|media| media.episodes))
            .or(candidate.episodes);
        let cover = entry
            .as_ref()
            .and_then(|entry| entry.media.as_ref())
            .and_then(|media| media.cover_url())
            .map(str::to_owned)
            .or_else(|| candidate.cover.clone());
        let media = entry.as_ref().and_then(|entry| entry.media.as_ref());
        let tracking = Tracking {
            player: view.player,
            file_title: view.file_title,
            series: Some(candidate.title),
            cover,
            format: media
                .and_then(|media| media.format)
                .unwrap_or(candidate.format),
            media_status: media
                .and_then(|media| media.status)
                .unwrap_or(candidate.media_status),
            year: media.and_then(|media| media.season_year).or(candidate.year),
            episode: view.episode,
            episode_end: view.episode_end,
            media_id: Some(media_id),
            status,
            in_library: entry.is_some(),
            entry_progress,
            entry_total,
            fraction: view.fraction,
            playing: view.playing,
            watched_seconds: view.watched_seconds,
            episode_seconds: view.episode_seconds,
        };
        self.current = Some(tracking);
        self.applied = None;
        self.away_since = None;
        self.last_active = pending.last_active;
        self.maybe_save(cx);
        cx.notify();
    }

    /// Writes the current title mapping table to `app_state`.
    fn persist_mappings(&self) {
        let db = self.db.clone();
        let body = MappingFile {
            version: 1,
            titles: self.mappings.clone(),
        };
        let body = match serde_json::to_string(&body) {
            Ok(body) => body,
            Err(error) => {
                log::warn!(%error, "serialising tracker mappings failed");
                return;
            }
        };
        drop(self.io.spawn_blocking(move || {
            if let Err(error) = db.state().kv_set(MAPPINGS_KEY, &body) {
                log::warn!(%error, "persisting tracker mappings failed");
            }
        }));
    }

    /// Pauses the current session when the foreground window is not a
    /// matching work: no time accrues, and after [`AWAY_GRACE`] the session
    /// is forgotten.
    fn mark_inactive(&mut self, now: Instant, cx: &mut Context<Self>) {
        self.last_active = None;
        let was_playing = match self.current.as_mut() {
            Some(current) => {
                let was = current.playing;
                current.playing = false;
                was
            }
            None => {
                self.away_since = None;
                return;
            }
        };
        let forget = match self.away_since {
            Some(since) => now.saturating_duration_since(since) >= AWAY_GRACE,
            None => {
                self.away_since = Some(now);
                false
            }
        };
        if forget {
            self.current = None;
            self.applied = None;
            self.away_since = None;
        }
        if was_playing || forget {
            cx.notify();
        }
    }

    /// Resolves a parsed title against the user's saved mappings first, then
    /// the anime library's romaji, English, native, preferred titles and
    /// synonyms. A title that matches neither is left to the fallback search.
    fn recognize(&self, sample: &Sample, parsed: &parse::Parsed, cx: &App) -> Option<Tracking> {
        let library = self.anime.read(cx);
        let episode_seconds = f64::from(DEFAULT_EPISODE_MINUTES) * 60.;
        if let Some(mapping) = self.mappings.get(&mapping_key(parsed)) {
            let entry = library.entry(mapping.media_id);
            let series = entry
                .and_then(|entry| entry.media.as_ref())
                .and_then(|media| media.display_title())
                .map(str::to_owned)
                .or_else(|| Some(mapping.title.clone()));
            let cover = entry
                .and_then(|entry| entry.media.as_ref())
                .and_then(|media| media.cover_url())
                .map(str::to_owned)
                .or_else(|| mapping.cover.clone());
            let media = entry.and_then(|entry| entry.media.as_ref());
            return Some(Tracking {
                player: sample.player.clone(),
                file_title: sample.title.clone(),
                series,
                cover,
                format: media
                    .and_then(|media| media.format)
                    .or(mapping.format)
                    .unwrap_or(MediaFormat::Unknown),
                media_status: media
                    .and_then(|media| media.status)
                    .or(mapping.media_status)
                    .unwrap_or(MediaStatus::Unknown),
                year: media.and_then(|media| media.season_year).or(mapping.year),
                episode: Some(parsed.episode),
                episode_end: parsed.episode_end,
                media_id: Some(mapping.media_id),
                status: entry
                    .map(|entry| entry.status)
                    .unwrap_or(MediaListStatus::Unknown),
                in_library: entry.is_some(),
                entry_progress: entry.map(|entry| entry.progress).unwrap_or(0),
                entry_total: entry
                    .and_then(|entry| entry.media.as_ref().and_then(|media| media.episodes))
                    .or(mapping.episodes),
                fraction: 0.,
                playing: true,
                watched_seconds: 0.,
                episode_seconds,
            });
        }
        let count = library.len(None);
        let entries = (0..count).filter_map(|index| library.entry_at(None, index));
        let matched = find_match(&parsed.title, entries)?;
        let media_id = matched.media_id;
        let series = matched
            .media
            .as_ref()
            .and_then(|media| media.display_title())
            .map(str::to_owned);
        let cover = matched
            .media
            .as_ref()
            .and_then(|media| media.cover_url())
            .map(str::to_owned);
        let media = matched.media.as_ref();
        Some(Tracking {
            player: sample.player.clone(),
            file_title: sample.title.clone(),
            series,
            cover,
            format: media
                .and_then(|media| media.format)
                .unwrap_or(MediaFormat::Unknown),
            media_status: media
                .and_then(|media| media.status)
                .unwrap_or(MediaStatus::Unknown),
            year: media.and_then(|media| media.season_year),
            episode: Some(parsed.episode),
            episode_end: parsed.episode_end,
            media_id: Some(media_id),
            status: matched.status,
            in_library: true,
            entry_progress: matched.progress,
            entry_total: matched.media.as_ref().and_then(|media| media.episodes),
            fraction: 0.,
            playing: true,
            watched_seconds: 0.,
            episode_seconds,
        })
    }

    /// The threshold rule: while the session covers up to episode `M` and
    /// the watched share reaches the threshold, the entry's progress is saved
    /// as `M` — clamped to the known total, never decremented, never twice
    /// for the same (entry, episode) pair.
    fn maybe_save(&mut self, cx: &mut Context<Self>) {
        let Some(tracking) = self.current.clone() else {
            return;
        };
        let Some(media_id) = tracking.media_id else {
            return;
        };
        let Some(episode_end) = tracking.covers_through() else {
            return;
        };
        if episode_end == 0 || !tracking.playing {
            return;
        }
        if (tracking.fraction * 100.).floor() < self.config.threshold as f32 {
            return;
        }
        // The clamp and the guard are read from the entry as it stands now,
        // not from the cached recognition: a save the user made by hand in
        // between is honoured.
        let (entry_progress, entry_total, pending) = {
            let library = self.anime.read(cx);
            let Some(entry) = library.entry(media_id) else {
                return;
            };
            let total = entry.media.as_ref().and_then(|media| media.episodes);
            (entry.progress, total, library.saving(media_id))
        };
        let target = match entry_total {
            Some(total) => episode_end.min(total),
            None => episode_end,
        };
        if entry_progress >= target {
            // Already at or past what the window covers: nothing to write.
            return;
        }
        if pending || self.applied == Some((media_id, target)) {
            // A save is in flight, or this pair was written already.
            return;
        }
        let edit = {
            let library = self.anime.read(cx);
            let Some(entry) = library.entry(media_id) else {
                return;
            };
            let mut edit = EntryEdit::of(entry);
            edit.progress = Some(target);
            edit
        };
        self.anime
            .update(cx, |library, cx| library.save_entry(media_id, edit, cx));
        self.applied = Some((media_id, target));
        if let Some(current) = self.current.as_mut() {
            current.entry_progress = target;
        }
        let message = match tracking.entry_total {
            Some(total) => format!("Progress updated to {target} / {total}"),
            None => format!("Progress updated to {target}"),
        };
        cx.emit(TrackerEvent::ProgressSaved {
            id: media_id,
            message,
        });
    }
}

/// Polls mpv over its IPC socket when enabled, then falls back to the
/// foreground window. Every poller folds its own failures into `None`/the
/// next source, so a player being off is never a tracking error.
async fn poll(io: Io, mpv: MpvConfig) -> anyhow::Result<Option<Sample>> {
    if mpv.enabled {
        match mpv_sample(&mpv.socket_path).await {
            Ok(Some(sample)) => return Ok(Some(sample)),
            Ok(None) => {}
            Err(error) => log::debug!(%error, "mpv poll failed"),
        }
    }
    let window = io
        .spawn_blocking(window::foreground_window)
        .await
        .map_err(|error| anyhow::anyhow!("the window probe did not finish: {error}"))?;
    Ok(window.map(|window| Sample {
        player: app_label(&window.app),
        title: window.title,
        position: None,
        duration: None,
        playing: true,
    }))
}

// ---------------------------------------------------------------------------
// mpv: JSON IPC over a Unix socket or a Windows named pipe
// ---------------------------------------------------------------------------

/// The properties one tick asks for, in request order.
const MPV_PROPERTIES: [&str; 5] = ["media-title", "filename", "time-pos", "duration", "pause"];

/// One mpv IPC exchange: connect, ask the properties, collect the replies
/// until all are answered or the budget runs out, close. A fresh connection
/// per tick keeps reconnect handling trivial.
#[cfg(any(unix, windows))]
async fn mpv_sample(socket_path: &str) -> anyhow::Result<Option<Sample>> {
    let Some(stream) = connect_mpv(socket_path).await? else {
        return Ok(None);
    };
    query_mpv(stream).await
}

/// Opens a fresh connection to mpv's Unix IPC socket. A missing socket or one
/// nobody is listening on (a stale file left when mpv exited) is simply "mpv
/// is not running", not a tracking error.
#[cfg(unix)]
async fn connect_mpv(socket_path: &str) -> anyhow::Result<Option<tokio::net::UnixStream>> {
    match tokio::time::timeout(MPV_TIMEOUT, tokio::net::UnixStream::connect(socket_path)).await {
        Ok(Ok(stream)) => Ok(Some(stream)),
        Ok(Err(error))
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(None)
        }
        Ok(Err(error)) => Err(anyhow::anyhow!("mpv socket: {error}")),
        Err(_) => Err(anyhow::anyhow!("connecting to mpv timed out")),
    }
}

/// Windows mpv listens on a named pipe (`\\.\pipe\...`), opened in
/// non-blocking mode like the Unix socket. A missing pipe means mpv is not
/// running; a busy one is retried until the budget runs out.
#[cfg(windows)]
async fn connect_mpv(
    socket_path: &str,
) -> anyhow::Result<Option<tokio::net::windows::named_pipe::NamedPipeClient>> {
    use std::time::Instant;

    use tokio::net::windows::named_pipe::ClientOptions;

    let deadline = Instant::now() + MPV_TIMEOUT;
    loop {
        match ClientOptions::new().open(socket_path) {
            Ok(client) => return Ok(Some(client)),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                ) =>
            {
                return Ok(None);
            }
            Err(error) if error.raw_os_error() == Some(231) && Instant::now() < deadline => {
                // ERROR_PIPE_BUSY: mpv has a pipe but all instances are busy.
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(error) => return Err(anyhow::anyhow!("mpv pipe: {error}")),
        }
    }
}

/// Sends the property queries over `stream` and parses mpv's replies.
#[cfg(any(unix, windows))]
async fn query_mpv<S>(mut stream: S) -> anyhow::Result<Option<Sample>>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use std::collections::HashMap;
    use std::time::Instant;

    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

    let mut commands = String::new();
    for (index, property) in MPV_PROPERTIES.iter().enumerate() {
        commands.push_str(&format!(
            "{{\"command\":[\"get_property\",\"{property}\"],\"request_id\":{}}}\n",
            index + 1
        ));
    }
    tokio::time::timeout(MPV_TIMEOUT, stream.write_all(commands.as_bytes()))
        .await
        .map_err(|_| anyhow::anyhow!("writing to mpv timed out"))?
        .map_err(|error| anyhow::anyhow!("mpv write: {error}"))?;

    let mut reader = BufReader::new(stream);
    let deadline = Instant::now() + MPV_TIMEOUT;
    let mut answers: HashMap<u64, serde_json::Value> = HashMap::new();
    let mut line = String::new();
    while answers.len() < MPV_PROPERTIES.len() && Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        let read = tokio::time::timeout(left, reader.read_line(&mut line)).await;
        let read = match read {
            Ok(read) => read,
            Err(_) => break, // the budget ran out with answers still missing
        };
        match read {
            Ok(0) => break, // mpv closed the connection
            Ok(_) => {}
            Err(error) => return Err(anyhow::anyhow!("mpv read: {error}")),
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim_end()) {
            // Event lines carry no request_id and are ignored.
            if let Some(id) = value.get("request_id").and_then(serde_json::Value::as_u64) {
                answers.insert(id, value);
            }
        }
        line.clear();
    }

    // A successful `media-title` (or its `filename` fallback) is the sign a
    // file is loaded at all; without it mpv answers "not running".
    let title = answer_text(&answers, 1).or_else(|| answer_text(&answers, 2));
    let Some(title) = title.filter(|title| !title.is_empty()) else {
        return Ok(None);
    };
    let Some(position) = answer_number(&answers, 3) else {
        return Ok(None);
    };
    let Some(duration) = answer_number(&answers, 4).filter(|duration| *duration > 0.) else {
        return Ok(None);
    };
    let pause = answers
        .get(&5)
        .and_then(|value| value.get("data"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    Ok(Some(Sample {
        player: "mpv".to_owned(),
        title,
        position: Some(position),
        duration: Some(duration),
        playing: !pause,
    }))
}

/// The `data` of one reply when its `error` is `"success"` and the value is a
/// string.
#[cfg(any(unix, windows))]
fn answer_text(
    answers: &std::collections::HashMap<u64, serde_json::Value>,
    id: u64,
) -> Option<String> {
    let value = answers.get(&id)?;
    if value.get("error").and_then(serde_json::Value::as_str) != Some("success") {
        return None;
    }
    value
        .get("data")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// The `data` of one reply when its `error` is `"success"` and the value is a
/// finite number.
#[cfg(any(unix, windows))]
fn answer_number(
    answers: &std::collections::HashMap<u64, serde_json::Value>,
    id: u64,
) -> Option<f64> {
    let value = answers.get(&id)?;
    if value.get("error").and_then(serde_json::Value::as_str) != Some("success") {
        return None;
    }
    value
        .get("data")
        .and_then(serde_json::Value::as_f64)
        .filter(|number| number.is_finite())
}

/// On platforms without named pipes or Unix sockets mpv never answers.
#[cfg(not(any(unix, windows)))]
async fn mpv_sample(_socket_path: &str) -> anyhow::Result<Option<Sample>> {
    Ok(None)
}

/// A tidy display label for the owning process or app id.
fn app_label(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let known = if lower.contains("firefox") {
        Some("Firefox")
    } else if lower.contains("chromium") {
        Some("Chromium")
    } else if lower.contains("chrome") {
        Some("Chrome")
    } else if lower.contains("msedge") || lower.contains("microsoft edge") {
        Some("Edge")
    } else if lower.contains("brave") {
        Some("Brave")
    } else if lower.contains("opera") {
        Some("Opera")
    } else if lower.contains("vivaldi") {
        Some("Vivaldi")
    } else if lower.contains("mpv") {
        Some("mpv")
    } else if lower == "vlc" || lower.contains("vlc media") {
        Some("VLC")
    } else if lower.contains("potplayer") {
        Some("PotPlayer")
    } else if lower.contains("mpc-hc") {
        Some("MPC-HC")
    } else if lower.contains("mpc-be") {
        Some("MPC-BE")
    } else if lower.contains("celluloid") {
        Some("Celluloid")
    } else if lower.contains("haruna") {
        Some("Haruna")
    } else if lower.contains("smplayer") {
        Some("SMPlayer")
    } else if lower.contains("kodi") {
        Some("Kodi")
    } else {
        None
    };
    match known {
        Some(label) => label.to_owned(),
        None => match trimmed.is_empty() {
            true => "Unknown app".to_owned(),
            false => trimmed.to_owned(),
        },
    }
}

// ---------------------------------------------------------------------------
// Matching the parsed title against the library
// ---------------------------------------------------------------------------

/// The first entry whose romaji, english, native or preferred title matches
/// `file` confidently: a normalised equality, or a token-wise containment
/// whose remainder is noise (or a long-enough single word). The entries come
/// from the library's own indexed accessors, so the borrow stays inside the
/// entity's read.
fn find_match<'a>(
    file: &str,
    mut entries: impl Iterator<Item = &'a crate::library::MediaListEntry>,
) -> Option<&'a crate::library::MediaListEntry> {
    let file = parse::normalize(file);
    if file.is_empty() {
        return None;
    }
    let file_tokens: Vec<&str> = file.split_whitespace().collect();
    entries.find(|entry| {
        let Some(media) = entry.media.as_ref() else {
            return false;
        };
        [
            media.title.romaji.as_deref(),
            media.title.english.as_deref(),
            media.title.native.as_deref(),
            media.title.user_preferred.as_deref(),
        ]
        .into_iter()
        .flatten()
        .chain(media.synonyms.iter().map(String::as_str))
        .any(|title| title_matches(&file, &file_tokens, title))
    })
}

/// The key a parsed title maps under: its normalised title, plus the season
/// when the parser found one so different seasons can map independently.
fn mapping_key(parsed: &parse::Parsed) -> String {
    let title = parse::normalize(&parsed.title);
    match parsed.season {
        Some(season) => format!("{title}#s{season}"),
        None => title,
    }
}

/// Builds a candidate row from one AniList search result.
fn candidate_from_media(media: &Media, in_library: bool) -> TitleCandidate {
    let title = media.display_title().unwrap_or("Unknown title").to_owned();
    let alternate = |value: &Option<String>| value.clone().filter(|value| value != &title);
    TitleCandidate {
        media_id: media.id,
        romaji: alternate(&media.title.romaji),
        english: alternate(&media.title.english),
        native: alternate(&media.title.native),
        title,
        cover: media
            .cover_image
            .extra_large
            .clone()
            .or_else(|| media.cover_image.large.clone())
            .or_else(|| media.cover_image.medium.clone()),
        episodes: media.episodes,
        format: media.format,
        media_status: media.status,
        year: media.season_year,
        in_library,
    }
}

/// The match rule for one candidate title against the parsed file title.
fn title_matches(file: &str, file_tokens: &[&str], title: &str) -> bool {
    let title = parse::normalize(title);
    if title.is_empty() {
        return false;
    }
    if title == file {
        return true;
    }
    let title_tokens: Vec<&str> = title.split_whitespace().collect();
    // Either direction of token-wise prefix/suffix containment, as long as the
    // inner side is long enough to be a real name. The leftover must be noise —
    // or, when the inner side is one word of five characters or more, at most
    // two short tokens of any make-up: "Sousou no" before "Frieren", or
    // "S2" after it, cannot disqualify a full series name.
    let long_enough = |tokens: &[&str]| {
        tokens
            .iter()
            .map(|token| token.chars().count())
            .sum::<usize>()
            >= 4
    };
    (long_enough(&title_tokens) && contains_with_noise(file_tokens, &title_tokens))
        || (long_enough(file_tokens) && contains_with_noise(&title_tokens, file_tokens))
}

/// Whether `outer` contains `inner` as a token-wise prefix or suffix, and
/// everything left over is noise — or small enough beside a single long word.
fn contains_with_noise<'a>(outer: &[&'a str], inner: &[&'a str]) -> bool {
    if inner.is_empty() || inner.len() >= outer.len() {
        return false;
    }
    let starts = outer.starts_with(inner);
    let ends = outer.ends_with(inner);
    if !starts && !ends {
        return false;
    }
    let remainder = if starts {
        &outer[inner.len()..]
    } else {
        &outer[..outer.len() - inner.len()]
    };
    let all_noise = remainder.iter().all(|token| parse::is_noise_word(token));
    let short_remainder = remainder.len() <= 2 && inner.len() == 1 && inner[0].chars().count() >= 5;
    all_noise || short_remainder
}

// ---------------------------------------------------------------------------
// Window/file-title parsing
// ---------------------------------------------------------------------------

/// A file name or window title parsed into its series title and episode span.
///
/// The work title, season and episode(s) come from Anitomy — the parser
/// Taiga uses, via its pure-Rust port `anitomy-ng`. Window titles are first
/// stripped of the player/browser/site labels around the work's name, then
/// handed to Anitomy exactly like a filename.
pub mod parse {
    use anitomy_ng::{Element, ElementKind, Options};

    /// A parsed title: the cleaned series title, an optional season from the
    /// title or path, and the episode span the input covers.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Parsed {
        pub title: String,
        pub season: Option<u32>,
        pub episode: u32,
        /// The last episode of a range (`Title 05-06` covers up to 6); `None`
        /// for a single-episode input.
        pub episode_end: Option<u32>,
    }

    /// Tokens stripped from a parsed title, and the words a containment
    /// remainder may consist of without disqualifying the match. Deliberately
    /// short and additive-only: these are release tags and grammatical
    /// connectors, never words a real series title needs.
    const NOISE: [&str; 29] = [
        // release tags
        "batch",
        "remux",
        "proper",
        "repack",
        "uncensored",
        "censored",
        "dual",
        "audio",
        "subbed",
        "dubbed",
        "dub",
        "sub",
        "raw",
        // sources and codecs
        "bluray",
        "blu",
        "bd",
        "web",
        "webdl",
        "webrip",
        "hdtv",
        "bdrip",
        "x264",
        "x265",
        "h264",
        "h265",
        "hevc",
        "avc",
        "aac",
        "flac",
    ];

    /// Words a containment remainder may still contain.
    const NOISE_WORDS: [&str; 16] = [
        "the", "a", "an", "of", "no", "wa", "ga", "wo", "ni", "de", "season", "specials", "ova",
        "oad", "ona", "part",
    ];

    /// Resolutions a title may carry as a release tag.
    const RESOLUTIONS: [&str; 8] = [
        "360p", "480p", "540p", "720p", "1080p", "1440p", "2160p", "4320p",
    ];

    /// Whether a whole lowercased token is a release tag a title never needs:
    /// source/codec words, resolutions, versions (`v2`), volume tags and
    /// 8+-character hex hashes. Deliberately additive-only — a token that is
    /// not on the list is kept, so a title never loses a word it needs.
    pub fn is_noise_token(token: &str) -> bool {
        let token = token.trim_matches(|c: char| matches!(c, '-' | '_' | '.' | ','));
        if token.is_empty() {
            return true;
        }
        if token.len() >= 8 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return true; // a hash
        }
        if let Some(rest) = token.strip_prefix('v')
            && !rest.is_empty()
            && rest.bytes().all(|b| b.is_ascii_digit())
        {
            return true; // a version tag, "v2"
        }
        if let Some(rest) = token.strip_prefix("vol")
            && !rest.is_empty()
            && rest.bytes().all(|b| b.is_ascii_digit())
        {
            return true; // a volume tag
        }
        NOISE.contains(&token) || RESOLUTIONS.contains(&token)
    }

    /// Whether a lowercased token may remain in a containment remainder.
    pub fn is_noise_word(token: &str) -> bool {
        token.bytes().all(|b| b.is_ascii_digit())
            || is_noise_token(token)
            || NOISE_WORDS.contains(&token)
    }

    /// Reads Anitomy's elements into the tracker's parsed shape: the first
    /// title, the first season, and the episode range when Anitomy emitted a
    /// second episode element for a range like `05-06` or `ep. 1-5`.
    fn parsed_from(elements: &[Element]) -> Option<Parsed> {
        let title = elements
            .iter()
            .find(|element| element.kind == ElementKind::Title)
            .map(|element| element.value.trim())
            .filter(|title| !title.is_empty())?
            .to_lowercase();
        let mut episodes = elements
            .iter()
            .filter(|element| element.kind == ElementKind::Episode)
            .filter_map(|element| element.value.trim().parse::<u32>().ok())
            .filter(|episode| *episode > 0);
        let episode = episodes.next()?;
        let episode_end = episodes.find(|end| *end > episode);
        let season = elements
            .iter()
            .find(|element| element.kind == ElementKind::Season)
            .and_then(|element| element.value.trim().parse::<u32>().ok())
            .filter(|season| *season > 0);
        Some(Parsed {
            title,
            season,
            episode,
            episode_end,
        })
    }

    /// Parses a file path (a player's `path`/`filename`/title) with Anitomy's
    /// path-aware entry point. `None` when no title or episode is found.
    pub fn parse_path(path: &str) -> Option<Parsed> {
        let elements = anitomy_ng::parse_path(path, Options::default());
        parsed_from(&elements)
    }

    /// App, browser and site labels that window titles carry around the
    /// work's name. Matched case-insensitively against a whole title segment.
    const WINDOW_LABELS: [&str; 46] = [
        "mpv",
        "mpv player",
        "vlc",
        "vlc media player",
        "mpc-hc",
        "mpc-hc64",
        "mpc-be",
        "mpc-be64",
        "potplayer",
        "potplayer mini",
        "kodi",
        "iina",
        "celluloid",
        "haruna",
        "smplayer",
        "totem",
        "videos",
        "mplayer",
        "google chrome",
        "chrome",
        "chromium",
        "mozilla firefox",
        "firefox",
        "microsoft edge",
        "edge",
        "brave",
        "brave browser",
        "opera",
        "vivaldi",
        "safari",
        "yandex browser",
        "crunchyroll",
        "netflix",
        "youtube",
        "hulu",
        "disney+",
        "disney plus",
        "hidive",
        "funimation",
        "prime video",
        "amazon prime video",
        "aniwatch",
        "zoro",
        "9anime",
        "gogoanime",
        "animepahe",
    ];

    /// Splits a window title on the separators browsers and players put
    /// around their own names, keeping every other segment intact.
    fn window_segments(title: &str) -> Vec<&str> {
        const SEPARATORS: [&str; 8] = [" - ", " — ", " – ", " | ", " |", "| ", " • ", " · "];
        let mut segments = Vec::new();
        let mut rest = title;
        while !rest.is_empty() {
            let mut best: Option<(usize, usize)> = None;
            for separator in SEPARATORS {
                if let Some(at) = rest.find(separator)
                    && best.is_none_or(|(best, _)| at < best)
                {
                    best = Some((at, separator.len()));
                }
            }
            // A bare `|` separator too, for titles without spaces around it.
            if let Some(at) = rest.find('|')
                && best.is_none_or(|(best, _)| at < best)
            {
                best = Some((at, 1));
            }
            match best {
                Some((at, len)) => {
                    segments.push(&rest[..at]);
                    rest = &rest[at + len..];
                }
                None => {
                    segments.push(rest);
                    break;
                }
            }
        }
        segments
    }

    /// Whether a whole window-title segment is just an app, browser or site
    /// label rather than part of the work's title.
    fn is_window_label(segment: &str) -> bool {
        let lower = segment.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return true;
        }
        WINDOW_LABELS.contains(&lower.as_str())
            || lower.ends_with(" - google chrome")
            || lower.ends_with(" - mozilla firefox")
            || lower.ends_with(" - microsoft edge")
    }

    /// Strips the punctuation and filler words a site puts before the work's
    /// name in a page title, e.g. `Watch Frieren Episode 12 — Crunchyroll`.
    fn clean_window_title(title: &str) -> String {
        let kept: Vec<&str> = window_segments(title)
            .into_iter()
            .map(str::trim)
            .filter(|segment| !is_window_label(segment))
            .collect();
        let mut text = kept.join(" - ");
        loop {
            let lower = text.to_ascii_lowercase();
            let stripped = ["watch anime online ", "watch anime ", "watch ", "stream "]
                .into_iter()
                .find(|prefix| lower.starts_with(prefix));
            match stripped {
                Some(prefix) => text = text[prefix.len()..].trim_start().to_owned(),
                None => break,
            }
        }
        text
    }

    /// Parses a foreground window title with Anitomy after stripping the
    /// player/browser/site labels around the work's name (`- mpv`,
    /// `- Google Chrome`, `- Crunchyroll`, leading `Watch `).
    pub fn parse_window_title(title: &str) -> Option<Parsed> {
        let cleaned = clean_window_title(title);
        if cleaned.is_empty() {
            return None;
        }
        parse_path(&cleaned)
    }

    /// Folds a title down for matching: lowercase, every punctuation or
    /// bracket character becomes a space, whitespace collapsed. Kept
    /// deliberately blunt — it is honest about what it does and cheap to
    /// reason about; see the pass report for what it does not handle.
    pub fn normalize(title: &str) -> String {
        let mut out = String::with_capacity(title.len());
        let mut last_space = false;
        for c in title.chars() {
            if c.is_alphanumeric() {
                out.extend(c.to_lowercase());
                last_space = false;
            } else if !last_space {
                out.push(' ');
                last_space = true;
            }
        }
        out.trim().to_owned()
    }
}
