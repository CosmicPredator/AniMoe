//! Cases 1–2: paging across `hasNextPage`.

mod support;

use std::sync::Arc;

use anilist::model::media::MediaKind;
use anilist::model::paging::Page;
use anilist::ops::MediaOps;
use support::{MockTransport, body_value, client, fixture};

#[tokio::test]
async fn search_page_one_then_two() {
    let mock = Arc::new(MockTransport::new([
        MockTransport::json(200, fixture("search_page_1.json")),
        MockTransport::json(200, fixture("search_page_2.json")),
    ]));
    let api = client(mock.clone());

    let first = api
        .search(
            anilist::ops::SearchQuery {
                text: "frieren".to_string(),
                kind: Some(MediaKind::Anime),
            },
            Page::new(1, 25),
        )
        .await
        .expect("first page");

    assert_eq!(first.page, 1);
    assert_eq!(first.per_page, 25);
    assert!(first.has_next, "page 1 has a next page");
    assert_eq!(first.next_request(), Some(Page::new(2, 25)));
    assert_eq!(first.items.len(), 2);

    // Request variables: search, type, page, perPage.
    let body = body_value(&mock.requests()[0]);
    let variables = &body["variables"];
    assert_eq!(variables["search"], "frieren");
    assert_eq!(variables["type"], "ANIME");
    assert_eq!(variables["page"], 1);
    assert_eq!(variables["perPage"], 25);

    let second = api
        .search(
            anilist::ops::SearchQuery {
                text: "frieren".to_string(),
                kind: Some(MediaKind::Anime),
            },
            first.next_request().expect("page 2 request"),
        )
        .await
        .expect("second page");

    assert!(!second.has_next, "page 2 is the last page");
    assert_eq!(second.next_request(), None);
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].id.get(), 3);

    assert_eq!(body_value(&mock.requests()[1])["variables"]["page"], 2);
    assert_eq!(mock.request_count(), 2);
}

/// 14-row: **Manga search + Pagination** — a `MediaKind::Manga` search sends
/// `type: MANGA`, parses manga-typed items, and chains to the next page.
#[tokio::test]
async fn manga_search_uses_manga_type() {
    let query = anilist::ops::SearchQuery {
        text: "frieren".to_string(),
        kind: Some(MediaKind::Manga),
    };
    let mock = Arc::new(MockTransport::new([
        MockTransport::json(200, fixture("search_manga_page_1.json")),
        MockTransport::json(200, fixture("search_manga_page_2.json")),
    ]));
    let api = client(mock.clone());

    let first = api
        .search(query.clone(), Page::new(1, 25))
        .await
        .expect("manga page 1");

    assert_eq!(first.page, 1);
    assert!(first.has_next, "page 1 has a next page");
    assert_eq!(first.next_request(), Some(Page::new(2, 25)));
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].id.get(), 30642);
    assert_eq!(first.items[0].kind, MediaKind::Manga, "manga-typed fixture");
    assert_eq!(first.items[0].chapters, Some(140));
    assert_eq!(first.items[0].volumes, Some(13));

    // Request variables: search, type, page, perPage.
    let body = body_value(&mock.requests()[0]);
    let variables = &body["variables"];
    assert_eq!(variables["search"], "frieren");
    assert_eq!(variables["type"], "MANGA", "manga search sends type: MANGA");
    assert_eq!(variables["page"], 1);
    assert_eq!(variables["perPage"], 25);

    let second = api
        .search(query, first.next_request().expect("page 2 request"))
        .await
        .expect("manga page 2");

    assert!(!second.has_next, "page 2 is the last page");
    assert_eq!(second.next_request(), None);
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].id.get(), 87216);
    assert_eq!(second.items[0].kind, MediaKind::Manga);
    // Novel format stays distinct; episode fields never appear on manga.
    assert_eq!(second.items[0].episodes, None);

    assert_eq!(
        body_value(&mock.requests()[1])["variables"]["type"],
        "MANGA"
    );
    assert_eq!(body_value(&mock.requests()[1])["variables"]["page"], 2);
    assert_eq!(mock.request_count(), 2);
}

#[tokio::test]
async fn paging_exhaustion_returns_none() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("search_page_2.json"),
    )]));
    let api = client(mock.clone());

    let only = api
        .trending(MediaKind::Anime, Page::new(1, 25))
        .await
        .expect("single page");

    assert!(!only.has_next);
    assert_eq!(only.next_request(), None);
    assert_eq!(only.items.len(), 1);
    // hasNextPage false drives the decision; total/lastPage are ignored.
    let body = body_value(&mock.requests()[0]);
    let page_info = body["query"].as_str().expect("query string");
    assert!(page_info.contains("hasNextPage"));
}
