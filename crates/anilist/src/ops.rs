//! Operation traits: the public surface `state` depends on.
//!
//! `AniList` is the single concrete implementor of all five traits; it is
//! cache-free by design — caching/SWR is a `state` policy.
//!
//! Deviations from `docs/api-design.md` (all verified):
//! - `UserOps::profile` takes a `UserRef` because the `User` query supports
//!   lookup by id **or** name and `Destination::Profile` carries a name.
//! - `follow` is `toggle_follow` returning the new `isFollowing` state; the
//!   API mutation is `ToggleFollow`, not set-follow.
//! - `NotifyOps::mark_read(id)` does not exist; replaced by
//!   `reset_unread_count()` (`resetNotificationCount: true`).
//! - `ActivityOps::user_feed` added; the feed is `Page.activities(userId:)`.

use crate::error::ApiError;
use crate::model::activity::Activity;
use crate::model::activity::ActivityLikeEcho;
use crate::model::activity::UserSummary;
use crate::model::airing::NextAiring;
use crate::model::ids::{ActivityId, CharacterId, ListEntryId, MediaId, ReviewId, StaffId, UserId};
use crate::model::list::{EntryMutation, MediaListCollection, MediaListEntry};
use crate::model::media::{
    Media, MediaAdvancedQuery, MediaKind, MediaSeason, MediaTag, ReviewFull,
};
use crate::model::notify::Notification;
use crate::model::paging::{Page, Paged};
use crate::model::people::{Character, CharacterSummary, Staff, StaffSummary};
use crate::model::user::UserOptionsPatch;
use crate::model::user::{User, Viewer};

/// Media kind filter for search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    pub text: String,
    pub kind: Option<MediaKind>,
}

/// Seasonal query: `seasonYear` requires `season` on the API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeasonQuery {
    pub season: MediaSeason,
    pub year: u32,
    pub kind: MediaKind,
}

/// Lookup by id or name; both are supported by the `User` query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserRef {
    Id(UserId),
    Name(String),
}

/// One combined startup response: the viewer plus the first page of every
/// signed-in surface the shell opens on. Missing blocks stay `None` so a
/// partial response falls back to that store's individual load.
#[derive(Clone, Debug)]
pub struct StartupBundle {
    pub viewer: Viewer,
    pub anime: Option<MediaListCollection>,
    pub manga: Option<MediaListCollection>,
    pub trending_anime: Option<Vec<Media>>,
    pub trending_manga: Option<Vec<Media>>,
    pub notifications: Option<Paged<Vec<Notification>>>,
    pub activity: Option<Paged<Vec<Activity>>>,
}

/// Browsing and detail operations (no auth required for public data).
#[async_trait::async_trait]
pub trait MediaOps: Send + Sync {
    async fn search(&self, query: SearchQuery, page: Page) -> Result<Paged<Vec<Media>>, ApiError>;
    /// AniList `Page.media` with the full advanced filter argument set
    /// (`query MediaAdvanced`). Empty/`None` filters are omitted from the
    /// request variables, an empty text query leaves `search` out, and the
    /// sort variable always carries an effective ordering.
    async fn advanced_search(
        &self,
        query: MediaAdvancedQuery,
        page: Page,
    ) -> Result<Paged<Vec<Media>>, ApiError>;
    /// The full AniList tag catalogue (`MediaTagCollection`), cached by the
    /// caller for the advanced filter's tag selectors.
    async fn tag_collection(&self) -> Result<Vec<MediaTag>, ApiError>;
    async fn trending(&self, kind: MediaKind, page: Page) -> Result<Paged<Vec<Media>>, ApiError>;
    async fn popular(&self, kind: MediaKind, page: Page) -> Result<Paged<Vec<Media>>, ApiError>;
    async fn seasonal(&self, query: SeasonQuery, page: Page)
    -> Result<Paged<Vec<Media>>, ApiError>;
    /// What comes next: `status: NOT_YET_RELEASED` by popularity. Anime is
    /// scoped to the season after the current one (`season` + `seasonYear`,
    /// verified against the `media` arguments); manga has no season
    /// calendar, so the query runs without one and ranks every unreleased
    /// manga by popularity.
    async fn upcoming(&self, kind: MediaKind, page: Page) -> Result<Paged<Vec<Media>>, ApiError>;
    /// The community's highest rated, `SCORE_DESC` (a `MediaSort` value).
    async fn top_rated(&self, kind: MediaKind, page: Page) -> Result<Paged<Vec<Media>>, ApiError>;
    async fn details(&self, id: MediaId) -> Result<Media, ApiError>;
    /// Lightweight previews for a batch of ids: `Page.media(id_in:)` with
    /// only the fields a compact media-link card shows.
    async fn media_previews(&self, ids: &[MediaId]) -> Result<Vec<Media>, ApiError>;
    async fn airing(&self, id: MediaId) -> Result<Option<NextAiring>, ApiError>;
}

/// User list collection reads and mutations.
#[async_trait::async_trait]
pub trait ListOps: Send + Sync {
    /// The first chunk of a user's collection.
    async fn collection(
        &self,
        user: UserRef,
        kind: MediaKind,
    ) -> Result<MediaListCollection, ApiError>;
    /// One chunk (1-based) of a user's collection. A response with
    /// `has_next_chunk` set is incomplete; the next chunk continues it.
    async fn collection_chunk(
        &self,
        user: UserRef,
        kind: MediaKind,
        chunk: u32,
    ) -> Result<MediaListCollection, ApiError>;
    async fn save_entry(&self, entry: EntryMutation) -> Result<MediaListEntry, ApiError>;
    async fn delete_entry(&self, id: ListEntryId) -> Result<(), ApiError>;
}

/// Viewer and profile operations.
#[async_trait::async_trait]
pub trait UserOps: Send + Sync {
    /// One combined request for startup restore: the viewer plus the first
    /// pages of collections, trending, notifications and the following feed.
    async fn startup(&self, user: UserId) -> Result<StartupBundle, ApiError>;
    async fn viewer(&self) -> Result<Viewer, ApiError>;
    async fn profile(&self, user: UserRef) -> Result<User, ApiError>;
    /// Returns the new `isFollowing` state after the toggle.
    async fn toggle_follow(&self, id: UserId) -> Result<bool, ApiError>;
    /// Saves the changed account options through `UpdateUser`. The patch
    /// carries only the changed fields; the echo confirms the change landed.
    async fn update_options(&self, patch: &UserOptionsPatch) -> Result<(), ApiError>;
}

/// Character, staff and user search plus character/staff detail reads.
#[async_trait::async_trait]
pub trait PeopleOps: Send + Sync {
    async fn character(&self, id: CharacterId) -> Result<Character, ApiError>;
    async fn staff(&self, id: StaffId) -> Result<Staff, ApiError>;
    async fn search_characters(
        &self,
        text: &str,
        page: Page,
    ) -> Result<Paged<Vec<CharacterSummary>>, ApiError>;
    async fn search_staff(
        &self,
        text: &str,
        page: Page,
    ) -> Result<Paged<Vec<StaffSummary>>, ApiError>;
    /// Character search with AniList's `isBirthday` argument: a non-empty
    /// `text` combines with the birthday filter, while an empty text leaves
    /// `search` out so `isBirthday: true` answers everyone with a birthday
    /// today. `birthday: false` omits `isBirthday` and keeps the plain search.
    async fn search_characters_birthday(
        &self,
        text: &str,
        birthday: bool,
        page: Page,
    ) -> Result<Paged<Vec<CharacterSummary>>, ApiError>;
    /// Staff search with AniList's `isBirthday` argument, the same contract
    /// as [`Self::search_characters_birthday`].
    async fn search_staff_birthday(
        &self,
        text: &str,
        birthday: bool,
        page: Page,
    ) -> Result<Paged<Vec<StaffSummary>>, ApiError>;
    async fn search_users(
        &self,
        text: &str,
        page: Page,
    ) -> Result<Paged<Vec<UserSummary>>, ApiError>;
}

/// Activity feed reads and mutations.
#[async_trait::async_trait]
pub trait ActivityOps: Send + Sync {
    async fn feed(&self, page: Page) -> Result<Paged<Vec<Activity>>, ApiError>;
    async fn user_feed(&self, user: UserId, page: Page) -> Result<Paged<Vec<Activity>>, ApiError>;
    /// The feed of the whole site (`None`) or of the users the
    /// authenticated account follows (`Some(true)`/`Some(false)`), through
    /// `Page.activities(isFollowing:)`. `None` is the same wire query
    /// `feed` runs; the scoped form is what a feed with a Global/Following
    /// toggle needs.
    async fn scoped_feed(
        &self,
        is_following: Option<bool>,
        page: Page,
    ) -> Result<Paged<Vec<Activity>>, ApiError>;
    /// The list activity around one media, newest first. Public data: no
    /// sign-in needed.
    async fn media_activity(
        &self,
        media: MediaId,
        page: Page,
    ) -> Result<Paged<Vec<Activity>>, ApiError>;
    async fn post_text(&self, body: String) -> Result<Activity, ApiError>;
    async fn delete(&self, id: ActivityId) -> Result<(), ApiError>;
    /// Adds or removes the authenticated user's like on one activity, and
    /// reads the likers list back: the count is its length and the
    /// authenticated viewer's own state is their membership in it.
    async fn toggle_like(&self, id: ActivityId) -> Result<ActivityLikeEcho, ApiError>;
}

/// Full review reads: one public review by its own id.
#[async_trait::async_trait]
pub trait ReviewOps: Send + Sync {
    async fn review(&self, id: ReviewId) -> Result<ReviewFull, ApiError>;
}

/// Notification reads; unread count resets via `resetNotificationCount`.
#[async_trait::async_trait]
pub trait NotifyOps: Send + Sync {
    async fn notifications(&self, page: Page) -> Result<Paged<Vec<Notification>>, ApiError>;
    async fn reset_unread_count(&self) -> Result<(), ApiError>;
}
