//! 14-row: **Empty responses** — degenerate-but-legal server bodies.
//!
//! Behavior map from the production-readiness audit probe, asserted here as
//! implemented (verified against `client.rs` envelope parsing and the
//! `data: null` handling in each ops implementation):
//!
//! | body                                  | mapped behavior                  |
//! |---------------------------------------|----------------------------------|
//! | empty 200 body                        | `Parse` ("empty response body")  |
//! | `{"data":null}`, no `errors`          | `Graphql` (no error details)     |
//! | `Page` with empty `media` array       | `Ok` empty `Paged`, no next      |
//! | `{"data":{"Media":null}}`             | `NotFound`                       |
//! | `{"data":{"Viewer":null}}`            | `NotFound`                       |
//! | `{"data":{"MediaListCollection":null}}`| `Ok` empty collection           |
//! | 200 with an HTML body                 | `Parse` ("invalid GraphQL envelope") |
//!
//! All bodies are served by the scripted `MockTransport`; no network.

mod support;

use std::sync::Arc;

use anilist::error::ApiError;
use anilist::model::ids::{MediaId, UserId};
use anilist::model::media::MediaKind;
use anilist::model::paging::Page;
use anilist::ops::{ListOps, MediaOps, UserOps, UserRef};
use support::{MockTransport, body_value, client};

/// A well-formed envelope whose page is empty — the "no results yet" case.
const EMPTY_PAGE: &[u8] = br#"{"data":{"Page":{"pageInfo":{"hasNextPage":false},"media":[]}}}"#;

/// (a) A 200 with a zero-byte body is a parse failure, not an empty result:
/// the UI must not render "no results" for a transport-level hiccup.
#[tokio::test]
async fn empty_200_body_is_a_parse_error() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(200, Vec::new())]));
    let api = client(mock.clone());

    let error = api
        .trending(MediaKind::Anime, Page::new(1, 25))
        .await
        .expect_err("an empty body cannot be an empty page");

    match &error {
        ApiError::Parse(message) => {
            assert!(message.contains("empty response body"), "got {message:?}");
            assert!(message.contains("Trending"), "names the op: {message:?}");
        }
        other => panic!("expected Parse, got {other:?}"),
    }
    assert_eq!(mock.request_count(), 1, "no retry on a parse error");
}

/// (b) `data: null` with no `errors` array is still a failure — mapped to
/// `Graphql` with an empty error list and the HTTP status attached.
#[tokio::test]
async fn data_null_without_errors_is_graphql_error() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        br#"{"data":null}"#.to_vec(),
    )]));
    let api = client(mock.clone());

    let error = api
        .trending(MediaKind::Anime, Page::new(1, 25))
        .await
        .expect_err("data: null with no errors is a failure");

    match &error {
        ApiError::Graphql { status, errors } => {
            assert_eq!(*status, Some(200));
            assert!(errors.is_empty(), "no error details, got {errors:?}");
        }
        other => panic!("expected Graphql, got {other:?}"),
    }
    assert!(!error.is_connectivity(), "server-shaped, not offline");
}

/// (c) `Page` with `hasNextPage: false` and an empty `media` array is a
/// legitimate empty result: `Ok`, zero items, no follow-up request.
#[tokio::test]
async fn empty_page_media_is_an_ok_empty_paged() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        EMPTY_PAGE.to_vec(),
    )]));
    let api = client(mock.clone());

    let page = api
        .search(
            anilist::ops::SearchQuery {
                text: "zzz-no-such-title".to_string(),
                kind: Some(MediaKind::Anime),
            },
            Page::new(1, 25),
        )
        .await
        .expect("an empty page is a valid page");

    assert!(page.items.is_empty());
    assert_eq!(page.page, 1);
    assert_eq!(page.per_page, 25);
    assert!(!page.has_next);
    assert_eq!(page.next_request(), None);
    assert_eq!(mock.request_count(), 1);
}

/// (d) `{"data":{"Media":null}}` on a details lookup is a miss → `NotFound`,
/// not a panic or a parse error.
#[tokio::test]
async fn null_media_details_is_not_found() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        br#"{"data":{"Media":null}}"#.to_vec(),
    )]));
    let api = client(mock.clone());

    let error = api
        .details(MediaId(999_999))
        .await
        .expect_err("a null Media is a miss");

    assert!(matches!(error, ApiError::NotFound), "got {error:?}");
}

/// (e) `{"data":{"Viewer":null}}` on the viewer lookup is a miss → `NotFound`.
#[tokio::test]
async fn null_viewer_is_not_found() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        br#"{"data":{"Viewer":null}}"#.to_vec(),
    )]));
    let api = client(mock.clone());

    let error = api.viewer().await.expect_err("a null Viewer is a miss");

    assert!(matches!(error, ApiError::NotFound), "got {error:?}");
}

/// (f) `{"data":{"MediaListCollection":null}}` degrades gracefully to an
/// empty collection (e.g. a user with no lists of that kind on the wire).
#[tokio::test]
async fn null_collection_is_an_ok_empty_collection() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        br#"{"data":{"MediaListCollection":null}}"#.to_vec(),
    )]));
    let api = client(mock.clone());

    let collection = api
        .collection(UserRef::Id(UserId(210_948)), MediaKind::Anime)
        .await
        .expect("a null collection degrades gracefully");

    assert!(collection.lists.is_empty());
    assert!(!collection.has_next_chunk);

    // The request itself was still well-formed.
    let body = body_value(&mock.requests()[0]);
    assert_eq!(body["variables"]["type"], "ANIME");
}

/// (g) A 200 whose body is not JSON at all (e.g. a captive-portal or proxy
/// HTML page) is a `Parse` error naming the malformed envelope.
#[tokio::test]
async fn html_body_is_a_parse_error() {
    let html = b"<html><body><h1>503 Service Unavailable</h1></body></html>".to_vec();
    let mock = Arc::new(MockTransport::new([MockTransport::json(200, html)]));
    let api = client(mock.clone());

    let error = api
        .trending(MediaKind::Anime, Page::new(1, 25))
        .await
        .expect_err("an HTML body is not a GraphQL envelope");

    match &error {
        ApiError::Parse(message) => {
            assert!(
                message.contains("invalid GraphQL envelope"),
                "got {message:?}"
            );
        }
        other => panic!("expected Parse, got {other:?}"),
    }
    assert_eq!(mock.request_count(), 1);
}
