//! Activity feed queries and mutations.
//!
//! The feed is `Page.activities(userId:, sort: [ID_DESC])` — `User` has no
//! `activities` field.

use serde::Serialize;

/// The activity feed query. A `ListActivity`'s media is selected through
/// the lightweight `MediaThumb` fragment rather than the full `MediaCard`:
/// activity rows read the media id and kind, its title variants, cover,
/// format, total length, average score and season year, so the heavier
/// genre/banner/description fields stay out of the hottest sign-in query.
pub(crate) const ACTIVITY_FEED: &str = "fragment MediaThumb on Media {
  id
  type
  format
  episodes
  chapters
  averageScore
  seasonYear
  title { romaji english native userPreferred }
  coverImage { extraLarge large medium color }
}
query ActivityFeed($page: Int!, $perPage: Int!, $userId: Int, $isFollowing: Boolean) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    activities(userId: $userId, isFollowing: $isFollowing, sort: [ID_DESC]) {
      __typename
      ... on TextActivity {
        id
        userId
        type
        text(asHtml: false)
        createdAt
        replyCount
        likeCount
        isLiked
        isPinned
        isLocked
        isSubscribed
        siteUrl
        user { id name avatar { large medium } }
      }
      ... on ListActivity {
        id
        userId
        type
        status
        progress
        createdAt
        replyCount
        likeCount
        isLiked
        isPinned
        isLocked
        isSubscribed
        siteUrl
        user { id name avatar { large medium } }
        media { ...MediaThumb }
      }
      ... on MessageActivity {
        id
        recipientId
        messengerId
        type
        message(asHtml: false)
        isPrivate
        createdAt
        replyCount
        likeCount
        isLiked
        isPinned
        isLocked
        isSubscribed
        siteUrl
        messenger { id name avatar { large medium } }
        recipient { id name avatar { large medium } }
      }
    }
  }
}";

pub(crate) const SAVE_TEXT_ACTIVITY: &str = "mutation SaveTextActivity($text: String!) {
  SaveTextActivity(text: $text) {
    id
    createdAt
  }
}";

pub(crate) const DELETE_ACTIVITY: &str = "mutation DeleteActivity($id: Int!) {
  DeleteActivity(id: $id) { deleted }
}";

/// Adds or removes the authenticated user's like on one activity. The
/// legacy `ToggleLike` (verified on docs.anilist.co: args `id: Int!`,
/// `type: LikeableType!` — activities are `LikeableType.ACTIVITY`; not
/// marked deprecated) returns **`[User]`**, the likers of the model after
/// the toggle: an echo that is always parseable and authoritative, so the
/// count is its length and the authenticated user's own state is whether
/// their id is in it.
pub(crate) const TOGGLE_LIKE: &str = "mutation ToggleLike($id: Int!, $type: LikeableType!) {
  ToggleLike(id: $id, type: $type) {
    id
    name
  }
}";

/// The activity around one media: `Page.activities(mediaId:, sort: [ID_DESC])`.
/// `mediaId` filters list activities by their associated media (verified on
/// docs.anilist.co/reference/object/page); `MEDIA_LIST` is the ActivityType
/// a list update carries.
pub(crate) const MEDIA_ACTIVITY: &str = "fragment MediaCard on Media {
  id
  type
  format
  status
  title { romaji english native userPreferred }
  coverImage { extraLarge large medium color }
  bannerImage
  averageScore
  meanScore
  popularity
  favourites
  genres
  season
  seasonYear
  episodes
  chapters
  volumes
  duration
  isAdult
  siteUrl
}
query MediaActivity($mediaId: Int!, $page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    activities(mediaId: $mediaId, type: MEDIA_LIST, sort: [ID_DESC]) {
      __typename
      ... on ListActivity {
        id
        userId
        type
        status
        progress
        createdAt
        replyCount
        likeCount
        isLiked
        isPinned
        isLocked
        isSubscribed
        siteUrl
        user { id name avatar { large medium } }
        media { ...MediaCard }
      }
    }
  }
}";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FeedVariables {
    pub page: i32,
    pub per_page: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<i64>,
    /// The `isFollowing` scope filter: `None` is the whole site's feed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_following: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaActivityVariables {
    pub media_id: i64,
    pub page: i32,
    pub per_page: i32,
}

#[derive(Debug, Serialize)]
pub(crate) struct TextVariables {
    pub text: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActivityIdVariables {
    pub id: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LikeVariables {
    pub id: i64,
    /// The likeable kind; activities are `ACTIVITY`. The wire spells the
    /// argument `type`, a Rust keyword, so it is renamed here.
    #[serde(rename = "type")]
    pub kind: &'static str,
}
