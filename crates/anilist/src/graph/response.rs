//! GraphQL envelope and wire error parsing.
//!
//! A `200` response may still carry GraphQL errors: partial `data` + `errors`
//! means the data is usable, while `data: null` + errors is a failure. The
//! `validation` map values can be arrays of strings or bare strings; parsing
//! is lenient.

use std::collections::HashMap;

use serde::Deserialize;

use crate::error::{ErrorLocation, GraphqlError, ValidationIssue};

/// Top-level GraphQL response envelope.
#[derive(Debug, Deserialize)]
pub(crate) struct Envelope<T> {
    pub data: Option<T>,
    #[serde(default)]
    pub errors: Option<Vec<WireGraphqlError>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireGraphqlError {
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub status: Option<i64>,
    #[serde(default)]
    pub locations: Option<Vec<WireErrorLocation>>,
    #[serde(default)]
    pub validation: Option<HashMap<String, serde_json::Value>>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub(crate) struct WireErrorLocation {
    #[serde(default)]
    pub line: Option<i64>,
    #[serde(default)]
    pub column: Option<i64>,
}

impl WireGraphqlError {
    /// Converts into the public [`GraphqlError`], never failing on odd shapes.
    pub(crate) fn to_model(&self) -> GraphqlError {
        GraphqlError {
            message: self
                .message
                .clone()
                .unwrap_or_else(|| "unknown GraphQL error".to_string()),
            status: self.status.and_then(|value| u16::try_from(value).ok()),
            locations: self
                .locations
                .as_ref()
                .map(|list| {
                    list.iter()
                        .map(|location| ErrorLocation {
                            line: location.line.unwrap_or(0).clamp(0, u32::MAX as i64) as u32,
                            column: location.column.unwrap_or(0).clamp(0, u32::MAX as i64) as u32,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            validation: self
                .validation
                .as_ref()
                .map(|map| {
                    map.iter()
                        .map(|(field, value)| ValidationIssue {
                            field: field.clone(),
                            messages: validation_messages(value),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }
}

/// Extracts string messages from a `validation` entry, which AniList emits as
/// either an array of strings or a single string.
fn validation_messages(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        serde_json::Value::String(text) => vec![text.clone()],
        _ => Vec::new(),
    }
}

/// Converts all wire errors; used for both partial-data warnings and
/// `data: null` failures.
pub(crate) fn convert_errors(errors: &[WireGraphqlError]) -> Vec<GraphqlError> {
    errors.iter().map(WireGraphqlError::to_model).collect()
}
