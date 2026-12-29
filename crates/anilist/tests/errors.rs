//! Cases 5–10 and 22: error classification, retries and partial success.

mod support;

use std::sync::Arc;
use std::time::Duration;

use anilist::error::ApiError;
use anilist::model::list::{EntryMutation, Score};
use anilist::model::media::MediaKind;
use anilist::model::paging::Page;
use anilist::ops::{ListOps, MediaOps};
use anilist::transport::TransportError;
use support::{MockTransport, body_value, client, fixture};

fn rate_limited_body() -> Vec<u8> {
    br#"{"data": null, "errors": [{"message": "Too Many Requests.", "status": 429}]}"#.to_vec()
}

#[tokio::test]
async fn unauthorized_maps_to_auth_error() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        401,
        br#"{"message": "Invalid token"}"#.to_vec(),
    )]));
    let api = client(mock.clone());

    let error = api
        .trending(MediaKind::Anime, Page::new(1, 25))
        .await
        .expect_err("401 is an error");

    assert!(matches!(error, ApiError::Auth), "got {error:?}");
    assert!(error.is_auth());
    assert!(!error.is_connectivity());
    assert_eq!(mock.request_count(), 1, "no retries on auth errors");
}

#[tokio::test(start_paused = true)]
async fn rate_limited_query_retries_exhausted() {
    // Three 429s with Retry-After: 0 and a reset header; max_retries is 2,
    // so the third 429 must surface as an error with no fourth request.
    let mock = Arc::new(MockTransport::new([
        MockTransport::with_headers(
            429,
            &[("Retry-After", "0"), ("X-RateLimit-Reset", "1")],
            rate_limited_body(),
        ),
        MockTransport::with_headers(
            429,
            &[("Retry-After", "0"), ("X-RateLimit-Reset", "2")],
            rate_limited_body(),
        ),
        MockTransport::with_headers(
            429,
            &[("Retry-After", "0"), ("X-RateLimit-Reset", "3")],
            rate_limited_body(),
        ),
    ]));
    let api = client(mock.clone());

    let error = api
        .trending(MediaKind::Anime, Page::new(1, 25))
        .await
        .expect_err("rate limited beyond retries");

    match error {
        ApiError::RateLimited { retry_after } => {
            assert_eq!(retry_after, Duration::ZERO);
        }
        other => panic!("expected RateLimited, got {other:?}"),
    }
    assert_eq!(mock.request_count(), 3, "exactly the initial + 2 retries");

    let snapshot = api.throttle().snapshot();
    assert!(
        snapshot.tokens < 0.5,
        "bucket drained, got {}",
        snapshot.tokens
    );
    assert!(snapshot.blocked_for > Duration::ZERO, "limiter is blocked");
}

#[tokio::test(start_paused = true)]
async fn rate_limited_query_recovers_after_retry() {
    let mock = Arc::new(MockTransport::new([
        MockTransport::with_headers(429, &[("Retry-After", "0")], rate_limited_body()),
        MockTransport::json(200, fixture("search_page_1.json")),
    ]));
    let api = client(mock.clone());

    let page = api
        .trending(MediaKind::Anime, Page::new(1, 25))
        .await
        .expect("second attempt succeeds");

    assert_eq!(page.items.len(), 2);
    assert_eq!(mock.request_count(), 2);
    // The limiter drained at the 429 and refilled before the retry.
    let snapshot = api.throttle().snapshot();
    assert!(
        snapshot.blocked_for == Duration::ZERO,
        "not blocked anymore"
    );
}

#[tokio::test(start_paused = true)]
async fn mutation_never_retries_rate_limit() {
    let mock = Arc::new(MockTransport::new([MockTransport::with_headers(
        429,
        &[("Retry-After", "5")],
        rate_limited_body(),
    )]));
    let api = client(mock.clone());

    let mutation = EntryMutation::create(anilist::model::ids::MediaId(154587));
    let error = api
        .save_entry(mutation)
        .await
        .expect_err("mutations do not retry 429");

    match error {
        ApiError::RateLimited { retry_after } => assert_eq!(retry_after, Duration::from_secs(5)),
        other => panic!("expected RateLimited, got {other:?}"),
    }
    assert_eq!(mock.request_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn mutation_never_retries_server_error() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        500,
        br#"{"message": "boom"}"#.to_vec(),
    )]));
    let api = client(mock.clone());

    let mutation = EntryMutation::create(anilist::model::ids::MediaId(154587));
    let error = api
        .save_entry(mutation)
        .await
        .expect_err("mutations do not retry 5xx");

    match error {
        ApiError::Http { status, .. } => assert_eq!(status, 500),
        other => panic!("expected Http 500, got {other:?}"),
    }
    assert!(error.is_retryable(), "5xx is retryable in principle");
    assert_eq!(mock.request_count(), 1);
}

#[tokio::test]
async fn graphql_errors_in_200_response() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("graphql_error.json"),
    )]));
    let api = client(mock.clone());

    let error = api
        .details(anilist::model::ids::MediaId(154587))
        .await
        .expect_err("data null + errors is a failure");

    match &error {
        ApiError::Graphql { status, errors } => {
            assert_eq!(*status, Some(200));
            assert_eq!(errors.len(), 1);
            let graphql_error = &errors[0];
            assert!(graphql_error.message.contains("$score"));
            assert_eq!(graphql_error.status, Some(400));
            assert_eq!(graphql_error.locations.len(), 1);
            assert_eq!(graphql_error.locations[0].line, 3);

            let fields: Vec<&str> = graphql_error
                .validation
                .iter()
                .map(|issue| issue.field.as_str())
                .collect();
            assert!(fields.contains(&"id"), "id issues parsed");
            assert!(fields.contains(&"score"), "score issues parsed");
            let id_issue = graphql_error
                .validation
                .iter()
                .find(|issue| issue.field == "id")
                .expect("id issue");
            assert_eq!(id_issue.messages.len(), 2, "array of strings parsed");
            let score_issue = graphql_error
                .validation
                .iter()
                .find(|issue| issue.field == "score")
                .expect("score issue");
            assert_eq!(
                score_issue.messages,
                vec!["must be between 0 and 100".to_string()],
                "bare string validation parsed"
            );
        }
        other => panic!("expected Graphql error, got {other:?}"),
    }
    assert!(!error.is_connectivity());
}

#[tokio::test]
async fn partial_success_returns_data() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("partial_success.json"),
    )]));
    let api = client(mock.clone());

    let media = api
        .details(anilist::model::ids::MediaId(154587))
        .await
        .expect("partial data still succeeds");

    assert_eq!(media.id.get(), 154587);
    assert_eq!(media.title.romaji.as_deref(), Some("Sousou no Frieren"));
}

#[tokio::test(start_paused = true)]
async fn query_retries_dropped_connection_once() {
    let mock = Arc::new(MockTransport::new([
        Err(TransportError::Connect("connection reset".to_string())),
        MockTransport::json(200, fixture("search_page_1.json")),
    ]));
    let api = client(mock.clone());

    let page = api
        .trending(MediaKind::Anime, Page::new(1, 25))
        .await
        .expect("single connection retry succeeds");

    assert_eq!(page.items.len(), 2);
    assert_eq!(mock.request_count(), 2);
}

#[tokio::test(start_paused = true)]
async fn query_retries_5xx_with_backoff() {
    let mock = Arc::new(MockTransport::new([
        MockTransport::json(502, br#"bad gateway"#.to_vec()),
        MockTransport::json(503, br#"unavailable"#.to_vec()),
        MockTransport::json(200, fixture("search_page_1.json")),
    ]));
    let api = client(mock.clone());

    let page = api
        .search(
            anilist::ops::SearchQuery {
                text: "frieren".to_string(),
                kind: None,
            },
            Page::new(1, 25),
        )
        .await
        .expect("success after two 5xx retries");

    assert_eq!(page.items.len(), 2);
    assert_eq!(mock.request_count(), 3);
}

#[tokio::test]
async fn query_does_not_retry_4xx() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        404,
        br#"{"message": "not found"}"#.to_vec(),
    )]));
    let api = client(mock.clone());

    let error = api
        .details(anilist::model::ids::MediaId(1))
        .await
        .expect_err("404 is not retried");

    assert!(matches!(error, ApiError::NotFound), "got {error:?}");
    assert_eq!(mock.request_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn connect_error_never_retries_mutations() {
    let mock = Arc::new(MockTransport::new([Err(TransportError::Connect(
        "connection reset".to_string(),
    ))]));
    let api = client(mock.clone());

    let mutation = EntryMutation {
        score: anilist::model::list::Patch::Set(Score(80.0)),
        ..EntryMutation::create(anilist::model::ids::MediaId(1))
    };
    let error = api
        .save_entry(mutation)
        .await
        .expect_err("mutations fail fast");

    assert!(matches!(error, ApiError::Network(_)), "got {error:?}");
    assert_eq!(mock.request_count(), 1);

    // The scripted body was still well-formed; assert via the recorded request.
    let body = body_value(&mock.requests()[0]);
    assert!(body["variables"]["scoreRaw"].is_i64(), "scoreRaw sent");
}

// ---------------------------------------------------------------------------
// X-RateLimit-Reset semantics (documented shape: a Unix timestamp).
// ---------------------------------------------------------------------------

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A documented-shape 429 (Retry-After: 0, Remaining: 0, Reset = Unix
/// timestamp) must leave the limiter blocked on the minutes scale — never
/// `now + timestamp` ≈ +57 years — and a later acquire must complete.
#[tokio::test(start_paused = true)]
async fn rate_limit_reset_is_unix_timestamp_and_bounded() {
    let reset_header = (unix_now() + 60).to_string();
    let headers = [
        ("Retry-After", "0"),
        ("X-RateLimit-Limit", "90"),
        ("X-RateLimit-Remaining", "0"),
        ("X-RateLimit-Reset", reset_header.as_str()),
    ];
    // Three 429s exhaust max_retries=2, so the error surfaces.
    let mock = Arc::new(MockTransport::new([
        MockTransport::with_headers(429, &headers, rate_limited_body()),
        MockTransport::with_headers(429, &headers, rate_limited_body()),
        MockTransport::with_headers(429, &headers, rate_limited_body()),
    ]));
    let api = client(mock.clone());

    let error = api
        .trending(MediaKind::Anime, Page::new(1, 25))
        .await
        .expect_err("rate limited beyond retries");
    assert!(
        matches!(error, ApiError::RateLimited { .. }),
        "got {error:?}"
    );
    assert_eq!(mock.request_count(), 3);

    let snapshot = api.throttle().snapshot();
    assert_eq!(snapshot.limit, Some(90));
    assert_eq!(snapshot.remaining, Some(0));
    assert!(
        snapshot.blocked_for >= Duration::from_secs(30),
        "drains until the reset timestamp (+grace), got {:?}",
        snapshot.blocked_for
    );
    assert!(
        snapshot.blocked_for <= Duration::from_secs(120),
        "minutes-scale, not years: {:?}",
        snapshot.blocked_for
    );

    // A subsequent request acquires within a bounded window instead of
    // hanging for decades.
    api.throttle().acquire().await;
    let snapshot = api.throttle().snapshot();
    assert_eq!(snapshot.blocked_for, Duration::ZERO, "acquire unblocked");
}

/// A far-future or non-numeric `X-RateLimit-Reset` must degrade to a bounded
/// wait (≤ 1 h), never brick the limiter for years.
#[tokio::test(start_paused = true)]
async fn far_future_reset_header_is_capped() {
    let mock = Arc::new(MockTransport::new([MockTransport::with_headers(
        429,
        &[
            ("X-RateLimit-Limit", "90"),
            ("X-RateLimit-Remaining", "0"),
            ("X-RateLimit-Reset", "9999999999"), // Unix year 2286
        ],
        rate_limited_body(),
    )]));
    let api = client(mock.clone());

    let mutation = EntryMutation::create(anilist::model::ids::MediaId(154587));
    let error = api.save_entry(mutation).await.expect_err("429 is an error");
    match error {
        ApiError::RateLimited { retry_after } => {
            assert_eq!(retry_after, Duration::from_secs(3600), "capped at 1 h");
        }
        other => panic!("expected RateLimited, got {other:?}"),
    }

    let snapshot = api.throttle().snapshot();
    assert!(
        snapshot.blocked_for >= Duration::from_secs(3600),
        "drains until the (capped) reset, got {:?}",
        snapshot.blocked_for
    );
    assert!(
        snapshot.blocked_for <= Duration::from_secs(3700),
        "bounded fallback, not ~2.6 billion seconds: {:?}",
        snapshot.blocked_for
    );
}

#[tokio::test(start_paused = true)]
async fn non_numeric_reset_header_falls_back_to_default() {
    let mock = Arc::new(MockTransport::new([MockTransport::with_headers(
        429,
        &[
            ("X-RateLimit-Remaining", "0"),
            ("X-RateLimit-Reset", "not-a-timestamp"),
        ],
        rate_limited_body(),
    )]));
    let api = client(mock.clone());

    let mutation = EntryMutation::create(anilist::model::ids::MediaId(154587));
    let error = api.save_entry(mutation).await.expect_err("429 is an error");
    match error {
        ApiError::RateLimited { retry_after } => {
            assert_eq!(retry_after, Duration::from_secs(60), "limiter default");
        }
        other => panic!("expected RateLimited, got {other:?}"),
    }

    let snapshot = api.throttle().snapshot();
    assert!(
        snapshot.blocked_for <= Duration::from_secs(120),
        "grace-bounded default, got {:?}",
        snapshot.blocked_for
    );
}

/// `Retry-After` still wins over a `X-RateLimit-Reset` timestamp when
/// resolving the 429 wait (the limiter default or capped reset must not
/// leak into the surfaced error).
#[tokio::test(start_paused = true)]
async fn retry_after_wins_over_reset_timestamp() {
    let mock = Arc::new(MockTransport::new([MockTransport::with_headers(
        429,
        &[
            ("Retry-After", "7"),
            // Non-zero remaining: no window drain, so the block window is
            // decided purely by Retry-After + grace.
            ("X-RateLimit-Remaining", "5"),
            ("X-RateLimit-Reset", "9999999999"),
        ],
        rate_limited_body(),
    )]));
    let api = client(mock.clone());

    let mutation = EntryMutation::create(anilist::model::ids::MediaId(154587));
    let error = api.save_entry(mutation).await.expect_err("429 is an error");
    match error {
        ApiError::RateLimited { retry_after } => assert_eq!(retry_after, Duration::from_secs(7)),
        other => panic!("expected RateLimited, got {other:?}"),
    }

    let snapshot = api.throttle().snapshot();
    assert!(
        snapshot.blocked_for >= Duration::from_secs(7),
        "honours Retry-After (+grace), got {:?}",
        snapshot.blocked_for
    );
    assert!(
        snapshot.blocked_for <= Duration::from_secs(30),
        "not the capped reset wait, got {:?}",
        snapshot.blocked_for
    );
}
