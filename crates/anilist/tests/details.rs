//! Case 13: details fixtures for anime and manga.

mod support;

use std::sync::Arc;

use anilist::model::ids::MediaId;
use anilist::model::media::{CharacterRole, MediaKind, MediaRelation, MediaSource, MediaStatus};
use anilist::ops::MediaOps;
use support::{MockTransport, client, fixture};

#[tokio::test]
async fn anime_details_fixture() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("media_anime.json"),
    )]));
    let api = client(mock.clone());

    let media = api.details(MediaId(154587)).await.expect("anime details");

    assert_eq!(media.kind, MediaKind::Anime);
    assert_eq!(media.status, MediaStatus::Finished);
    assert_eq!(
        media.source,
        Some(MediaSource::Manga),
        "wire MANGA source maps"
    );
    assert_eq!(media.country_of_origin.as_deref(), Some("JP"));
    assert_eq!(media.episodes, Some(28));
    assert_eq!(media.duration, Some(24));
    assert_eq!(media.chapters, None, "anime has no chapters");
    assert_eq!(media.volumes, None, "anime has no volumes");
    assert_eq!(media.average_score, Some(92));
    assert_eq!(
        media.description.as_deref(),
        Some("<p>The journey continues.</p>")
    );
    assert_eq!(media.start_date.map(|d| d.to_int().0), Some(20230929));
    assert_eq!(media.end_date.map(|d| d.to_int().0), Some(20240322));

    // Tags with spoiler flags.
    assert_eq!(media.tags.len(), 2);
    let time_skip = media
        .tags
        .iter()
        .find(|tag| tag.name == "Time Skip")
        .unwrap();
    assert!(time_skip.is_general_spoiler);
    assert_eq!(time_skip.rank, Some(55));

    // Relations, including the unknown future relation.
    assert_eq!(media.relations.len(), 3);
    assert_eq!(media.relations[0].relation_type, MediaRelation::Adaptation);
    assert_eq!(media.relations[0].node.kind, MediaKind::Manga);
    assert_eq!(media.relations[1].relation_type, MediaRelation::Sequel);
    assert_eq!(
        media.relations[2].relation_type,
        MediaRelation::Unknown,
        "FUTURE_RELATION degrades"
    );

    // Characters with voice actors, including the unknown role.
    assert_eq!(media.characters.len(), 2);
    let frieren = &media.characters[0];
    assert_eq!(frieren.role, CharacterRole::Main);
    assert_eq!(frieren.character.name.full.as_deref(), Some("Frieren"));
    assert_eq!(frieren.voice_actors.len(), 1);
    assert_eq!(
        frieren.voice_actors[0].name.full.as_deref(),
        Some("Kanehira Yamamoto")
    );
    assert_eq!(
        media.characters[1].role,
        CharacterRole::Unknown,
        "FUTURE_ROLE degrades"
    );

    // Staff and studios.
    assert_eq!(media.staff.len(), 1);
    assert_eq!(media.staff[0].role.as_deref(), Some("Original Creator"));
    assert_eq!(media.studios.len(), 2);
    assert!(media.studios[0].is_main);
    assert_eq!(media.studios[0].name, "Madhouse");
    assert!(!media.studios[1].is_main);

    assert!(
        media.next_airing.is_none(),
        "fixture nextAiringEpisode null"
    );
}

#[tokio::test]
async fn manga_details_fixture() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("media_manga.json"),
    )]));
    let api = client(mock.clone());

    let media = api.details(MediaId(30642)).await.expect("manga details");

    assert_eq!(media.kind, MediaKind::Manga);
    assert_eq!(media.chapters, Some(140));
    assert_eq!(media.volumes, Some(13));
    assert_eq!(media.episodes, None, "manga never reports episode fields");
    assert_eq!(media.duration, None);
    assert_eq!(media.season, None);
    assert_eq!(media.end_date, None);
    assert_eq!(media.relations.len(), 1);
    assert_eq!(media.relations[0].node.kind, MediaKind::Anime);
    assert_eq!(media.staff.len(), 1);
    assert_eq!(media.studios.len(), 0);
}
