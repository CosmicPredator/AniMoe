//! Case 11: unknown enum values and extra fields degrade to `Unknown`.

mod support;

use std::sync::Arc;

use anilist::model::media::{MediaFormat, MediaKind, MediaSeason, MediaSource, MediaStatus};
use anilist::model::paging::Page;
use anilist::ops::MediaOps;
use support::{MockTransport, client, fixture};

#[tokio::test]
async fn unknown_enum_values_and_extra_fields_are_tolerated() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("unknown_fields.json"),
    )]));
    let api = client(mock.clone());

    let page = api
        .trending(MediaKind::Anime, Page::new(1, 25))
        .await
        .expect("response still parses");

    assert_eq!(page.items.len(), 1);
    let media = &page.items[0];
    assert_eq!(
        media.format,
        MediaFormat::Unknown,
        "FUTURE_FORMAT becomes Unknown"
    );
    assert_eq!(
        media.status,
        MediaStatus::Unknown,
        "FUTURE_STATUS becomes Unknown"
    );
    assert_eq!(
        media.season,
        Some(MediaSeason::Unknown),
        "FUTURE_SEASON becomes Unknown"
    );
    // `type: "FUTURE_TYPE"` is not ANIME/MANGA; conversion defaults to Anime.
    assert_eq!(media.kind, MediaKind::Anime);
    assert_eq!(
        media.source,
        Some(MediaSource::Unknown),
        "FUTURE_SOURCE becomes Unknown"
    );
    // Extra unknown fields are ignored, not denied.
    assert_eq!(media.id.get(), 777);
    assert_eq!(media.title.romaji.as_deref(), Some("From the future"));
}
