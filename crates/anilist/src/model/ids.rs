//! Identifier newtypes for AniList entities.
//!
//! Wire values arrive as GraphQL `Int` (`i64`); they are clamped into the
//! unsigned model ranges during conversion. IDs are never reconstructed from
//! user input, so clamping only guards against hostile server data.

use serde::{Deserialize, Serialize};

macro_rules! id_newtype {
    ($(#[$meta:meta])* $name:ident($inner:ty)) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub struct $name(pub $inner);

        impl $name {
            /// Clamps a signed wire value into the unsigned id range.
            #[allow(dead_code)]
            pub(crate) fn from_wire(value: i64) -> Self {
                Self(value.clamp(0, <$inner>::MAX as i64) as $inner)
            }

            pub fn get(self) -> $inner {
                self.0
            }
        }
    };
}

id_newtype!(
    /// An AniList media (anime or manga) id.
    MediaId(u32)
);
id_newtype!(
    /// An AniList user id.
    UserId(u32)
);
id_newtype!(
    /// An AniList character id.
    CharacterId(u32)
);
id_newtype!(
    /// An AniList staff member id.
    StaffId(u32)
);
id_newtype!(
    /// An AniList activity id.
    ActivityId(u32)
);
id_newtype!(
    /// An AniList review id.
    ReviewId(u32)
);
id_newtype!(
    /// A server-assigned media list entry id. `MediaListEntry.id` is nullable
    /// before the first save, hence `Option<ListEntryId>` on the model.
    ListEntryId(u32)
);
id_newtype!(
    /// A notification id. Wire `Int`, promoted to `u64` to stay future-proof.
    NotificationId(u64)
);
