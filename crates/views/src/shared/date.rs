//! Unix-stamp formatting shared by the screens that show a review's or an
//! activity's age.

/// How long ago a stamp was, in words; older than a week reads as its date.
pub(crate) fn relative_time(seconds: Option<u64>) -> gpui::SharedString {
    let Some(seconds) = seconds else {
        return "—".into();
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default();
    let elapsed = now.saturating_sub(seconds);
    if elapsed < 60 {
        return "Just now".into();
    }
    if elapsed < 3_600 {
        return format!("{} minutes ago", (elapsed / 60).max(2)).into();
    }
    if elapsed < 86_400 {
        return format!("{} hours ago", elapsed / 3_600).into();
    }
    if elapsed < 7 * 86_400 {
        return format!("{} days ago", elapsed / 86_400).into();
    }
    calendar_date(seconds).into()
}

/// A unix stamp as "Oct 2, 2026" — Howard Hinnant's civil_from_days, so no
/// date library joins the views crate.
pub(crate) fn calendar_date(seconds: u64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = (seconds / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 {
        era * 400 + yoe + 1
    } else {
        era * 400 + yoe
    };
    let day = doy - (153 * mp + 2) / 5 + 1;
    format!(
        "{} {day}, {year}",
        MONTHS[(month as usize).clamp(1, 12) - 1]
    )
}
