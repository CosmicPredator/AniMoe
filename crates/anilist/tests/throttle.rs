//! Case 20: token-bucket rate limiter unit behavior.

use std::time::{Duration, SystemTime};

use anilist::throttle::{RateLimitConfig, RateLimiter};

fn config(capacity: f64, refill_per_second: f64) -> RateLimitConfig {
    RateLimitConfig {
        capacity,
        refill_per_second,
        max_retries: 2,
        retry_grace: Duration::from_secs(1),
        max_retry_wait: Duration::from_secs(10),
        default_retry_after: Duration::from_secs(60),
    }
}

#[tokio::test(start_paused = true)]
async fn acquire_consumes_from_capacity() {
    // Zero refill keeps the arithmetic exact; refill behavior is covered by
    // `acquire_waits_for_refill_when_empty`.
    let limiter = RateLimiter::new(config(2.0, 0.0));
    // Two acquires drain the bucket of 2.
    limiter.acquire().await;
    limiter.acquire().await;
    let snapshot = limiter.snapshot();
    assert!(snapshot.tokens < 0.5, "bucket drained: {}", snapshot.tokens);
    assert_eq!(snapshot.blocked_for, Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn acquire_waits_for_refill_when_empty() {
    let limiter = RateLimiter::new(config(2.0, 1_000_000.0));
    limiter.acquire().await;
    limiter.acquire().await;
    // Third acquire: with the fast refill this completes (auto-advanced in
    // paused time); with a slow refill it would wait for a full token.
    limiter.acquire().await;
}

#[tokio::test(start_paused = true)]
async fn penalize_drains_and_blocks() {
    let limiter = RateLimiter::new(config(2.0, 1_000_000.0));
    limiter.acquire().await;
    limiter.penalize(Duration::from_secs(30));

    let snapshot = limiter.snapshot();
    assert!(snapshot.tokens < 0.5, "tokens drained to 0");
    // 30 s exceeds the 10 s retry bound, so the block is clamped to that
    // bound plus the grace period.
    let expected = limiter.config().max_retry_wait + limiter.config().retry_grace;
    assert!(
        snapshot.blocked_for >= expected,
        "blocked for min(retry_after, max_retry_wait) + grace"
    );

    // Acquire sleeps through the block window (auto-advanced) and succeeds.
    limiter.acquire().await;
}

#[tokio::test(start_paused = true)]
async fn note_headers_zero_remaining_blocks_until_reset() {
    let limiter = RateLimiter::new(config(2.0, 1_000_000.0));
    let reset = SystemTime::now() + Duration::from_secs(45);
    limiter.note_headers(Some(30), Some(0), Some(reset));

    let snapshot = limiter.snapshot();
    assert_eq!(snapshot.limit, Some(30));
    assert_eq!(snapshot.remaining, Some(0));
    assert!(
        snapshot.blocked_for >= Duration::from_secs(45),
        "blocked until reset"
    );
    assert!(snapshot.tokens < 0.5, "bucket drained on zero remaining");

    // Non-zero remaining does not block.
    limiter.note_headers(Some(30), Some(12), None);
    // (Still blocked from above; only the reported values update.)
    let snapshot = limiter.snapshot();
    assert_eq!(snapshot.remaining, Some(12));
}

#[test]
fn snapshot_reports_headers_without_blocking() {
    let limiter = RateLimiter::new(config(4.0, 25.0 / 60.0));
    limiter.note_headers(Some(90), Some(87), None);
    let snapshot = limiter.snapshot();
    assert_eq!(snapshot.limit, Some(90));
    assert_eq!(snapshot.remaining, Some(87));
    assert_eq!(snapshot.blocked_for, Duration::ZERO);
    assert_eq!(limiter.config().refill_per_second, 25.0 / 60.0);
}

#[tokio::test(start_paused = true)]
async fn note_headers_caps_absurd_reset_wait() {
    // A hostile/malformed reset timestamp (here: ~100 years out) must be
    // capped at one hour so the limiter can never brick.
    let limiter = RateLimiter::new(config(2.0, 1_000_000.0));
    let far_future = SystemTime::now() + Duration::from_secs(100 * 365 * 24 * 3600);
    limiter.note_headers(Some(90), Some(0), Some(far_future));

    let snapshot = limiter.snapshot();
    assert!(
        snapshot.blocked_for >= Duration::from_secs(3600),
        "capped wait still applies (+grace), got {:?}",
        snapshot.blocked_for
    );
    assert!(
        snapshot.blocked_for <= Duration::from_secs(3601),
        "blocked for at most one hour + grace, got {:?}",
        snapshot.blocked_for
    );
    assert!(snapshot.tokens < 0.5, "bucket still drained");

    // Acquire sleeps out the bounded window (auto-advanced) and succeeds.
    limiter.acquire().await;
}
