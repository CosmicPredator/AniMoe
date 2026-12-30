//! The playback tracker: what a desktop player is playing right now, which
//! library entry that file belongs to, and when watching far enough means the
//! entry's progress should move on its own.
//!
//! Two players are polled, each behind the user's explicit opt-in (the whole
//! feature is `enabled: false` until they turn it on):
//!
//! - **mpv** over its JSON IPC socket (`--input-ipc-server`): newline-delimited
//!   JSON request/reply on a Unix domain socket. The tracker polls
//!   `get_property` for `media-title`, `filename`, `time-pos`, `duration` and
//!   `pause` on a fresh connection per tick; property names follow the mpv
//!   manual's JSON IPC section (<https://mpv.io/manual/master/#json-ipc>).
//!   A persistent `observe_property` stream would fit a dedicated event pump,
//!   not a 2-second tick with reconnects, so polling per tick was chosen
//!   (recorded in the pass report).
//! - **VLC** over its Lua HTTP interface: a plain authenticated GET of
//!   `http://127.0.0.1:{port}/requests/status.xml`, whose `<state>`, `<time>`,
//!   `<length>`, `<position>` and the meta `filename` leaf carry everything the
//!   tracker needs. The GET goes through [`anilist::AniList::get_text`], the
//!   client's one non-AniList escape hatch over the shared transport — `state`
//!   still never sees reqwest.
//!
//! A file name is parsed into (series, episode) by [`parse`], matched against
//! the **anime** library only (desktop players play video; the manga entity is
//! irrelevant here), and a watched fraction at or past the threshold saves the
//! episode the file ends on through the library's own save path — never
//! decrementing, never past the clamp, never twice for the same pair.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use gpui::{App, Context, Entity, EventEmitter, Task};
use tracing as log;

use anilist::transport::HttpRequest;

use crate::AniListApp;
use crate::io::Io;
use crate::library::{EntryEdit, Library, MediaId, MediaListStatus};
use crate::session::{Session, SessionState};

/// How often the enabled players are polled. A long tick keeps the socket and
/// HTTP chatter negligible and still lands a save within seconds of the
/// threshold.
const TICK: Duration = Duration::from_secs(2);

/// The watch-fraction bounds and step of the threshold stepper.
pub const THRESHOLD_MIN: u32 = 50;
pub const THRESHOLD_MAX: u32 = 95;
pub const THRESHOLD_STEP: u32 = 5;
/// The default watch fraction a file must reach before progress moves.
pub const THRESHOLD_DEFAULT: u32 = 85;

/// The default mpv socket name: `mpvsocket`, the name the mpv community has
/// standardised on for `--input-ipc-server`. mpv creates a socket only when
/// the user passes the option, so "no such file" simply means mpv is not
/// running (or not configured).
pub const MPV_SOCKET_DEFAULT_FILE: &str = "mpvsocket";

/// VLC's Lua HTTP interface default port.
pub const VLC_PORT_DEFAULT: u16 = 8080;

/// How long one mpv IPC exchange (connect + commands + replies) may take.
const MPV_TIMEOUT: Duration = Duration::from_millis(750);

/// The storage key the tracker's configuration persists under, next to the
/// other `app_state` records.
const CONFIG_KEY: &str = "tracker.config";

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// The per-player VLC settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VlcConfig {
    pub enabled: bool,
    pub port: u16,
    /// The Lua HTTP interface password (basic auth with an empty user).
    pub password: String,
}

/// The per-player mpv settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MpvConfig {
    pub enabled: bool,
    /// The IPC socket path (`--input-ipc-server`): a Unix socket on Unix and a
    /// named pipe (`\\.\pipe\...`) on Windows.
    pub socket_path: String,
}

/// The tracker's configuration, all of it user opt-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackerConfig {
    /// The feature switch. Automatic progress writes never happen while this
    /// is off, whatever the per-player switches say.
    pub enabled: bool,
    pub vlc: VlcConfig,
    pub mpv: MpvConfig,
    /// The watched fraction, as a percent between [`THRESHOLD_MIN`] and
    /// [`THRESHOLD_MAX`], a file must reach before its episode is saved.
    pub threshold: u32,
}

impl Default for TrackerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            vlc: VlcConfig {
                enabled: false,
                port: VLC_PORT_DEFAULT,
                password: String::new(),
            },
            mpv: MpvConfig {
                enabled: false,
                socket_path: default_socket_path(),
            },
            threshold: THRESHOLD_DEFAULT,
        }
    }
}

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

impl TrackerConfig {
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "version": 1,
            "enabled": self.enabled,
            "vlc": {
                "enabled": self.vlc.enabled,
                "port": self.vlc.port,
                "password": self.vlc.password,
            },
            "mpv": {
                "enabled": self.mpv.enabled,
                "socketPath": self.mpv.socket_path,
            },
            "threshold": self.threshold,
        })
    }

    /// Reads a persisted configuration back. Unknown or malformed parts fall
    /// back to their defaults field by field, so an older saved shape never
    /// wedges the tracker.
    fn from_json(value: &serde_json::Value) -> Self {
        let mut config = Self::default();
        let object = match value.as_object() {
            Some(object) => object,
            None => return config,
        };
        config.enabled = object
            .get("enabled")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(config.enabled);
        if let Some(vlc) = object.get("vlc") {
            config.vlc.enabled = vlc
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(config.vlc.enabled);
            config.vlc.port = vlc
                .get("port")
                .and_then(serde_json::Value::as_u64)
                .and_then(|port| u16::try_from(port).ok())
                .unwrap_or(config.vlc.port);
            if let Some(password) = vlc.get("password").and_then(serde_json::Value::as_str) {
                config.vlc.password = password.to_owned();
            }
        }
        if let Some(mpv) = object.get("mpv") {
            config.mpv.enabled = mpv
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(config.mpv.enabled);
            if let Some(path) = mpv.get("socketPath").and_then(serde_json::Value::as_str) {
                config.mpv.socket_path = path.to_owned();
            }
        }
        config.threshold = object
            .get("threshold")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .map(|value| value.clamp(THRESHOLD_MIN, THRESHOLD_MAX))
            .unwrap_or(config.threshold);
        config
    }
}

// ---------------------------------------------------------------------------
// What one poll found, and what the tracker holds
// ---------------------------------------------------------------------------

/// A player's answer, player-agnostic. `title` is the raw title the player
/// reports (`media-title` for mpv, the meta `filename` for VLC) — the parser
/// works on exactly that.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    /// The player's display name: `"mpv"` or `"VLC"`.
    pub player: &'static str,
    pub title: String,
    /// Playback position, seconds.
    pub position: f64,
    /// File duration, seconds (always > 0 when present).
    pub duration: f64,
    /// Whether the player is actively playing (not paused).
    pub playing: bool,
}

impl Sample {
    /// The watched fraction, clamped into `0.0..=1.0`.
    fn fraction(&self) -> f32 {
        if self.duration <= 0. {
            return 0.;
        }
        (self.position / self.duration).clamp(0., 1.) as f32
    }
}

/// What the chip shows for the file being tracked right now. `None` on the
/// tracker means no enabled player answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Tracking {
    pub player: &'static str,
    /// The raw player title the file was recognised from.
    pub file_title: String,
    /// The matched entry's display title; `None` — shown as "Unknown series"
    /// — when nothing in the library matched confidently.
    pub series: Option<String>,
    /// The episode the file starts on, as parsed from the file name.
    pub episode: Option<u32>,
    /// The episode the file ends on (a range like `05-06` covers up to here).
    pub episode_end: Option<u32>,
    /// The matched entry; `None` unless `series` is.
    pub media_id: Option<MediaId>,
    /// The matched entry's status, for the editor's tab.
    pub status: MediaListStatus,
    /// The entry's progress when the file was recognised.
    pub entry_progress: u32,
    /// The entry's known total, when the media carries one.
    pub entry_total: Option<u32>,
    /// The watched fraction this instant.
    pub fraction: f32,
    pub playing: bool,
}

impl Tracking {
    /// The episode the file covers through: the range's end, or the single
    /// episode itself.
    pub fn covers_through(&self) -> Option<u32> {
        self.episode_end.or(self.episode)
    }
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

/// Polls the enabled players, keeps the current [`Tracking`], and saves
/// progress through the anime library when a file crosses the threshold.
pub struct Tracker {
    io: Io,
    db: storage::Database,
    api: Arc<anilist::AniList>,
    session: Entity<Session>,
    anime: Entity<Library>,
    config: TrackerConfig,
    /// What the current file is, as last parsed and matched. `None` while no
    /// player responds or tracking is off.
    current: Option<Tracking>,
    /// The player+title the `current` parse was built from, so parsing and
    /// matching only run when the file changes.
    parsed_for: Option<String>,
    /// The last (entry, episode) pair an auto-save was issued for. Reset when
    /// the file changes, so the same episode is never written twice.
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
        api: Arc<anilist::AniList>,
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
            current: None,
            parsed_for: None,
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

    /// Replaces the configuration and persists it. Toggling the feature (or
    /// the players) clears the recognition state, so a re-enabled tracker
    /// never keeps a stale file or a stale once-per-pair guard.
    pub fn set_config(&mut self, config: TrackerConfig, cx: &mut Context<Self>) {
        if self.config == config {
            return;
        }
        let feature_toggled = self.config.enabled != config.enabled;
        let players_toggled = self.config.vlc.enabled != config.vlc.enabled
            || self.config.mpv.enabled != config.mpv.enabled;
        self.config = config;
        if feature_toggled || players_toggled {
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
    /// guard forgets, so a changed file can be written again.
    fn reset_file(&mut self) {
        self.current = None;
        self.parsed_for = None;
        self.applied = None;
    }

    // ------------------------------------------------------------------ tick

    /// One tick: without a signed-in session or with the feature off, the
    /// tracker goes idle; otherwise the players are polled on the io runtime
    /// and the answer is applied on this thread.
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
        let api = self.api.clone();
        let config = self.config.clone();
        self.task = Some(self.io.load(
            poll(config, api),
            |this, result, cx| this.apply(result, cx),
            cx,
        ));
    }

    /// Applies one poll's answer. Connection failures are "the player is not
    /// running", never a failure state; the file is parsed and matched only
    /// when it changed.
    fn apply(&mut self, result: anyhow::Result<Option<Sample>>, cx: &mut Context<Self>) {
        let sample = match result {
            Ok(sample) => sample,
            Err(error) => {
                // The tokio work itself failed (it should not: every poller
                // folds its own errors into `None`), but the tick still ends
                // idle rather than wedged.
                log::debug!(%error, "the tracker poll did not finish");
                None
            }
        };
        let Some(sample) = sample else {
            if self.current.take().is_some() {
                self.reset_file();
                cx.notify();
            }
            return;
        };

        let key = sample_key(&sample);
        if self.parsed_for.as_deref() != Some(key.as_str()) {
            // A different file: re-parse, re-match, forget the last write.
            self.parsed_for = Some(key);
            self.applied = None;
            self.current = Some(self.recognize(&sample, cx));
        } else if let Some(tracking) = self.current.as_mut() {
            tracking.fraction = sample.fraction();
            tracking.playing = sample.playing;
        }

        self.maybe_save(cx);
        cx.notify();
    }

    /// Parses the sample's title and matches it against the anime library.
    fn recognize(&self, sample: &Sample, cx: &App) -> Tracking {
        let parsed = parse::parse_path(&sample.title);
        let library = self.anime.read(cx);
        // Every entry in the entity's sort, through its indexed accessors —
        // the anime library only; desktop players play video.
        let matched = parsed.as_ref().and_then(|parsed| {
            if parsed.title.is_empty() {
                return None;
            }
            let count = library.len(None);
            let entries = (0..count).filter_map(|index| library.entry_at(None, index));
            find_match(&parsed.title, entries)
        });
        Tracking {
            player: sample.player,
            file_title: sample.title.clone(),
            series: matched
                .and_then(|entry| entry.media.as_ref())
                .and_then(|media| media.display_title())
                .map(str::to_owned),
            episode: parsed.as_ref().map(|parsed| parsed.episode),
            episode_end: parsed.as_ref().and_then(|parsed| parsed.episode_end),
            media_id: matched.map(|entry| entry.media_id),
            status: matched.map_or(MediaListStatus::Current, |entry| entry.status),
            entry_progress: matched.map_or(0, |entry| entry.progress),
            entry_total: matched
                .and_then(|entry| entry.media.as_ref())
                .and_then(|media| media.episodes),
            fraction: sample.fraction(),
            playing: sample.playing,
        }
    }

    /// The threshold rule: while the file covers up to episode `M` and the
    /// watched fraction is at or past the threshold, the entry's progress is
    /// saved as `M` — clamped to the known total, never decremented, never
    /// twice for the same (entry, episode) pair.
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
            // Already at or past what the file covers: nothing to write; the
            // popover says "already at {progress}".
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

/// The key a file is recognised under: one player's title. Parsing and
/// matching only re-run when the key changes.
fn sample_key(sample: &Sample) -> String {
    format!("{}\u{1}{title}", sample.player, title = sample.title)
}

/// Polls the enabled players in priority order and answers the first one
/// that reports a file. Every poller folds its own failures into `None`, so
/// a player being off is "not running", not an error.
async fn poll(config: TrackerConfig, api: Arc<anilist::AniList>) -> anyhow::Result<Option<Sample>> {
    if config.mpv.enabled {
        match mpv_sample(&config.mpv.socket_path).await {
            Ok(sample) => return Ok(sample),
            Err(error) => log::debug!(%error, "mpv poll failed"),
        }
    }
    if config.vlc.enabled {
        match vlc_sample(&api, &config.vlc).await {
            Ok(sample) => return Ok(sample),
            Err(error) => log::debug!(%error, "VLC poll failed"),
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// mpv: JSON IPC over a Unix socket or a Windows named pipe
// ---------------------------------------------------------------------------

/// The properties one tick asks for, in request order.
const MPV_PROPERTIES: [&str; 5] = ["media-title", "filename", "time-pos", "duration", "pause"];

/// One mpv IPC exchange: connect, ask the five properties, collect the
/// replies until all are answered or the budget runs out, close. A fresh
/// connection per tick keeps reconnect handling trivial; a persistent
/// `observe_property` stream is the alternative and needs its own pump.
#[cfg(any(unix, windows))]
async fn mpv_sample(socket_path: &str) -> anyhow::Result<Option<Sample>> {
    let stream = connect_mpv(socket_path).await?;
    query_mpv(stream).await
}

/// Opens a fresh connection to mpv's IPC endpoint.
#[cfg(unix)]
async fn connect_mpv(socket_path: &str) -> anyhow::Result<tokio::net::UnixStream> {
    tokio::time::timeout(MPV_TIMEOUT, tokio::net::UnixStream::connect(socket_path))
        .await
        .map_err(|_| anyhow::anyhow!("connecting to mpv timed out"))?
        .map_err(|error| anyhow::anyhow!("mpv socket: {error}"))
}

/// Windows mpv listens on a named pipe (`\\.\pipe\...`), opened in
/// non-blocking mode like the Unix socket.
#[cfg(windows)]
async fn connect_mpv(
    socket_path: &str,
) -> anyhow::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    use std::time::{Duration, Instant};

    use tokio::net::windows::named_pipe::ClientOptions;

    let deadline = Instant::now() + MPV_TIMEOUT;
    loop {
        match ClientOptions::new().open(socket_path) {
            Ok(client) => return Ok(client),
            Err(error) if error.raw_os_error() == Some(231) && Instant::now() < deadline => {
                // ERROR_PIPE_BUSY: mpv has a pipe but all instances are busy.
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(error) => return Err(anyhow::anyhow!("mpv pipe: {error}")),
        }
    }
}

/// Sends the five property queries over `stream` and parses mpv's replies.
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
        player: "mpv",
        title,
        position,
        duration,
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
/// number (finite).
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

// ---------------------------------------------------------------------------
// VLC: the Lua HTTP interface's status.xml
// ---------------------------------------------------------------------------

/// One authenticated GET of `status.xml`. VLC's Lua HTTP interface uses basic
/// auth with an empty user name and the password set under Main Interfaces →
/// Lua (or `--http-password`).
async fn vlc_sample(api: &anilist::AniList, vlc: &VlcConfig) -> anyhow::Result<Option<Sample>> {
    let encoded = base64::engine::general_purpose::STANDARD.encode(format!(":{}", vlc.password));
    let request = HttpRequest {
        url: format!("http://127.0.0.1:{}/requests/status.xml", vlc.port),
        headers: vec![("Authorization".to_owned(), format!("Basic {encoded}"))],
        body: Vec::new(),
    };
    let body = api
        .get_text(request)
        .await
        .map_err(|error| anyhow::anyhow!("VLC status.xml: {error}"))?;
    Ok(parse::parse_vlc_status(&body))
}

// ---------------------------------------------------------------------------
// Matching the parsed title against the library
// ---------------------------------------------------------------------------

/// The first entry whose romaji, english or native title matches `file`
/// confidently: a normalised equality, or a token-wise containment whose
/// remainder is noise (or a long-enough single word). The entries come from
/// the library's own indexed accessors, so the borrow stays inside the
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
        .any(|title| title_matches(&file, &file_tokens, title))
    })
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
// File-name parsing
// ---------------------------------------------------------------------------

/// A file name parsed into its series title and episode span.
pub mod parse {
    /// A parsed file name: the cleaned series title, an optional season from
    /// the folder path, and the episode span the file covers.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Parsed {
        pub title: String,
        pub season: Option<u32>,
        pub episode: u32,
        /// The last episode of a range (`Title 05-06` covers up to 6); `None`
        /// for a single-episode file.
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

    /// Parses a file path (a player's `path`/`filename`/title) into
    /// [`Parsed`]. `None` when no episode marker is found at all.
    ///
    /// Shapes covered: `[Group] Title - 05 [1080p][Dual Audio].mkv`,
    /// `Title S01E05`, `Title Episode 5`, `Title 05`, `[Group] Title E05 v2`,
    /// `Title 05-06`, and a `Season 2` (or `S02`) folder above the file.
    pub fn parse_path(path: &str) -> Option<Parsed> {
        let mut parts = path
            .split(['/', '\\'])
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>();
        let file = parts.pop()?;
        // The season may be named by any folder above the file; the closest
        // one wins.
        let mut season = None;
        for folder in &parts {
            if let Some(number) = season_of(folder) {
                season = Some(number);
            }
        }

        let stem = strip_extension(file);
        let stem = strip_brackets(stem);
        let marker = find_marker(&stem)?;
        let title = clean_title(&stem[..marker.start]);
        Some(Parsed {
            title,
            season,
            episode: marker.episode,
            episode_end: marker.episode_end,
        })
    }

    /// The season number a folder name carries, if it is one.
    fn season_of(folder: &str) -> Option<u32> {
        let folder = folder.trim().to_lowercase();
        let stripped = folder
            .strip_prefix("season ")
            .or_else(|| folder.strip_prefix("season"))
            .unwrap_or(&folder);
        let stripped = stripped.strip_prefix('s').unwrap_or(stripped);
        let number = stripped.trim();
        if !number.is_empty() && number.len() <= 4 && number.bytes().all(|b| b.is_ascii_digit()) {
            number.parse().ok().filter(|n: &u32| *n > 0)
        } else {
            None
        }
    }

    /// Strips a short final extension (`.mkv`, `.mp4`), when the stem keeps
    /// something meaningful.
    fn strip_extension(file: &str) -> &str {
        match file.rfind('.') {
            Some(at) if matches!(file.len() - at - 1, 1..=5) => &file[..at],
            _ => file,
        }
    }

    /// Removes `[...]`, `(...)` and `{...}` groups — fan groups, release tags
    /// and hashes live in them — replacing each with a space. An unmatched
    /// closer is just a separator.
    fn strip_brackets(stem: &str) -> String {
        let mut out = String::with_capacity(stem.len());
        let mut depth = [0usize; 3];
        for c in stem.chars() {
            match c {
                '[' | '(' | '{' => {
                    let slot = match c {
                        '[' => 0,
                        '(' => 1,
                        _ => 2,
                    };
                    depth[slot] += 1;
                    out.push(' ');
                }
                ']' | ')' | '}' => {
                    let slot = match c {
                        ']' => 0,
                        ')' => 1,
                        _ => 2,
                    };
                    depth[slot] = depth[slot].saturating_sub(1);
                    out.push(' ');
                }
                _ => {
                    if depth.iter().all(|d| *d == 0) {
                        out.push(c);
                    }
                }
            }
        }
        out
    }

    /// Where the episode marker starts in the stem, and what it says.
    struct Marker {
        start: usize,
        episode: u32,
        episode_end: Option<u32>,
    }

    /// Finds the episode marker in the debracketed stem, highest-priority
    /// shape first: `S01E05`, `Episode 5` / `Ep 5`, standalone `E05`, then a
    /// trailing number (single or range). The range `N-M` is accepted wherever
    /// the episode number was.
    fn find_marker(stem: &str) -> Option<Marker> {
        let lower = stem.to_lowercase();
        let bytes = lower.as_bytes();
        let digits_at = |at: usize| -> Option<(u32, usize)> {
            let mut end = at;
            while end < bytes.len() && bytes[end].is_ascii_digit() && end - at < 4 {
                end += 1;
            }
            if end == at {
                return None;
            }
            let number: u32 = lower[at..end].parse().ok()?;
            Some((number, end))
        };
        let version_after = |end: usize| -> usize {
            // An immediate "v2" belongs to the episode, not the title.
            let mut end = end;
            if lower[end..].starts_with('v')
                && end + 1 < bytes.len()
                && bytes[end + 1].is_ascii_digit()
            {
                end += 2;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
            }
            end
        };
        // After an episode number: an optional separator, an `e`/dash/tilde and
        // a second number — the range tail.
        let range_after = |end: usize| -> (usize, Option<u32>) {
            let at = version_after(end);
            let gap = lower[at..]
                .find(|c: char| !matches!(c, ' ' | '.' | '_' | '-'))
                .unwrap_or(lower.len() - at);
            let at = at + gap;
            if at >= bytes.len() {
                return (end, None);
            }
            let joined = matches!(bytes[at], b'e' | b'-' | b'~');
            if joined {
                let at = at + 1;
                let gap = lower[at..]
                    .find(|c: char| !matches!(c, ' ' | '.'))
                    .unwrap_or(lower.len() - at);
                let at = at + gap;
                if let Some((number, end2)) = digits_at(at) {
                    return (version_after(end2), Some(number));
                }
            }
            (version_after(end), None)
        };

        let boundary_before = |at: usize| at == 0 || !bytes[at - 1].is_ascii_alphanumeric();

        // S01E05 (and S01E05-06).
        for (at, c) in lower.char_indices() {
            if c != 's' || !boundary_before(at) {
                continue;
            }
            let Some((season, after)) = digits_at(at + 1) else {
                continue;
            };
            let gap = lower[after..]
                .find(|c: char| !matches!(c, ' ' | '.' | '_' | '-'))
                .unwrap_or(lower.len() - after);
            let e_at = after + gap;
            if e_at < bytes.len()
                && bytes[e_at] == b'e'
                && let Some((episode, end)) = digits_at(e_at + 1)
                && season > 0
                && episode > 0
            {
                let (_, episode_end) = range_after(end);
                return Some(Marker {
                    start: at,
                    episode,
                    episode_end,
                });
            }
        }

        // Episode 5 / Ep 5.
        for prefix in ["episode", "ep"] {
            let mut from = 0;
            while let Some(at) = lower[from..].find(prefix) {
                let at = from + at;
                if boundary_before(at) {
                    let mut after = at + prefix.len();
                    let gap = lower[after..]
                        .find(|c: char| !matches!(c, ' ' | '.' | '_' | '-'))
                        .unwrap_or(lower.len() - after);
                    after += gap;
                    if let Some((episode, end)) = digits_at(after)
                        && episode > 0
                    {
                        let (_, episode_end) = range_after(end);
                        return Some(Marker {
                            start: at,
                            episode,
                            episode_end,
                        });
                    }
                }
                from = at + prefix.len();
            }
        }

        // E05 (standalone).
        for (at, c) in lower.char_indices() {
            if c != 'e' || !boundary_before(at) {
                continue;
            }
            if let Some((episode, end)) = digits_at(at + 1)
                && episode > 0
            {
                let (_, episode_end) = range_after(end);
                return Some(Marker {
                    start: at,
                    episode,
                    episode_end,
                });
            }
        }

        // A trailing number: `Title - 05`, `Title 05`, `Title 05-06`,
        // `Title - 05v2`. The number must sit at the very end (after an
        // optional version), preceded by a separator or nothing at all.
        let trimmed = stem.trim_end();
        if let Some((episode, episode_end, start)) = tail_number(trimmed) {
            let preceded = start == 0 || trimmed[..start].ends_with([' ', '-', '_', '.']);
            if preceded {
                return Some(Marker {
                    start,
                    episode,
                    episode_end,
                });
            }
        }
        None
    }

    /// The trailing number of `stem`, behind an optional `v2` version token:
    /// `Some((episode, episode_end, byte start of the number run))`. For a
    /// range the **first** number is the episode and the trailing one the end
    /// (`05-06` starts at 5 and covers up to 6).
    fn tail_number(stem: &str) -> Option<(u32, Option<u32>, usize)> {
        let bytes = stem.as_bytes();
        let mut at = stem.len();
        // Skip a trailing version token `v2` so the number can end at it.
        if at >= 2 && bytes[at - 1].is_ascii_digit() {
            let mut digits_start = at - 1;
            while digits_start > 0 && bytes[digits_start - 1].is_ascii_digit() {
                digits_start -= 1;
            }
            if digits_start > 0 && bytes[digits_start - 1].eq_ignore_ascii_case(&b'v') {
                at = digits_start - 1;
            }
        }
        // The last number run: the range's end when a range is present.
        let second_end = at;
        while at > 0 && bytes[at - 1].is_ascii_digit() {
            at -= 1;
        }
        if at == second_end {
            return None;
        }
        let second = stem[at..second_end]
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0)?;
        // An optional range `-` (or `~`) in front of the last number.
        let mut start = at;
        let mut episode_end = None;
        let mut episode = second;
        if at >= 1 && matches!(bytes[at - 1], b'-' | b'~') {
            let mut first_start = at - 1;
            while first_start > 0 && bytes[first_start - 1].is_ascii_digit() {
                first_start -= 1;
            }
            if first_start < at - 1
                && let Some(first) = stem[first_start..at - 1]
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n > 0)
                && second > first
            {
                episode = first;
                episode_end = Some(second);
                start = first_start;
            }
        }
        Some((episode, episode_end, start))
    }

    /// Cleans the part before the marker into a series title: separators
    /// trimmed, release-tag tokens dropped, whitespace collapsed.
    fn clean_title(raw: &str) -> String {
        let tokens = raw
            .split([' ', '-', '_', '.', ',', '~'])
            .filter(|token| !token.is_empty())
            .filter(|token| !is_noise_token(token))
            .collect::<Vec<_>>();
        tokens.join(" ").trim().to_lowercase()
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

    /// The `<state>` element's text, or `None`.
    fn xml_tag<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        let start = text.find(&open)? + open.len();
        let end = start + text[start..].find(&close)?;
        Some(&text[start..end])
    }

    /// The meta `filename` leaf under `<information>`, in both the older
    /// `<meta name='filename'>` and the newer `<info name="filename">` shapes,
    /// XML-escaped entities decoded.
    fn xml_meta_filename(text: &str) -> Option<String> {
        let information = text.find("<information>")?;
        let rest = &text[information..];
        let at = rest
            .find("name=\"filename\"")
            .or_else(|| rest.find("name='filename'"))?;
        let tag = &rest[..at];
        let name = tag[tag.rfind('<')? + 1..].trim_end_matches(['/', '>', ' ']);
        let after = rest[at..].find('>')? + at + 1;
        let close = format!("</{name}>");
        let end = after + rest[after..].find(&close)?;
        Some(decode_entities(rest[after..end].trim()))
    }

    /// Decodes the five XML entities a file name can carry.
    fn decode_entities(text: &str) -> String {
        text.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&")
    }

    /// Parses a VLC `status.xml` body into a [`super::Sample`]. `None` when
    /// VLC is stopped (no item), the file name is missing, or the duration is
    /// not known. `<position>` is VLC's own 0..1 fraction and wins over
    /// `<time>` when it looks sane; both are seconds of `<length>`.
    pub fn parse_vlc_status(body: &str) -> Option<super::Sample> {
        let state = xml_tag(body, "state")?.trim().to_lowercase();
        let filename = xml_meta_filename(body).filter(|name| !name.is_empty())?;
        let length = xml_tag(body, "length")
            .and_then(|value| value.trim().parse::<f64>().ok())
            .unwrap_or(0.);
        if length <= 0. {
            return None;
        }
        let fraction = xml_tag(body, "position").and_then(|value| value.trim().parse::<f64>().ok());
        let seconds = match fraction {
            Some(fraction) if (0. ..=1.).contains(&fraction) => fraction * length,
            _ => xml_tag(body, "time")
                .and_then(|value| value.trim().parse::<f64>().ok())
                .unwrap_or(0.),
        };
        Some(super::Sample {
            player: "VLC",
            title: filename,
            position: seconds,
            duration: length,
            playing: state == "playing",
        })
    }
}
