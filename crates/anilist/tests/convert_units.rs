//! Case 21: fuzzy dates, scores and custom list shapes.

mod support;

use std::sync::Arc;

use anilist::cache::{encode_custom_lists, fuzzy_date_from_db, fuzzy_date_to_db};
use anilist::model::date::{FuzzyDate, FuzzyDateInt};
use anilist::model::ids::UserId;
use anilist::model::list::{MediaListStatus, Score};
use anilist::model::media::MediaKind;
use anilist::ops::{ListOps, UserRef};
use support::{MockTransport, body_value, client};

#[test]
fn fuzzy_date_int_expansion() {
    // Year-only.
    let date = FuzzyDate::from_int(FuzzyDateInt(2016)).expect("2016");
    assert_eq!(
        date,
        FuzzyDate {
            year: Some(2016),
            month: None,
            day: None
        }
    );
    assert_eq!(date.to_int(), FuzzyDateInt(20160000));

    // Year + month.
    let date = FuzzyDate::from_int(FuzzyDateInt(19760500)).expect("19760500");
    assert_eq!(
        date,
        FuzzyDate {
            year: Some(1976),
            month: Some(5),
            day: None
        }
    );

    // Full date.
    let date = FuzzyDate::from_int(FuzzyDateInt(20140705)).expect("20140705");
    assert_eq!(
        date,
        FuzzyDate {
            year: Some(2014),
            month: Some(7),
            day: Some(5)
        }
    );

    // 0 = unknown date.
    assert_eq!(FuzzyDate::from_int(FuzzyDateInt(0)), None);
}

#[test]
fn fuzzy_date_db_helpers() {
    let date = FuzzyDate {
        year: Some(2025),
        month: Some(12),
        day: Some(24),
    };
    assert_eq!(fuzzy_date_to_db(&Some(date)).as_deref(), Some("20251224"));
    assert_eq!(fuzzy_date_from_db("20251224"), Some(date));

    let partial = FuzzyDate {
        year: Some(2016),
        month: None,
        day: None,
    };
    assert_eq!(
        fuzzy_date_to_db(&Some(partial)).as_deref(),
        Some("20160000")
    );
    assert_eq!(fuzzy_date_from_db("20160000"), Some(partial));

    assert_eq!(fuzzy_date_to_db(&None), None);
    assert_eq!(fuzzy_date_from_db(""), None);
    assert_eq!(fuzzy_date_from_db("garbage"), None);
    assert_eq!(fuzzy_date_from_db("00000000"), None);
}

#[test]
fn custom_lists_codec_round_trip() {
    let lists = vec![
        anilist::model::list::CustomListRef {
            name: "Rewatch".to_string(),
            enabled: true,
        },
        anilist::model::list::CustomListRef {
            name: "Honoured".to_string(),
            enabled: false,
        },
    ];
    let json = encode_custom_lists(&lists).expect("encode");
    let parsed: Vec<anilist::model::list::CustomListRef> =
        serde_json::from_str(&json).expect("valid json");
    assert_eq!(parsed, lists);
}

/// Score 0 vs null and both custom-list shapes, driven end-to-end through
/// the collection pipeline with an inline envelope.
#[tokio::test]
async fn score_zero_null_and_custom_list_shapes() {
    let envelope = br#"{
      "data": {
        "MediaListCollection": {
          "hasNextChunk": true,
          "lists": [
            {
              "name": "Completed",
              "isCustomList": false,
              "status": "COMPLETED",
              "entries": [
                { "id": 1, "userId": 5, "mediaId": 10, "status": "COMPLETED", "score": 0,
                  "customLists": [{ "name": "All-time", "enabled": true }], "media": { "id": 10, "type": "ANIME" } },
                { "id": 2, "userId": 5, "mediaId": 11, "status": "COMPLETED", "score": null,
                  "customLists": null, "media": { "id": 11, "type": "ANIME" } },
                { "id": 3, "userId": 5, "mediaId": 12, "status": "COMPLETED", "score": null,
                  "customLists": { "Read later": false }, "media": { "id": 12, "type": "MANGA" } }
              ]
            }
          ]
        }
      }
    }"#.to_vec();

    let mock = Arc::new(MockTransport::new([MockTransport::json(200, envelope)]));
    let api = client(mock.clone());

    let collection = api
        .collection(UserRef::Id(UserId(5)), MediaKind::Anime)
        .await
        .expect("collection");

    let entries = &collection.lists[0].entries;

    // Score 0 is valid and preserved; null stays None.
    assert_eq!(entries[0].score, Some(Score(0.0)));
    assert_eq!(entries[1].score, None);
    assert_ne!(entries[0].score, entries[1].score, "0 != null");

    // asArray shape with explicit enabled flag.
    assert_eq!(entries[0].custom_lists.len(), 1);
    assert_eq!(entries[0].custom_lists[0].name, "All-time");
    assert!(entries[0].custom_lists[0].enabled);

    // null customLists → empty.
    assert!(entries[1].custom_lists.is_empty());

    // Legacy JSON map shape parses; `false` means disabled.
    assert_eq!(entries[2].custom_lists.len(), 1);
    assert_eq!(entries[2].custom_lists[0].name, "Read later");
    assert!(!entries[2].custom_lists[0].enabled);

    assert!(collection.has_next_chunk);

    // Wire status parse.
    assert_eq!(collection.lists[0].status, Some(MediaListStatus::Completed));
}

/// POINT_100 document shape sanity: the collection document requests
/// `score(format: POINT_100)` and saves use `scoreRaw` (asserted through the
/// recorded requests, since query documents are internal).
#[tokio::test]
async fn documents_use_point_100_and_score_raw() {
    let mock = Arc::new(MockTransport::new([
        MockTransport::json(200, br#"{"data": {"SaveMediaListEntry": {"id": 1, "mediaId": 2, "media": {"id": 2, "type": "ANIME"}}}}"#.to_vec()),
        MockTransport::json(200, br#"{"data": {"MediaListCollection": {"hasNextChunk": false, "lists": []}}}"#.to_vec()),
    ]));
    let api = client(mock.clone());

    api.save_entry(anilist::model::list::EntryMutation::create(
        anilist::model::ids::MediaId(2),
    ))
    .await
    .expect("save");
    api.collection(UserRef::Id(UserId(5)), MediaKind::Anime)
        .await
        .expect("collection");

    let save_query = body_value(&mock.requests()[0])["query"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(save_query.contains("$scoreRaw: Int"));
    assert!(save_query.contains("score(format: POINT_100)"));
    assert!(!save_query.contains("$score:"));
    assert!(!save_query.contains("$finishedAt"));

    let collection_query = body_value(&mock.requests()[1])["query"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(collection_query.contains("score(format: POINT_100)"));
    assert!(collection_query.contains("customLists(asArray: true)"));
}
