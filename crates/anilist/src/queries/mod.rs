//! GraphQL documents and variables.
//!
//! Documents are byte-identical to the verified contract (fragment names,
//! argument spellings, `score(format: POINT_100)`, `customLists(asArray:
//! true)`, header-only notifications). Variables structs skip `None` fields;
//! mutation clear semantics are built explicitly in `list.rs`.

pub(crate) mod activity;
pub(crate) mod list;
pub(crate) mod media;
pub(crate) mod notify;
pub(crate) mod people;
pub(crate) mod startup;
pub(crate) mod user;
