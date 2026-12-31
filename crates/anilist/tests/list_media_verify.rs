//! V1 verification for W2a (anilist delta): the `ListEntryMedia` display
//! shape on library entries, its title/cover preference chains, the conversion
//! `None` rule for bare `media { id type }` selections, serde back-compat for
//! stored entries that predate the field, and the collection query document.

mod support;

use std::sync::Arc;

use anilist::model::ids::{ListEntryId, MediaId, UserId};
use anilist::model::list::{CustomListRef, ListEntryMedia, MediaListEntry, MediaListStatus};
use anilist::model::media::{CoverImage, MediaKind, MediaTitle};
use anilist::ops::{ListOps, UserRef};
use support::{MockTransport, body_value, client, fixture};

fn title(
    up: Option<&str>,
    romaji: Option<&str>,
    english: Option<&str>,
    native: Option<&str>,
) -> MediaTitle {
    MediaTitle {
        user_preferred: up.map(str::to_owned),
        romaji: romaji.map(str::to_owned),
        english: english.map(str::to_owned),
        native: native.map(str::to_owned),
    }
}

fn media(
    t: MediaTitle,
    cover: CoverImage,
    episodes: Option<u32>,
    chapters: Option<u32>,
    volumes: Option<u32>,
) -> ListEntryMedia {
    ListEntryMedia {
        title: t,
        synonyms: Vec::new(),
        cover_image: cover,
        episodes,
        chapters,
        volumes,
        site_url: None,
        format: None,
        genres: Vec::new(),
        tags: Vec::new(),
        status: None,
        country_of_origin: None,
        season: None,
        season_year: None,
        start_date: None,
        average_score: None,
        popularity: None,
        next_airing: None,
    }
}

#[test]
fn display_title_prefers_user_preferred_then_romaji_then_english_then_native() {
    let all = CoverImage::default();

    let m = media(
        title(
            Some("Preferred"),
            Some("Romaji"),
            Some("English"),
            Some("Native"),
        ),
        all.clone(),
        None,
        None,
        None,
    );
    assert_eq!(m.display_title(), Some("Preferred"), "userPreferred wins");

    let m = media(
        title(None, Some("Romaji"), Some("English"), Some("Native")),
        all.clone(),
        None,
        None,
        None,
    );
    assert_eq!(m.display_title(), Some("Romaji"), "romaji next");

    let m = media(
        title(None, None, Some("English"), Some("Native")),
        all.clone(),
        None,
        None,
        None,
    );
    assert_eq!(m.display_title(), Some("English"), "english next");

    let m = media(
        title(None, None, None, Some("Native")),
        all.clone(),
        None,
        None,
        None,
    );
    assert_eq!(m.display_title(), Some("Native"), "native last");

    let m = media(title(None, None, None, None), all, None, None, None);
    assert_eq!(m.display_title(), None, "an all-absent title answers None");
}

#[test]
fn cover_url_prefers_extra_large_then_large_then_medium() {
    let m = media(
        MediaTitle::default(),
        CoverImage {
            extra_large: Some("xl".into()),
            large: Some("lg".into()),
            medium: Some("md".into()),
            color: Some("#fff".into()),
        },
        None,
        None,
        None,
    );
    assert_eq!(m.cover_url(), Some("xl"), "extraLarge wins");

    let m = media(
        MediaTitle::default(),
        CoverImage {
            extra_large: None,
            large: Some("lg".into()),
            medium: Some("md".into()),
            color: None,
        },
        None,
        None,
        None,
    );
    assert_eq!(m.cover_url(), Some("lg"), "large next");

    let m = media(
        MediaTitle::default(),
        CoverImage {
            extra_large: None,
            large: None,
            medium: Some("md".into()),
            color: None,
        },
        None,
        None,
        None,
    );
    assert_eq!(m.cover_url(), Some("md"), "medium last");

    // A colour-only cover has no drawable URL; the chain answers None.
    let m = media(
        MediaTitle::default(),
        CoverImage {
            extra_large: None,
            large: None,
            medium: None,
            color: Some("#fff".into()),
        },
        None,
        None,
        None,
    );
    assert_eq!(m.cover_url(), None, "colour is not a URL");
}

#[test]
fn a_saved_entry_without_a_media_field_parses_as_media_none() {
    // The field is new; previously stored entries (SQLite cache, fixtures)
    // have no "media" key at all and must keep parsing.
    let entry = MediaListEntry {
        id: Some(ListEntryId(42)),
        user_id: UserId(210948),
        media_id: MediaId(154587),
        kind: MediaKind::Anime,
        status: MediaListStatus::Current,
        progress: 12,
        progress_volumes: None,
        score: None,
        repeat_count: 0,
        notes: None,
        started_at: None,
        finished_at: None,
        private: false,
        hidden_from_status_lists: false,
        custom_lists: vec![CustomListRef {
            name: "Rewatch".to_owned(),
            enabled: true,
        }],
        server_updated_at: Some(1767225600),
        created_at: None,
        local_updated_at: 1767225601,
        media: Some(media(
            title(Some("Frieren"), None, None, None),
            CoverImage::default(),
            Some(28),
            None,
            None,
        )),
    };

    let mut json = serde_json::to_value(&entry).expect("serialize");
    let removed = json
        .as_object_mut()
        .expect("object")
        .remove("media")
        .expect("media was written");
    assert!(
        removed.is_object(),
        "the delta serializes an object under media"
    );

    let old: MediaListEntry =
        serde_json::from_value(json.clone()).expect("pre-delta JSON (no media key) parses");
    assert!(old.media.is_none(), "absent media decodes to None");
    assert_eq!(old.user_id, entry.user_id);
    assert_eq!(old.custom_lists, entry.custom_lists);
    assert_eq!(old.server_updated_at, entry.server_updated_at);

    // An explicit null behaves the same.
    json["media"] = serde_json::Value::Null;
    let nullish: MediaListEntry = serde_json::from_value(json).expect("null media parses");
    assert!(nullish.media.is_none());
}

#[tokio::test]
async fn wire_media_maps_to_none_when_it_carries_only_display_free_fields() {
    // A `media { id type }` selection (save responses) must not yield a
    // ListEntryMedia; a media with any title/cover/length field must.
    let body = br#"{
      "data": {
        "MediaListCollection": {
          "hasNextChunk": false,
          "lists": [
            {
              "name": "Watching",
              "isCustomList": false,
              "entries": [
                {
                  "id": 1, "userId": 7, "mediaId": 100, "status": "CURRENT",
                  "media": { "id": 100, "type": "ANIME" }
                },
                {
                  "id": 2, "userId": 7, "mediaId": 101, "status": "CURRENT",
                  "media": {
                    "id": 101, "type": "ANIME",
                    "episodes": 24, "chapters": null, "volumes": null,
                    "title": { "romaji": "Sample" },
                    "coverImage": { "large": "https://e/l.png" }
                  }
                },
                {
                  "id": 3, "userId": 7, "mediaId": 102, "status": "CURRENT",
                  "media": {
                    "id": 102, "type": "MANGA",
                    "chapters": 145, "volumes": 13
                  }
                },
                {
                  "id": 4, "userId": 7, "mediaId": 103, "status": "CURRENT",
                  "media": {
                    "id": 103, "type": "ANIME",
                    "episodes": -5, "chapters": 4294967296, "volumes": 2
                  }
                }
              ]
            }
          ]
        }
      }
    }"#;
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        body.to_vec(),
    )]));
    let api = client(mock.clone());

    let collection = api
        .collection(UserRef::Id(UserId(7)), MediaKind::Anime)
        .await
        .expect("collection");
    let entries = &collection.lists[0].entries;

    assert!(
        entries[0].media.is_none(),
        "media with only id+type maps to None"
    );

    let m = entries[1].media.as_ref().expect("entry 1 keeps media");
    assert_eq!(m.display_title(), Some("Sample"));
    assert_eq!(m.cover_url(), Some("https://e/l.png"));
    assert_eq!(m.episodes, Some(24));
    assert_eq!(m.chapters, None);
    assert_eq!(m.volumes, None);

    let m = entries[2]
        .media
        .as_ref()
        .expect("length counts alone count as display data");
    assert_eq!(m.chapters, Some(145));
    assert_eq!(m.volumes, Some(13));
    assert_eq!(m.episodes, None);
    assert!(m.cover_url().is_none(), "no cover was selected");

    // Hostile integers: negatives clamp to zero, over-max falls out to None,
    // and one usable count keeps the media.
    let m = entries[3]
        .media
        .as_ref()
        .expect("entry 3 keeps media via volumes");
    assert_eq!(m.episodes, Some(0), "negative episodes clamp to zero");
    assert_eq!(m.chapters, None, "over-max chapters fall out to None");
    assert_eq!(m.volumes, Some(2));
}

#[tokio::test]
async fn the_collection_document_adds_exactly_the_three_length_fields() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("collection.json"),
    )]));
    let api = client(mock.clone());
    api.collection(UserRef::Id(UserId(210948)), MediaKind::Anime)
        .await
        .expect("collection");

    let body = body_value(&mock.requests()[0]);
    let query = body["query"].as_str().expect("query string");

    // The media selection inside the collection document must match the
    // fields the library rows and offline filters rely on.
    let start = query.find("media {").expect("media selection");
    let block_lines: Vec<&str> = query[start..]
        .lines()
        .skip(1)
        .map(str::trim)
        .take_while(|line| *line != "}")
        .filter(|line| !line.starts_with("title {") && !line.starts_with("coverImage {"))
        .collect();
    assert_eq!(
        block_lines,
        vec![
            "id",
            "type",
            "episodes",
            "chapters",
            "volumes",
            "synonyms",
            "siteUrl",
            "format",
            "genres",
            "tags { name category isAdult }",
            "status",
            "countryOfOrigin",
            "season",
            "seasonYear",
            "startDate { year month day }",
            "averageScore",
            "popularity",
            "nextAiringEpisode { airingAt timeUntilAiring episode }",
        ],
        "the media block carries the base selection, length, site, metadata and offline-filter fields"
    );
    // Nested title/cover selections stay as they were.
    assert!(
        query.contains("title { romaji english native userPreferred }"),
        "title selection unchanged"
    );
    assert!(
        query.contains("coverImage { extraLarge large medium color }"),
        "cover selection unchanged"
    );
    // Each length field appears exactly once in the document.
    for word in ["episodes", "chapters", "volumes"] {
        assert_eq!(
            query.matches(word).count(),
            1,
            "{word} should appear once in the collection document"
        );
    }
}
