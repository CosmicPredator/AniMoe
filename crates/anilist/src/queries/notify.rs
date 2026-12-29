//! Notification queries.
//!
//! There is no mark-read mutation; the only documented reset is the
//! `resetNotificationCount: true` argument, executed as a `Page` query.

use serde::Serialize;

/// The notification selection. Every field — the common header fields
/// included — lives inside a per-member inline fragment: the API rejects
/// even `id` selected directly on the union (only the `__typename` meta
/// field works there, verified live), and each member only requests fields
/// it actually owns, so a wrong field fails its own fragment at validation
/// instead of the whole panel at load.
///
/// Member fields verified on docs.anilist.co, one page per type: the
/// activity, thread and following members own `user { id name avatar }`;
/// AIRING owns `episode` and `media`; the media members own `media`;
/// MEDIA_DELETION owns only the bare `deletedMediaTitle`; the submission
/// members own NO `user` (MEDIA_SUBMISSION carries `media` and
/// `submittedTitle`, not an acting user; staff/character carry `contexts`
/// alone).
pub(crate) const NOTIFICATIONS: &str = "query Notifications($page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    notifications {
      __typename
      ... on AiringNotification { id type createdAt contexts episode media { title { userPreferred } coverImage { medium } } }
      ... on ActivityLikeNotification { id type createdAt context user { id name avatar { large } } }
      ... on ActivityMentionNotification { id type createdAt context user { id name avatar { large } } }
      ... on ActivityMessageNotification { id type createdAt context user { id name avatar { large } } }
      ... on ActivityReplyNotification { id type createdAt context user { id name avatar { large } } }
      ... on ActivityReplySubscribedNotification { id type createdAt context user { id name avatar { large } } }
      ... on ActivityReplyLikeNotification { id type createdAt context user { id name avatar { large } } }
      ... on FollowingNotification { id type createdAt context user { id name avatar { large } } }
      ... on ThreadCommentMentionNotification { id type createdAt context user { id name avatar { large } } }
      ... on ThreadCommentReplyNotification { id type createdAt context user { id name avatar { large } } }
      ... on ThreadCommentSubscribedNotification { id type createdAt context user { id name avatar { large } } }
      ... on ThreadCommentLikeNotification { id type createdAt context user { id name avatar { large } } }
      ... on ThreadLikeNotification { id type createdAt context user { id name avatar { large } } }
      ... on RelatedMediaAdditionNotification { id type createdAt context media { title { userPreferred } coverImage { medium } } }
      ... on MediaDataChangeNotification { id type createdAt context media { title { userPreferred } coverImage { medium } } }
      ... on MediaMergeNotification { id type createdAt context media { title { userPreferred } coverImage { medium } } }
      ... on MediaDeletionNotification { id type createdAt deletedMediaTitle }
      ... on MediaSubmissionUpdateNotification { id type createdAt contexts }
      ... on StaffSubmissionUpdateNotification { id type createdAt contexts }
      ... on CharacterSubmissionUpdateNotification { id type createdAt contexts }
    }
  }
}";

/// Resets `unreadNotificationCount` server-side by querying one notification
/// with `resetNotificationCount: true`.
pub(crate) const RESET_UNREAD: &str = "query ResetUnreadCount {
  Page(perPage: 1) {
    notifications(resetNotificationCount: true) {
      __typename
    }
  }
}";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageVariables {
    pub page: i32,
    pub per_page: i32,
}
