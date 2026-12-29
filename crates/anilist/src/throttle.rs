//! Client-side rate limiting: a token bucket with a penalty window.
//!
//! Defaults are deliberately conservative: **25 requests/minute** with burst
//! capacity 4 — below the currently documented degraded limit of 30/min and
//! far below the normal 90/min. The config is public so the limit can be
//! raised if the API is restored.
//!
//! On HTTP 429 the bucket is drained and blocked for `Retry-After` (+ a small
//! grace). If `Retry-After` is absent, `X-RateLimit-Reset` (a Unix timestamp)
//! minus now is used; if both are absent a 60 s default applies. Waits
//! derived from reset headers are capped at one hour so a malformed header
//! can never block the limiter for longer.

use std::sync::Mutex;
use std::time::{Duration, SystemTime};

// Block windows use tokio's clock (`tokio::time::Instant`) so tests can
// pause/advance time and so the wait sleeps line up with the windows.
use tokio::time::Instant;

/// Rate limiter tuning.
#[derive(Clone, Debug)]
pub struct RateLimitConfig {
    /// Maximum burst size (tokens held at once).
    pub capacity: f64,
    /// Token refill rate (tokens per second).
    pub refill_per_second: f64,
    /// How many times a rate-limited *query* may retry within `max_retry_wait`.
    pub max_retries: u8,
    /// Extra wait added after every penalty window.
    pub retry_grace: Duration,
    /// Retry only while the server wait is at most this long.
    pub max_retry_wait: Duration,
    /// Wait used when the server sends neither `Retry-After` nor a reset time.
    pub default_retry_after: Duration,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            capacity: 4.0,
            // Current docs: degraded 30/min limit; stay below it.
            refill_per_second: 25.0 / 60.0,
            max_retries: 2,
            retry_grace: Duration::from_secs(1),
            max_retry_wait: Duration::from_secs(10),
            default_retry_after: Duration::from_secs(60),
        }
    }
}

/// Upper bound for any wait derived from a reset header so a malformed or
/// absurd `X-RateLimit-Reset` can never brick the limiter for years.
const MAX_RESET_WAIT: Duration = Duration::from_secs(3600);

/// Immutable view of the limiter state, safe to render in a UI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RateLimitSnapshot {
    pub tokens: f64,
    pub blocked_for: Duration,
    pub limit: Option<u32>,
    pub remaining: Option<u32>,
}

#[derive(Debug, Default)]
struct Inner {
    tokens: f64,
    last_refill: Option<Instant>,
    blocked_until: Option<Instant>,
    limit: Option<u32>,
    remaining: Option<u32>,
}

/// Shared token-bucket rate limiter.
pub struct RateLimiter {
    config: RateLimitConfig,
    inner: Mutex<Inner>,
}

impl RateLimiter {
    pub fn new(config: RateLimitConfig) -> Self {
        let tokens = config.capacity;
        Self {
            config,
            inner: Mutex::new(Inner {
                tokens,
                ..Inner::default()
            }),
        }
    }

    pub fn config(&self) -> &RateLimitConfig {
        &self.config
    }

    /// Waits until at least one token is available and consumes it.
    ///
    /// While the limiter is penalized (after a 429) this sleeps out the
    /// remaining block window first, so callers re-enter after the server's
    /// `Retry-After` has elapsed.
    pub async fn acquire(&self) {
        loop {
            let wait = {
                let mut inner = self.inner.lock().expect("rate limiter lock");
                let now = Instant::now();
                self.refill(&mut inner, now);
                if let Some(until) = inner.blocked_until {
                    if until > now {
                        until - now
                    } else {
                        inner.blocked_until = None;
                        Duration::ZERO
                    }
                } else if inner.tokens >= 1.0 {
                    inner.tokens -= 1.0;
                    return;
                } else {
                    let deficit = 1.0 - inner.tokens;
                    Duration::from_secs_f64((deficit / self.config.refill_per_second).min(3600.0))
                }
                // lock dropped here
            };
            if wait.is_zero() {
                continue;
            }
            tokio::time::sleep(wait).await;
        }
    }

    /// Drains the bucket and blocks for `retry_after` (+ grace) after a 429.
    ///
    /// The window never exceeds the configured retry bound: a longer server
    /// wait would hold *every later request* inside `acquire` for its whole
    /// length — a user-visible "loading forever" — so it is capped and the
    /// excess surfaces as a rate-limited failure instead.
    pub fn penalize(&self, retry_after: Duration) {
        let retry_after = retry_after.min(self.config.max_retry_wait);
        let mut inner = self.inner.lock().expect("rate limiter lock");
        inner.tokens = 0.0;
        let until = Instant::now() + retry_after + self.config.retry_grace;
        inner.blocked_until = Some(match inner.blocked_until {
            Some(existing) if existing > until => existing,
            _ => until,
        });
    }

    /// Records `X-RateLimit-*` headers from any response. When the server
    /// reports zero remaining requests with a reset time, the bucket drains
    /// until that time.
    pub fn note_headers(
        &self,
        limit: Option<u32>,
        remaining: Option<u32>,
        reset_at: Option<SystemTime>,
    ) {
        let mut inner = self.inner.lock().expect("rate limiter lock");
        inner.limit = limit;
        inner.remaining = remaining;
        if let Some(reset_at) = reset_at.filter(|_| remaining == Some(0)) {
            let wait = reset_at
                .duration_since(SystemTime::now())
                .unwrap_or(Duration::ZERO)
                .min(MAX_RESET_WAIT);
            let until = Instant::now() + wait + self.config.retry_grace;
            inner.blocked_until = Some(match inner.blocked_until {
                Some(existing) if existing > until => existing,
                _ => until,
            });
            inner.tokens = 0.0;
        }
    }

    /// Current state for diagnostics and UI badges.
    pub fn snapshot(&self) -> RateLimitSnapshot {
        let inner = self.inner.lock().expect("rate limiter lock");
        let now = Instant::now();
        let blocked_for = inner
            .blocked_until
            .and_then(|until| until.checked_duration_since(now))
            .unwrap_or(Duration::ZERO);
        RateLimitSnapshot {
            tokens: inner.tokens,
            blocked_for,
            limit: inner.limit,
            remaining: inner.remaining,
        }
    }

    fn refill(&self, inner: &mut Inner, now: Instant) {
        let last = inner.last_refill.unwrap_or(now);
        inner.last_refill = Some(now);
        let elapsed = now.duration_since(last).as_secs_f64();
        if elapsed > 0.0 && inner.tokens < self.config.capacity {
            inner.tokens =
                (inner.tokens + elapsed * self.config.refill_per_second).min(self.config.capacity);
        }
    }
}
