//! HTTP transport abstraction.
//!
//! The client speaks to a `Transport`, not to reqwest directly, so tests can
//! inject a mock and `state` never sees a reqwest type. `ReqwestTransport` is
//! the only place a reqwest client is constructed, and it must be built after
//! the app installs the rustls crypto provider (`rustls-no-provider` feature).

use std::fmt;
use std::time::Duration;

use crate::error::ApiError;

/// A prepared HTTP request. Headers carry the bearer token, so the `Debug`
/// implementation redacts `Authorization` and the body — the token must never
/// reach a log.
#[derive(Clone)]
pub struct HttpRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequest")
            .field("url", &self.url)
            .field(
                "headers",
                &self
                    .headers
                    .iter()
                    .map(|(name, value)| {
                        if name.eq_ignore_ascii_case("authorization") {
                            (name.clone(), "[redacted]".to_string())
                        } else {
                            (name.clone(), value.clone())
                        }
                    })
                    .collect::<Vec<_>>(),
            )
            .field(
                "body",
                &format_args!("<{} bytes redacted>", self.body.len()),
            )
            .finish()
    }
}

/// A transport-level response. The `Debug` implementation mirrors
/// `HttpRequest`: bodies are redacted so a GraphQL payload can never reach a
/// log, and `Authorization` values are dropped for symmetry.
#[derive(Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field(
                "headers",
                &self
                    .headers
                    .iter()
                    .map(|(name, value)| {
                        if name.eq_ignore_ascii_case("authorization") {
                            (name.clone(), "[redacted]".to_string())
                        } else {
                            (name.clone(), value.clone())
                        }
                    })
                    .collect::<Vec<_>>(),
            )
            .field(
                "body",
                &format_args!("<{} bytes redacted>", self.body.len()),
            )
            .finish()
    }
}

impl HttpResponse {
    /// Case-insensitive single header lookup (first match wins).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Body decoded as UTF-8; non-UTF-8 bodies become a parse error.
    pub fn body_text(&self) -> Result<&str, ApiError> {
        std::str::from_utf8(&self.body)
            .map_err(|_| ApiError::Parse("response body is not valid utf-8".to_string()))
    }
}

/// Transport failure before a status code exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    Timeout,
    /// Connection could not be established or was dropped.
    Connect(String),
    /// Request/response body transfer or decode failure.
    Body(String),
    Other(String),
}

impl TransportError {
    /// True for connection establishment/drop failures; queries retry these
    /// exactly once (single retry for dropped connections), mutations never do.
    pub fn is_connect(&self) -> bool {
        matches!(self, TransportError::Connect(_))
    }
}

/// Sends prepared requests. Implementations must not log bodies or
/// authorization values.
#[async_trait::async_trait]
pub trait Transport: Send + Sync {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError>;

    /// A plain GET for non-AniList integrations: the state layer reaches a
    /// local player's HTTP interface (VLC's `status.xml`) through the same
    /// client. No bearer token is added and no GraphQL envelope is parsed —
    /// the caller owns the URL, the headers and the body. The default
    /// refuses, so test and stub transports stay untouched.
    async fn get(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let _ = request;
        Err(TransportError::Other(
            "this transport does not support plain GET requests".to_owned(),
        ))
    }
}

/// Production transport on top of reqwest.
#[derive(Clone)]
pub struct ReqwestTransport {
    client: reqwest::Client,
}

impl fmt::Debug for ReqwestTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReqwestTransport").finish_non_exhaustive()
    }
}

impl ReqwestTransport {
    /// Builds the shared client. Call **after** installing the rustls crypto
    /// provider; reqwest is compiled with `rustls-no-provider`.
    pub fn new(total_timeout: Duration, connect_timeout: Duration) -> Result<Self, ApiError> {
        let client = reqwest::Client::builder()
            .timeout(total_timeout)
            .connect_timeout(connect_timeout)
            // The GraphQL endpoint is a single fixed URL; redirects would only
            // hide misconfiguration.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("AniMoe/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| ApiError::Config(format!("reqwest client: {error}")))?;
        Ok(Self { client })
    }

    /// Wraps an existing client (for tests or advanced wiring).
    pub fn from_client(client: reqwest::Client) -> Self {
        Self { client }
    }
}

#[async_trait::async_trait]
impl Transport for ReqwestTransport {
    /// The GraphQL endpoint contract is always `POST`, so the method is fixed
    /// here instead of carried on `HttpRequest`.
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let mut builder = self.client.post(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        let response = builder.body(request.body).send().await;
        match response {
            Ok(response) => {
                let status = response.status().as_u16();
                let headers = response
                    .headers()
                    .iter()
                    .map(|(name, value)| {
                        (
                            name.as_str().to_string(),
                            value.to_str().unwrap_or("").to_string(),
                        )
                    })
                    .collect();
                let body = response.bytes().await;
                match body {
                    Ok(bytes) => Ok(HttpResponse {
                        status,
                        headers,
                        body: bytes.to_vec(),
                    }),
                    Err(error) => Err(classify_error(error)),
                }
            }
            Err(error) => Err(classify_error(error)),
        }
    }

    /// The plain GET for local player integrations. The shared client's
    /// no-redirect policy stands: a localhost interface answers directly or
    /// fails.
    async fn get(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let mut builder = self.client.get(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        let response = builder.send().await;
        match response {
            Ok(response) => {
                let status = response.status().as_u16();
                let headers = response
                    .headers()
                    .iter()
                    .map(|(name, value)| {
                        (
                            name.as_str().to_string(),
                            value.to_str().unwrap_or("").to_string(),
                        )
                    })
                    .collect();
                let body = response.bytes().await;
                match body {
                    Ok(bytes) => Ok(HttpResponse {
                        status,
                        headers,
                        body: bytes.to_vec(),
                    }),
                    Err(error) => Err(classify_error(error)),
                }
            }
            Err(error) => Err(classify_error(error)),
        }
    }
}

fn classify_error(error: reqwest::Error) -> TransportError {
    let detail = error_chain(&error);
    if error.is_timeout() {
        TransportError::Timeout
    } else if error.is_connect() {
        TransportError::Connect(detail)
    } else if error.is_body() || error.is_decode() {
        TransportError::Body(detail)
    } else {
        TransportError::Other(detail)
    }
}

/// Formats the full error chain; `reqwest`'s Display only names the outer
/// layer (e.g. "error decoding response body") and hides the transport cause
/// needed to diagnose failures on platforms without a terminal.
fn error_chain(error: &dyn std::error::Error) -> String {
    let mut detail = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        detail.push_str(": ");
        detail.push_str(&cause.to_string());
        source = cause.source();
    }
    detail
}
