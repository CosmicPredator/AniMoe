//! Case 18: notification header mapping + unread count reset.

mod support;

use std::sync::Arc;

use anilist::model::notify::{NotificationKind, NotificationPayload};
use anilist::model::paging::Page;
use anilist::ops::NotifyOps;
use support::{MockTransport, client, fixture};

#[tokio::test]
async fn notifications_header_fixture() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("notifications_page.json"),
    )]));
    let api = client(mock.clone());

    let page = api.notifications(Page::new(1, 25)).await.expect("page");

    assert_eq!(page.items.len(), 5);

    // Airing notification uses `contexts`.
    let airing = &page.items[0];
    assert_eq!(airing.id, 7_000_000_000_001, "wire Int promoted to u64");
    assert_eq!(airing.kind, NotificationKind::Airing);
    assert_eq!(
        airing.context,
        vec!["Episode 13 aired".to_string()],
        "contexts normalized into a list"
    );

    // Activity reply uses `context` (single).
    let reply = &page.items[1];
    assert_eq!(reply.kind, NotificationKind::ActivityReply);
    assert_eq!(reply.context.len(), 1);

    // Nullable createdAt stays Option.
    let following = &page.items[2];
    assert_eq!(following.kind, NotificationKind::Follow);
    assert!(following.created_at.is_none());
    assert_eq!(following.id, 43);

    // Multiple contexts normalized.
    let data_change = &page.items[3];
    assert_eq!(data_change.kind, NotificationKind::MediaDataChange);
    assert_eq!(data_change.context.len(), 2);

    // Unknown kind degrades without failing the page.
    let unknown = &page.items[4];
    assert_eq!(unknown.kind, NotificationKind::Unknown);

    // `read` is local-only and always false here; payload deferred.
    for notification in &page.items {
        assert!(!notification.read, "read must never come from the wire");
        assert_eq!(notification.payload, NotificationPayload::Unknown);
    }
}

#[tokio::test]
async fn reset_unread_count_executes_reset_query() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        br#"{"data": {"Page": {"notifications": [{"__typename": "AiringNotification"}]}}}"#
            .to_vec(),
    )]));
    let api = client(mock.clone());

    api.reset_unread_count().await.expect("reset ok");

    let body =
        serde_json::from_slice::<serde_json::Value>(&mock.requests()[0].body).expect("json body");
    let query = body["query"].as_str().expect("query");
    assert!(
        query.contains("resetNotificationCount: true"),
        "reset uses the documented argument"
    );
    assert!(
        !query.contains("mutation"),
        "there is no mark-read mutation; this is a query"
    );
}
