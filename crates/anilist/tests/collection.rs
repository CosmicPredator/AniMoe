//! Case 14: collection fixture — status/custom lists, score 0 vs null,
//! custom list shapes, hidden entries retained.

mod support;

use std::sync::Arc;

use anilist::model::ids::UserId;
use anilist::model::list::{MediaListStatus, Score};
use anilist::model::media::MediaKind;
use anilist::ops::{ListOps, UserRef};
use support::{MockTransport, body_value, client, fixture};

#[tokio::test]
async fn collection_fixture_maps_lists_and_entries() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("collection.json"),
    )]));
    let api = client(mock.clone());

    let collection = api
        .collection(UserRef::Id(UserId(210948)), MediaKind::Anime)
        .await
        .expect("collection");

    assert!(!collection.has_next_chunk);
    assert_eq!(collection.lists.len(), 4);

    // Watching group.
    let watching = &collection.lists[0];
    assert_eq!(watching.name.as_deref(), Some("Watching"));
    assert!(!watching.is_custom_list);
    assert_eq!(watching.status, Some(MediaListStatus::Current));
    assert_eq!(watching.entries.len(), 2);

    let first = &watching.entries[0];
    assert_eq!(first.id.map(|id| id.get()), Some(910001));
    assert_eq!(first.user_id.get(), 210948);
    assert_eq!(first.media_id.get(), 154587);
    assert_eq!(first.status, MediaListStatus::Current);
    assert_eq!(first.progress, 12);
    assert_eq!(first.score, Some(Score(95.0)));
    assert_eq!(first.notes.as_deref(), Some("S1 rewatch"));
    assert!(!first.private);
    assert_eq!(first.started_at.map(|d| d.to_int().0), Some(20260102));
    assert_eq!(first.finished_at, None);
    assert_eq!(first.server_updated_at, Some(1767225600));
    // Custom lists with a disabled entry are retained, not skipped.
    assert_eq!(first.custom_lists.len(), 2);
    let rewatch = first
        .custom_lists
        .iter()
        .find(|l| l.name == "Rewatch")
        .unwrap();
    assert!(rewatch.enabled);
    let honoured = first
        .custom_lists
        .iter()
        .find(|l| l.name == "Honoured")
        .unwrap();
    assert!(!honoured.enabled, "disabled custom list element preserved");
    assert_eq!(first.kind, MediaKind::Anime);

    // Embedded media display fields for the Library cards.
    let media = first.media.as_ref().expect("media present");
    assert_eq!(
        media.display_title(),
        Some("Sousou no Frieren"),
        "romaji fallback when userPreferred absent"
    );
    assert_eq!(
        media.cover_url(),
        Some("https://s4.anilist.co/frieren-m.png"),
        "medium is the only cover variant here"
    );
    assert_eq!(media.episodes, Some(28));
    assert_eq!(media.chapters, None);
    assert_eq!(media.volumes, None);

    // Score null stays distinct from score 0.
    let second = &watching.entries[1];
    assert_eq!(second.score, None, "null score is None");
    assert!(second.private, "private flag retained");
    assert!(
        second.custom_lists.is_empty(),
        "empty customLists becomes empty vec"
    );
    // Partial date: month/day 0 → None parts.
    assert_eq!(second.started_at.map(|d| d.to_int().0), Some(20260000));

    // Media with an empty coverImage still yields display fields; the cover
    // preference chain falls through to None.
    let media = second.media.as_ref().expect("media present");
    assert_eq!(media.display_title(), Some("One Piece"));
    assert!(media.cover_url().is_none(), "empty coverImage → no URL");
    assert!(media.episodes.is_none());

    // Completed group: score 0 is a valid score.
    let completed = &collection.lists[1];
    assert_eq!(completed.status, Some(MediaListStatus::Completed));
    let entry = &completed.entries[0];
    assert_eq!(entry.score, Some(Score(0.0)), "score 0 preserved");
    assert_eq!(entry.progress_volumes, Some(13));
    assert_eq!(entry.finished_at.map(|d| d.to_int().0), Some(20251224));
    assert_eq!(entry.kind, MediaKind::Manga, "kind from entry media type");

    // Manga length counts survive the wire conversion.
    let media = entry.media.as_ref().expect("media present");
    assert_eq!(media.episodes, None);
    assert_eq!(media.chapters, Some(145));
    assert_eq!(media.volumes, Some(13));

    // Custom list group.
    let custom = &collection.lists[2];
    assert!(custom.is_custom_list);
    assert!(custom.status.is_none());
    assert_eq!(custom.entries[0].status, MediaListStatus::Completed);
    assert!(
        custom.entries[0].status == MediaListStatus::Completed && !custom.entries[0].private,
        "hiddenFromStatusLists entries still present"
    );
    // Cover preference chain: extraLarge wins over large.
    let media = custom.entries[0].media.as_ref().expect("media present");
    assert_eq!(
        media.cover_url(),
        Some("https://s4.anilist.co/frieren-xl.png")
    );

    // Legacy map-shape customLists also parse.
    let legacy = &collection.lists[3];
    assert_eq!(legacy.entries[0].custom_lists.len(), 1);
    assert_eq!(legacy.entries[0].custom_lists[0].name, "Read later");
    assert!(legacy.entries[0].custom_lists[0].enabled);
    // `media { id type }`-shaped selections carry no display fields, so the
    // model keeps `media: None` (same shape as save responses).
    assert!(
        legacy.entries[0].media.is_none(),
        "media with id+type only maps to None"
    );

    // Request variables.
    let body = body_value(&mock.requests()[0]);
    assert_eq!(body["variables"]["userId"], 210948);
    assert_eq!(body["variables"]["type"], "ANIME");
    assert!(
        body["query"]
            .as_str()
            .unwrap()
            .contains("customLists(asArray: true)"),
        "document uses asArray"
    );
    assert!(
        body["query"]
            .as_str()
            .unwrap()
            .contains("score(format: POINT_100)"),
        "document uses POINT_100"
    );
}

#[tokio::test]
async fn collection_by_name_uses_user_name_variable() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("collection.json"),
    )]));
    let api = client(mock.clone());

    api.collection(UserRef::Name("FrierenFan".to_string()), MediaKind::Manga)
        .await
        .expect("collection by name");

    let body = body_value(&mock.requests()[0]);
    assert_eq!(body["variables"]["userName"], "FrierenFan");
    assert!(
        body["variables"].get("userId").is_none(),
        "name lookup omits userId"
    );
    assert_eq!(body["variables"]["type"], "MANGA");
}

/// Tiny gap check: `hasNextChunk: true` must survive the conversion so the
/// UI can fetch the next chunk of a huge list.
#[tokio::test]
async fn collection_has_next_chunk_flag_is_preserved() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        br#"{"data":{"MediaListCollection":{"hasNextChunk":true,"lists":[]}}}"#.to_vec(),
    )]));
    let api = client(mock.clone());

    let collection = api
        .collection(UserRef::Id(UserId(210_948)), MediaKind::Anime)
        .await
        .expect("collection");

    assert!(collection.has_next_chunk, "true flag preserved");
    assert!(collection.lists.is_empty());
}
