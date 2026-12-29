//! Score display: the raw 0–100 number every list entry stores, read in the
//! account's chosen display format.
//!
//! AniList stores every score as raw 0–100 and never rewrites it when the
//! account's `scoreFormat` changes (verified on docs.anilist.co and the
//! AniList forum): the 5-star system uses the raw steps 10, 30, 50, 70, 90
//! and the 3-smiley system 35, 60, 85. The library keeps storing raw; these
//! helpers only translate for display and input.

use gpui::App;

use crate::library::Score;
use crate::session::Session;

// The domain vocabulary a view may name.
pub use anilist::model::user::ScoreFormat;

/// The account's score display format, straight from the signed-in viewer;
/// the 100-point scale where there is no viewer or no stored preference.
pub fn score_format(cx: &App) -> ScoreFormat {
    Session::global(cx)
        .read(cx)
        .viewer()
        .and_then(|viewer| viewer.options.score_format)
        .unwrap_or(ScoreFormat::Point100)
}

/// Renders a raw 0–100 score in `format`. The mappings follow AniList's own
/// display rules:
///
/// | format            | raw → label                                            |
/// |-------------------|--------------------------------------------------------|
/// | `Point100`        | `85`                                                    |
/// | `Point10Decimal`  | `raw / 10`, one decimal (`85` → `8.5`)                  |
/// | `Point10`         | `raw / 10` rounded to a whole number (`85` → `9`)       |
/// | `Point5`          | `((raw + 10) / 20).round()` of 5, as `★★★★☆` (`70` → 4) |
/// | `Point3`          | `35` → `:(`, `60` → `:|`, `85` → `:)` — text smileys,   |
/// |                   | not icons (the icon set carries no smiley glyphs)       |
///
/// A raw `0` means "no score" on every scale and renders as `0`, exactly as
/// the table did before the formats existed.
pub fn score_label(format: ScoreFormat, score: Score) -> String {
    let Score(raw) = score;
    // A raw 0 is "no score" on every scale, and reads the same everywhere.
    if raw == 0. {
        return "0".to_owned();
    }
    match format {
        ScoreFormat::Point100 => format!("{raw:.0}"),
        ScoreFormat::Point10Decimal => format!("{:.1}", raw / 10.),
        ScoreFormat::Point10 => format!("{}", (raw / 10.).round() as u32),
        ScoreFormat::Point5 => {
            let stars = ((raw + 10.) / 20.).round().clamp(1., 5.) as usize;
            format!("{}{}", "★".repeat(stars), "☆".repeat(5 - stars))
        }
        ScoreFormat::Point3 => match raw as u32 {
            value if value <= 35 => ":(".to_owned(),
            value if value <= 60 => ":|".to_owned(),
            _ => ":)".to_owned(),
        },
        ScoreFormat::Unknown => format!("{raw:.0}"),
    }
}

/// The hint a score field shows for `format`.
pub fn score_hint(format: ScoreFormat) -> &'static str {
    match format {
        ScoreFormat::Point100 => "0–100 · empty clears the score",
        ScoreFormat::Point10Decimal => "0–10, one decimal · empty clears the score",
        ScoreFormat::Point10 => "0–10 · empty clears the score",
        ScoreFormat::Point5 => "1–5 stars · empty clears the score",
        ScoreFormat::Point3 => "1–3 smileys · empty clears the score",
        ScoreFormat::Unknown => "0–100 · empty clears the score",
    }
}

/// Parses a score typed in `format`'s own scale into the raw 0–100 the
/// library stores — the inverse of [`score_label`]. The 5-star and smiley
/// scales write AniList's own raw steps (10, 30, 50, 70, 90 and 35, 60, 85),
/// so a saved entry reads back on every other display scale too.
pub fn score_from_input(format: ScoreFormat, text: &str) -> Option<Score> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let value: f32 = text.parse().ok()?;
    let raw = match format {
        ScoreFormat::Point100 | ScoreFormat::Unknown => value,
        ScoreFormat::Point10Decimal | ScoreFormat::Point10 => value * 10.,
        ScoreFormat::Point5 => match value as u32 {
            0 => 0.,
            stars => (stars as f32) * 20. - 10.,
        },
        ScoreFormat::Point3 => match value as u32 {
            0 => 0.,
            1 => 35.,
            2 => 60.,
            _ => 85.,
        },
    };
    match (0.0..=100.0).contains(&raw) {
        true => Some(Score(raw)),
        false => None,
    }
}
