//! Native GPUI renderer for the parsed AniList markdown tree.
//!
//! Every block and inline is drawn with GPUI primitives: styled text runs for
//! paragraphs (bold, italic, strike, links, inline code, spoilers and colour
//! tokens), native cards for images and video embeds, and native list/quote/
//! table/code layouts. No WebView or HTML engine is involved.
//!
//! Interactive inline ranges (links and spoilers) are hit-tested through the
//! shaped text layout, so they flow and wrap with the surrounding prose. Each
//! document keeps its revealed spoilers in a window-keyed entity keyed by the
//! caller's element id.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, CursorStyle, Element, ElementId, Entity, FontStyle, FontWeight,
    GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, InspectorElementId, IntoElement,
    LayoutId, MouseUpEvent, ObjectFit, Pixels, RenderOnce, Role, SharedString, StrikethroughStyle,
    StyledText, Subscription, TextAlign, UnderlineStyle, Window, div, img, px, svg,
};
use ui::markdown::{
    self, Align, Block, ColorToken, Embed, Image, ImageWidth, Inline, youtube_thumbnail,
};
use ui::{ActiveTheme as _, Artwork, Glowing as _, LEADING, POSTER_RATIO, Skeleton, Text, Theme};

/// The hairline used for underlines and rules; the same width as a one-pixel
/// border.
const HAIRLINE: Pixels = px(1.);
/// A placeholder's height before an image loads, 16:9.
const PLACEHOLDER_RATIO: f32 = 9. / 16.;
/// The proportional font fallback used for code; the app bundles Inter only,
/// so code uses the platform monospace face.
const MONO_FAMILY: &str = "monospace";
/// The fixed share of the poster token a YouTube card takes.
const EMBED_WIDTH_SHARE: f32 = 3.;
/// A list marker's share of a body line's height.
const MARKER_WIDTH: f32 = 1.35;
/// A table cell's horizontal padding share of the theme pad.
const CELL_PAD_SHARE: f32 = 0.75;
/// The icon of a concealed block spoiler.
const LOCK_ICON: &str = "icons/lock.svg";
/// The icon of a missing image.
const IMAGE_FALLBACK_ICON: &str = "icons/image-off.svg";
/// The icon of the play overlay.
const PLAY_ICON: &str = "icons/play.svg";
/// The icon of an external link card.
const LINK_ICON: &str = "icons/external-link.svg";
/// The fixed share of the poster token a media-link card takes.
const MEDIA_LINK_CARD_SHARE: f32 = 2.5;
/// The share of the thumb token a media-link card's cover takes.
const MEDIA_LINK_THUMB_SHARE: f32 = 1.5;

/// Spoiler reveal state, kept per rendered markdown document. Inline
/// spoilers are numbered by document order; block spoilers are keyed by
/// their block path so revealing one never shifts another's key.
#[derive(Default)]
struct RevealState {
    inline: HashSet<usize>,
    blocks: HashSet<SharedString>,
}

/// Which media-link previews this document already asked the preview store
/// for. Keyed by the document's element id so re-renders of the same
/// document never re-issue the ensure; the store itself also dedupes across
/// documents and keeps failed ids from being requested again.
struct LinkPreviewWatch {
    seen: HashSet<(state::MediaKind, state::MediaId)>,
    _subscription: Subscription,
}

/// A native markdown block. Construct with [`Markdown::new`] (or
/// [`Markdown::from_blocks`] when the caller already parsed the document) and
/// hand it to a GPUI parent.
#[derive(IntoElement)]
pub(crate) struct Markdown {
    id: ElementId,
    blocks: Vec<Block>,
    size: Text,
    muted: bool,
}

impl Markdown {
    /// Parses `source` and prepares it for rendering under `id`. The id must
    /// be unique within the view; it keys the revealed-spoiler state.
    pub fn new(id: impl Into<ElementId>, source: &str) -> Self {
        Self {
            id: id.into(),
            blocks: markdown::parse(source).blocks,
            size: Text::Body,
            muted: false,
        }
    }

    /// Renders an already parsed list of blocks.
    pub fn from_blocks(id: impl Into<ElementId>, blocks: Vec<Block>) -> Self {
        Self {
            id: id.into(),
            blocks,
            size: Text::Body,
            muted: false,
        }
    }

    /// Uses the muted foreground for body text, as section previews do.
    pub fn muted(mut self) -> Self {
        self.muted = true;
        self
    }

    /// Sets the base text step for paragraphs and lists.
    pub fn size(mut self, size: Text) -> Self {
        self.size = size;
        self
    }
}

fn child_id(base: &ElementId, name: impl Into<SharedString>) -> ElementId {
    ElementId::NamedChild(Arc::new(base.clone()), name.into())
}

impl RenderOnce for Markdown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *cx.theme();
        let state = window.use_keyed_state(child_id(&self.id, "spoilers"), cx, |_, _| {
            RevealState::default()
        });
        let (revealed_inline, revealed_blocks) = {
            let state = state.read(cx);
            (state.inline.clone(), state.blocks.clone())
        };
        // Ask the preview store for this document's media links once. The
        // watch lives in keyed state tied to the document id, and the store
        // skips already-queued, cached and failed keys.
        let links_store = state::MediaLinkPreview::global(cx);
        let link_keys = collect_media_links(&self.blocks);
        if !link_keys.is_empty() {
            let watched = links_store.clone();
            let watch = window.use_keyed_state(child_id(&self.id, "media-links"), cx, |_, cx| {
                let subscription = cx.observe(&watched, |_, _, cx| cx.notify());
                LinkPreviewWatch {
                    seen: HashSet::new(),
                    _subscription: subscription,
                }
            });
            let unseen: Vec<_> = {
                let watch = watch.read(cx);
                link_keys
                    .iter()
                    .copied()
                    .filter(|key| !watch.seen.contains(key))
                    .collect()
            };
            if !unseen.is_empty() {
                watch.update(cx, |watch, _| watch.seen.extend(unseen.iter().copied()));
                links_store.update(cx, |store, cx| store.ensure(&unseen, cx));
            }
        }
        let mut ctx = RenderCtx {
            theme,
            font: ui::font_family(cx),
            size: self.size,
            muted: self.muted,
            id: self.id,
            state,
            revealed_inline,
            revealed_blocks,
            inline_spoiler: 0,
            key: 0,
        };
        let blocks = ctx.render_blocks(&self.blocks, Align::Left, false, "");
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme.metrics.pad)
            .children(blocks)
    }
}

struct RenderCtx {
    theme: Theme,
    font: SharedString,
    size: Text,
    muted: bool,
    id: ElementId,
    state: Entity<RevealState>,
    revealed_inline: HashSet<usize>,
    revealed_blocks: HashSet<SharedString>,
    inline_spoiler: usize,
    key: usize,
}

impl RenderCtx {
    fn next_id(&mut self) -> ElementId {
        self.key += 1;
        child_id(&self.id, format!("md-{}", self.key))
    }

    fn render_blocks(
        &mut self,
        blocks: &[Block],
        align: Align,
        quote: bool,
        path: &str,
    ) -> Vec<AnyElement> {
        let mut rendered = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            let block_path = format!("{path}/{index}");
            let element = match block {
                Block::Paragraph {
                    align: block_align,
                    content,
                } => {
                    let effective = effective_align(align, *block_align);
                    let (size, color) = self.body_text(quote);
                    self.render_flow(content, effective, size, FontWeight::NORMAL, color, quote)
                }
                Block::Heading {
                    level,
                    align: block_align,
                    content,
                } => {
                    let effective = effective_align(align, *block_align);
                    let size = heading_size(&self.theme, *level);
                    let color = match self.muted || quote {
                        true => self.theme.muted_foreground,
                        false => self.theme.foreground,
                    };
                    self.render_flow(content, effective, size, FontWeight::BOLD, color, quote)
                }
                Block::Quote { blocks } => self.render_quote(blocks, align, path),
                Block::CodeBlock { lang, text } => self.render_code_block(lang.as_deref(), text),
                Block::List {
                    ordered,
                    start,
                    items,
                } => self.render_list(*ordered, *start, items, align, quote, path),
                Block::Rule => div()
                    .w_full()
                    .h(HAIRLINE)
                    .flex_none()
                    .bg(self.theme.border)
                    .into_any_element(),
                Block::Table {
                    align: columns,
                    head,
                    rows,
                } => self.render_table(columns, head, rows),
                Block::Aligned {
                    align: block_align,
                    blocks,
                } => {
                    let inner = self.render_blocks(blocks, *block_align, quote, &block_path);
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(self.theme.metrics.pad)
                        .children(inner)
                        .into_any_element()
                }
                Block::Spoiler { blocks } => {
                    self.render_block_spoiler(blocks, align, quote, &block_path)
                }
                Block::Embed(embed) => self.render_embed(embed, media_align(align)),
                Block::Image(image) => self.render_image(image, media_align(align)),
            };
            rendered.push(element);
        }
        rendered
    }

    fn body_text(&self, quote: bool) -> (Pixels, gpui::Hsla) {
        let size = self.theme.text(self.size);
        let color = match self.muted || quote {
            true => self.theme.muted_foreground,
            false => self.theme.foreground,
        };
        (size, color)
    }

    fn render_flow(
        &mut self,
        inlines: &[Inline],
        align: Align,
        size: Pixels,
        weight: FontWeight,
        color: gpui::Hsla,
        italic: bool,
    ) -> AnyElement {
        let mut buffer = TextBuf::default();
        let mut pieces: Vec<Piece> = Vec::new();
        flatten_inlines(
            inlines,
            &SpanStyle::default(),
            &mut buffer,
            &mut pieces,
            &mut self.inline_spoiler,
        );
        flush_buffer(&mut buffer, &mut pieces);
        // Media standing on its own — an image, embed or AniList media card
        // with no prose beside it — centres by default, unless the block
        // explicitly asks for the right edge.
        let media_only = pieces.iter().any(|piece| {
            matches!(
                piece,
                Piece::Image(_) | Piece::Embed(_) | Piece::MediaLink(_)
            )
        }) && pieces.iter().all(|piece| match piece {
            Piece::Text(buffer) => buffer.text.trim().is_empty(),
            _ => true,
        });
        let align = match (media_only, align) {
            (true, Align::Right) => Align::Right,
            (true, _) => Align::Center,
            (false, align) => align,
        };
        let mut children: Vec<AnyElement> = Vec::new();
        for piece in pieces {
            match piece {
                Piece::Text(buffer) => {
                    if buffer.text.is_empty() {
                        continue;
                    }
                    let inline = self.build_inline_text(buffer);
                    let text_align = text_align_of(align);
                    children.push(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(size)
                            .line_height(size * LEADING)
                            .font_family(self.font.clone())
                            .font_weight(weight)
                            .text_color(color)
                            .text_align(text_align)
                            .when(italic, |this| this.italic())
                            .child(inline)
                            .into_any_element(),
                    );
                }
                Piece::Image(image) => children.push(self.render_image(&image, align)),
                Piece::Embed(embed) => children.push(self.render_embed(&embed, align)),
                Piece::MediaLink(link) => {
                    children.push(self.render_media_link(link, align, size));
                }
            }
        }
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(self.theme.metrics.pad / 2.)
            .children(children)
            .into_any_element()
    }

    fn build_inline_text(&mut self, buffer: TextBuf) -> InlineText {
        let theme = self.theme;
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        let mut font_overrides: Vec<(Range<usize>, SharedString)> = Vec::new();
        let mut links: Vec<(Range<usize>, String)> = Vec::new();
        let mut spoilers: Vec<(Range<usize>, usize)> = Vec::new();

        for run in &buffer.runs {
            let hidden = run
                .style
                .spoiler
                .is_some_and(|id| !self.revealed_inline.contains(&id));
            let mut highlight = HighlightStyle::default();
            if hidden {
                highlight.color = Some(theme.muted);
                highlight.background_color = Some(theme.muted);
            } else {
                if run.style.spoiler.is_some() {
                    highlight.background_color = Some(theme.secondary);
                }
                if let Some(token) = run.style.color {
                    highlight.color = Some(token_color(&theme, token));
                }
                if let Some(link) = &run.style.link {
                    highlight.color = Some(theme.selection);
                    if link.url.is_some() {
                        highlight.underline = Some(UnderlineStyle {
                            thickness: HAIRLINE,
                            color: None,
                            wavy: false,
                        });
                    }
                }
                if run.style.code {
                    highlight.color = Some(theme.foreground);
                    highlight.background_color = Some(theme.muted);
                    push_font_override(&mut font_overrides, run.start..run.end);
                }
                if run.style.bold {
                    highlight.font_weight = Some(FontWeight::BOLD);
                }
                if run.style.italic {
                    highlight.font_style = Some(FontStyle::Italic);
                }
                if run.style.strike {
                    highlight.strikethrough = Some(StrikethroughStyle {
                        thickness: HAIRLINE,
                        color: None,
                    });
                }
            }
            if highlight != HighlightStyle::default() {
                push_highlight(&mut highlights, run.start..run.end, highlight);
            }
            if let Some(link) = &run.style.link
                && let Some(url) = &link.url
            {
                push_link(&mut links, run.start..run.end, url);
            }
            if let Some(id) = run.style.spoiler {
                push_spoiler(&mut spoilers, run.start..run.end, id);
            }
        }

        let id = self.next_id();
        InlineText {
            id,
            text: SharedString::from(buffer.text),
            highlights,
            font_overrides,
            links,
            spoilers,
            state: self.state.clone(),
            styled: StyledText::new(""),
        }
    }

    fn render_quote(&mut self, blocks: &[Block], align: Align, path: &str) -> AnyElement {
        let theme = self.theme;
        let children = self.render_blocks(blocks, align, true, path);
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme.metrics.pad / 2.)
            .border_l_2()
            .border_color(theme.border)
            .pl(theme.metrics.pad * 1.5)
            .children(children)
            .into_any_element()
    }

    fn render_code_block(&mut self, lang: Option<&str>, text: &str) -> AnyElement {
        let theme = self.theme;
        let size = match self.size {
            Text::Tiny | Text::Small => self.size,
            _ => Text::Small,
        };
        let mut column = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme.metrics.pad / 2.)
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .p(theme.metrics.pad);
        if let Some(lang) = lang.filter(|lang| !lang.is_empty()) {
            column = column.child(
                div()
                    .text_size(theme.text(Text::Tiny))
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(lang.to_owned())),
            );
        }
        column
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .font_family(MONO_FAMILY)
                    .text_size(theme.text(size))
                    .line_height(theme.text(size) * LEADING)
                    .text_color(theme.foreground)
                    .child(SharedString::from(text.to_owned())),
            )
            .into_any_element()
    }

    fn render_list(
        &mut self,
        ordered: bool,
        start: u64,
        items: &[Vec<Block>],
        align: Align,
        quote: bool,
        path: &str,
    ) -> AnyElement {
        let theme = self.theme;
        let (body_size, body_color) = self.body_text(quote);
        let marker_width = body_size * MARKER_WIDTH;
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let marker = if ordered {
                format!("{}.", start + index as u64)
            } else {
                "•".to_owned()
            };
            let item_path = format!("{path}/li{index}");
            let content = self.render_blocks(item, align, quote, &item_path);
            rows.push(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(theme.metrics.pad / 2.)
                    .child(
                        div()
                            .flex_none()
                            .w(marker_width)
                            .text_size(body_size)
                            .line_height(body_size * LEADING)
                            .text_color(body_color)
                            .child(SharedString::from(marker)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .flex_col()
                            .gap(theme.metrics.pad / 2.)
                            .children(content),
                    )
                    .into_any_element(),
            );
        }
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme.metrics.pad / 2.)
            .children(rows)
            .into_any_element()
    }

    fn render_table(
        &mut self,
        columns: &[Align],
        head: &[Vec<Inline>],
        rows: &[Vec<Vec<Inline>>],
    ) -> AnyElement {
        let theme = self.theme;
        let cell_pad = theme.metrics.pad * CELL_PAD_SHARE;
        let size = theme.text(Text::Small);
        let mut body = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden();
        body =
            body.child(self.render_table_row(columns, head, size, cell_pad, true, theme.secondary));
        for row in rows {
            body = body
                .child(div().w_full().h(HAIRLINE).flex_none().bg(theme.border))
                .child(self.render_table_row(
                    columns,
                    row,
                    size,
                    cell_pad,
                    false,
                    theme.background,
                ));
        }
        body.into_any_element()
    }

    fn render_table_row(
        &mut self,
        columns: &[Align],
        cells: &[Vec<Inline>],
        size: Pixels,
        cell_pad: Pixels,
        header: bool,
        background: gpui::Hsla,
    ) -> AnyElement {
        let theme = self.theme;
        let mut row = div().w_full().min_w_0().flex().items_start().bg(background);
        for (index, cell) in cells.iter().enumerate() {
            let align = columns.get(index).copied().unwrap_or(Align::Left);
            let cell_align = align;
            let weight = match header {
                true => FontWeight::SEMIBOLD,
                false => FontWeight::NORMAL,
            };
            row = row.child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .flex_col()
                    .px(cell_pad)
                    .py(theme.metrics.pad / 2.)
                    .child(self.render_flow(
                        cell,
                        cell_align,
                        size,
                        weight,
                        theme.foreground,
                        false,
                    )),
            );
        }
        row.into_any_element()
    }

    fn render_block_spoiler(
        &mut self,
        blocks: &[Block],
        align: Align,
        quote: bool,
        key: &str,
    ) -> AnyElement {
        let theme = self.theme;
        let shared_key = SharedString::from(key.to_owned());
        let revealed = self.revealed_blocks.contains(&shared_key);
        let id = self.next_id();
        if !revealed {
            let state = self.state.clone();
            let key = shared_key;
            return div()
                .id(id)
                .role(Role::Button)
                .aria_label("Reveal spoiler")
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(theme.metrics.pad)
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .bg(theme.muted)
                .p(theme.metrics.pad)
                .cursor_pointer()
                .hover(move |style| style.bg(theme.secondary_hover))
                .on_click(move |_, _, cx| {
                    let key = key.clone();
                    state.update(cx, |state, cx| {
                        state.blocks.insert(key);
                        cx.notify();
                    });
                })
                .child(
                    svg()
                        .path(icons::path(LOCK_ICON))
                        .size(theme.metrics.control / 2.)
                        .flex_none()
                        .text_color(theme.muted_foreground),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(theme.text(Text::Small))
                        .text_color(theme.foreground)
                        .child("Spoiler — click to reveal"),
                )
                .into_any_element();
        }
        let content = self.render_blocks(blocks, align, quote, key);
        let hide_id = self.next_id();
        let state = self.state.clone();
        let key_for_hide = shared_key;
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme.metrics.pad)
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .p(theme.metrics.pad)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(theme.metrics.pad)
                    .child(
                        div()
                            .text_size(theme.text(Text::Tiny))
                            .text_color(theme.muted_foreground)
                            .child("Spoiler"),
                    )
                    .child(
                        div()
                            .id(hide_id)
                            .role(Role::Button)
                            .aria_label("Hide spoiler")
                            .cursor_pointer()
                            .text_size(theme.text(Text::Tiny))
                            .text_color(theme.muted_foreground)
                            .hover(move |style| style.text_color(theme.foreground))
                            .on_click(move |_, _, cx| {
                                let key = key_for_hide.clone();
                                state.update(cx, |state, cx| {
                                    state.blocks.remove(&key);
                                    cx.notify();
                                });
                            })
                            .child("Hide"),
                    ),
            )
            .children(content)
            .into_any_element()
    }

    fn render_image(&mut self, image: &Image, align: Align) -> AnyElement {
        let theme = self.theme;
        let max_width = theme.metrics.poster * EMBED_WIDTH_SHARE;
        let width = image_width_pixels(image.width, max_width);
        let radius = theme.radius;
        let src = SharedString::from(image.url.clone());
        let alt = image.alt.clone();
        let label = if alt.is_empty() {
            SharedString::from("Image")
        } else {
            SharedString::from(alt)
        };
        let click_url = image.link.clone().unwrap_or_else(|| image.url.clone());
        let fallback = move || {
            div()
                .w(width)
                .max_w_full()
                .h(width * PLACEHOLDER_RATIO)
                .rounded(radius)
                .bg(theme.muted)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    svg()
                        .path(icons::path(IMAGE_FALLBACK_ICON))
                        .size(theme.metrics.control)
                        .flex_none()
                        .text_color(theme.muted_foreground),
                )
                .into_any_element()
        };
        let loading = move || {
            div()
                .w(width)
                .max_w_full()
                .h(width * PLACEHOLDER_RATIO)
                .rounded(radius)
                .bg(theme.muted)
                .into_any_element()
        };
        let picture = img(src)
            .w(width)
            .max_w_full()
            .rounded(radius)
            .object_fit(ObjectFit::Contain)
            .with_loading(loading)
            .with_fallback(fallback);
        let id = self.next_id();
        let frame = div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .max_w_full()
            .cursor_pointer()
            .on_click(move |_, _, cx| cx.open_url(&click_url))
            .child(picture)
            .into_any_element();
        align_item(frame, align)
    }

    fn render_media_link(&mut self, link: MediaLink, align: Align, size: Pixels) -> AnyElement {
        let id = self.next_id();
        MediaLinkCard {
            id,
            kind: link.kind,
            media_id: link.id,
            url: link.url,
            label: link.label,
            align,
            size,
        }
        .into_any_element()
    }

    fn render_embed(&mut self, embed: &Embed, align: Align) -> AnyElement {
        let element = match embed {
            Embed::YouTube { id, url } => self.render_youtube(id, url),
            Embed::Video { url } => self.render_video_card(url),
        };
        align_item(element, align)
    }

    fn render_youtube(&mut self, id: &str, url: &str) -> AnyElement {
        let theme = self.theme;
        let width = theme.metrics.poster * EMBED_WIDTH_SHARE;
        let height = width * PLACEHOLDER_RATIO;
        let thumbnail = youtube_thumbnail(id);
        let play_size = theme.metrics.control / 2.;
        let circle = theme.metrics.control * 1.4;
        let open = SharedString::from(url.to_owned());
        let element_id = self.next_id();
        div()
            .id(element_id)
            .role(Role::Button)
            .aria_label("Play video on YouTube")
            .relative()
            .w(width)
            .max_w_full()
            .h(height)
            .flex_none()
            .cursor_pointer()
            .rounded(theme.radius)
            .overflow_hidden()
            .border_1()
            .border_color(theme.border)
            .on_click(move |_, _, cx| cx.open_url(&open))
            .child(
                Artwork::new(Some(SharedString::from(thumbnail)))
                    .size(width)
                    .wide(height)
                    .corner_radius(theme.radius),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(circle)
                            .rounded_full()
                            .bg(theme.overlay)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .path(icons::path(PLAY_ICON))
                                    .size(play_size)
                                    .flex_none()
                                    .text_color(theme.overlay_foreground),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_video_card(&mut self, url: &str) -> AnyElement {
        let theme = self.theme;
        let open = SharedString::from(url.to_owned());
        let element_id = self.next_id();
        div()
            .id(element_id)
            .role(Role::Button)
            .aria_label("Open video in browser")
            .w_full()
            .max_w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme.metrics.pad)
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .p(theme.metrics.pad)
            .cursor_pointer()
            .hover(move |style| style.bg(theme.secondary_hover))
            .on_click(move |_, _, cx| cx.open_url(&open))
            .child(
                div()
                    .flex_none()
                    .size(theme.metrics.control)
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path(icons::path(PLAY_ICON))
                            .size(theme.metrics.control / 2.)
                            .flex_none()
                            .text_color(theme.foreground),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .flex_col()
                    .gap(theme.metrics.pad / 4.)
                    .child(
                        div()
                            .text_size(theme.text(Text::Tiny))
                            .text_color(theme.muted_foreground)
                            .child("Video link"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.text(Text::Small))
                            .text_color(theme.foreground)
                            .child(SharedString::from(url.to_owned())),
                    ),
            )
            .child(
                svg()
                    .path(icons::path(LINK_ICON))
                    .size(theme.metrics.control / 2.)
                    .flex_none()
                    .text_color(theme.muted_foreground),
            )
            .into_any_element()
    }
}

fn effective_align(outer: Align, inner: Align) -> Align {
    match inner {
        Align::Left => outer,
        other => other,
    }
}

fn text_align_of(align: Align) -> TextAlign {
    match align {
        Align::Center => TextAlign::Center,
        Align::Right => TextAlign::Right,
        Align::Left | Align::Justify => TextAlign::Left,
    }
}

/// Standalone media centres by default; only an explicit right alignment
/// keeps it against the edge.
fn media_align(align: Align) -> Align {
    match align {
        Align::Right => Align::Right,
        _ => Align::Center,
    }
}

fn align_item(element: AnyElement, align: Align) -> AnyElement {
    match align {
        Align::Center => div()
            .w_full()
            .min_w_0()
            .flex()
            .justify_center()
            .child(element)
            .into_any_element(),
        Align::Right => div()
            .w_full()
            .min_w_0()
            .flex()
            .justify_end()
            .child(element)
            .into_any_element(),
        Align::Left | Align::Justify => element,
    }
}

/// Recognises only AniList media pages (`anilist.co/anime/{id}` and
/// `anilist.co/manga/{id}`); user, activity, forum and other AniList links
/// stay ordinary links. The slug, trailing slash, query and fragment are
/// ignored once a valid id is read.
fn media_link_target(url: &str) -> Option<(state::MediaKind, state::MediaId)> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = match lower.starts_with("https://") {
        true => trimmed.get(8..)?,
        false if lower.starts_with("http://") => trimmed.get(7..)?,
        false => return None,
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest.get(..authority_end)?.to_ascii_lowercase();
    if authority != "anilist.co" && authority != "www.anilist.co" {
        return None;
    }
    let path = rest.get(authority_end..)?;
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let path = path.strip_prefix('/')?;
    let (segment, tail) = path.split_once('/')?;
    let kind = match segment.to_ascii_lowercase().as_str() {
        "anime" => state::MediaKind::Anime,
        "manga" => state::MediaKind::Manga,
        _ => return None,
    };
    let id_segment = tail.split('/').next().unwrap_or_default();
    if id_segment.is_empty() || !id_segment.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let id = id_segment.parse::<u32>().ok().filter(|id| *id > 0)?;
    Some((kind, state::MediaId(id)))
}

fn router_kind(kind: state::MediaKind) -> router::MediaKind {
    match kind {
        state::MediaKind::Anime => router::MediaKind::Anime,
        state::MediaKind::Manga => router::MediaKind::Manga,
    }
}

fn collect_media_links(blocks: &[Block]) -> Vec<(state::MediaKind, state::MediaId)> {
    let mut keys = Vec::new();
    collect_block_media_links(blocks, &mut keys);
    keys
}

fn collect_block_media_links(blocks: &[Block], out: &mut Vec<(state::MediaKind, state::MediaId)>) {
    for block in blocks {
        match block {
            Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
                collect_inline_media_links(content, out);
            }
            Block::Quote { blocks } | Block::Aligned { blocks, .. } | Block::Spoiler { blocks } => {
                collect_block_media_links(blocks, out);
            }
            Block::List { items, .. } => {
                for item in items {
                    collect_block_media_links(item, out);
                }
            }
            Block::Table { head, rows, .. } => {
                for cell in head {
                    collect_inline_media_links(cell, out);
                }
                for row in rows {
                    for cell in row {
                        collect_inline_media_links(cell, out);
                    }
                }
            }
            Block::CodeBlock { .. } | Block::Rule | Block::Embed(_) | Block::Image(_) => {}
        }
    }
}

fn collect_inline_media_links(
    inlines: &[Inline],
    out: &mut Vec<(state::MediaKind, state::MediaId)>,
) {
    for inline in inlines {
        match inline {
            Inline::Link { url: Some(url), .. } if let Some(key) = media_link_target(url) => {
                if !out.contains(&key) {
                    out.push(key);
                }
            }
            Inline::Link { content, .. }
            | Inline::Bold(content)
            | Inline::Italic(content)
            | Inline::Strike(content)
            | Inline::Monospace(content)
            | Inline::Color { content, .. } => collect_inline_media_links(content, out),
            Inline::Spoiler(_)
            | Inline::Text(_)
            | Inline::Code(_)
            | Inline::Image(_)
            | Inline::Embed(_)
            | Inline::LineBreak => {}
        }
    }
}

fn inline_label(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Code(text) => out.push_str(text),
            Inline::Bold(children)
            | Inline::Italic(children)
            | Inline::Strike(children)
            | Inline::Monospace(children)
            | Inline::Spoiler(children)
            | Inline::Color {
                content: children, ..
            }
            | Inline::Link {
                content: children, ..
            } => out.push_str(&inline_label(children)),
            Inline::Image(image) => out.push_str(&image.alt),
            Inline::Embed(_) => {}
            Inline::LineBreak => out.push('\n'),
        }
    }
    out
}

/// One AniList media link drawn as a compact card in the markdown flow,
/// with its skeleton while previews load and a plain styled link fallback
/// when the preview could not be fetched.
#[derive(IntoElement)]
struct MediaLinkCard {
    id: ElementId,
    kind: state::MediaKind,
    media_id: state::MediaId,
    url: String,
    label: String,
    align: Align,
    size: Pixels,
}

impl MediaLinkCard {
    fn ready(self, preview: state::MediaPreview, window: &mut Window, cx: &mut App) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let thumb_w = theme.metrics.thumb * MEDIA_LINK_THUMB_SHARE;
        let thumb_h = thumb_w * POSTER_RATIO;
        let card_w = theme.metrics.poster * MEDIA_LINK_CARD_SHARE;
        let meta = preview_meta(&preview);
        let title = match preview.title.trim().is_empty() {
            true => self.fallback_label(),
            false => preview.title,
        };
        let fallback_icon = match self.kind {
            state::MediaKind::Anime => "icons/tv.svg",
            state::MediaKind::Manga => "icons/library-big.svg",
        };
        let destination_kind = router_kind(self.kind);
        let destination_id: SharedString = self.media_id.get().to_string().into();
        let title_text = SharedString::from(title);
        let title_size = theme.text(Text::Small);
        let meta_size = theme.text(Text::Tiny);
        let card = div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(title_text.clone())
            .w(card_w)
            .max_w_full()
            .flex()
            .items_center()
            .gap(pad)
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .p(pad)
            .cursor_pointer()
            .glow(theme.table_hover, window, cx)
            .on_click(move |_, _, cx| {
                router::navigate(
                    router::Destination::Media(destination_kind, destination_id.clone()),
                    cx,
                );
            })
            .child(
                Artwork::new(preview.cover)
                    .size(thumb_w)
                    .wide(thumb_h)
                    .corner_radius(theme.radius)
                    .fallback(icons::path(fallback_icon))
                    .flex_none(),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(pad / 4.)
                    .child(
                        div()
                            .min_w_0()
                            .line_clamp(2)
                            .text_size(title_size)
                            .line_height(title_size * LEADING)
                            .text_color(theme.foreground)
                            .child(title_text),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(meta_size)
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(meta)),
                    ),
            );
        card.into_any_element()
    }

    fn loading(self, cx: &mut App) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let thumb_w = theme.metrics.thumb * MEDIA_LINK_THUMB_SHARE;
        let thumb_h = thumb_w * POSTER_RATIO;
        let card_w = theme.metrics.poster * MEDIA_LINK_CARD_SHARE;
        let title_line = theme.text(Text::Small) * LEADING;
        let meta_line = theme.text(Text::Tiny);
        div()
            .id(self.id)
            .w(card_w)
            .max_w_full()
            .flex()
            .items_center()
            .gap(pad)
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .p(pad)
            .child(Skeleton::new().w(thumb_w).h(thumb_h).flex_none())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(pad / 4.)
                    .child(Skeleton::new().w_full().h(title_line))
                    .child(
                        Skeleton::new()
                            .w(theme.metrics.poster)
                            .max_w_full()
                            .h(title_line),
                    )
                    .child(Skeleton::new().w(theme.metrics.control * 2.).h(meta_line)),
            )
            .into_any_element()
    }

    fn failed(self, cx: &mut App) -> AnyElement {
        let theme = *cx.theme();
        let label = SharedString::from(self.fallback_label());
        let url = self.url;
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(label.clone())
            .cursor_pointer()
            .text_size(self.size)
            .line_height(self.size * LEADING)
            .font_family(ui::font_family(cx))
            .text_color(theme.selection)
            .underline()
            .hover(move |style| style.text_color(theme.foreground))
            .on_click(move |_, _, cx| cx.open_url(&url))
            .child(label)
            .into_any_element()
    }

    fn fallback_label(&self) -> String {
        match self.label.trim().is_empty() {
            true => self.url.clone(),
            false => self.label.clone(),
        }
    }
}

impl RenderOnce for MediaLinkCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let align = self.align;
        let kind = self.kind;
        let media_id = self.media_id;
        let status = state::MediaLinkPreview::global(cx)
            .read(cx)
            .preview(kind, media_id);
        let element = match status {
            Some(state::MediaPreviewStatus::Ready(preview)) => self.ready(preview, window, cx),
            Some(state::MediaPreviewStatus::Loading) => self.loading(cx),
            Some(state::MediaPreviewStatus::Failed) | None => self.failed(cx),
        };
        align_item(element, align)
    }
}

fn preview_format_label(format: state::MediaFormat, kind: state::MediaKind) -> &'static str {
    match format {
        state::MediaFormat::Tv => "TV",
        state::MediaFormat::TvShort => "TV Short",
        state::MediaFormat::Movie => "Movie",
        state::MediaFormat::Special => "Special",
        state::MediaFormat::Ova => "OVA",
        state::MediaFormat::Ona => "ONA",
        state::MediaFormat::Music => "Music",
        state::MediaFormat::Manga => "Manga",
        state::MediaFormat::Novel => "Novel",
        state::MediaFormat::OneShot => "One Shot",
        state::MediaFormat::Unknown => match kind {
            state::MediaKind::Anime => "Anime",
            state::MediaKind::Manga => "Manga",
        },
    }
}

fn preview_meta(preview: &state::MediaPreview) -> String {
    let format = preview_format_label(preview.format, preview.kind);
    let count = match preview.kind {
        state::MediaKind::Anime => preview
            .episodes
            .filter(|count| *count > 0)
            .map(|count| format!("{count} episodes")),
        state::MediaKind::Manga => preview
            .chapters
            .filter(|count| *count > 0)
            .map(|count| format!("{count} chapters")),
    };
    match count {
        Some(count) => format!("{format} · {count}"),
        None => format.to_owned(),
    }
}

fn heading_size(theme: &Theme, level: u8) -> Pixels {
    match level {
        1 => theme.text(Text::Title),
        2 => theme.text(Text::Large),
        3 => theme.text(Text::Heading),
        4 => theme.text(Text::Body),
        _ => theme.text(Text::Small),
    }
}

fn image_width_pixels(width: Option<ImageWidth>, max_width: Pixels) -> Pixels {
    let wanted = match width {
        Some(ImageWidth::Pixels(pixels)) => px(pixels as f32),
        Some(ImageWidth::Percent(percent)) => max_width * (percent.clamp(1, 100) as f32 / 100.),
        None => max_width,
    };
    wanted.min(max_width)
}

fn token_color(theme: &Theme, token: ColorToken) -> gpui::Hsla {
    match token {
        ColorToken::Primary => theme.foreground,
        ColorToken::Accent => theme.selection,
        ColorToken::Muted => theme.muted_foreground,
        ColorToken::Error => theme.status_error,
        ColorToken::Success => theme.status_success,
        ColorToken::Warning => theme.status_warning,
        ColorToken::Info => theme.status_info,
    }
}

// ---------------------------------------------------------------------------
// Inline flattening and styled-text element
// ---------------------------------------------------------------------------

#[derive(Clone, Default, PartialEq)]
struct LinkRef {
    url: Option<String>,
}

#[derive(Clone, Default, PartialEq)]
struct SpanStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    color: Option<ColorToken>,
    link: Option<LinkRef>,
    spoiler: Option<usize>,
}

struct FlatRun {
    start: usize,
    end: usize,
    style: SpanStyle,
}

#[derive(Default)]
struct TextBuf {
    text: String,
    runs: Vec<FlatRun>,
}

impl TextBuf {
    fn push(&mut self, text: &str, style: SpanStyle) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        let end = self.text.len();
        if let Some(last) = self.runs.last_mut()
            && last.end == start
            && last.style == style
        {
            last.end = end;
        } else {
            self.runs.push(FlatRun { start, end, style });
        }
    }
}

enum Piece {
    Text(TextBuf),
    Image(Image),
    Embed(Embed),
    MediaLink(MediaLink),
}

/// An AniList media link found in the document, upgraded to a card in the
/// flow once its preview resolves.
#[derive(Clone)]
struct MediaLink {
    kind: state::MediaKind,
    id: state::MediaId,
    url: String,
    label: String,
}

fn flush_buffer(buffer: &mut TextBuf, pieces: &mut Vec<Piece>) {
    if buffer.text.is_empty() {
        buffer.runs.clear();
        return;
    }
    let finished = std::mem::take(buffer);
    pieces.push(Piece::Text(finished));
}

fn flatten_inlines(
    inlines: &[Inline],
    style: &SpanStyle,
    buffer: &mut TextBuf,
    pieces: &mut Vec<Piece>,
    spoiler_counter: &mut usize,
) {
    for inline in inlines {
        match inline {
            Inline::Text(text) => buffer.push(text, style.clone()),
            Inline::LineBreak => buffer.push("\n", style.clone()),
            Inline::Bold(children) => {
                let mut next = style.clone();
                next.bold = true;
                flatten_inlines(children, &next, buffer, pieces, spoiler_counter);
            }
            Inline::Italic(children) => {
                let mut next = style.clone();
                next.italic = true;
                flatten_inlines(children, &next, buffer, pieces, spoiler_counter);
            }
            Inline::Strike(children) => {
                let mut next = style.clone();
                next.strike = true;
                flatten_inlines(children, &next, buffer, pieces, spoiler_counter);
            }
            Inline::Monospace(children) => {
                let mut next = style.clone();
                next.code = true;
                flatten_inlines(children, &next, buffer, pieces, spoiler_counter);
            }
            Inline::Code(text) => {
                let mut next = style.clone();
                next.code = true;
                buffer.push(text, next);
            }
            Inline::Color { color, content } => {
                let mut next = style.clone();
                next.color = Some(*color);
                flatten_inlines(content, &next, buffer, pieces, spoiler_counter);
            }
            Inline::Link { url, content } => {
                if style.spoiler.is_none()
                    && let Some(url) = url.as_deref()
                    && let Some((kind, id)) = media_link_target(url)
                {
                    flush_buffer(buffer, pieces);
                    let label = inline_label(content);
                    pieces.push(Piece::MediaLink(MediaLink {
                        kind,
                        id,
                        url: url.to_owned(),
                        label: if label.trim().is_empty() {
                            url.to_owned()
                        } else {
                            label
                        },
                    }));
                    continue;
                }
                let mut next = style.clone();
                next.link = Some(LinkRef { url: url.clone() });
                flatten_inlines(content, &next, buffer, pieces, spoiler_counter);
            }
            Inline::Spoiler(content) => {
                let id = *spoiler_counter;
                *spoiler_counter += 1;
                let mut next = style.clone();
                next.spoiler = Some(id);
                flatten_inlines(content, &next, buffer, pieces, spoiler_counter);
            }
            Inline::Image(image) => {
                flush_buffer(buffer, pieces);
                pieces.push(Piece::Image(image.clone()));
            }
            Inline::Embed(embed) => {
                flush_buffer(buffer, pieces);
                pieces.push(Piece::Embed(embed.clone()));
            }
        }
    }
}

fn push_highlight(
    highlights: &mut Vec<(Range<usize>, HighlightStyle)>,
    range: Range<usize>,
    highlight: HighlightStyle,
) {
    if range.is_empty() {
        return;
    }
    if let Some((last_range, last_style)) = highlights.last_mut()
        && last_range.end == range.start
        && *last_style == highlight
    {
        last_range.end = range.end;
        return;
    }
    highlights.push((range, highlight));
}

fn push_font_override(overrides: &mut Vec<(Range<usize>, SharedString)>, range: Range<usize>) {
    if range.is_empty() {
        return;
    }
    if let Some((last_range, _)) = overrides.last_mut()
        && last_range.end == range.start
    {
        last_range.end = range.end;
        return;
    }
    overrides.push((range, SharedString::new_static(MONO_FAMILY)));
}

fn push_link(links: &mut Vec<(Range<usize>, String)>, range: Range<usize>, url: &str) {
    if range.is_empty() {
        return;
    }
    if let Some((last_range, last_url)) = links.last_mut()
        && last_range.end == range.start
        && last_url == url
    {
        last_range.end = range.end;
        return;
    }
    links.push((range, url.to_owned()));
}

fn push_spoiler(spoilers: &mut Vec<(Range<usize>, usize)>, range: Range<usize>, id: usize) {
    if range.is_empty() {
        return;
    }
    if let Some((last_range, last_id)) = spoilers.last_mut()
        && last_range.end == range.start
        && *last_id == id
    {
        last_range.end = range.end;
        return;
    }
    spoilers.push((range, id));
}

/// A paragraph or inline run drawn as one shaped, wrapped text block. Links
/// and spoilers are styled ranges inside it and hit-tested on click through
/// the laid-out text, so they break and wrap exactly like the prose around
/// them.
struct InlineText {
    id: ElementId,
    text: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    font_overrides: Vec<(Range<usize>, SharedString)>,
    links: Vec<(Range<usize>, String)>,
    spoilers: Vec<(Range<usize>, usize)>,
    state: Entity<RevealState>,
    styled: StyledText,
}

impl Element for InlineText {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let styled = StyledText::new(self.text.clone())
            .with_highlights(self.highlights.iter().cloned())
            .with_font_family_overrides(self.font_overrides.iter().cloned());
        self.styled = styled;
        let (layout_id, ()) = self
            .styled
            .request_layout(global_id, inspector_id, window, cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled
            .prepaint(global_id, inspector_id, bounds, request_layout, window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let text_layout = self.styled.layout().clone();
        self.styled
            .paint(global_id, None, bounds, request_layout, &mut (), window, cx);

        let hitbox = hitbox.clone();
        if hitbox.is_hovered(window) {
            let position = window.mouse_position();
            if let Ok(index) = text_layout.index_for_position(position)
                && (self
                    .spoilers
                    .iter()
                    .any(|(range, _)| range.contains(&index))
                    || self.links.iter().any(|(range, _)| range.contains(&index)))
            {
                window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
            }
        }

        let spoilers = self.spoilers.clone();
        let links = self.links.clone();
        let state = self.state.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if !phase.bubble() || !hitbox.is_hovered(window) {
                return;
            }
            let Ok(index) = text_layout.index_for_position(event.position) else {
                return;
            };
            let spoiler = spoilers
                .iter()
                .find(|(range, _)| range.contains(&index))
                .map(|(_, id)| *id);
            let link = links
                .iter()
                .find(|(range, _)| range.contains(&index))
                .map(|(_, url)| url.clone());
            if let Some(id) = spoiler {
                let hidden = !state.read(cx).inline.contains(&id);
                if hidden {
                    state.update(cx, |state, cx| {
                        state.inline.insert(id);
                        cx.notify();
                    });
                    cx.stop_propagation();
                    return;
                }
                if let Some(url) = link {
                    cx.stop_propagation();
                    cx.open_url(&url);
                    return;
                }
                state.update(cx, |state, cx| {
                    state.inline.remove(&id);
                    cx.notify();
                });
                cx.stop_propagation();
                return;
            }
            if let Some(url) = link {
                cx.stop_propagation();
                cx.open_url(&url);
            }
        });
    }
}
