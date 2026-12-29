//! Model-level cache contract and codecs.
//!
//! Placement: `storage` must never depend on `anilist` (forbidden-dependency
//! matrix), and `anilist` must never depend on storage/GPUI. So this crate
//! defines the thin model-level [`Cache`] trait plus serde codecs, and the
//! `state::CacheBridge` implements the trait over storage's generic
//! `CacheStore`. `AniList` itself never calls the cache — caching/SWR is a
//! state policy.

use crate::error::ApiError;
use crate::model::date::FuzzyDate;
use crate::model::ids::{MediaId, UserId};
use crate::model::list::CustomListRef;
use crate::model::media::{Media, MediaTitle};
use crate::model::user::Viewer;
use serde::{Deserialize, Serialize};

/// Stable hash of the query field selection that produced a cached value.
/// Callers store it alongside the payload and can detect selection changes
/// without a schema version file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FieldsHash(pub u64);

/// A cached viewer payload with its save timestamp (unix seconds).
#[derive(Clone, Debug)]
pub struct Cached<T> {
    pub value: T,
    pub saved_at: u64,
}

/// A cached media entry with field-selection hash and expiry.
#[derive(Clone, Debug)]
pub struct CachedMedia {
    pub media: Media,
    pub fields_hash: FieldsHash,
    pub saved_at: u64,
    pub expires_at: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("cache unavailable: {0}")]
    Unavailable(String),
    #[error("cache codec error: {0}")]
    Codec(String),
}

impl From<CacheError> for ApiError {
    fn from(error: CacheError) -> Self {
        ApiError::Cache(error.to_string())
    }
}

/// Model-level cache seam implemented by `state` (never by `storage`).
#[async_trait::async_trait]
pub trait Cache: Send + Sync {
    async fn media(&self, id: MediaId) -> Result<Option<CachedMedia>, CacheError>;
    async fn put_media(
        &self,
        media: &Media,
        fields_hash: FieldsHash,
        expires_at: u64,
    ) -> Result<(), CacheError>;
    async fn viewer(&self, user: UserId) -> Result<Option<Cached<Viewer>>, CacheError>;
    async fn put_viewer(
        &self,
        user: UserId,
        viewer: &Viewer,
        saved_at: u64,
    ) -> Result<(), CacheError>;
}

/// Serializes a media model for the cache payload column.
pub fn encode_media(media: &Media) -> Result<String, CacheError> {
    serde_json::to_string(media).map_err(|error| CacheError::Codec(error.to_string()))
}

/// Deserializes a cached media model. Corrupt rows surface as `Codec`, which
/// callers treat as a miss.
pub fn decode_media(json: &str) -> Result<Media, CacheError> {
    serde_json::from_str(json).map_err(|error| CacheError::Codec(error.to_string()))
}

/// Serializes a media title for the cache title column.
pub fn encode_title(title: &MediaTitle) -> Result<String, CacheError> {
    serde_json::to_string(title).map_err(|error| CacheError::Codec(error.to_string()))
}

/// Serializes a viewer for the cache payload column.
pub fn encode_viewer(viewer: &Viewer) -> Result<String, CacheError> {
    serde_json::to_string(viewer).map_err(|error| CacheError::Codec(error.to_string()))
}

/// Deserializes a cached viewer.
pub fn decode_viewer(json: &str) -> Result<Viewer, CacheError> {
    serde_json::from_str(json).map_err(|error| CacheError::Codec(error.to_string()))
}

/// Serializes custom list references as a JSON array of `{name, enabled}`.
pub fn encode_custom_lists(lists: &[CustomListRef]) -> Result<String, CacheError> {
    serde_json::to_string(lists).map_err(|error| CacheError::Codec(error.to_string()))
}

/// Encodes a fuzzy date as `YYYYMMDD` text for `started_at`/`finished_at`
/// columns; unknown parts are zero. Returns `None` for unknown dates.
pub fn fuzzy_date_to_db(date: &Option<FuzzyDate>) -> Option<String> {
    let date = date.as_ref()?;
    let year = date.year?;
    let month = date.month.unwrap_or(0);
    let day = date.day.unwrap_or(0);
    Some(format!("{year:04}{month:02}{day:02}"))
}

/// Decodes `YYYYMMDD` text; zero components become `None`, an all-zero or
/// malformed string yields `None`.
pub fn fuzzy_date_from_db(value: &str) -> Option<FuzzyDate> {
    let bytes: Vec<char> = value.chars().collect();
    if bytes.len() != 8 || !bytes.iter().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let digits = |start: usize, end: usize| -> i32 {
        value
            .get(start..end)
            .and_then(|part| part.parse::<i32>().ok())
            .unwrap_or(0)
    };
    FuzzyDate::from_int(crate::model::date::FuzzyDateInt(digits(0, 8)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_date_db_round_trip() {
        let date = Some(FuzzyDate {
            year: Some(2016),
            month: None,
            day: None,
        });
        assert_eq!(fuzzy_date_to_db(&date).as_deref(), Some("20160000"));
        assert_eq!(fuzzy_date_from_db("20160000"), date);
    }

    #[test]
    fn fuzzy_date_db_none_cases() {
        assert_eq!(fuzzy_date_to_db(&None), None);
        assert_eq!(
            fuzzy_date_to_db(&Some(FuzzyDate {
                year: None,
                month: Some(5),
                day: Some(1)
            })),
            None
        );
        assert_eq!(fuzzy_date_from_db("0"), None);
        assert_eq!(fuzzy_date_from_db("1976-05"), None);
        assert_eq!(fuzzy_date_from_db("00000000"), None);
    }

    #[test]
    fn media_codec_round_trip() {
        let envelope: crate::graph::response::Envelope<crate::graph::media::WireMediaResponse> =
            serde_json::from_str(include_str!("../tests/fixtures/media_anime.json"))
                .expect("fixture parses");
        let media = crate::convert::media_from_wire(
            envelope
                .data
                .expect("envelope data")
                .media
                .expect("media present"),
        );
        let encoded = encode_media(&media).expect("encode");
        let decoded = decode_media(&encoded).expect("decode");
        assert_eq!(decoded, media);
    }
}
