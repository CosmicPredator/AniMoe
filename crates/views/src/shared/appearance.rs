//! The window's look: theme kind, corner rounding, row size, text size, accent tint and the
//! motion controls, all published to the theme and the chrome as they change.

use gpui::{Context, Hsla, IntoElement, Render, Window, div};
use state::{
    AppearancePace, AppearancePrefs, AppearanceRounding, AppearanceRows, AppearanceStillness,
    AppearanceStore, AppearanceTheme, AppearanceTint,
};
use ui::motion::{Pace, Stillness, apply};
use ui::{
    Look, MAX_FONT, MAX_SCALE, MIN_FONT, MIN_SCALE, Rounding, RowSize, Theme, ThemeKind,
    ThemeOverrides,
};

use crate::chrome::Chrome;

/// The accent tints the appearance offers. `Warm` and `Cool` are fixed demo tints, sampled at
/// either end of the wheel away from the brand blue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tint {
    None,
    #[default]
    AniList,
    Warm,
    Cool,
}

impl Tint {
    pub const ALL: [Self; 4] = [Self::None, Self::AniList, Self::Warm, Self::Cool];

    /// The tint's name.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::AniList => "AniList blue",
            Self::Warm => "Warm",
            Self::Cool => "Cool",
        }
    }

    fn from_saved(tint: AppearanceTint) -> Self {
        match tint {
            AppearanceTint::None => Self::None,
            AppearanceTint::AniList => Self::AniList,
            AppearanceTint::Warm => Self::Warm,
            AppearanceTint::Cool => Self::Cool,
        }
    }

    fn saved(self) -> AppearanceTint {
        match self {
            Self::None => AppearanceTint::None,
            Self::AniList => AppearanceTint::AniList,
            Self::Warm => AppearanceTint::Warm,
            Self::Cool => AppearanceTint::Cool,
        }
    }

    /// The colour the look is tinted with, or `None` to keep the theme's own.
    pub fn color(self) -> Option<Hsla> {
        match self {
            Self::None => None,
            Self::AniList => Some(ui::ACCENT),
            Self::Warm => Some(Hsla {
                h: 0.07,
                s: 0.85,
                l: 0.55,
                a: 1.,
            }),
            Self::Cool => Some(Hsla {
                h: 0.62,
                s: 0.85,
                l: 0.55,
                a: 1.,
            }),
        }
    }
}

/// The appearance the window keeps: the look it hands the theme and the motion it hands the
/// animation system, in one place the showcase and the title bar drive.
pub struct Appearance {
    look: Look,
    overrides: ThemeOverrides,
    tint: Tint,
    stillness: Stillness,
    pace: Pace,
    scale: f32,
}

impl Appearance {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let _ = window;
        let saved = AppearanceStore::global(cx).read(cx).prefs().clone();
        let tint = Tint::from_saved(saved.tint);
        let look = Look {
            kind: match saved.theme {
                AppearanceTheme::System => ThemeKind::System,
                AppearanceTheme::Dark => ThemeKind::Dark,
                AppearanceTheme::Light => ThemeKind::Light,
            },
            rounding: match saved.rounding {
                AppearanceRounding::Square => Rounding::Square,
                AppearanceRounding::Subtle => Rounding::Subtle,
                AppearanceRounding::Rounded => Rounding::Rounded,
                AppearanceRounding::Round => Rounding::Round,
            },
            font: saved.font.clamp(MIN_FONT, MAX_FONT),
            rows: match saved.rows {
                AppearanceRows::Compact => RowSize::Compact,
                AppearanceRows::Regular => RowSize::Regular,
                AppearanceRows::Spacious => RowSize::Spacious,
            },
            tint: tint.color(),
            ..Look::default()
        };
        let stillness = match saved.stillness {
            AppearanceStillness::System => Stillness::System,
            AppearanceStillness::Always => Stillness::Always,
            AppearanceStillness::Never => Stillness::Never,
        };
        let pace = match saved.pace {
            AppearancePace::Slow => Pace::Slow,
            AppearancePace::Base => Pace::Base,
            AppearancePace::Quick => Pace::Quick,
        };
        let scale = saved.scale.clamp(MIN_SCALE, MAX_SCALE);
        let overrides = ThemeOverrides::default();
        Chrome::set_rounding(look.rounding, cx);
        Theme::set(look, &overrides, cx);
        apply(stillness, pace, cx);
        Self {
            look,
            overrides,
            tint,
            stillness,
            pace,
            scale,
        }
    }

    pub fn look(&self) -> Look {
        self.look
    }

    pub fn tint(&self) -> Tint {
        self.tint
    }

    pub fn overrides(&self) -> ThemeOverrides {
        self.overrides.clone()
    }

    pub fn stillness(&self) -> Stillness {
        self.stillness
    }

    pub fn pace(&self) -> Pace {
        self.pace
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn set_kind(&mut self, kind: ThemeKind, cx: &mut Context<Self>) {
        if self.look.kind == kind {
            return;
        }
        self.look.kind = kind;
        self.retheme(cx);
        self.persist(cx);
    }

    /// Dark and light, by the theme kind on show, with `ThemeKind::System` resolved first so the
    /// toggle always flips what the listener sees.
    pub fn toggle_kind(&mut self, cx: &mut Context<Self>) {
        let shown = match self.look.kind {
            ThemeKind::System => self.look.kind.resolved(cx),
            kind => kind,
        };
        self.look.kind = match shown {
            ThemeKind::Light => ThemeKind::Dark,
            _ => ThemeKind::Light,
        };
        self.retheme(cx);
        self.persist(cx);
    }

    pub fn set_rounding(&mut self, rounding: Rounding, cx: &mut Context<Self>) {
        if self.look.rounding == rounding {
            return;
        }
        self.look.rounding = rounding;
        Chrome::set_rounding(rounding, cx);
        self.resize(cx);
        self.persist(cx);
    }

    pub fn set_rows(&mut self, rows: RowSize, cx: &mut Context<Self>) {
        if self.look.rows == rows {
            return;
        }
        self.look.rows = rows;
        self.resize(cx);
        self.persist(cx);
    }

    pub fn set_font(&mut self, font: f32, cx: &mut Context<Self>) {
        let font = font.clamp(MIN_FONT, MAX_FONT);
        if self.look.font == font {
            return;
        }
        self.look.font = font;
        self.resize(cx);
        self.persist(cx);
    }

    pub fn set_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        let scale =
            ((scale.clamp(MIN_SCALE, MAX_SCALE) * 100.).round() / 100.).clamp(MIN_SCALE, MAX_SCALE);
        if self.scale == scale {
            return;
        }
        self.scale = scale;
        self.persist(cx);
        cx.refresh_windows();
        cx.notify();
    }

    pub fn set_tint(&mut self, tint: Tint, cx: &mut Context<Self>) {
        if self.tint == tint {
            return;
        }
        self.tint = tint;
        self.look.tint = tint.color();
        self.retheme(cx);
        self.persist(cx);
    }

    pub fn set_pace(&mut self, pace: Pace, cx: &mut Context<Self>) {
        if self.pace == pace {
            return;
        }
        self.pace = pace;
        self.motion(cx);
        self.persist(cx);
    }

    pub fn set_stillness(&mut self, stillness: Stillness, cx: &mut Context<Self>) {
        if self.stillness == stillness {
            return;
        }
        self.stillness = stillness;
        self.motion(cx);
        self.persist(cx);
    }

    /// The OS preference moved while the look follows it: crossfade the palette over, as the
    /// window's appearance observation asks.
    pub(crate) fn system_changed(&mut self, changed: bool, cx: &mut Context<Self>) {
        if self.look.kind != ThemeKind::System || !changed {
            return;
        }
        self.retheme(cx);
    }

    /// Saves the current look, tint and motion settings for the next launch.
    fn persist(&self, cx: &mut Context<Self>) {
        let prefs = AppearancePrefs {
            theme: match self.look.kind {
                ThemeKind::System => AppearanceTheme::System,
                ThemeKind::Dark => AppearanceTheme::Dark,
                ThemeKind::Light => AppearanceTheme::Light,
            },
            rounding: match self.look.rounding {
                Rounding::Square => AppearanceRounding::Square,
                Rounding::Subtle => AppearanceRounding::Subtle,
                Rounding::Rounded => AppearanceRounding::Rounded,
                Rounding::Round => AppearanceRounding::Round,
            },
            rows: match self.look.rows {
                RowSize::Compact => AppearanceRows::Compact,
                RowSize::Regular => AppearanceRows::Regular,
                RowSize::Spacious => AppearanceRows::Spacious,
            },
            font: self.look.font,
            scale: self.scale,
            tint: self.tint.saved(),
            stillness: match self.stillness {
                Stillness::System => AppearanceStillness::System,
                Stillness::Always => AppearanceStillness::Always,
                Stillness::Never => AppearanceStillness::Never,
            },
            pace: match self.pace {
                Pace::Slow => AppearancePace::Slow,
                Pace::Base => AppearancePace::Base,
                Pace::Quick => AppearancePace::Quick,
            },
        };
        AppearanceStore::global(cx).update(cx, |store, cx| store.set(prefs, cx));
    }

    /// Crossfades the palette, for a change the listener should see as one move.
    fn retheme(&mut self, cx: &mut Context<Self>) {
        Theme::fade(self.look, &self.overrides, cx);
        cx.refresh_windows();
        cx.notify();
    }

    /// Swaps the theme at once, for changes of size that need no crossfade.
    fn resize(&mut self, cx: &mut Context<Self>) {
        Theme::set(self.look, &self.overrides, cx);
        cx.refresh_windows();
        cx.notify();
    }

    fn motion(&mut self, cx: &mut Context<Self>) {
        apply(self.stillness, self.pace, cx);
        cx.notify();
    }
}

impl Render for Appearance {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // The entity is a state holder, not a view; the root keeps it off the tree.
        div()
    }
}
