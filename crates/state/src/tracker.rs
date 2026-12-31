//! The playback tracker: what foreground window is playing an anime right
//! now, which library entry its title belongs to, and when watching long
//! enough means the entry's progress should move on its own.
//!
//! The tracker reads the active window's title and owning app once every
//! couple of seconds, strips the player/browser/site labels around it, and
//! matches the work and episode against the **anime** library. There is no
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

use std::time::{Duration, Instant};

use gpui::{App, Context, Entity, EventEmitter, Task};
use tracing as log;

use crate::AniListApp;
use crate::io::Io;
use crate::library::{EntryEdit, Library, MediaId, MediaListStatus};
use crate::session::{Session, SessionState};

mod window;

/// How often the foreground window is polled.
const TICK: Duration = Duration::from_secs(2);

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

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// The tracker's configuration, all of it user opt-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackerConfig {
    /// The feature switch. Automatic progress writes never happen while this
    /// is off.
    pub enabled: bool,
    /// The watched share, as a percent between [`THRESHOLD_MIN`] and
    /// [`THRESHOLD_MAX`], a session must reach before its episode is saved.
    pub threshold: u32,
}

impl Default for TrackerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold: THRESHOLD_DEFAULT,
        }
    }
}

impl TrackerConfig {
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "version": 2,
            "enabled": self.enabled,
            "threshold": self.threshold,
        })
    }

    /// Reads a persisted configuration back. Older shapes with `vlc`/`mpv`
    /// fields keep their `enabled` and `threshold`; unknown or malformed
    /// parts fall back to the default field by field.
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
        config
    }
}

// ---------------------------------------------------------------------------
// What one poll found, and what the tracker holds
// ---------------------------------------------------------------------------

/// One foreground window sample, player-agnostic. `player` is the owning
/// app's display label (for the chip and tray) and `title` is the raw window
/// title the parser works on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    /// The app's display name: `"mpv"`, `"Chrome"`, `"Firefox"`, ...
    pub player: String,
    pub title: String,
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
    /// The episode parsed from the window title.
    pub episode: Option<u32>,
    /// The episode the title ends on (a range like `05-06` covers up to here).
    pub episode_end: Option<u32>,
    /// The matched entry.
    pub media_id: Option<MediaId>,
    /// The matched entry's status, for the editor's tab.
    pub status: MediaListStatus,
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
    session: Entity<Session>,
    anime: Entity<Library>,
    config: TrackerConfig,
    /// What the foreground window is playing, as last parsed and matched.
    /// `None` while no matching window is active or tracking is off.
    current: Option<Tracking>,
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
            session,
            anime,
            config: TrackerConfig::default(),
            current: None,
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

    /// Replaces the configuration and persists it. Toggling the feature
    /// clears the recognition state, so a re-enabled tracker never keeps a
    /// stale session or a stale once-per-pair guard.
    pub fn set_config(&mut self, config: TrackerConfig, cx: &mut Context<Self>) {
        if self.config == config {
            return;
        }
        let feature_toggled = self.config.enabled != config.enabled;
        self.config = config;
        if feature_toggled {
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
        self.last_active = None;
        self.away_since = None;
        self.applied = None;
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
        self.task = Some(
            self.io
                .load(poll(io), |this, result, cx| this.apply(result, cx), cx),
        );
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
            self.mark_inactive(now, cx);
            return;
        };
        let Some(tracking) = self.recognize(&sample, cx) else {
            self.mark_inactive(now, cx);
            return;
        };

        let same_session = self.current.as_ref().is_some_and(|current| {
            current.media_id == tracking.media_id
                && current.episode == tracking.episode
                && current.episode_end == tracking.episode_end
        });
        if same_session {
            let delta = self
                .last_active
                .map(|last| now.saturating_duration_since(last).min(MAX_STEP))
                .unwrap_or(Duration::ZERO);
            if let Some(current) = self.current.as_mut() {
                current.player = tracking.player;
                current.file_title = tracking.file_title;
                current.playing = true;
                current.watched_seconds = (current.watched_seconds + delta.as_secs_f64())
                    .min(current.episode_seconds.max(1.));
                current.fraction = (current.watched_seconds / current.episode_seconds.max(1.))
                    .clamp(0., 1.) as f32;
            }
        } else {
            let mut fresh = tracking;
            fresh.playing = true;
            fresh.watched_seconds = 0.;
            fresh.fraction = 0.;
            self.current = Some(fresh);
            self.applied = None;
        }
        self.away_since = None;
        self.last_active = Some(now);
        self.maybe_save(cx);
        cx.notify();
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

    /// Parses the window title and matches it against the anime library. A
    /// title with no episode marker, or one that matches nothing in the
    /// library, is not a tracked session.
    fn recognize(&self, sample: &Sample, cx: &App) -> Option<Tracking> {
        let parsed = parse::parse_window_title(&sample.title)?;
        if parsed.title.is_empty() {
            return None;
        }
        let library = self.anime.read(cx);
        let count = library.len(None);
        let entries = (0..count).filter_map(|index| library.entry_at(None, index));
        let matched = find_match(&parsed.title, entries)?;
        let media_id = matched.media_id;
        let series = matched
            .media
            .as_ref()
            .and_then(|media| media.display_title())
            .map(str::to_owned);
        let episode_seconds = f64::from(DEFAULT_EPISODE_MINUTES) * 60.;
        Some(Tracking {
            player: sample.player.clone(),
            file_title: sample.title.clone(),
            series,
            episode: Some(parsed.episode),
            episode_end: parsed.episode_end,
            media_id: Some(media_id),
            status: matched.status,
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

/// Probes the foreground window on the blocking pool and turns it into a
/// player-agnostic [`Sample`].
async fn poll(io: Io) -> anyhow::Result<Option<Sample>> {
    let window = io
        .spawn_blocking(window::foreground_window)
        .await
        .map_err(|error| anyhow::anyhow!("the window probe did not finish: {error}"))?;
    Ok(window.map(|window| Sample {
        player: app_label(&window.app),
        title: window.title,
    }))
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
// Window/file-title parsing
// ---------------------------------------------------------------------------

/// A file name or window title parsed into its series title and episode span.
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

    /// Parses a foreground window title into the work's title and episode.
    /// Player/browser/site segments (`- mpv`, `- Google Chrome`,
    /// `- Crunchyroll`, leading `Watch `) are stripped first, then the
    /// normal file-title parser runs on what remains.
    pub fn parse_window_title(title: &str) -> Option<Parsed> {
        let cleaned = clean_window_title(title);
        if cleaned.is_empty() {
            return None;
        }
        parse_path(&cleaned)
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
}
