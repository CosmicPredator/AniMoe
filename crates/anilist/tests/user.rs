//! Case 12: viewer fixture (score format from mediaListOptions, not options).

mod support;

use std::sync::Arc;

use anilist::model::media::MediaKind;
use anilist::model::user::{ScoreFormat, UserTitleLanguage};
use anilist::ops::UserOps;
use support::{MockTransport, body_value, client, fixture};

#[tokio::test]
async fn viewer_fixture_maps_profile_and_options() {
    let mock = Arc::new(MockTransport::new([MockTransport::json(
        200,
        fixture("viewer.json"),
    )]));
    let api = client(mock.clone());

    let viewer = api.viewer().await.expect("viewer");

    let user = &viewer.user;
    assert_eq!(user.id.get(), 210948);
    assert_eq!(user.name, "FrierenFan");
    assert_eq!(
        user.avatar.large.as_deref(),
        Some("https://s4.anilist.co/avatar-l.png")
    );
    assert_eq!(
        user.banner_image.as_deref(),
        Some("https://s4.anilist.co/user-banner.png")
    );
    assert_eq!(user.about.as_deref(), Some("I post about elves."));
    assert_eq!(user.unread_notification_count, Some(7));
    assert_eq!(user.site_url, "https://anilist.co/user/FrierenFan");

    // Score format comes from mediaListOptions, never from options.
    assert_eq!(
        viewer.options.score_format,
        Some(ScoreFormat::Point100),
        "scoreFormat read from mediaListOptions"
    );
    assert_eq!(
        viewer.options.title_language,
        Some(UserTitleLanguage::English)
    );
    assert_eq!(viewer.options.display_adult_content, Some(false));
    assert_eq!(viewer.options.airing_notifications, Some(true));
    assert_eq!(viewer.options.profile_color.as_deref(), Some("blue"));
    assert_eq!(viewer.options.row_order.as_deref(), Some("score desc"));
    assert_eq!(viewer.options.restrict_messages_to_following, Some(false));

    // Statistics.
    let anime = user
        .statistics
        .as_ref()
        .and_then(|stats| stats.anime.as_ref())
        .expect("anime stats");
    assert_eq!(anime.count, 812);
    assert!((anime.mean_score - 78.3).abs() < 0.01);
    assert_eq!(anime.episodes_watched, 1430);
    let manga = user
        .statistics
        .as_ref()
        .and_then(|stats| stats.manga.as_ref())
        .expect("manga stats");
    assert_eq!(manga.chapters_read, 5400);
    assert_eq!(manga.volumes_read, 340);

    // Favourites, one per kind.
    assert_eq!(user.favourites.len(), 2);
    assert!(
        user.favourites
            .iter()
            .any(|media| media.kind == MediaKind::Anime)
    );
    assert!(
        user.favourites
            .iter()
            .any(|media| media.kind == MediaKind::Manga)
    );

    // The document asks for both blocks; the request carried the full query.
    let body = body_value(&mock.requests()[0]);
    let query = body["query"].as_str().expect("query string");
    assert!(query.contains("mediaListOptions"));
    assert!(query.contains("scoreFormat"));
    assert!(query.contains("unreadNotificationCount"));
}
