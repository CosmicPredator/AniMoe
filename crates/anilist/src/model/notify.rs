//! Notification models.
//!
//! The API has **no** `read` field and **no** mark-read mutation; the only
//! documented reset is the `resetNotificationCount` argument. `read` is
//! therefore local-only state (default `false`) and `payload` stays
//! `Unknown` until the Phase 7 rich mapping.

use crate::model::activity::UserSummary;
use serde::{Deserialize, Serialize};

/// Notification type; unknown wire values degrade to `Unknown`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NotificationKind {
    ActivityMessage,
    ActivityReply,
    Follow,
    ActivityMention,
    ThreadCommentMention,
    ThreadSubscribed,
    ThreadCommentReply,
    Airing,
    ActivityLike,
    ActivityReplyLike,
    ThreadLike,
    ThreadCommentLike,
    ActivityReplySubscribed,
    RelatedMediaAddition,
    MediaDataChange,
    MediaMerge,
    MediaDeletion,
    MediaSubmissionUpdate,
    StaffSubmissionUpdate,
    CharacterSubmissionUpdate,
    Unknown,
}

impl NotificationKind {
    /// Maps a GraphQL `NotificationType` literal (or a `__typename`) to the
    /// model kind. Unknown strings map to `Unknown`.
    pub fn parse_wire(value: &str) -> Self {
        match value {
            "ACTIVITY_MESSAGE" => NotificationKind::ActivityMessage,
            "ACTIVITY_REPLY" => NotificationKind::ActivityReply,
            "FOLLOWING" => NotificationKind::Follow,
            "ACTIVITY_MENTION" => NotificationKind::ActivityMention,
            "THREAD_COMMENT_MENTION" => NotificationKind::ThreadCommentMention,
            "THREAD_SUBSCRIBED" => NotificationKind::ThreadSubscribed,
            "THREAD_COMMENT_REPLY" => NotificationKind::ThreadCommentReply,
            "AIRING" => NotificationKind::Airing,
            "ACTIVITY_LIKE" => NotificationKind::ActivityLike,
            "ACTIVITY_REPLY_LIKE" => NotificationKind::ActivityReplyLike,
            "THREAD_LIKE" => NotificationKind::ThreadLike,
            "THREAD_COMMENT_LIKE" => NotificationKind::ThreadCommentLike,
            "ACTIVITY_REPLY_SUBSCRIBED" => NotificationKind::ActivityReplySubscribed,
            "RELATED_MEDIA_ADDITION" => NotificationKind::RelatedMediaAddition,
            "MEDIA_DATA_CHANGE" => NotificationKind::MediaDataChange,
            "MEDIA_MERGE" => NotificationKind::MediaMerge,
            "MEDIA_DELETION" => NotificationKind::MediaDeletion,
            "MEDIA_SUBMISSION_UPDATE" => NotificationKind::MediaSubmissionUpdate,
            "STAFF_SUBMISSION_UPDATE" => NotificationKind::StaffSubmissionUpdate,
            "CHARACTER_SUBMISSION_UPDATE" => NotificationKind::CharacterSubmissionUpdate,
            _ => NotificationKind::Unknown,
        }
    }
}

/// Rich per-kind payload; the header fields the summaries need (actor,
/// media title, episode) live on `Notification` itself, so the payload
/// stays `Unknown` until a rich mapping is wanted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum NotificationPayload {
    Unknown,
}

/// A notification. `read` is local-only and defaults to `false`; the
/// summary fields (`actor`, `media_title`, `episode`) are whatever the
/// query selected for the notification's type, `None` everywhere else.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    pub id: u64,
    pub kind: NotificationKind,
    pub created_at: Option<u64>,
    /// LOCAL ONLY; never populated from the wire.
    pub read: bool,
    /// `context` or `contexts` normalized into a list.
    pub context: Vec<String>,
    /// The acting user, on the types that carry one: who liked, replied,
    /// mentioned, messaged or followed.
    #[serde(default)]
    pub actor: Option<UserSummary>,
    /// The associated work's preferred title, on the media-typed types —
    /// and the deleted work's bare title for MEDIA_DELETION, where the
    /// media object no longer exists.
    #[serde(default)]
    pub media_title: Option<String>,
    /// The associated work's medium cover, on the media-typed types; the
    /// feed rows show it in their leading slot.
    #[serde(default)]
    pub media_cover: Option<String>,
    /// The episode that aired, AIRING only.
    #[serde(default)]
    pub episode: Option<u32>,
    pub payload: NotificationPayload,
}
