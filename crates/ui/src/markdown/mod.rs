//! AniList-flavored markdown: a pure parser producing a presentation-free
//! document tree. Rendering lives in `views`; nothing here knows about GPUI.
//!
//! AniList mixes Markdown with HTML-flavored tags and a handful of custom
//! constructs (`~!spoiler!~`, `~~~center~~~`, `img###(url)`, `youtube(...)`,
//! `webm(...)`, `@mentions`). The same parser reads both the raw markdown the
//! API returns with `asHtml: false` and the pre-rendered HTML it returns with
//! `asHtml: true`.

mod ast;
mod block;
mod html;
mod inline;

pub use ast::{
    Align, Block, ColorToken, Document, Embed, Image, ImageWidth, Inline, UrlKind, sanitize_url,
    youtube_id, youtube_thumbnail, youtube_url,
};

/// Parses an AniList markdown or HTML-ish document.
///
/// Never panics on malformed markup: unknown tags lose their tags but keep
/// their text, unmatched syntax stays literal and oversized documents are
/// bounded by nesting limits.
pub fn parse(input: &str) -> Document {
    block::parse_document(input)
}
