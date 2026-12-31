//! Desktop notification popups for new AniList notifications.
//!
//! The state layer already emits [`state::NotificationsEvent::NewItems`] for
//! the notifications that arrived since the last poll, gated by the user's
//! `desktop_popups` preference. This module subscribes to that event on the
//! app side and hands each summary to the operating system's notification
//! service through `notify-rust` (XDG D-Bus on Linux, NSUserNotification on
//! macOS, Windows toast notifications on Windows).

use std::path::Path;
#[cfg(not(target_os = "android"))]
use std::path::PathBuf;
#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui::App;
use state::{
    Notification, Notifications, NotificationsEvent, notification_context, notification_heading,
    notification_summary,
};
#[cfg(not(target_os = "android"))]
use ui::APP_NAME;

/// The bundled logo used as the notification image on desktop backends.
#[cfg(not(target_os = "android"))]
const NOTIFICATION_LOGO: &[u8] = include_bytes!("../../../assets/icon/dev.animoe-256.png");

/// A fixed file under the data directory so every desktop backend can read the
/// icon without depending on the executable's unpacked location.
#[cfg(not(target_os = "android"))]
const ICON_FILE: &str = "notification.png";

/// Desktop notification daemons such as GNOME's reject bursts of similar
/// notifications (`ExcessNotificationGeneration`). Keep at least this much
/// space between popups and merge anything queued in the same burst.
const MIN_GAP: Duration = Duration::from_secs(5);

/// Wires desktop notifications to the app's notification feed.
pub fn install(data_dir: &Path, cx: &mut App) {
    #[cfg(target_os = "android")]
    let icon: Option<String> = {
        let _ = data_dir;
        if let Err(error) = gpui_mobile::packages::notifications::initialize() {
            log::warn!("Android notification channel could not be created: {error}");
        }
        None
    };
    #[cfg(not(target_os = "android"))]
    let icon = ensure_icon(data_dir);
    let (sender, receiver) = mpsc::channel::<(String, String)>();
    spawn_worker(receiver, icon);

    let notifications = Notifications::global(cx);
    cx.subscribe(&notifications, move |_, event: &NotificationsEvent, _| {
        let NotificationsEvent::NewItems { items } = event;
        if items.is_empty() {
            return;
        }
        let heading = batch_heading(items);
        let body = items
            .iter()
            .map(|item| match notification_context(item) {
                Some(context) => format!("{}\n{context}", notification_summary(item)),
                None => notification_summary(item),
            })
            .collect::<Vec<_>>()
            .join("\n");
        // One batch becomes one popup: a burst of separate popups with the
        // same app name is what notification daemons rate-limit away.
        let _ = sender.send((heading, body));
    })
    .detach();
}

/// The popup heading for one batch: the shared notification type when all
/// items agree, otherwise a generic mixed-batch heading.
fn batch_heading(items: &[Notification]) -> String {
    let mut kinds = items.iter().map(|item| item.kind);
    match kinds.next() {
        Some(first) if kinds.all(|kind| kind == first) => notification_heading(first).to_owned(),
        _ => "New Notifications".to_owned(),
    }
}

/// Adds a queued batch to the popup about to be shown. Different types in
/// one merged popup fall back to the generic heading.
fn merge_batch(heading: &mut String, body: &mut String, next: (String, String)) {
    if *heading != next.0 {
        heading.clear();
        heading.push_str("New Notifications");
    }
    body.push('\n');
    body.push_str(&next.1);
}

/// Serialises popups on one background thread so `notify-rust`'s blocking
/// show call never touches GPUI and rapid batches cannot flood the desktop.
fn spawn_worker(receiver: mpsc::Receiver<(String, String)>, icon: Option<String>) {
    let _ = std::thread::Builder::new()
        .name("animoe-notification".into())
        .spawn(move || {
            let mut last: Option<Instant> = None;
            while let Ok((mut heading, mut body)) = receiver.recv() {
                // Merge anything already queued before showing this popup.
                while let Ok(more) = receiver.try_recv() {
                    merge_batch(&mut heading, &mut body, more);
                }
                if let Some(since) = last {
                    let elapsed = since.elapsed();
                    if elapsed < MIN_GAP {
                        std::thread::sleep(MIN_GAP - elapsed);
                        while let Ok(more) = receiver.try_recv() {
                            merge_batch(&mut heading, &mut body, more);
                        }
                    }
                }
                if let Err(error) = show_popup(&heading, &body, icon.as_deref()) {
                    log::warn!("notification could not be shown: {error}");
                }
                last = Some(Instant::now());
            }
        });
}

/// Shows one popup through the platform's notification service.
#[cfg(not(target_os = "android"))]
fn show_popup(heading: &str, body: &str, icon: Option<&str>) -> Result<(), String> {
    let mut notification = notify_rust::Notification::new();
    notification.appname(APP_NAME).summary(heading).body(body);
    if let Some(path) = icon {
        notification.image_path(path);
    }
    notification
        .show()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Android posts through NotificationManager using the channel initialized at
/// startup. A process-wide id counter lets later batches replace earlier ones
/// instead of stacking duplicates.
#[cfg(target_os = "android")]
fn show_popup(heading: &str, body: &str, _icon: Option<&str>) -> Result<(), String> {
    use gpui_mobile::packages::notifications::{Notification, NotificationChannel};

    static INITIALIZED: AtomicBool = AtomicBool::new(false);
    static NEXT_ID: AtomicU32 = AtomicU32::new(1);
    if !INITIALIZED.swap(true, Ordering::AcqRel)
        && let Err(error) = gpui_mobile::packages::notifications::initialize()
    {
        log::warn!("Android notification channel could not be created: {error}");
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed) as i32;
    gpui_mobile::packages::notifications::show(&Notification {
        id,
        title: heading.to_owned(),
        body: body.to_owned(),
        channel: NotificationChannel::default(),
        payload: None,
    })
}

/// Writes the bundled logo once into the data directory for the OS
/// notification backend to load; failure simply omits the image.
#[cfg(not(target_os = "android"))]
fn ensure_icon(data_dir: &Path) -> Option<String> {
    let path: PathBuf = data_dir.join(ICON_FILE);
    if !path.is_file()
        && let Err(error) = std::fs::write(&path, NOTIFICATION_LOGO)
    {
        log::warn!("cannot write notification icon {}: {error}", path.display());
        return None;
    }
    Some(path.to_string_lossy().into_owned())
}
