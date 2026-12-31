//! The system-tray side of `state`: the persisted "close to tray" preference
//! and the now-playing line the tray's menu shares with the workspace's
//! tracker chip.
//!
//! [`TraySettingStore`] carries the persistence: one kv row loaded in the
//! background at `init` and rewritten on change, the start page's pattern.
//! [`tracker_status_label`] derives the one label both surfaces show for
//! whatever the tracker recognises, so the chip and the tray never disagree.

use gpui::{App, Context, Entity};
use storage::Database;
use tracing as log;

use crate::AniListApp;
use crate::io::Io;
use crate::tracker::Tracking;

/// The kv row the preferences persist under, next to the other `app` records.
const KEY: &str = "app.tray";

/// The token the "close to tray" toggle persists as.
const ON: &str = "on";
const OFF: &str = "off";

/// The tray's persisted preferences. Closing the window keeps the app
/// running in the tray by default; only the tray's Quit exits the app unless
/// the toggle turns close-to-tray off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraySetting {
    /// Whether closing the main window keeps the app running in the tray.
    pub close_to_tray: bool,
}

impl Default for TraySetting {
    fn default() -> Self {
        Self {
            close_to_tray: true,
        }
    }
}

/// The tray preference store: the value in force plus the write to its kv
/// row. Built once by `state::init`, so a window closing soon after start-up
/// reads a warm value.
pub struct TraySettingStore {
    io: Io,
    db: Database,
    setting: TraySetting,
}

impl TraySettingStore {
    /// Builds the store over the default value and loads the saved one in
    /// the background, the start page's pattern.
    pub(crate) fn new(io: Io, db: Database, cx: &mut Context<Self>) -> Self {
        let load = io.spawn_blocking({
            let db = db.clone();
            move || db.state().kv_get(KEY)
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(text)) = load.await {
                let setting = TraySetting {
                    close_to_tray: text.as_deref() != Some(OFF),
                };
                this.update(cx, |this, cx| this.loaded(setting, cx)).ok();
            }
        })
        .detach();

        Self {
            io,
            db,
            setting: TraySetting::default(),
        }
    }

    /// The store of the running app.
    pub fn global(cx: &App) -> Entity<Self> {
        AniListApp::global(cx).tray_settings.clone()
    }

    /// The preference in force.
    pub fn setting(&self) -> TraySetting {
        self.setting
    }

    /// Whether closing the window keeps the app running in the tray.
    pub fn close_to_tray(&self) -> bool {
        self.setting.close_to_tray
    }

    /// Applies a loaded value without a write.
    fn loaded(&mut self, setting: TraySetting, cx: &mut Context<Self>) {
        if setting == self.setting {
            return;
        }
        self.setting = setting;
        cx.notify();
    }

    /// Sets the "close to tray" toggle and persists it. A write failure
    /// keeps the value in force for this run and is logged; the next run
    /// reads the last row that landed.
    pub fn set_close_to_tray(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.setting.close_to_tray {
            return;
        }
        self.setting.close_to_tray = on;
        cx.notify();

        let db = self.db.clone();
        let body = if on { ON } else { OFF }.to_owned();
        // Dropping the handle detaches the write; a failure is logged inside.
        drop(self.io.spawn_blocking(move || {
            if let Err(error) = db.state().kv_set(KEY, &body) {
                log::warn!(%error, "persisting the tray preference failed");
            }
        }));
    }
}

/// The one line the tracker chip and the tray's now-playing entry share for
/// whatever the tracker recognises: `"mpv · Frieren · EP 5"`, or without the
/// episode when the window title carries no marker. `None` when nothing is
/// being tracked — no matching foreground window, the feature off, or the
/// session signed out — which the tray shows as "Nothing playing".
pub fn tracker_status_label(tracking: Option<&Tracking>) -> Option<String> {
    let tracking = tracking?;
    Some(match (tracking.series.as_deref(), tracking.episode) {
        (series, Some(episode)) => format!(
            "{} · {} · EP {}",
            tracking.player,
            series.unwrap_or("Unknown series"),
            episode
        ),
        (series, None) => {
            format!(
                "{} · {}",
                tracking.player,
                series.unwrap_or("Unknown series")
            )
        }
    })
}
