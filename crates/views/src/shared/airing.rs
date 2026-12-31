//! Upcoming airing schedule shared between the title-bar popup and the
//! library entries the Home page already loads.

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{App, SharedString};
use router::MediaKind;
use state::{Library, LibraryState, MediaId, MediaListEntry};

use crate::shared::date::timezone_offset;

/// One library entry whose media has a next airing.
pub(crate) struct Item {
    pub kind: MediaKind,
    pub media_id: MediaId,
    pub entry: MediaListEntry,
}

/// The upcoming schedule derived from both libraries on screen.
pub(crate) enum Feed {
    Loading,
    Failed(String),
    Ready(Vec<Item>),
}

/// Builds the upcoming schedule, soonest first, from the anime and manga libraries.
pub(crate) fn feed(cx: &App) -> Feed {
    let libraries = [
        Library::for_kind(cx, state::MediaKind::Anime),
        Library::for_kind(cx, state::MediaKind::Manga),
    ];
    if libraries
        .iter()
        .any(|library| library.read(cx).is_loading())
    {
        return Feed::Loading;
    }
    if let Some(reason) = libraries
        .iter()
        .filter_map(|library| {
            let library = library.read(cx);
            (matches!(library.state(), LibraryState::Failed(_)) && library.count_all() == 0)
                .then(|| library.error().unwrap_or_default().to_owned())
        })
        .next()
    {
        return Feed::Failed(reason);
    }

    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for library in libraries {
        let library = library.read(cx);
        for index in 0..library.count_all() {
            let Some(entry) = library.entry_at(None, index) else {
                continue;
            };
            if !seen.insert(entry.media_id) {
                continue;
            }
            let has_airing = entry
                .media
                .as_ref()
                .and_then(|media| media.next_airing.as_ref())
                .is_some();
            if has_airing {
                items.push(Item {
                    kind: match entry.kind {
                        state::MediaKind::Anime => MediaKind::Anime,
                        state::MediaKind::Manga => MediaKind::Manga,
                    },
                    media_id: entry.media_id,
                    entry: entry.clone(),
                });
            }
        }
    }
    items.sort_by_key(|item| {
        item.entry
            .media
            .as_ref()
            .and_then(|media| media.next_airing.as_ref())
            .map(|next| next.airing_at)
            .unwrap_or(u64::MAX)
    });
    Feed::Ready(items)
}

/// The local calendar day a unix airing stamp falls on.
pub(crate) fn day_key(airing_at: u64, cx: &App) -> i64 {
    let offset = timezone_offset(cx).unwrap_or(0);
    (airing_at as i64 + offset).div_euclid(86_400)
}

/// A day-group heading for an airing stamp: "Today · Thu, Dec 31",
/// "Tomorrow · Fri, Jan 1", or "Sat, Jan 2".
pub(crate) fn day_heading(airing_at: u64, cx: &App) -> SharedString {
    let offset = timezone_offset(cx).unwrap_or(0);
    let days = (airing_at as i64 + offset).div_euclid(86_400);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or(0);
    let today = (now + offset).div_euclid(86_400);
    const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let weekday = WEEKDAYS[(days + 4).rem_euclid(7) as usize];
    let (month, day) = month_day(days);
    let date = format!("{weekday}, {} {day}", MONTHS[month - 1]);
    match days - today {
        0 => SharedString::from(format!("Today · {date}")),
        1 => SharedString::from(format!("Tomorrow · {date}")),
        -1 => SharedString::from(format!("Yesterday · {date}")),
        _ => SharedString::from(date),
    }
}

/// The local clock time of an airing stamp: "16:05".
pub(crate) fn clock_time(airing_at: u64, cx: &App) -> SharedString {
    let local = airing_at as i64 + timezone_offset(cx).unwrap_or(0);
    let hours = local.rem_euclid(86_400) / 3_600;
    let minutes = local.rem_euclid(3_600) / 60;
    SharedString::from(format!("{hours:02}:{minutes:02}"))
}

/// The countdown an airing row reads: "in 1h 0m", "in 2d 4h", "in 45m".
pub(crate) fn countdown_short(seconds: u64) -> SharedString {
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    let tail = match (days, hours, minutes) {
        (d, _, _) if d > 0 => format!("{d}d {hours}h"),
        (0, h, _) if h > 0 => format!("{h}h {minutes}m"),
        (_, _, m) => format!("{m}m"),
    };
    SharedString::from(format!("in {tail}"))
}

/// The month and day-of-month a unix day count falls in, Hinnant's civil-from-days.
fn month_day(days: i64) -> (usize, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let day = doy - (153 * mp + 2) / 5 + 1;
    (month as usize, day as u32)
}
