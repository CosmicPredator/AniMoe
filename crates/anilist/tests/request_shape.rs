//! Cases 3–4: public request shape and bearer-token header + redaction.

mod support;

use std::sync::Arc;

use anilist::model::media::MediaKind;
use anilist::model::paging::Page;
use anilist::ops::{MediaOps, UserOps};
use support::{MockTransport, body_value, client, client_with_token, fixture};

#[tokio::test]
async fn public_request_shape() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("search_page_1.json"),
    )]));
    let api = client(mock.clone());

    api.trending(MediaKind::Anime, Page::new(1, 25))
        .await
        .expect("trending page");

    let request = &mock.requests()[0];
    assert_eq!(request.url, "https://graphql.anilist.co");
    assert!(
        !request
            .headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("authorization")),
        "no Authorization header without a token"
    );
    assert!(
        request
            .headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("content-type")
                && value.eq_ignore_ascii_case("application/json")),
        "Content-Type: application/json"
    );
    assert!(
        request
            .headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("accept")
                && value.eq_ignore_ascii_case("application/json")),
        "Accept: application/json"
    );

    let body = body_value(request);
    assert!(body["query"].as_str().is_some(), "body carries the query");
    assert!(
        body["variables"].as_object().is_some(),
        "body carries variables"
    );
    assert!(
        body["query"].as_str().unwrap().contains("TRENDING_DESC"),
        "trending sort is in the document"
    );
}

#[tokio::test]
async fn auth_header_and_redaction() {
    let token = "BearerSecretExample.jwt.payload";
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("viewer.json"),
    )]));
    let api = client_with_token(mock.clone(), token);

    api.viewer().await.expect("viewer");

    let request = &mock.requests()[0];
    let authorization = request
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .map(|(_, value)| value.clone())
        .expect("Authorization header present");
    assert_eq!(authorization, format!("Bearer {token}"));

    // The token must never appear in the Debug rendering of the request.
    let debug = format!("{request:?}");
    assert!(!debug.contains(token), "token redacted from Debug: {debug}");
    assert!(
        !request
            .body
            .windows(token.len())
            .any(|w| w == token.as_bytes()),
        "token not present in body"
    );
}
