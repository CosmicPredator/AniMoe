//! The document tree AniList's markup parses into.
//!
//! The tree is deliberately presentation-free: it names kinds of content and
//! nothing about fonts, colours or spacing. The view layer walks it and decides
//! how each node looks; the parser only knows the grammar.

/// The horizontal alignment a block carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

impl Align {
    /// The alignment an HTML `align` attribute names, if it names one this
    /// client draws differently.
    pub fn from_attr(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "left" => Some(Self::Left),
            "center" => Some(Self::Center),
            "right" => Some(Self::Right),
            "justify" => Some(Self::Justify),
            _ => None,
        }
    }
}

/// A parsed markdown document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    pub blocks: Vec<Block>,
}

impl Document {
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
}

/// A block-level node.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph {
        align: Align,
        content: Vec<Inline>,
    },
    Heading {
        level: u8,
        align: Align,
        content: Vec<Inline>,
    },
    Quote {
        blocks: Vec<Block>,
    },
    CodeBlock {
        lang: Option<String>,
        text: String,
    },
    List {
        ordered: bool,
        start: u64,
        items: Vec<Vec<Block>>,
    },
    Rule,
    Table {
        align: Vec<Align>,
        head: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    /// A block wrapper that centres or aligns everything inside it.
    Aligned {
        align: Align,
        blocks: Vec<Block>,
    },
    /// A block-level spoiler, shown concealed until the reader asks for it.
    Spoiler {
        blocks: Vec<Block>,
    },
    Embed(Embed),
    Image(Image),
}

/// A media embed rendered as a native card rather than a live frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Embed {
    /// A YouTube video. `url` is what a click opens; `id` builds the thumbnail.
    YouTube { id: String, url: String },
    /// A direct audio/video file or an explicit `webm(...)` embed.
    Video { url: String },
}

/// An image's requested width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageWidth {
    Pixels(u32),
    Percent(u32),
}

/// An image reference. `link` is set when the image was wrapped in a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub url: String,
    pub alt: String,
    pub width: Option<ImageWidth>,
    pub link: Option<String>,
}

/// A palette token a coloured span can name. User markup never supplies raw
/// colours; it can only pick one of the theme's semantic steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorToken {
    Primary,
    Accent,
    Muted,
    Error,
    Success,
    Warning,
    Info,
}

/// An inline-level node. Wrappers nest freely, so bold inside a link, a
/// spoiler inside italics and a code span inside a quote all survive parsing.
#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    Text(String),
    Bold(Vec<Inline>),
    Italic(Vec<Inline>),
    Strike(Vec<Inline>),
    /// HTML `<code>`: monospaced while still parsing markdown inside it.
    Monospace(Vec<Inline>),
    /// Backtick code: literal text, never parsed as markdown.
    Code(String),
    Link {
        /// `None` is an `<a>` without a usable href, which AniList draws in
        /// the link colour without making it clickable.
        url: Option<String>,
        content: Vec<Inline>,
    },
    Spoiler(Vec<Inline>),
    Color {
        color: ColorToken,
        content: Vec<Inline>,
    },
    Image(Image),
    Embed(Embed),
    LineBreak,
}

/// How a parser URL is treated once validated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlKind {
    Link,
    Image,
    Video,
}

/// A URL the renderer may open or load without further checks.
///
/// Only `http`, `https`, `mailto` and AniList-relative links are accepted;
/// anything else (most importantly `javascript:`) yields `None`.
pub fn sanitize_url(raw: &str, kind: UrlKind) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        // AniList upgrades insecure image and video URLs to https.
        if matches!(kind, UrlKind::Image | UrlKind::Video) && lower.starts_with("http://") {
            let mut upgraded = String::with_capacity(trimmed.len() + 1);
            upgraded.push_str("https://");
            upgraded.push_str(trimmed.get(7..)?);
            return Some(upgraded);
        }
        return Some(trimmed.to_owned());
    }
    if lower.starts_with("mailto:") {
        if kind == UrlKind::Link {
            return Some(trimmed.to_owned());
        }
        return None;
    }
    // AniList-relative paths resolve against the site; images and videos
    // have no site-relative meaning for the app's loader.
    if kind == UrlKind::Link && trimmed.starts_with('/') && !trimmed.starts_with("//") {
        let mut resolved = String::with_capacity(trimmed.len() + 19);
        resolved.push_str("https://anilist.co");
        resolved.push_str(trimmed);
        return Some(resolved);
    }
    None
}

/// Extracts a YouTube video id from a URL or a bare id.
pub fn youtube_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if let Some(rest) = trimmed.split_once("v=").map(|(_, rest)| rest) {
        rest.split(['&', '#']).next().unwrap_or("")
    } else if let Some(rest) = trimmed.split_once("youtu.be/").map(|(_, rest)| rest) {
        rest.split(['?', '&', '#', '/']).next().unwrap_or("")
    } else if let Some(rest) = trimmed.split_once("/embed/").map(|(_, rest)| rest) {
        rest.split(['?', '&', '#', '/']).next().unwrap_or("")
    } else if let Some(rest) = trimmed.split_once("/shorts/").map(|(_, rest)| rest) {
        rest.split(['?', '&', '#', '/']).next().unwrap_or("")
    } else {
        trimmed
    };
    let id = candidate.trim();
    if (6..=32).contains(&id.len())
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        Some(id.to_owned())
    } else {
        None
    }
}

/// The canonical watch URL for a YouTube id.
pub fn youtube_url(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

/// The thumbnail URL AniList's own cards use.
pub fn youtube_thumbnail(id: &str) -> String {
    format!("https://img.youtube.com/vi/{id}/hqdefault.jpg")
}
