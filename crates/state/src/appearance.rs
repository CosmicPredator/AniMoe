//! The persisted window appearance: theme kind, corner rounding, row size,
//! text size, accent tint and motion controls.
//!
//! Loaded synchronously during `state::init`, before the first window exists,
//! so the first rendered frame already wears the saved theme instead of
//! flashing the default and switching after a background read.

use gpui::{App, Context, Entity};
use storage::Database;
use tracing as log;

use crate::AniListApp;
use crate::io::Io;

const THEME_KEY: &str = "appearance.theme";
const ROUNDING_KEY: &str = "appearance.rounding";
const ROWS_KEY: &str = "appearance.rows";
const FONT_KEY: &str = "appearance.font";
const SCALE_KEY: &str = "appearance.scale";
const TINT_KEY: &str = "appearance.tint";
const STILLNESS_KEY: &str = "appearance.stillness";
const PACE_KEY: &str = "appearance.pace";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppearanceTheme {
    System,
    #[default]
    Dark,
    Light,
}

impl AppearanceTheme {
    fn token(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    fn parse(text: Option<&str>) -> Self {
        match text {
            Some("system") => Self::System,
            Some("light") => Self::Light,
            _ => Self::Dark,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppearanceRounding {
    Square,
    #[default]
    Subtle,
    Rounded,
    Round,
}

impl AppearanceRounding {
    fn token(self) -> &'static str {
        match self {
            Self::Square => "square",
            Self::Subtle => "subtle",
            Self::Rounded => "rounded",
            Self::Round => "round",
        }
    }

    fn parse(text: Option<&str>) -> Self {
        match text {
            Some("square") => Self::Square,
            Some("rounded") => Self::Rounded,
            Some("round") => Self::Round,
            _ => Self::Subtle,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppearanceRows {
    Compact,
    #[default]
    Regular,
    Spacious,
}

impl AppearanceRows {
    fn token(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Regular => "regular",
            Self::Spacious => "spacious",
        }
    }

    fn parse(text: Option<&str>) -> Self {
        match text {
            Some("compact") => Self::Compact,
            Some("spacious") => Self::Spacious,
            _ => Self::Regular,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppearanceTint {
    None,
    #[default]
    AniList,
    Warm,
    Cool,
}

impl AppearanceTint {
    fn token(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::AniList => "anilist",
            Self::Warm => "warm",
            Self::Cool => "cool",
        }
    }

    fn parse(text: Option<&str>) -> Self {
        match text {
            Some("none") => Self::None,
            Some("warm") => Self::Warm,
            Some("cool") => Self::Cool,
            _ => Self::AniList,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppearanceStillness {
    #[default]
    System,
    Always,
    Never,
}

impl AppearanceStillness {
    fn token(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Always => "always",
            Self::Never => "never",
        }
    }

    fn parse(text: Option<&str>) -> Self {
        match text {
            Some("always") => Self::Always,
            Some("never") => Self::Never,
            _ => Self::System,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppearancePace {
    Slow,
    #[default]
    Base,
    Quick,
}

impl AppearancePace {
    fn token(self) -> &'static str {
        match self {
            Self::Slow => "slow",
            Self::Base => "base",
            Self::Quick => "quick",
        }
    }

    fn parse(text: Option<&str>) -> Self {
        match text {
            Some("slow") => Self::Slow,
            Some("quick") => Self::Quick,
            _ => Self::Base,
        }
    }
}

/// The saved appearance preferences.
#[derive(Clone, Debug, PartialEq)]
pub struct AppearancePrefs {
    pub theme: AppearanceTheme,
    pub rounding: AppearanceRounding,
    pub rows: AppearanceRows,
    pub font: f32,
    pub scale: f32,
    pub tint: AppearanceTint,
    pub stillness: AppearanceStillness,
    pub pace: AppearancePace,
}

impl Default for AppearancePrefs {
    fn default() -> Self {
        Self {
            theme: AppearanceTheme::default(),
            rounding: AppearanceRounding::default(),
            rows: AppearanceRows::default(),
            font: 14.,
            scale: 1.,
            tint: AppearanceTint::default(),
            stillness: AppearanceStillness::default(),
            pace: AppearancePace::default(),
        }
    }
}

/// The appearance preference store: the values in force plus their kv writes.
pub struct AppearanceStore {
    io: Io,
    db: Database,
    prefs: AppearancePrefs,
}

impl AppearanceStore {
    /// Builds the store and reads the saved rows synchronously, so the first
    /// frame of a fresh launch starts in the saved look.
    pub(crate) fn new(io: Io, db: Database, _cx: &mut Context<Self>) -> Self {
        let prefs = load(&db);
        Self { io, db, prefs }
    }

    /// The store of the running app.
    pub fn global(cx: &App) -> Entity<Self> {
        AniListApp::global(cx).appearance.clone()
    }

    /// The appearance in force.
    pub fn prefs(&self) -> &AppearancePrefs {
        &self.prefs
    }

    /// Applies and persists a full set of appearance preferences. A write
    /// failure keeps the values in force for this run and is logged; the next
    /// run reads the last rows that landed.
    pub fn set(&mut self, prefs: AppearancePrefs, cx: &mut Context<Self>) {
        if prefs == self.prefs {
            return;
        }
        self.prefs = prefs;
        cx.notify();

        let db = self.db.clone();
        let rows = [
            (THEME_KEY, self.prefs.theme.token().to_owned()),
            (ROUNDING_KEY, self.prefs.rounding.token().to_owned()),
            (ROWS_KEY, self.prefs.rows.token().to_owned()),
            (FONT_KEY, self.prefs.font.to_string()),
            (SCALE_KEY, self.prefs.scale.to_string()),
            (TINT_KEY, self.prefs.tint.token().to_owned()),
            (STILLNESS_KEY, self.prefs.stillness.token().to_owned()),
            (PACE_KEY, self.prefs.pace.token().to_owned()),
        ];
        // Dropping the handle detaches the write; a failure is logged inside.
        drop(self.io.spawn_blocking(move || {
            for (key, body) in rows {
                if let Err(error) = db.state().kv_set(key, &body) {
                    log::warn!(%error, key, "persisting an appearance setting failed");
                }
            }
        }));
    }
}

fn load(db: &Database) -> AppearancePrefs {
    let get = |key: &str| match db.state().kv_get(key) {
        Ok(value) => value,
        Err(error) => {
            log::warn!(%error, key, "reading an appearance setting failed");
            None
        }
    };
    let defaults = AppearancePrefs::default();
    let font = get(FONT_KEY)
        .and_then(|text| text.parse::<f32>().ok())
        .filter(|font| font.is_finite() && *font > 0.)
        .unwrap_or(defaults.font);
    let scale = get(SCALE_KEY)
        .and_then(|text| text.parse::<f32>().ok())
        .filter(|scale| scale.is_finite() && *scale > 0.)
        .unwrap_or(defaults.scale);
    AppearancePrefs {
        theme: AppearanceTheme::parse(get(THEME_KEY).as_deref()),
        rounding: AppearanceRounding::parse(get(ROUNDING_KEY).as_deref()),
        rows: AppearanceRows::parse(get(ROWS_KEY).as_deref()),
        font,
        scale,
        tint: AppearanceTint::parse(get(TINT_KEY).as_deref()),
        stillness: AppearanceStillness::parse(get(STILLNESS_KEY).as_deref()),
        pace: AppearancePace::parse(get(PACE_KEY).as_deref()),
    }
}
