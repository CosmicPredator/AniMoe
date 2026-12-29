//! Wire scalars: fuzzy dates and lenient `Json` fields.
//!
//! Returned dates are `{ year, month, day }` objects with nullable fields
//! (not the 8-digit `FuzzyDateInt`, which is only used for query filters).
//! `customLists(asArray: true)` returns JSON whose exact element shape the
//! official docs do not pin down; community evidence says
//! `[{ "name": "...", "enabled": true }]`, so parsing is lenient over both
//! the array-of-objects and legacy map shapes.

use serde::Deserialize;

use crate::model::list::CustomListRef;

/// Wire `FuzzyDate` object.
#[derive(Debug, Clone, Copy, Deserialize)]
pub(crate) struct WireFuzzyDate {
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub month: Option<i32>,
    #[serde(default)]
    pub day: Option<i32>,
}

impl WireFuzzyDate {
    /// Converts, clamping month/day into the model ranges.
    pub(crate) fn to_model(self) -> crate::model::date::FuzzyDate {
        crate::model::date::FuzzyDate {
            year: self.year,
            month: self.month.and_then(|m| u8::try_from(m.clamp(0, 12)).ok()),
            day: self.day.and_then(|d| u8::try_from(d.clamp(0, 31)).ok()),
        }
    }
}

/// Builds a `FuzzyDateInput` variable value (`{ year, month, day }`), with
/// unknown parts as `null` (never `0`, which means "unknown" to the API).
pub(crate) fn fuzzy_date_input(date: &crate::model::date::FuzzyDate) -> serde_json::Value {
    serde_json::json!({
        "year": date.year,
        "month": date.month,
        "day": date.day,
    })
}

/// Parses `customLists` JSON in any of the shapes seen in the wild:
/// - `[{ "name": "...", "enabled": true }]` (asArray, community-documented),
/// - `{ "name": true, ... }` (legacy JSON map shape),
/// - `null` → empty.
pub(crate) fn custom_lists_from_json(value: Option<&serde_json::Value>) -> Vec<CustomListRef> {
    match value {
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|item| {
                let name = item.get("name").and_then(|name| name.as_str())?;
                Some(CustomListRef {
                    name: name.to_string(),
                    enabled: item
                        .get("enabled")
                        .and_then(|enabled| enabled.as_bool())
                        .unwrap_or(true),
                })
            })
            .collect(),
        Some(serde_json::Value::Object(map)) => map
            .iter()
            .map(|(name, enabled)| CustomListRef {
                name: name.clone(),
                enabled: enabled.as_bool().unwrap_or(false),
            })
            .collect(),
        _ => Vec::new(),
    }
}
