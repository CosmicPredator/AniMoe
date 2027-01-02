//! Wire structs mirroring exact GraphQL response shapes.
//!
//! Structs use `#[serde(rename_all = "camelCase")]` and **no**
//! `deny_unknown_fields`, so new API fields are ignored. Every wire enum has
//! an `Unknown` catch-all (`#[serde(other)]`) for values added after this
//! crate shipped (risk R10).

// Wire structs mirror the full verified GraphQL selection even where the
// Phase 1 model does not consume every field yet; suppress dead-code for
// those parsed-but-unread fields.
#![allow(dead_code)]

pub(crate) mod activity;
pub(crate) mod list;
pub(crate) mod media;
pub(crate) mod notify;
pub(crate) mod people;
pub(crate) mod response;
pub(crate) mod scalar;
pub(crate) mod startup;
pub(crate) mod user;
