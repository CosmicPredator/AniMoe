//! Activity feed models.
//!
//! The feed comes from `Page.activities` (`ActivityUnion`), not from
//! `User.activities` which does not exist. `ListActivity` carries plain
//! `status`/`progress` strings plus `media`; it never returns a
//! `MediaListEntry`.

use crate::model::ids::{ActivityId, UserId};
use crate::model::media::Media;
use crate::model::user::UserAvatar;
use serde::{Deserialize, Serialize};
/// Minimal user reference embedded in activities and user search results.
///
/// Activity selections only populate `id`, `name` and `avatar`; user search
/// adds the optional profile card fields. Older cached payloads lack the new
/// fields, so they deserialize as `None`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserSummary {
    pub id: UserId,
    pub name: String,
    pub avatar: UserAvatar,
    #[serde(default)]
    pub banner_image: Option<String>,
    #[serde(default)]
    pub site_url: Option<String>,
    #[serde(default)]
    pub is_following: Option<bool>,
}

/// One activity entry; unknown `__typename` values degrade to `Unknown`.
///
/// Variants are large by design (the model mirrors the verified wire
/// selection and the enum is passed by value into UI layering in Phase 2+);
/// boxing the `List` variant's media would contradict the plan's model shape.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Activity {
    Text {
        id: ActivityId,
        user: Option<UserSummary>,
        text: String,
        created_at: u64,
        reply_count: u32,
        like_count: u32,
        is_liked: bool,
        is_pinned: bool,
        is_locked: bool,
        is_subscribed: bool,
        site_url: Option<String>,
    },
    List {
        id: ActivityId,
        user: Option<UserSummary>,
        status: Option<String>,
        progress: Option<String>,
        media: Option<Media>,
        created_at: u64,
        reply_count: u32,
        like_count: u32,
        is_liked: bool,
        is_pinned: bool,
        is_locked: bool,
        is_subscribed: bool,
        site_url: Option<String>,
    },
    Message {
        id: ActivityId,
        messenger: Option<UserSummary>,
        recipient: Option<UserSummary>,
        message: String,
        is_private: bool,
        created_at: u64,
        reply_count: u32,
        like_count: u32,
        is_liked: bool,
        is_pinned: bool,
        is_locked: bool,
        is_subscribed: bool,
        site_url: Option<String>,
    },
    Unknown,
}

impl Activity {
    pub fn id(&self) -> Option<ActivityId> {
        match self {
            Activity::Text { id, .. }
            | Activity::List { id, .. }
            | Activity::Message { id, .. } => Some(*id),
            Activity::Unknown => None,
        }
    }
}

/// The like state a `ToggleLike` echo reads back: the likers of the model
/// after the toggle, from which the count is the list's length and the
/// authenticated viewer's own state is whether their id is in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityLikeEcho {
    pub likers: Vec<UserId>,
}

impl ActivityLikeEcho {
    /// How many likes the model carries after the toggle.
    pub fn like_count(&self) -> u32 {
        self.likers.len() as u32
    }

    /// Whether the viewer now likes the model. Without a viewer the
    /// membership test cannot include them and reads as not liked.
    pub fn is_liked(&self, viewer: Option<UserId>) -> bool {
        viewer.is_some_and(|viewer| self.likers.contains(&viewer))
    }
}
