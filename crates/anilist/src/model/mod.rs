//! Domain models for the AniList API.
//!
//! Models are presentation-independent: no GPUI types, no serde wire names
//! beyond stable serialization for the cache codecs.

pub mod activity;
pub mod airing;
pub mod date;
pub mod ids;
pub mod list;
pub mod media;
pub mod notify;
pub mod paging;
pub mod people;
pub mod user;

pub use activity::{Activity, UserSummary};
pub use airing::{AiringEntry, NextAiring};
pub use date::{FuzzyDate, FuzzyDateInt};
pub use ids::{
    ActivityId, CharacterId, ListEntryId, MediaId, NotificationId, ReviewId, StaffId, UserId,
};
pub use list::{
    CustomListRef, EntryMutation, EntryTarget, ListEntryMedia, MediaList, MediaListCollection,
    MediaListEntry, MediaListStatus, Patch, Score,
};
pub use media::{
    CharacterEdge, CharacterImage, CharacterName, CharacterRole, CountryCode, CoverImage,
    MEDIA_GENRES, Media, MediaAdvancedQuery, MediaEdge, MediaFormat, MediaKind, MediaRelation,
    MediaSearchFilters, MediaSeason, MediaSort, MediaSource, MediaStatus, MediaTag, MediaTitle,
    Review, ReviewFull, ReviewMedia, StaffEdge, StaffImage, StaffName, Studio,
};
pub use notify::{Notification, NotificationKind, NotificationPayload};
pub use paging::{Page, Paged};
pub use people::{
    Character, CharacterMediaCredit, CharacterSummary, Staff, StaffCharacterCredit,
    StaffMediaCredit, StaffSummary,
};
pub use user::{
    FormatStat, GenreStat, LengthStat, ReleaseYearStat, ScoreFormat, ScoreStat, StaffStat,
    StartYearStat, StatBlock, StudioStat, TagStat, User, UserAvatar, UserStatistics,
    UserTitleLanguage, Viewer, ViewerOptions, VoiceActorStat,
};
