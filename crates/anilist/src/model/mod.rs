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
pub mod user;

pub use activity::{Activity, UserSummary};
pub use airing::{AiringEntry, NextAiring};
pub use date::{FuzzyDate, FuzzyDateInt};
pub use ids::{ActivityId, ListEntryId, MediaId, NotificationId, ReviewId, UserId};
pub use list::{
    CustomListRef, EntryMutation, EntryTarget, ListEntryMedia, MediaList, MediaListCollection,
    MediaListEntry, MediaListStatus, Patch, Score,
};
pub use media::{
    CharacterEdge, CharacterImage, CharacterName, CharacterRole, CoverImage, Media, MediaEdge,
    MediaFormat, MediaKind, MediaRelation, MediaSeason, MediaSource, MediaStatus, MediaTag,
    MediaTitle, Review, ReviewFull, ReviewMedia, Staff, StaffEdge, StaffImage, StaffName, Studio,
};
pub use notify::{Notification, NotificationKind, NotificationPayload};
pub use paging::{Page, Paged};
pub use user::{
    ScoreFormat, StatBlock, User, UserAvatar, UserStatistics, UserTitleLanguage, Viewer,
    ViewerOptions,
};
