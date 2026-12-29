//! The persisted UI font preference: the typeface family the window draws
//! with, plus the last custom font file loaded into the text system. The
//! preference is one kv record loaded in the background at `init` and
//! rewritten on change, the start page's pattern. `None` for the family means
//! the bundled Inter face; a saved family that is not installed anymore is
//! kept in the record and the views fall back to Inter while it is missing.

use std::borrow::Cow;

use gpui::{App, Context, Entity};
use storage::Database;
use tracing as log;

use crate::AniListApp;
use crate::io::Io;

/// The kv row the family persists under. An empty value clears the choice.
const FAMILY_KEY: &str = "appearance.font_family";
/// The kv row the custom font file path persists under, so the file is
/// registered again on the next launch.
const FILE_KEY: &str = "appearance.font_file";

/// The saved font preference. `family` is `None` for the bundled Inter face.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontPrefs {
    /// The chosen family, or `None` for the bundled default.
    pub family: Option<String>,
    /// The last custom font file loaded, reloaded at start-up.
    pub file: Option<String>,
}

/// What the background load reads: the two saved rows and the custom font
/// file bytes when the file can still be read.
struct Loaded {
    family: Option<String>,
    file: Option<String>,
    bytes: Option<Vec<u8>>,
}

/// The font preference store: the value in force plus the writes to its kv
/// rows.
pub struct FontStore {
    io: Io,
    db: Database,
    prefs: FontPrefs,
}

impl FontStore {
    /// Builds the store over the default value and loads the saved rows in
    /// the background. A saved custom font file is registered with the text
    /// system before the store publishes the preference, so the views see its
    /// family installed when they apply it.
    pub(crate) fn new(io: Io, db: Database, cx: &mut Context<Self>) -> Self {
        let load = io.spawn_blocking({
            let db = db.clone();
            move || -> anyhow::Result<Loaded> {
                let family = db.state().kv_get(FAMILY_KEY)?;
                let file = db.state().kv_get(FILE_KEY)?;
                let bytes = match file.as_deref().filter(|path| !path.is_empty()) {
                    Some(path) => match std::fs::read(path) {
                        Ok(bytes) => Some(bytes),
                        Err(error) => {
                            log::warn!(%error, path, "reading the saved font file failed");
                            None
                        }
                    },
                    None => None,
                };
                Ok(Loaded {
                    family,
                    file,
                    bytes,
                })
            }
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(loaded)) = load.await else {
                return;
            };
            if let Some(bytes) = loaded.bytes {
                cx.update(|cx| {
                    if let Err(error) = cx.text_system().add_fonts(vec![Cow::Owned(bytes)]) {
                        log::warn!(%error, "registering the saved font file failed");
                    }
                });
            }
            let prefs = FontPrefs {
                family: loaded.family.filter(|name| !name.is_empty()),
                file: loaded.file.filter(|path| !path.is_empty()),
            };
            this.update(cx, |this, cx| this.loaded(prefs, cx)).ok();
        })
        .detach();

        Self {
            io,
            db,
            prefs: FontPrefs::default(),
        }
    }

    /// The store of the running app.
    pub fn global(cx: &App) -> Entity<Self> {
        AniListApp::global(cx).fonts.clone()
    }

    /// The saved preference.
    pub fn prefs(&self) -> &FontPrefs {
        &self.prefs
    }

    /// The chosen family, or `None` for the bundled Inter face.
    pub fn family(&self) -> Option<&str> {
        self.prefs.family.as_deref()
    }

    /// Applies a loaded value without a write.
    fn loaded(&mut self, prefs: FontPrefs, cx: &mut Context<Self>) {
        if prefs == self.prefs {
            return;
        }
        self.prefs = prefs;
        cx.notify();
    }

    /// Sets the chosen family and persists it. `None` returns to the bundled
    /// Inter face. A write failure keeps the value in force for this run and
    /// is logged; the next run reads the last row that landed.
    pub fn set_family(&mut self, family: Option<String>, cx: &mut Context<Self>) {
        let family = family.filter(|name| !name.is_empty());
        if family == self.prefs.family {
            return;
        }
        self.prefs.family = family.clone();
        cx.notify();

        let db = self.db.clone();
        let body = family.unwrap_or_default();
        // Dropping the handle detaches the write; a failure is logged inside.
        drop(self.io.spawn_blocking(move || {
            if let Err(error) = db.state().kv_set(FAMILY_KEY, &body) {
                log::warn!(%error, "persisting the font family failed");
            }
        }));
    }

    /// Records a loaded custom font file and selects its `family`, so the
    /// same file is registered again on the next launch.
    pub fn set_file(&mut self, path: String, family: String, cx: &mut Context<Self>) {
        let changed = self.prefs.family.as_deref() != Some(family.as_str())
            || self.prefs.file.as_deref() != Some(path.as_str());
        if !changed {
            return;
        }
        self.prefs.family = Some(family.clone());
        self.prefs.file = Some(path.clone());
        cx.notify();

        let db = self.db.clone();
        // Dropping the handle detaches the write; a failure is logged inside.
        drop(self.io.spawn_blocking(move || {
            if let Err(error) = db.state().kv_set(FAMILY_KEY, &family) {
                log::warn!(%error, "persisting the font family failed");
            }
            if let Err(error) = db.state().kv_set(FILE_KEY, &path) {
                log::warn!(%error, "persisting the font file failed");
            }
        }));
    }
}
