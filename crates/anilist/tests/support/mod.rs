//! Shared test harness: `MockTransport`, fixture loading, client builders.
//!
//! Rules enforced here: no reqwest construction, no live network, no global
//! tracing subscriber. The limiter is configured for determinism (instant
//! refill, zero-to-default grace) and tests rely on `start_paused` tokio
//! time to auto-advance any sleeps.
#![allow(dead_code)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anilist::transport::{HttpRequest, HttpResponse, Transport, TransportError};

/// Scripted transport: pops queued responses in order and records requests.
pub struct MockTransport {
    responses: Mutex<VecDeque<Result<HttpResponse, TransportError>>>,
    requests: Mutex<Vec<HttpRequest>>,
}

impl MockTransport {
    pub fn new(responses: impl IntoIterator<Item = Result<HttpResponse, TransportError>>) -> Self {
        Self {
            responses: Mutex::new(responses.into_iter().collect()),
            requests: Mutex::new(Vec::new()),
        }
    }

    /// A plain JSON response with no extra headers.
    pub fn json(status: u16, body: impl Into<Vec<u8>>) -> Result<HttpResponse, TransportError> {
        Self::with_headers(status, &[], body)
    }

    /// A JSON response with additional headers (rate limiting tests).
    pub fn with_headers(
        status: u16,
        headers: &[(&str, &str)],
        body: impl Into<Vec<u8>>,
    ) -> Result<HttpResponse, TransportError> {
        Ok(HttpResponse {
            status,
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
                .collect(),
            body: body.into(),
        })
    }

    pub fn requests(&self) -> Vec<HttpRequest> {
        self.requests.lock().expect("mock requests lock").clone()
    }

    pub fn request_count(&self) -> usize {
        self.requests.lock().expect("mock requests lock").len()
    }
}

#[async_trait::async_trait]
impl Transport for MockTransport {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        self.requests
            .lock()
            .expect("mock requests lock")
            .push(request);
        self.responses
            .lock()
            .expect("mock responses lock")
            .pop_front()
            .expect("test scripted more requests than responses")
    }
}

/// Reads a fixture file from `tests/fixtures/`.
pub fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(path).expect("fixture exists")
}

/// Parses a recorded request body into JSON.
pub fn body_value(request: &HttpRequest) -> serde_json::Value {
    serde_json::from_slice(&request.body).expect("request body is JSON")
}

/// Deterministic limiter: instant refill so retry loops are not timing-bound;
/// default grace/max_retry_wait/default_retry_after are kept where tests
/// assert penalization.
pub fn test_limiter() -> Arc<anilist::throttle::RateLimiter> {
    Arc::new(anilist::throttle::RateLimiter::new(
        anilist::throttle::RateLimitConfig {
            capacity: 4.0,
            refill_per_second: 1_000_000_000.0,
            max_retries: 2,
            retry_grace: Duration::from_secs(1),
            max_retry_wait: Duration::from_secs(10),
            default_retry_after: Duration::from_secs(60),
        },
    ))
}

/// Builds a client over the given transport with an empty token source.
pub fn client(transport: Arc<MockTransport>) -> anilist::AniList {
    anilist::AniList::new(anilist::Config::new(
        transport as Arc<dyn Transport>,
        anilist::TokenSource::new(None),
        test_limiter(),
    ))
}

/// Builds a client with a preset token.
pub fn client_with_token(transport: Arc<MockTransport>, token: &str) -> anilist::AniList {
    anilist::AniList::new(anilist::Config::new(
        transport as Arc<dyn Transport>,
        anilist::TokenSource::new(Some(anilist::token::SecretToken::new(token.to_string()))),
        test_limiter(),
    ))
}
