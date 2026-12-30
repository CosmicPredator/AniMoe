use std::sync::LazyLock;
use std::time::Duration;

use gpui::{FontFeatureTag, FontFeatures, SharedString};

/// Built once and shared, since every clock and number column on screen asks for it each frame.
static TABULAR: LazyLock<FontFeatures> =
    LazyLock::new(|| FontFeatures::new([(FontFeatureTag::expect_valid(*b"tnum"), 1)]));

#[allow(
    dead_code,
    reason = "airing/clock formatter for the Home/Airing screens"
)]
pub fn clock(value: Duration) -> SharedString {
    let total = value.as_secs();
    let hours = total / 3600;
    let minutes = total % 3600 / 60;
    let seconds = total % 60;
    match hours {
        0 => SharedString::from(format!("{minutes}:{seconds:02}")),
        _ => SharedString::from(format!("{hours}:{minutes:02}:{seconds:02}")),
    }
}

/// Font features that give every digit the same width, so a column of clock
/// values lines up like monospace text while staying in the UI font.
pub fn tabular() -> FontFeatures {
    TABULAR.clone()
}
