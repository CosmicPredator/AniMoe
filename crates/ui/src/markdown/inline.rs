//! Inline parser: turns one block's text into nested [`Inline`] nodes.
//!
//! It is a hand-written scanner over UTF-8 bytes. Every construct degrades
//! safely: an unmatched delimiter or broken tag becomes literal text (or the
//! tag is dropped while its children survive), never a panic.

use super::ast::{
    ColorToken, Embed, Image, ImageWidth, Inline, UrlKind, sanitize_url, youtube_id, youtube_url,
};
use super::html::{RawTag, decode_entities, decode_entity_at, find_close, parse_tag};

/// How deep wrapper constructs may nest before the rest is taken literally.
const MAX_DEPTH: usize = 24;

pub(crate) fn parse_inlines(input: &str, depth: usize) -> Vec<Inline> {
    if depth > MAX_DEPTH {
        return vec![Inline::Text(input.to_owned())];
    }
    let mut out = Vec::new();
    let mut pos = 0;
    let mut text = String::new();
    let flush = |text: &mut String, out: &mut Vec<Inline>| {
        if !text.is_empty() {
            push_text(out, std::mem::take(text));
        }
    };

    while pos < input.len() {
        let rest = input.get(pos..).unwrap_or_default();
        let Some(ch) = rest.chars().next() else {
            break;
        };
        let prev = input.get(..pos).and_then(|head| head.chars().next_back());
        let simple = match ch {
            '\\' => {
                let after = rest.get(1..).unwrap_or_default();
                if let Some(next) = after.chars().next()
                    && next.is_ascii_punctuation()
                {
                    flush(&mut text, &mut out);
                    push_text(&mut out, next.to_string());
                    pos += 1 + next.len_utf8();
                    true
                } else {
                    false
                }
            }
            '\n' => {
                flush(&mut text, &mut out);
                trim_trailing_space(&mut out);
                out.push(Inline::LineBreak);
                pos += 1;
                true
            }
            '\r' => {
                pos += 1;
                true
            }
            '`' => {
                let run = rest.bytes().take_while(|byte| *byte == b'`').count();
                if run > 0
                    && let Some((inner, consumed)) = code_span(rest, run)
                {
                    flush(&mut text, &mut out);
                    let inner = inner.replace(['\n', '\r'], " ");
                    let inner = inner.trim().to_owned();
                    out.push(Inline::Code(decode_entities(&inner)));
                    pos += consumed;
                    true
                } else {
                    false
                }
            }
            '!' if rest.starts_with("![") => {
                if let Some((inline, consumed)) = markdown_image(rest, depth) {
                    flush(&mut text, &mut out);
                    out.push(inline);
                    pos += consumed;
                    true
                } else {
                    false
                }
            }
            '[' => {
                if let Some((inline, consumed)) = markdown_link(rest, depth) {
                    flush(&mut text, &mut out);
                    out.extend(inline);
                    pos += consumed;
                    true
                } else {
                    false
                }
            }
            '~' => {
                if rest.starts_with("~!") {
                    flush(&mut text, &mut out);
                    if let Some((inline, consumed)) = spoiler(rest, depth) {
                        out.push(inline);
                        pos += consumed;
                    } else {
                        push_text(&mut out, "~!".to_owned());
                        pos += 2;
                    }
                    true
                } else {
                    let run = rest.bytes().take_while(|byte| *byte == b'~').count();
                    if run >= 3 {
                        flush(&mut text, &mut out);
                        if let Some((inner, consumed)) = wrapped_run(rest, '~', run) {
                            out.extend(parse_inlines(inner, depth + 1));
                            pos += consumed;
                        } else {
                            push_text(&mut out, "~".repeat(run));
                            pos += run;
                        }
                        true
                    } else if run == 2 {
                        flush(&mut text, &mut out);
                        if let Some((inner, consumed)) = strike(rest, depth) {
                            out.push(inner);
                            pos += consumed;
                        } else {
                            push_text(&mut out, "~~".to_owned());
                            pos += 2;
                        }
                        true
                    } else {
                        false
                    }
                }
            }
            '*' | '_' => {
                let run = rest.bytes().take_while(|byte| *byte == ch as u8).count();
                let allowed_open = rest
                    .get(run..)
                    .and_then(|tail| tail.chars().next())
                    .is_some_and(|next| !next.is_whitespace());
                let word_ok = ch != '_' || !prev.is_some_and(|prev| prev.is_alphanumeric());
                if run > 4 {
                    flush(&mut text, &mut out);
                    push_text(&mut out, ch.to_string().repeat(run));
                    pos += run;
                    true
                } else if run > 0
                    && allowed_open
                    && word_ok
                    && let Some((inner, consumed)) = emphasis(rest, ch, run, depth)
                {
                    flush(&mut text, &mut out);
                    out.push(inner);
                    pos += consumed;
                    true
                } else {
                    false
                }
            }
            '<' => {
                if rest.starts_with("<!--") {
                    flush(&mut text, &mut out);
                    if let Some(end) = rest.find("-->") {
                        pos += end + 3;
                    } else {
                        pos = input.len();
                    }
                    true
                } else if let Some((link, consumed)) = angle_autolink(rest) {
                    flush(&mut text, &mut out);
                    out.push(link);
                    pos += consumed;
                    true
                } else if let Some((inline, consumed)) = html_inline(rest, depth) {
                    flush(&mut text, &mut out);
                    out.extend(inline);
                    pos += consumed;
                    true
                } else {
                    false
                }
            }
            '&' => {
                if let Some((decoded, consumed)) = decode_entity_at(rest) {
                    text.push_str(&decoded);
                    pos += consumed;
                    true
                } else {
                    false
                }
            }
            '@' => {
                if !prev.is_some_and(|prev| prev.is_alphanumeric() || prev == '_')
                    && let Some((link, consumed)) = mention(rest)
                {
                    flush(&mut text, &mut out);
                    out.push(link);
                    pos += consumed;
                    true
                } else {
                    false
                }
            }
            'h' | 'H' => {
                if !prev.is_some_and(|prev| prev.is_alphanumeric())
                    && let Some((link, consumed)) = bare_url(rest)
                {
                    flush(&mut text, &mut out);
                    out.push(link);
                    pos += consumed;
                    true
                } else {
                    false
                }
            }
            'i' | 'I' | 'y' | 'Y' | 'w' | 'W' => {
                if !prev.is_some_and(|prev| prev.is_alphanumeric())
                    && let Some((inline, consumed)) = anilist_construct(rest)
                {
                    flush(&mut text, &mut out);
                    out.push(inline);
                    pos += consumed;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if simple {
            continue;
        }
        text.push(ch);
        pos += ch.len_utf8();
    }
    flush(&mut text, &mut out);
    out
}

/// Appends text, merging with a preceding text node so runs stay compact.
pub(crate) fn push_text(out: &mut Vec<Inline>, text: String) {
    if text.is_empty() {
        return;
    }
    if let Some(Inline::Text(last)) = out.last_mut() {
        last.push_str(&text);
    } else {
        out.push(Inline::Text(text));
    }
}

fn trim_trailing_space(out: &mut Vec<Inline>) {
    if let Some(Inline::Text(last)) = out.last_mut() {
        while last.ends_with([' ', '\t']) {
            last.pop();
        }
        if last.is_empty() {
            out.pop();
        }
    }
}

fn code_span(input: &str, run: usize) -> Option<(&str, usize)> {
    let marker = &input.get(..run)?;
    let mut search = run;
    while let Some(found) = input.get(search..)?.find(marker) {
        let start = search + found;
        let before = input.get(..start).and_then(|head| head.as_bytes().last());
        let after = input
            .get(start + run..)
            .and_then(|tail| tail.as_bytes().first());
        let exact_before = before != Some(&b'`');
        let exact_after = after != Some(&b'`');
        if exact_before && exact_after {
            let inner = input.get(run..start)?;
            return Some((inner, start + run));
        }
        search = start + run;
    }
    None
}

/// Strips `run` delimiter characters from both sides and returns the inner
/// slice plus total bytes consumed.
fn wrapped_run(input: &str, ch: char, run: usize) -> Option<(&str, usize)> {
    let marker = ch.to_string().repeat(run);
    let inner_start = run;
    let rest = input.get(inner_start..)?;
    let found = rest.find(&marker)?;
    let end = inner_start + found;
    let inner = input.get(inner_start..end)?;
    if inner.is_empty() {
        return None;
    }
    Some((inner, end + run))
}

fn spoiler(input: &str, depth: usize) -> Option<(Inline, usize)> {
    let rest = input.get(2..)?;
    let end = rest.find("!~")?;
    let inner = rest.get(..end)?;
    if inner.is_empty() {
        return None;
    }
    Some((Inline::Spoiler(parse_inlines(inner, depth + 1)), end + 4))
}

fn strike(input: &str, depth: usize) -> Option<(Inline, usize)> {
    let (inner, _, consumed) = find_emphasis_close(input, '~', 2)?;
    if inner.is_empty() {
        return None;
    }
    Some((Inline::Strike(parse_inlines(inner, depth + 1)), consumed))
}

fn emphasis(input: &str, ch: char, run: usize, depth: usize) -> Option<(Inline, usize)> {
    let (inner, _, consumed) = find_emphasis_close(input, ch, run)?;
    if inner.is_empty() {
        return None;
    }
    let parsed = parse_inlines(inner, depth + 1);
    let wrapped = match run {
        1 => Inline::Italic(parsed),
        2 => Inline::Bold(parsed),
        _ => Inline::Bold(vec![Inline::Italic(parsed)]),
    };
    Some((wrapped, consumed))
}

/// Finds the closing run for emphasis, allowing a longer closing run to lend
/// its extra characters to the inner content (so `**bold *italic***` works).
fn find_emphasis_close(input: &str, ch: char, run: usize) -> Option<(&str, usize, usize)> {
    let bytes = input.as_bytes();
    let mut index = run;
    while index < input.len() {
        let byte = *bytes.get(index)?;
        if byte == b'\\' {
            index += 2;
            continue;
        }
        if byte == ch as u8 {
            let mut end = index;
            while bytes.get(end) == Some(&(ch as u8)) {
                end += 1;
            }
            let count = end - index;
            if count >= run {
                let before = input.get(..index).and_then(|head| head.chars().next_back());
                let after = input.get(end..).and_then(|tail| tail.chars().next());
                let closer_ok = before.is_some_and(|before| !before.is_whitespace())
                    && (ch != '_' || !after.is_some_and(|after| after.is_alphanumeric()));
                if closer_ok {
                    let content_end = index + (count - run);
                    let inner = input.get(run..content_end)?;
                    return Some((inner, content_end, end));
                }
            }
            index = end;
            continue;
        }
        let step = input.get(index..)?.chars().next()?.len_utf8();
        index += step;
    }
    None
}

fn markdown_image(input: &str, depth: usize) -> Option<(Inline, usize)> {
    let (alt_raw, link_sep) = bracket_content(input, 1)?;
    let after = input.get(link_sep..)?;
    if !after.starts_with('(') {
        return None;
    }
    let (dest, consumed) = paren_destination(after)?;
    let (url_raw, _title) = split_destination(&dest);
    let alt = plain_text(&parse_inlines(alt_raw, depth + 1));
    let url = sanitize_url(url_raw, UrlKind::Image)?;
    Some((
        Inline::Image(Image {
            url,
            alt,
            width: None,
            link: None,
        }),
        link_sep + consumed,
    ))
}

fn markdown_link(input: &str, depth: usize) -> Option<(Vec<Inline>, usize)> {
    let (label, link_sep) = bracket_content(input, 0)?;
    let after = input.get(link_sep..)?;
    if !after.starts_with('(') {
        return None;
    }
    let (dest, consumed) = paren_destination(after)?;
    let (url_raw, _title) = split_destination(&dest);
    let children = parse_inlines(label, depth + 1);
    let total = link_sep + consumed;
    if url_raw.trim().is_empty() {
        return Some((
            vec![Inline::Link {
                url: None,
                content: children,
            }],
            total,
        ));
    }
    let Some(url) = sanitize_url(url_raw, UrlKind::Link) else {
        // A rejected scheme renders as plain text.
        return Some((children, total));
    };
    if let [Inline::Image(image)] = children.as_slice() {
        let mut linked = image.clone();
        linked.link = Some(url);
        return Some((vec![Inline::Image(linked)], total));
    }
    Some((
        vec![Inline::Link {
            url: Some(url),
            content: children,
        }],
        total,
    ))
}

/// Reads `[ ... ]` with nesting, returning the inner slice and the byte index
/// just after the closing bracket.
fn bracket_content(input: &str, start: usize) -> Option<(&str, usize)> {
    let rest = input.get(start..)?;
    if !rest.starts_with('[') {
        return None;
    }
    let mut depth = 1usize;
    let mut index = start + 1;
    while index < input.len() {
        let ch = input.get(index..)?.chars().next()?;
        match ch {
            '\\' => index += 2,
            '[' => {
                depth += 1;
                index += 1;
            }
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let inner = input.get(start + 1..index)?;
                    return Some((inner, index + 1));
                }
                index += 1;
            }
            _ => index += ch.len_utf8(),
        }
    }
    None
}

/// Reads `(...)` after a link label, balancing nested parentheses.
fn paren_destination(input: &str) -> Option<(String, usize)> {
    if !input.starts_with('(') {
        return None;
    }
    let mut depth = 1usize;
    let mut index = 1;
    let mut in_angle = false;
    while index < input.len() {
        let ch = input.get(index..)?.chars().next()?;
        match ch {
            '<' if depth == 1 => {
                in_angle = true;
                index += 1;
            }
            '>' if in_angle => {
                in_angle = false;
                index += 1;
            }
            '\\' => index += 2,
            '(' if !in_angle => {
                depth += 1;
                index += 1;
            }
            ')' if !in_angle => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let inner = input.get(1..index)?;
                    return Some((inner.trim().to_owned(), index + 1));
                }
                index += 1;
            }
            _ => index += ch.len_utf8(),
        }
    }
    None
}

fn split_destination(dest: &str) -> (&str, Option<&str>) {
    let trimmed = dest.trim();
    if let Some(inner) = trimmed.strip_prefix('<')
        && let Some(end) = inner.find('>')
    {
        let url = inner.get(..end).unwrap_or_default();
        return (url, inner.get(end + 1..).map(str::trim));
    }
    let mut split = trimmed.len();
    for (index, ch) in trimmed.char_indices() {
        if ch.is_whitespace() {
            split = index;
            break;
        }
    }
    let url = trimmed.get(..split).unwrap_or_default();
    let title = trimmed
        .get(split..)
        .map(str::trim)
        .filter(|t| !t.is_empty());
    (url, title)
}

fn plain_text(inlines: &[Inline]) -> String {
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
            } => out.push_str(&plain_text(children)),
            Inline::Image(image) => out.push_str(&image.alt),
            Inline::Embed(_) => {}
            Inline::LineBreak => out.push('\n'),
        }
    }
    out
}

fn mention(input: &str) -> Option<(Inline, usize)> {
    let rest = input.get(1..)?;
    let len = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'-')
        .count();
    if len == 0 || len > 32 {
        return None;
    }
    let name = input.get(1..1 + len)?;
    if !name.chars().any(|ch| ch.is_ascii_alphanumeric()) {
        return None;
    }
    let url = format!("https://anilist.co/user/{name}");
    let shown = format!("@{name}");
    Some((
        Inline::Link {
            url: Some(url),
            content: vec![Inline::Text(shown)],
        },
        1 + len,
    ))
}

fn bare_url(input: &str) -> Option<(Inline, usize)> {
    let lower = input.get(..8.min(input.len()))?.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return None;
    }
    let mut end = 0;
    for (index, ch) in input.char_indices() {
        if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | '`') {
            end = index;
            break;
        }
        end = index + ch.len_utf8();
    }
    while end > 0 {
        let tail = input.get(..end)?;
        let Some(last) = tail.chars().next_back() else {
            break;
        };
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?') {
            end -= last.len_utf8();
        } else if last == ')' {
            let tail = input.get(..end)?;
            let opens = tail.chars().filter(|ch| *ch == '(').count();
            let closes = tail.chars().filter(|ch| *ch == ')').count();
            if closes > opens {
                end -= 1;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    let raw = input.get(..end)?;
    let url = sanitize_url(raw, UrlKind::Link)?;
    if is_video_url(&url) {
        let video = sanitize_url(&url, UrlKind::Video)?;
        return Some((Inline::Embed(Embed::Video { url: video }), end));
    }
    Some((
        Inline::Link {
            url: Some(url),
            content: vec![Inline::Text(raw.to_owned())],
        },
        end,
    ))
}

fn is_video_url(url: &str) -> bool {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    [".mp4", ".webm", ".ogv", ".ogg", ".mov", ".m4v"]
        .iter()
        .any(|ext| path.ends_with(ext))
}

fn angle_autolink(input: &str) -> Option<(Inline, usize)> {
    let rest = input.get(1..)?;
    let end = rest.find('>')?;
    let inner = rest.get(..end)?;
    if inner.is_empty() || inner.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = inner.to_ascii_lowercase();
    if !(lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:"))
    {
        return None;
    }
    let url = sanitize_url(inner, UrlKind::Link)?;
    Some((
        Inline::Link {
            url: Some(url),
            content: vec![Inline::Text(inner.to_owned())],
        },
        end + 2,
    ))
}

fn anilist_construct(input: &str) -> Option<(Inline, usize)> {
    if starts_ascii_ci(input, "img") {
        return anilist_image(input);
    }
    if starts_ascii_ci(input, "youtube") {
        return anilist_youtube(input);
    }
    if starts_ascii_ci(input, "webm") {
        return anilist_webm(input);
    }
    None
}

fn starts_ascii_ci(input: &str, prefix: &str) -> bool {
    input
        .as_bytes()
        .get(..prefix.len())
        .is_some_and(|bytes| bytes.eq_ignore_ascii_case(prefix.as_bytes()))
}

/// Reads `keyword(...)` with balanced parentheses, returning the argument and
/// the total bytes consumed from `input`.
fn construct_arg(input: &str, keyword_len: usize) -> Option<(&str, usize)> {
    let rest = input.get(keyword_len..)?;
    let trimmed = rest.trim_start();
    let spaces = rest.len() - trimmed.len();
    let inner = trimmed.strip_prefix('(')?;
    let mut depth = 1usize;
    let mut end = None;
    for (index, ch) in inner.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    let arg = inner.get(..end)?;
    Some((arg, keyword_len + spaces + 1 + end + 1))
}

fn anilist_image(input: &str) -> Option<(Inline, usize)> {
    let rest = input.get(3..)?;
    let trimmed = rest.trim_start();
    let spaces = rest.len() - trimmed.len();
    let mut digits_len = 0;
    for (index, ch) in trimmed.char_indices() {
        if ch.is_ascii_digit() && digits_len < 6 {
            digits_len = index + ch.len_utf8();
        } else {
            break;
        }
    }
    let mut width_len = digits_len;
    let mut percent = false;
    if digits_len > 0
        && trimmed
            .get(digits_len..)
            .is_some_and(|s| s.starts_with('%'))
    {
        percent = true;
        width_len += 1;
    }
    let after_width_raw = trimmed.get(width_len..)?;
    let after_width = after_width_raw.trim_start();
    let spaces_after_width = after_width_raw.len() - after_width.len();
    let inner = after_width.strip_prefix('(')?;
    let close = inner.find(')')?;
    let url_raw = inner.get(..close)?.trim();
    if url_raw.is_empty() {
        return None;
    }
    let url = sanitize_url(url_raw, UrlKind::Image)?;
    let width = if digits_len == 0 {
        None
    } else {
        let amount = trimmed.get(..digits_len)?.parse::<u32>().ok()?;
        Some(if percent {
            ImageWidth::Percent(amount.clamp(1, 100))
        } else if amount > 0 {
            ImageWidth::Pixels(amount)
        } else {
            return None;
        })
    };
    let consumed = 3 + spaces + width_len + spaces_after_width + 1 + close + 1;
    Some((
        Inline::Image(Image {
            url,
            alt: String::new(),
            width,
            link: None,
        }),
        consumed,
    ))
}

fn anilist_youtube(input: &str) -> Option<(Inline, usize)> {
    let (arg, consumed) = construct_arg(input, 7)?;
    let id = youtube_id(arg)?;
    let url = youtube_url(&id);
    Some((Inline::Embed(Embed::YouTube { id, url }), consumed))
}

fn anilist_webm(input: &str) -> Option<(Inline, usize)> {
    let (arg, consumed) = construct_arg(input, 4)?;
    let raw = arg.split_whitespace().next().unwrap_or(arg).trim();
    let url = sanitize_url(raw, UrlKind::Video)?;
    Some((Inline::Embed(Embed::Video { url }), consumed))
}

/// Parses one inline HTML tag (and its matching close where it wraps).
/// Returns `None` if this is not a usable tag, so the caller emits `<` as text.
fn html_inline(input: &str, depth: usize) -> Option<(Vec<Inline>, usize)> {
    let (tag, consumed) = parse_tag(input)?;
    let after = input.get(consumed..)?;
    if tag.closing {
        // A stray close tag degrades to nothing; its content, if any, has
        // already been parsed by the outer scanner.
        return Some((Vec::new(), consumed));
    }
    match tag.name.as_str() {
        "br" => return Some((vec![Inline::LineBreak], consumed)),
        "hr" => return Some((vec![Inline::LineBreak], consumed)),
        "img" => {
            let mut inlines = Vec::new();
            if let Some(src) = tag.attr("src")
                && let Some(url) = sanitize_url(src, UrlKind::Image)
            {
                let alt = tag.attr("alt").unwrap_or_default().to_owned();
                let width = parse_width_attr(tag.attr("width"));
                inlines.push(Inline::Image(Image {
                    url,
                    alt,
                    width,
                    link: None,
                }));
            } else if let Some(alt) = tag.attr("alt")
                && !alt.is_empty()
            {
                push_text(&mut inlines, alt.to_owned());
            }
            return Some((inlines, consumed));
        }
        "video" => {
            let mut inlines = Vec::new();
            if let Some(src) = tag.attr("src")
                && let Some(url) = sanitize_url(src, UrlKind::Video)
            {
                inlines.push(Inline::Embed(Embed::Video { url }));
            }
            return Some((inlines, consumed));
        }
        "wbr" => return Some((Vec::new(), consumed)),
        _ => {}
    }
    if tag.self_closing {
        return Some((Vec::new(), consumed));
    }
    let Some((inner_len, close_len)) = find_close(after, &tag.name) else {
        // Unclosed wrapper: drop the opening tag, keep parsing what follows.
        return Some((Vec::new(), consumed));
    };
    let inner = after.get(..inner_len)?;
    let total = consumed + inner_len + close_len;
    let children = parse_inlines(inner, depth + 1);
    let wrapped = match tag.name.as_str() {
        "b" | "strong" => vec![Inline::Bold(children)],
        "i" | "em" => vec![Inline::Italic(children)],
        "s" | "strike" | "del" => vec![Inline::Strike(children)],
        "code" => vec![Inline::Monospace(children)],
        "a" => wrap_anchor(&tag, children),
        "span" if tag.has_class("markdown_spoiler") => vec![Inline::Spoiler(children)],
        "span" => match color_from_style(tag.attr("style")) {
            Some(color) => vec![Inline::Color {
                color,
                content: children,
            }],
            None => children,
        },
        "font" => match tag.attr("color").and_then(color_token) {
            Some(color) => vec![Inline::Color {
                color,
                content: children,
            }],
            None => children,
        },
        "div"
            if tag
                .attr("rel")
                .is_some_and(|rel| rel.eq_ignore_ascii_case("spoiler")) =>
        {
            vec![Inline::Spoiler(children)]
        }
        // p, div, center and unknown tags keep their children transparently.
        _ => children,
    };
    Some((wrapped, total))
}

fn wrap_anchor(tag: &RawTag, children: Vec<Inline>) -> Vec<Inline> {
    match tag
        .attr("href")
        .map(str::trim)
        .filter(|href| !href.is_empty())
    {
        None => vec![Inline::Link {
            url: None,
            content: children,
        }],
        Some(href) => match sanitize_url(href, UrlKind::Link) {
            Some(url) => {
                if let [Inline::Image(image)] = children.as_slice() {
                    let mut linked = image.clone();
                    linked.link = Some(url);
                    vec![Inline::Image(linked)]
                } else {
                    vec![Inline::Link {
                        url: Some(url),
                        content: children,
                    }]
                }
            }
            None => children,
        },
    }
}

pub(crate) fn parse_width_attr(value: Option<&str>) -> Option<ImageWidth> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(percent) = raw.strip_suffix('%') {
        let amount = percent.trim().parse::<u32>().ok()?;
        return Some(ImageWidth::Percent(amount.clamp(1, 100)));
    }
    if let Ok(pixels) = raw.parse::<u32>()
        && pixels > 0
    {
        return Some(ImageWidth::Pixels(pixels));
    }
    None
}

fn color_from_style(style: Option<&str>) -> Option<ColorToken> {
    let style = style?;
    for declaration in style.split(';') {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        if property.trim().eq_ignore_ascii_case("color") {
            return color_token(value.trim());
        }
    }
    None
}

fn color_token(raw: &str) -> Option<ColorToken> {
    let value = raw.trim().trim_matches(['\'', '"']).to_ascii_lowercase();
    match value.as_str() {
        "red" | "crimson" | "tomato" | "salmon" | "firebrick" => Some(ColorToken::Error),
        "green" | "lime" | "seagreen" | "forestgreen" | "teal" => Some(ColorToken::Success),
        "yellow" | "gold" | "orange" | "amber" | "darkorange" => Some(ColorToken::Warning),
        "blue" | "dodgerblue" | "cyan" | "aqua" | "skyblue" | "navy" => Some(ColorToken::Info),
        "gray" | "grey" | "silver" | "dimgray" => Some(ColorToken::Muted),
        "purple" | "violet" | "magenta" | "pink" | "hotpink" | "orchid" => Some(ColorToken::Accent),
        "white" | "black" | "inherit" | "currentcolor" => Some(ColorToken::Primary),
        other if other.starts_with('#') => color_from_hex(other),
        _ => None,
    }
}

fn color_from_hex(raw: &str) -> Option<ColorToken> {
    let hex = raw.trim_start_matches('#');
    let (red, green, blue) = match hex.len() {
        3 => {
            let expand = |idx: usize| {
                let digit = hex.as_bytes().get(idx)?;
                let value = (*digit as char).to_digit(16)?;
                Some((value * 17) as f32 / 255.)
            };
            (expand(0)?, expand(1)?, expand(2)?)
        }
        6 => {
            let channel = |range: std::ops::Range<usize>| -> Option<f32> {
                let value = u8::from_str_radix(hex.get(range)?, 16).ok()?;
                Some(f32::from(value) / 255.)
            };
            (channel(0..2)?, channel(2..4)?, channel(4..6)?)
        }
        _ => return None,
    };
    let max = red.max(green).max(blue);
    let min = red.min(green).min(blue);
    let lightness = (max + min) / 2.;
    let delta = max - min;
    if delta < 0.08 {
        return Some(ColorToken::Muted);
    }
    let hue = if max == red {
        ((green - blue) / delta).rem_euclid(6.) * 60.
    } else if max == green {
        ((blue - red) / delta + 2.) * 60.
    } else {
        ((red - green) / delta + 4.) * 60.
    };
    let token = match hue {
        h if h < 20. || h >= 330. => ColorToken::Error,
        h if h < 50. => ColorToken::Warning,
        h if h < 165. => ColorToken::Success,
        h if h < 255. => ColorToken::Info,
        _ => ColorToken::Accent,
    };
    if lightness < 0.05 {
        Some(ColorToken::Primary)
    } else {
        Some(token)
    }
}
