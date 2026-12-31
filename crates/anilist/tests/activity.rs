//! Case 17: activity feed union mapping.

mod support;

use std::sync::Arc;

use anilist::model::activity::Activity;
use anilist::model::ids::UserId;
use anilist::model::paging::Page;
use anilist::ops::ActivityOps;
use support::{MockTransport, body_value, client, fixture};

#[tokio::test]
async fn activity_feed_fixture() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("activity_page.json"),
    )]));
    let api = client(mock.clone());

    let page = api.feed(Page::new(1, 25)).await.expect("feed page");

    assert!(!page.has_next);
    assert_eq!(page.items.len(), 4);

    // TextActivity: `text` (not `body`).
    match &page.items[0] {
        Activity::Text {
            id,
            user,
            text,
            created_at,
            reply_count,
            like_count,
            is_liked,
            site_url,
            ..
        } => {
            assert_eq!(id.get(), 301001);
            assert_eq!(text, "Finished Frieren. What a journey.");
            assert_eq!(user.as_ref().map(|u| u.name.as_str()), Some("FrierenFan"));
            assert_eq!(*created_at, 1767225600);
            assert_eq!(*reply_count, 4);
            assert_eq!(*like_count, 22);
            assert!(*is_liked);
            assert_eq!(
                site_url.as_deref(),
                Some("https://anilist.co/activity/301001")
            );
        }
        other => panic!("expected Text activity, got {other:?}"),
    }

    // ListActivity: status/progress strings + media (no MediaListEntry).
    match &page.items[1] {
        Activity::List {
            id,
            status,
            progress,
            media,
            is_pinned,
            ..
        } => {
            assert_eq!(id.get(), 301002);
            assert_eq!(status.as_deref(), Some("watched episode"));
            assert_eq!(progress.as_deref(), Some("12 of 28"));
            assert!(is_pinned);
            let media = media.as_ref().expect("media on list activity");
            assert_eq!(media.id.get(), 154587);
        }
        other => panic!("expected List activity, got {other:?}"),
    }

    // MessageActivity: message + messenger/recipient.
    match &page.items[2] {
        Activity::Message {
            id,
            message,
            is_private,
            messenger,
            recipient,
            ..
        } => {
            assert_eq!(id.get(), 301003);
            assert_eq!(message, "Trade friend codes?");
            assert!(*is_private);
            assert_eq!(messenger.as_ref().map(|u| u.id.get()), Some(210948));
            assert_eq!(recipient.as_ref().map(|u| u.id.get()), Some(8888));
        }
        other => panic!("expected Message activity, got {other:?}"),
    }

    // Unknown union member degrades without failing the page.
    assert!(matches!(page.items[3], Activity::Unknown));
}

#[tokio::test]
async fn user_feed_sends_user_id() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("activity_page.json"),
    )]));
    let api = client(mock.clone());

    api.user_feed(UserId(210948), Page::new(2, 10))
        .await
        .expect("user feed");

    let body = body_value(&mock.requests()[0]);
    assert_eq!(body["variables"]["userId"], 210948);
    assert_eq!(body["variables"]["page"], 2);
    assert_eq!(body["variables"]["perPage"], 10);
    assert!(
        body["query"]
            .as_str()
            .unwrap()
            .contains("activities(userId: $userId, isFollowing: $isFollowing, sort: [ID_DESC])"),
        "feed uses Page.activities"
    );
}
