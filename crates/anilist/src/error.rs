//! API error taxonomy.
//!
//! Classification rules (verified against current docs):
//! - `401` → [`ApiError::Auth`] (invalid/expired token).
//! - `403` → [`ApiError::Http`] (API disabled or IP blocked; **not** auth).
//! - `404` → [`ApiError::NotFound`].
//! - GraphQL errors can arrive with HTTP 200; partial `data` + `errors`
//!   returns the data, `data: null` + errors → [`ApiError::Graphql`].

use std::time::Duration;

/// A GraphQL error from the response envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphqlError {
    pub message: String,
    /// HTTP-ish status embedded by AniList (e.g. 429, 400).
    pub status: Option<u16>,
    pub locations: Vec<ErrorLocation>,
    /// Field validation issues from the `validation` map.
    pub validation: Vec<ValidationIssue>,
}

/// Source location of an error in the query document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorLocation {
    pub line: u32,
    pub column: u32,
}

/// One validation issue: field name plus its error messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationIssue {
    pub field: String,
    pub messages: Vec<String>,
}

/// Everything that can fail inside the AniList client.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("request timed out")]
    Timeout,
    #[error("network error: {0}")]
    Network(String),
    #[error("rate limited; retry after {retry_after:?}")]
    RateLimited { retry_after: Duration },
    /// A GraphQL error from the response envelope. The message reads the
    /// first API error, so a refused document names the field or argument
    /// that broke it instead of a bare "GraphQL error".
    #[error("GraphQL error{}: {}", .status.map(|status| format!(" (HTTP {status})")).unwrap_or_default(), .errors.first().map(|error| error.message.clone()).unwrap_or_else(|| "unknown".to_owned()))]
    Graphql {
        status: Option<u16>,
        errors: Vec<GraphqlError>,
    },
    #[error("HTTP {status}")]
    Http { status: u16, body: Option<String> },
    #[error("authentication required")]
    Auth,
    #[error("not found")]
    NotFound,
    #[error("parse error: {0}")]
    Parse(String),
    #[error("cache error: {0}")]
    Cache(String),
    #[error("configuration error: {0}")]
    Config(String),
}

impl ApiError {
    /// True for authentication failures (`401`, invalid token). Deliberately
    /// false for `403`, which means API-disabled/blocked, not signed-out.
    pub fn is_auth(&self) -> bool {
        matches!(self, ApiError::Auth)
    }

    /// True for transport-level failures the user can plausibly recover by
    /// waiting for connectivity: timeouts and network errors.
    pub fn is_connectivity(&self) -> bool {
        matches!(self, ApiError::Timeout | ApiError::Network(_))
    }

    /// True when the same query may succeed on retry: timeouts, network
    /// errors and HTTP 5xx. Mutations must not consult this for auto-retry.
    pub fn is_retryable(&self) -> bool {
        match self {
            ApiError::Timeout | ApiError::Network(_) => true,
            ApiError::Http { status, .. } => *status >= 500,
            _ => false,
        }
    }

    /// Server-provided wait time for rate limited requests.
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            ApiError::RateLimited { retry_after } => Some(*retry_after),
            _ => None,
        }
    }
}
