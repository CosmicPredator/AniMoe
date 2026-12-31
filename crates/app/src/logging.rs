//! The app's tracing stack.
//!
//! Two sinks behind one global subscriber, installed exactly once by the
//! app process before any client is built. Libraries and tests never call
//! [`init`]: they have no subscriber, so events without one disappear.
//!
//! - Console: stderr, warn+ by default, retuned by `ANILIST_LOG`.
//! - Disk: `logs/anilist.log` under the data dir, capped at 16 MiB and
//!   rotated to `anilist.log.1`, so the two files together never exceed
//!   twice the limit. Every line is scrubbed of tokens, credentials and the
//!   home folder path before it lands, since this file is the one people
//!   attach to bug reports.
//!
//! The `log` facade is bridged into tracing by `try_init` itself: with
//! tracing-subscriber's `tracing-log` feature enabled (a default),
//! `SubscriberInitExt::try_init` installs `LogTracer` and sets the `log`
//! max level. Production code in icons, ui and the asset loader logs through
//! `log::`, and without that bridge those events would vanish.

use std::borrow::Cow;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tracing_subscriber::layer::{Layer as _, SubscriberExt as _};
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, fmt};

const CONSOLE: &str = "warn,anilist=debug,state=debug,storage=info,app=info,gpui=warn";
const DISK: &str =
    "warn,anilist=debug,state=debug,storage=info,app=info,gpui=warn,gpui::window=info";
const FILTER: &str = "ANILIST_LOG";
const LOG_FILE: &str = "anilist.log";
const PREVIOUS: &str = "anilist.log.1";
const LIMIT: u64 = 16 * 1024 * 1024;
/// How many runs the log keeps, counting the one that is starting.
const SESSIONS: usize = 5;
/// The first line of every run, which is how a later start finds where each
/// run began. Pre-rename runs were written with "logging: anilist-desktop";
/// those older boundaries simply stop being recognised once.
const STARTED: &str = "logging: animoe";

/// Installs the global subscriber, the `log` bridge and the panic hook.
/// Call once, from `main`, before anything else that might log.
pub fn init(data_dir: &Path) -> anyhow::Result<()> {
    let filter = |default: &'static str| {
        EnvFilter::try_from_env(FILTER).or_else(|_| EnvFilter::try_new(default))
    };
    let console_filter =
        filter(CONSOLE).map_err(|error| anyhow::anyhow!("bad {FILTER} filter: {error}"))?;
    #[cfg(not(target_os = "android"))]
    let console = fmt::layer()
        .with_target(false)
        .with_writer(|| Redacted::new(io::stderr()))
        .with_filter(console_filter);
    #[cfg(target_os = "android")]
    let console = fmt::layer()
        .with_target(false)
        .with_ansi(false)
        .with_writer(|| Redacted::new(Logcat))
        .with_filter(console_filter);

    match open_disk(data_dir) {
        Ok(disk) => {
            let disk_filter =
                filter(DISK).map_err(|error| anyhow::anyhow!("bad {FILTER} filter: {error}"))?;
            let disk = fmt::layer()
                .with_writer(move || Redacted::new(DiskWriter(Arc::clone(&disk))))
                .with_filter(disk_filter);
            tracing_subscriber::registry()
                .with(console)
                .with(disk)
                .try_init()
        }
        // A log file that cannot open is never worth failing the app for.
        Err(error) => {
            eprintln!("logging: the log file is unavailable: {error}");
            tracing_subscriber::registry().with(console).try_init()
        }
    }
    .map_err(|error| anyhow::anyhow!("logging is already installed: {error}"))?;

    // The `log` bridge needs no separate install: `try_init` above already
    // installed `LogTracer` (tracing-subscriber's default `tracing-log`
    // feature) and set the `log` max level. A second `LogTracer::init()`
    // always fails because a `log` logger can be set only once per process.
    catch_panics();

    tracing::debug!("{STARTED} started");
    Ok(())
}

/// Writes a panic to the log before the default hook prints it. A desktop
/// entry or tray launch has no terminal to lose it to, so this is the only
/// place a crash leaves a trace. `RUST_BACKTRACE` still decides whether
/// there is a backtrace to write. The `log::logger().flush()` after the
/// event is a no-op on the bridge (`LogTracer` never buffers) and the hook
/// logs through `tracing::` only, so it cannot re-enter itself.
fn catch_panics() {
    let default = std::panic::take_hook();

    std::panic::set_hook(Box::new(move |panic| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        let backtrace = std::backtrace::Backtrace::capture();
        match backtrace.status() {
            std::backtrace::BacktraceStatus::Captured => {
                tracing::error!("panic: {panic} on the {name} thread\n{backtrace}")
            }
            _ => tracing::error!("panic: {panic} on the {name} thread"),
        }
        log::logger().flush();
        default(panic);
    }));
}

/// The `MakeWriter` the disk fmt layer sees: one clone per event, so a
/// whole formatted line is scrubbed in one write with nothing straddling.
#[derive(Clone)]
struct DiskWriter(Arc<Mutex<Capped>>);

/// The log file under the size limit: a write that would carry it past
/// `LIMIT` rotates it first and lands in a fresh file, so a flood of lines
/// churns through the two files instead of filling the disk.
struct Capped {
    path: PathBuf,
    file: File,
    written: u64,
}

impl Write for Capped {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let overflowing = self.written + buf.len() as u64 > LIMIT;
        if overflowing && self.written > 0 {
            rotate(&self.path);
            if let Ok(file) = append(&self.path) {
                self.file = file;
                self.written = 0;
            }
        }
        let count = self.file.write(buf)?;
        self.written += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Write for DiskWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut file = self
            .0
            .lock()
            .map_err(|_| io::Error::other("the log writer is poisoned"))?;
        file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut file = self
            .0
            .lock()
            .map_err(|_| io::Error::other("the log writer is poisoned"))?;
        file.flush()
    }
}

/// Wraps any writer, scrubbing every write before it passes through: the
/// console and the disk file alike carry no token, credential or home
/// folder, whatever a third-party crate logs.
struct Redacted<W> {
    inner: W,
    home: Option<String>,
}

impl<W: Write> Redacted<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            home: home_dir(),
        }
    }
}

/// Console sink on Android: stderr does not reach logcat for apps, so each
/// formatted block is written to the `animoe` tag through liblog instead.
#[cfg(target_os = "android")]
struct Logcat;

#[cfg(target_os = "android")]
impl Write for Logcat {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        use std::ffi::CString;
        use std::os::raw::{c_char, c_int};

        #[link(name = "log")]
        unsafe extern "C" {
            fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
        }

        const ANDROID_LOG_INFO: c_int = 4;
        let text = String::from_utf8_lossy(buf);
        let text = text.trim_end_matches(['\n', '\r']);
        // A NUL byte ends the C string; drop any so a stray byte cannot hide
        // the rest of the line.
        let text: String = text.chars().filter(|c| *c != '\0').collect();
        if let Ok(text) = CString::new(text) {
            let tag = c"animoe";
            // SAFETY: both pointers are valid NUL-terminated strings for the call.
            unsafe {
                __android_log_write(ANDROID_LOG_INFO, tag.as_ptr(), text.as_ptr());
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<W: Write> Write for Redacted<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        match redact(&text, self.home.as_deref()) {
            Cow::Borrowed(_) => self.inner.write(buf),
            Cow::Owned(clean) => self.inner.write(clean.as_bytes()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// The user's home folder, so log lines never carry it in full.
fn home_dir() -> Option<String> {
    dirs::home_dir().map(|path| path.to_string_lossy().into_owned())
}

/// Scrubs what must never survive into a shared bug report: token-bearing
/// query and fragment values, `Bearer` credentials, bare JWT-shaped
/// strings, and the home folder path.
fn redact<'a>(text: &'a str, home: Option<&str>) -> Cow<'a, str> {
    let mut out = match home {
        Some(home) if !home.is_empty() && text.contains(home) => {
            Cow::Owned(text.replace(home, "~"))
        }
        _ => Cow::Borrowed(text),
    };
    for marker in [
        "access_token=",
        "refresh_token=",
        "authorization: bearer ",
        "bearer ",
        "client_secret=",
        "\"client_secret\":\"",
        "code=",
    ] {
        out = redact_after(out, marker);
    }
    redact_jwt(out)
}

/// Replaces the value after each occurrence of `marker` (ASCII-insensitive,
/// so header casing does not matter) with `[redacted]`, up to the next
/// delimiter, whitespace or end of line.
fn redact_after<'a>(text: Cow<'a, str>, marker: &str) -> Cow<'a, str> {
    let mut result = String::new();
    let mut rest = &*text;
    let mut changed = false;
    loop {
        // `to_ascii_lowercase` keeps byte offsets aligned, so positions
        // found in the lowercase copy index into the original.
        let Some(at) = rest.to_ascii_lowercase().find(marker) else {
            result.push_str(rest);
            break;
        };
        let value_start = at + marker.len();
        let value_end = token_end(rest, value_start);
        result.push_str(&rest[..value_start]);
        if value_end > value_start {
            result.push_str("[redacted]");
            changed = true;
        }
        rest = &rest[value_end.max(value_start)..];
    }
    if changed { Cow::Owned(result) } else { text }
}

/// Where a `token`-style value stops: at a delimiter, whitespace or the end
/// of the line.
fn token_end(text: &str, from: usize) -> usize {
    from + text[from..]
        .find(['&', ' ', '\t', '"', '\'', ')', ',', ';'])
        .unwrap_or(text.len() - from)
}

/// Replaces bare JWT-shaped values (`eyJ…header.payload.signature`) that
/// appear without a marker, scanning finds in reverse so replacements do
/// not shift the positions still ahead.
fn redact_jwt(text: Cow<'_, str>) -> Cow<'_, str> {
    let mut clean: Option<String> = None;
    for (at, _) in text
        .match_indices("eyJ")
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let end = token_end(&text, at);
        let segment = &text[at..end];
        // A JWT has two dots and long base64url segments; short strings
        // that merely start with `eyJ` stay untouched.
        if segment.matches('.').count() == 2 && segment.len() > 40 {
            let out = clean.get_or_insert_with(|| text.to_string());
            out.replace_range(at..end, "[redacted]");
        }
    }
    match clean {
        Some(clean) => Cow::Owned(clean),
        None => text,
    }
}

/// Trims old runs, appends the run-start marker and returns the shared
/// writer the disk layer formats into.
fn open_disk(data_dir: &Path) -> io::Result<Arc<Mutex<Capped>>> {
    let folder = data_dir.join("logs");
    fs::create_dir_all(&folder)?;
    let path = folder.join(LOG_FILE);
    trim(&path);

    let mut file = open_capped(path)?;
    // Stamp this run so the next one knows where it began.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default();
    let _ = writeln!(file, "[{stamp}] {STARTED} run");
    Ok(Arc::new(Mutex::new(file)))
}

fn append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

/// Moves the file to `PREVIOUS`, dropping what was there, so however much
/// is written the two files together never exceed twice the limit.
fn rotate(path: &Path) {
    let Some(folder) = path.parent() else { return };
    let _ = fs::rename(path, folder.join(PREVIOUS));
}

/// Opens the log file for appending, starting it at zero written if it was
/// rotated just now.
fn open_capped(path: PathBuf) -> io::Result<Capped> {
    let outgrown = fs::metadata(&path).is_ok_and(|file| file.len() > LIMIT);
    if outgrown {
        rotate(&path);
    }
    let file = append(&path)?;
    let written = file.metadata().map(|file| file.len()).unwrap_or(0);
    Ok(Capped {
        path,
        file,
        written,
    })
}

/// Cuts the log down to its last `SESSIONS - 1` runs, so the run that is
/// starting makes `SESSIONS`. Once the log holds that many, everything in
/// `PREVIOUS` is older, so it goes too.
fn trim(path: &Path) {
    let Ok(text) = fs::read_to_string(path) else {
        return;
    };
    let marker = format!("] {STARTED} ");
    let starts: Vec<usize> = text
        .match_indices(&marker)
        .map(|(at, _)| text[..at].rfind('\n').map_or(0, |line| line + 1))
        .collect();
    let Some(&keep) = starts
        .len()
        .checked_sub(SESSIONS - 1)
        .and_then(|first| starts.get(first))
    else {
        return;
    };
    if let Some(folder) = path.parent() {
        let _ = fs::remove_file(folder.join(PREVIOUS));
    }
    if keep > 0 {
        let _ = fs::write(path, &text[keep..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    const LIMIT_USIZE: usize = LIMIT as usize;

    /// Captures event messages into memory, so a test can look at what a
    /// subscriber received.
    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<String>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::layer::Layer<S> for Capture {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _ctx: tracing_subscriber::layer::Context<'_, S>,
        ) {
            let mut message = String::new();
            event.record(
                &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                    if field.name() == "message" {
                        let _ = write!(message, "{value:?}");
                    }
                },
            );
            if let Ok(mut seen) = self.0.lock() {
                seen.push(message);
            }
        }
    }

    /// The `log` facade bridges into tracing: a `log::warn!` reaches the
    /// active tracing subscriber as an event. Hermetic — the subscriber is
    /// installed only for the probe call (`with_default`), and the global
    /// log logger is the bridge, which installs once per process (as
    /// `init` does in the app).
    #[test]
    fn log_facade_reaches_tracing_through_the_bridge() {
        static BRIDGE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let installed = *BRIDGE.get_or_init(|| tracing_log::LogTracer::init().is_ok());
        assert!(
            installed,
            "the log bridge must install in a fresh test process"
        );

        let capture = Capture::default();
        let subscriber = tracing_subscriber::registry().with(capture.clone());
        tracing::subscriber::with_default(subscriber, || {
            log::warn!("bridge probe: this must reach the tracing stack");
        });

        let seen = capture.0.lock().expect("capture").clone();
        assert!(
            seen.iter().any(|message| message.contains("bridge probe")),
            "the log::warn! event did not reach the tracing layer: {seen:?}"
        );
    }

    /// Nothing ordinary is ever rewritten.
    #[test]
    fn redact_leaves_plain_text_alone() {
        let text = "anilist: search returned 25 media for \"one piece\"";
        assert!(matches!(
            redact(text, Some("/home/cosmic")),
            Cow::Borrowed(_)
        ));
    }

    /// The home folder path never survives.
    #[test]
    fn redact_home_path() {
        let out = redact(
            "reading cover cache at /home/cosmic/.local/share/anilist-desktop/cache.sqlite",
            Some("/home/cosmic"),
        );
        assert_eq!(
            out,
            "reading cover cache at ~/.local/share/anilist-desktop/cache.sqlite"
        );
    }

    /// Query and fragment token values never survive.
    #[test]
    fn redact_token_values() {
        let out = redact(
            "open https://anilist.co/api/v2/oauth/authorize?client_id=1234&access_token=eyJhbGciOi.eyJzdWIiOiJ1.fk&state=abc",
            None,
        );
        assert!(out.contains("client_id=1234"), "{out}");
        assert!(out.contains("state=abc"), "{out}");
        assert!(out.contains("access_token=[redacted]"), "{out}");
        assert!(!out.contains("eyJhbGci"), "{out}");
    }

    /// `Bearer` credentials never survive, in any casing of the header.
    #[test]
    fn redact_bearer_credentials() {
        let out = redact(
            "sending authorization: Bearer eyJhbGciOi.eyJzdWIiOiJ1.fk",
            None,
        );
        assert!(out.contains("[redacted]"), "{out}");
        assert!(!out.contains("eyJhbGci"), "{out}");
    }

    /// Client secret and authorization-code values never survive, in query
    /// (`client_secret=…`, `code=…`) or JSON body (`"client_secret":"…"`)
    /// shapes.
    #[test]
    fn redact_client_secret_and_code() {
        let out = redact(
            r#"exchange rejected: {"error":"invalid_grant","client_secret":"s3cret-value"} after code=code-value&state=kept"#,
            None,
        );
        assert!(!out.contains("s3cret-value"), "{out}");
        assert!(!out.contains("code-value"), "{out}");
        assert!(out.contains("state=kept"), "{out}");
        assert!(out.contains("invalid_grant"), "{out}");
    }

    /// Bare JWT-shaped strings never survive, short lookalikes do.
    #[test]
    fn redact_bare_jwts() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        let input = format!("token validated: {jwt} ok");
        let out = redact(&input, None);
        assert!(!out.contains("eyJhbGci"), "{out}");
        // A short `eyJ…` string that is not a JWT stays.
        let plain = "wrote eyJsmall entry";
        assert!(matches!(redact(plain, None), Cow::Borrowed(_)));
    }

    /// A write that would cross the cap rotates first, so the file stays
    /// under the limit.
    #[test]
    fn capped_writer_rotates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(LOG_FILE);
        let mut file = open_capped(path.clone()).expect("open");
        let _ = write!(file, "{}", "x".repeat(LIMIT_USIZE / 2));
        let _ = write!(file, "{}", "y".repeat(LIMIT_USIZE));
        drop(file);

        // The remainder landed in a fresh file; the overflow moved to `.1`.
        let current = fs::read(&path).expect("current log");
        assert!(
            current.len() <= LIMIT_USIZE,
            "current log is {}",
            current.len()
        );
        let previous = dir.path().join(PREVIOUS);
        assert!(previous.is_file(), "the previous log was rotated in");
    }

    /// `trim` keeps the last `SESSIONS - 1` run markers.
    #[test]
    fn trim_keeps_recent_runs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(LOG_FILE);
        let mut text = String::new();
        for run in 1..=SESSIONS + 1 {
            text.push_str(&format!(
                "2026-01-0{run}T00:00:00Z DEBUG ] {STARTED} run {run}\n"
            ));
            text.push_str(&format!("run {run} body\n"));
        }
        fs::write(&path, &text).expect("write log");
        trim(&path);
        let kept = fs::read_to_string(&path).expect("read log");
        assert!(kept.contains(&format!("{STARTED} run {}", SESSIONS + 1)));
        assert!(!kept.contains("run 1\n"));
    }
}
