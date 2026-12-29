//! Cases 15–16: save/delete entry round-trips and variable shapes.

mod support;

use std::sync::Arc;

use anilist::model::date::FuzzyDate;
use anilist::model::ids::{ListEntryId, MediaId};
use anilist::model::list::{EntryMutation, MediaListStatus, Patch, Score};
use anilist::ops::ListOps;
use support::{MockTransport, body_value, client, fixture};

#[tokio::test]
async fn save_entry_round_trip() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("save_entry.json"),
    )]));
    let api = client(mock.clone());

    let mutation = EntryMutation {
        status: Some(MediaListStatus::Planning),
        score: Patch::Set(Score(85.0)),
        notes: Patch::Set("Start this weekend".to_string()),
        custom_lists: Patch::Set(vec!["Rewatch".to_string()]),
        started_at: Patch::Set(FuzzyDate {
            year: Some(2026),
            month: Some(12),
            day: Some(25),
        }),
        completed_at: Patch::Clear,
        ..EntryMutation::create(MediaId(154587))
    };

    let entry = api.save_entry(mutation).await.expect("save entry");

    // Returned entry from the fixture.
    assert_eq!(entry.id.map(|id| id.get()), Some(910006));
    assert_eq!(entry.media_id.get(), 154587);
    assert_eq!(entry.status, MediaListStatus::Planning);
    assert_eq!(entry.score, None, "fixture score null stays None");
    assert_eq!(entry.started_at.map(|d| d.to_int().0), Some(20261225));
    assert_eq!(
        entry.custom_lists.len(),
        1,
        "asArray customLists parsed from save response"
    );

    // Variable shape.
    let body = body_value(&mock.requests()[0]);
    let query = body["query"].as_str().expect("query string");
    assert!(query.contains("mutation SaveEntry"));
    assert!(query.contains("$scoreRaw: Int"), "scoreRaw declared");
    assert!(!query.contains("$score:"), "raw score arg is scoreRaw only");
    assert!(!query.contains("$finishedAt"), "no finishedAt argument");

    let variables = &body["variables"];
    assert_eq!(variables["mediaId"], 154587);
    assert_eq!(variables["scoreRaw"], 85, "scoreRaw (not score) is sent");
    assert!(
        variables.get("score").is_none(),
        "no `score` variable is sent"
    );
    assert_eq!(variables["status"], "PLANNING");
    assert_eq!(variables["notes"], "Start this weekend");
    assert_eq!(
        variables["customLists"],
        serde_json::json!(["Rewatch"]),
        "customLists is [String]"
    );
    assert_eq!(
        variables["startedAt"],
        serde_json::json!({ "year": 2026, "month": 12, "day": 25 }),
        "startedAt is a FuzzyDateInput object"
    );
    assert_eq!(
        variables["completedAt"],
        serde_json::json!(null),
        "Clear sends explicit null for completedAt"
    );
    assert!(
        variables.get("progress").is_none(),
        "Unchanged fields are omitted"
    );
    assert!(
        variables.get("private").is_none(),
        "Unchanged patches are omitted"
    );
}

#[tokio::test]
async fn save_entry_update_targets_id() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("save_entry.json"),
    )]));
    let api = client(mock.clone());

    let mutation = EntryMutation {
        progress: Some(13),
        ..EntryMutation::update(ListEntryId(910001))
    };
    api.save_entry(mutation).await.expect("update");

    let variables = &body_value(&mock.requests()[0])["variables"];
    assert_eq!(variables["id"], 910001);
    assert!(variables.get("mediaId").is_none(), "updates use id only");
    assert_eq!(variables["progress"], 13);
}

#[tokio::test]
async fn delete_entry_round_trip() {
    let mock = Arc::new(MockTransport::new([
        MockTransport::json(
            200,
            br#"{"data": {"DeleteMediaListEntry": {"deleted": true}}}"#.to_vec(),
        ),
        MockTransport::json(
            200,
            br#"{"data": {"DeleteMediaListEntry": {"deleted": false}}}"#.to_vec(),
        ),
    ]));
    let api = client(mock.clone());

    api.delete_entry(ListEntryId(910001))
        .await
        .expect("deleted");

    let body = body_value(&mock.requests()[0]);
    assert_eq!(body["variables"]["id"], 910001);
    assert!(
        body["variables"].get("mediaListId").is_none(),
        "argument is `id`, not mediaListId"
    );
    assert!(
        body["query"]
            .as_str()
            .unwrap()
            .contains("DeleteMediaListEntry")
    );

    // Absent/false `deleted` is an error.
    let error = api
        .delete_entry(ListEntryId(910001))
        .await
        .expect_err("false deleted is an error");
    assert!(
        matches!(error, anilist::ApiError::Parse(_)),
        "got {error:?}"
    );
    assert_eq!(mock.request_count(), 2);
}
