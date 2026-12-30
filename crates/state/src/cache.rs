//! The `anilist::Cache` ↔ `storage` bridge.
//!
//! `storage` must never depend on `anilist` and `anilist` must never depend
//! on storage or GPUI, so this adapter implements the model-level
//! [`anilist::cache::Cache`] trait over storage's generic [`CacheStore`]:
//! model JSON codecs from `anilist`, row plumbing from `storage`, every SQL
//! call off-thread through [`Io::spawn_blocking`].

use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use anilist::cache::{
    Cache, CacheError, Cached, CachedMedia, FieldsHash, decode_media, decode_viewer, encode_media,
    encode_title, encode_viewer,
};
use anilist::model::ids::{MediaId, UserId};
use anilist::model::media::Media;
use anilist::model::user::Viewer;
use async_trait::async_trait;
use storage::Database;
use storage::rows::{MediaRow, ViewerRow};

use crate::io::{Io, blocking};

/// Implements `anilist::cache::Cache` over the cache database.
#[derive(Clone)]
pub struct CacheBridge {
    db: Database,
    io: Io,
}

impl CacheBridge {
    pub fn new(db: Database, io: Io) -> Self {
        Self { db, io }
    }
}

#[async_trait]
impl Cache for CacheBridge {
    /// Reads one cached media row; the caller decides TTL. A corrupt payload
    /// surfaces as `Codec`, which callers treat as a miss.
    async fn media(&self, id: MediaId) -> Result<Option<CachedMedia>, CacheError> {
        let db = self.db.clone();
        let row = blocking(&self.io, move || db.cache().get_media(id.get() as i64))
            .await
            .map_err(unavailable)?;
        let Some(row) = row else { return Ok(None) };
        let media = decode_media(&row.payload_json)?;
        Ok(Some(CachedMedia {
            media,
            fields_hash: FieldsHash(row.fields_hash as u64),
            saved_at: row.saved_at as u64,
            expires_at: row.expires_at as u64,
        }))
    }

    /// Writes one media row. `saved_at` is stamped here (now, unix seconds)
    /// so the last load always wins, as storage enforces.
    async fn put_media(
        &self,
        media: &Media,
        fields_hash: FieldsHash,
        expires_at: u64,
    ) -> Result<(), CacheError> {
        let title_json = encode_title(&media.title)?;
        let payload_json = encode_media(media)?;
        let row = MediaRow {
            media_id: media.id.get() as i64,
            // The DDL check wants lowercase `anime`/`manga`.
            kind: media.kind.wire_name().to_ascii_lowercase(),
            title_json,
            payload_json,
            fields_hash: fields_hash.0 as i64,
            saved_at: now_unix() as i64,
            expires_at: expires_at as i64,
        };
        let db = self.db.clone();
        blocking(&self.io, move || db.cache().put_media(&row))
            .await
            .map_err(unavailable)
    }

    /// Reads the cached viewer profile for one user.
    async fn viewer(&self, user: UserId) -> Result<Option<Cached<Viewer>>, CacheError> {
        let db = self.db.clone();
        let row = blocking(&self.io, move || db.cache().get_viewer(user.get() as i64))
            .await
            .map_err(unavailable)?;
        let Some(row) = row else { return Ok(None) };
        let saved_at = row.saved_at as u64;
        let value = decode_viewer(&row.payload_json)?;
        Ok(Some(Cached { value, saved_at }))
    }

    /// Writes the cached viewer profile with the caller's save stamp so the
    /// offline-fallback path can tell how fresh its answer is.
    async fn put_viewer(
        &self,
        user: UserId,
        viewer: &Viewer,
        saved_at: u64,
    ) -> Result<(), CacheError> {
        let payload_json = encode_viewer(viewer)?;
        let row = ViewerRow {
            user_id: user.get() as i64,
            payload_json,
            saved_at: saved_at as i64,
        };
        let db = self.db.clone();
        blocking(&self.io, move || db.cache().put_viewer(&row))
            .await
            .map_err(unavailable)
    }
}

fn unavailable(error: anyhow::Error) -> CacheError {
    CacheError::Unavailable(error.to_string())
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use anilist::model::activity::UserSummary;
    use anilist::model::airing::NextAiring;
    use anilist::model::date::FuzzyDate;
    use anilist::model::ids::ListEntryId;
    use anilist::model::list::{CustomListRef, MediaListStatus, Score};
    use anilist::model::media::{
        CharacterEdge, CharacterRole, CoverImage, MediaCharacter, MediaEdge, MediaFormat,
        MediaKind, MediaRelation, MediaSeason, MediaSource, MediaStatus, MediaTag, MediaTitle,
        Staff, StaffEdge, StaffImage, StaffName, Studio,
    };
    use anilist::model::user::{
        ScoreFormat, StatBlock, User, UserAvatar, UserStatistics, UserTitleLanguage, ViewerOptions,
    };

    fn sample_media() -> Media {
        Media {
            id: MediaId(21),
            kind: MediaKind::Anime,
            format: MediaFormat::Tv,
            title: MediaTitle {
                romaji: Some("One Piece".into()),
                english: None,
                native: Some("ワンピース".into()),
                user_preferred: Some("One Piece".into()),
            },
            cover_image: CoverImage {
                extra_large: Some("https://s4.anilist.co/file/x.png".into()),
                large: None,
                medium: None,
                color: Some("#e7e7e7".into()),
            },
            banner_image: None,
            description: Some("<b>pirates</b>".into()),
            genres: vec!["Adventure".into()],
            tags: vec![MediaTag {
                id: 1,
                name: "Shounen".into(),
                description: None,
                category: None,
                rank: Some(80),
                is_general_spoiler: false,
                is_media_spoiler: false,
                is_adult: false,
            }],
            studios: vec![Studio {
                id: 1,
                name: "Toei".into(),
                is_main: true,
            }],
            season: Some(MediaSeason::Fall),
            season_year: Some(1999),
            start_date: Some(FuzzyDate {
                year: Some(1999),
                month: Some(10),
                day: Some(20),
            }),
            end_date: None,
            episodes: None,
            chapters: None,
            volumes: None,
            duration: Some(24),
            status: MediaStatus::Releasing,
            source: Some(MediaSource::Manga),
            average_score: Some(88),
            mean_score: Some(87),
            popularity: Some(1_000),
            favourites: Some(2_000),
            country_of_origin: Some("JP".into()),
            is_adult: false,
            site_url: "https://anilist.co/anime/21".into(),
            next_airing: Some(NextAiring {
                episode: 1100,
                airing_at: 1_700_000_000,
                countdown_seconds: 60,
            }),
            relations: vec![MediaEdge {
                relation_type: MediaRelation::Adaptation,
                node: Box::new(Media {
                    id: MediaId(30001),
                    kind: MediaKind::Manga,
                    format: MediaFormat::Manga,
                    title: MediaTitle {
                        romaji: Some("One Piece".into()),
                        ..MediaTitle::default()
                    },
                    cover_image: CoverImage::default(),
                    banner_image: None,
                    description: None,
                    genres: vec![],
                    tags: vec![],
                    studios: vec![],
                    season: None,
                    season_year: None,
                    start_date: None,
                    end_date: None,
                    episodes: None,
                    chapters: Some(1_000),
                    volumes: Some(100),
                    duration: None,
                    status: MediaStatus::Releasing,
                    source: None,
                    average_score: None,
                    mean_score: None,
                    popularity: None,
                    favourites: None,
                    country_of_origin: None,
                    is_adult: false,
                    site_url: String::new(),
                    next_airing: None,
                    relations: vec![],
                    characters: vec![],
                    staff: vec![],
                    external_links: vec![],
                    trailer: None,
                    synonyms: vec![],
                    reviews: vec![],
                    statistics: None,
                }),
            }],
            characters: vec![CharacterEdge {
                role: CharacterRole::Main,
                character: MediaCharacter {
                    id: 1,
                    name: anilist::model::media::CharacterName {
                        full: Some("Monkey D. Luffy".into()),
                        native: None,
                        user_preferred: None,
                        alternative: vec![],
                    },
                    image: anilist::model::media::CharacterImage {
                        large: None,
                        medium: None,
                    },
                },
                voice_actors: vec![],
                english_voice_actors: vec![],
            }],
            staff: vec![StaffEdge {
                role: Some("Original Creator".into()),
                staff: Staff {
                    id: 2,
                    name: StaffName {
                        full: Some("Eiichiro Oda".into()),
                        ..StaffName::default()
                    },
                    image: StaffImage::default(),
                },
            }],
            external_links: vec![],
            trailer: None,
            synonyms: vec![],
            reviews: vec![],
            statistics: None,
        }
    }

    fn sample_viewer() -> Viewer {
        Viewer {
            user: User {
                id: UserId(1),
                name: "cosmic".into(),
                avatar: UserAvatar {
                    large: Some("https://s4.anilist.co/user/l.png".into()),
                    medium: None,
                },
                banner_image: None,
                about: Some("about".into()),
                statistics: Some(UserStatistics {
                    anime: Some(StatBlock {
                        count: 10,
                        mean_score: 7.5,
                        standard_deviation: 1.2,
                        minutes_watched: 1_000,
                        episodes_watched: 100,
                        chapters_read: 0,
                        volumes_read: 0,
                        statuses: vec![],
                        ..StatBlock::default()
                    }),
                    manga: None,
                }),
                favourites: vec![],
                favourite_characters: vec![],
                favourite_staff: vec![],
                is_following: None,
                is_follower: None,
                site_url: "https://anilist.co/user/cosmic".into(),
                unread_notification_count: Some(3),
                donator_tier: None,
                donator_badge: None,
                created_at: None,
                updated_at: None,
            },
            options: ViewerOptions {
                title_language: Some(UserTitleLanguage::Romaji),
                display_adult_content: Some(false),
                airing_notifications: Some(true),
                score_format: Some(ScoreFormat::Point100),
                row_order: None,
                profile_color: Some("blue".into()),
                staff_name_language: None,
                restrict_messages_to_following: None,
                timezone: None,
                anime_custom_lists: Vec::new(),
                manga_custom_lists: Vec::new(),
            },
        }
    }

    /// One runtime per test binary: a tokio runtime must never drop inside
    /// an async context, so the shared `Io` outlives every test instead.
    fn test_io() -> Io {
        static IO: std::sync::OnceLock<Io> = std::sync::OnceLock::new();
        IO.get_or_init(|| Io::new().expect("io")).clone()
    }

    #[test]
    fn model_helpers_compile() {
        // Touches the model types so the imports above stay exercised even
        // as the anilist crate evolves.
        let _ = Score(0.0);
        let _ = MediaListStatus::Current;
        let _ = ListEntryId(1);
        let _ = CustomListRef {
            name: "x".into(),
            enabled: true,
        };
        let _ = UserSummary {
            id: UserId(1),
            name: String::new(),
            avatar: UserAvatar::default(),
            banner_image: None,
            site_url: None,
            is_following: None,
        };
    }

    #[tokio::test]
    async fn media_round_trip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bridge = CacheBridge::new(Database::open_in(dir.path()).expect("database"), test_io());
        let media = sample_media();
        bridge
            .put_media(&media, FieldsHash(42), 100)
            .await
            .expect("put media");
        let cached = bridge.media(media.id).await.expect("get media");
        let cached = cached.expect("row present");
        assert_eq!(cached.media, media);
        assert_eq!(cached.fields_hash, FieldsHash(42));
        assert_eq!(cached.expires_at, 100);
        assert!(cached.saved_at > 0);
        // Unknown id is a miss, not an error.
        assert!(
            bridge
                .media(MediaId(999_999))
                .await
                .expect("miss")
                .is_none()
        );
    }

    #[tokio::test]
    async fn viewer_round_trip_keeps_caller_stamp() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bridge = CacheBridge::new(Database::open_in(dir.path()).expect("database"), test_io());
        let user = UserId(7);
        bridge
            .put_viewer(user, &sample_viewer(), 5_000)
            .await
            .expect("put viewer");
        let cached = bridge.viewer(user).await.expect("get viewer");
        let cached = cached.expect("row present");
        assert_eq!(cached.value, sample_viewer());
        assert_eq!(cached.saved_at, 5_000);
        assert!(bridge.viewer(UserId(8)).await.expect("miss").is_none());
    }

    #[tokio::test]
    async fn corrupt_payload_is_codec_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open_in(dir.path()).expect("database");
        let bridge = CacheBridge::new(db.clone(), test_io());
        // Write a row whose payload no codec can read.
        db.cache()
            .put_media(&MediaRow {
                media_id: 21,
                kind: "anime".into(),
                title_json: "{}".into(),
                payload_json: "not json".into(),
                fields_hash: 0,
                saved_at: 1,
                expires_at: 2,
            })
            .expect("raw put");
        let error = bridge
            .media(MediaId(21))
            .await
            .expect_err("corrupt payload must be a Codec error");
        assert!(matches!(error, CacheError::Codec(_)));
    }
}
