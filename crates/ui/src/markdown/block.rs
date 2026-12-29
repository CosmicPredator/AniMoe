//! Block parser: lines, fences, headings, lists, quotes, tables and the
//! HTML block tags AniList's own renderer emits.
//!
//! AniList has two shapes the app receives: raw markdown (profile about,
//! review bodies) and the pre-parsed HTML AniList renders for media
//! descriptions (`asHtml: true`). Both go through this parser.

use super::ast::{Align, Block, Document, Embed, Inline, youtube_id, youtube_url};
use super::html::{RawTag, decode_entities, find_close, parse_tag, strip_tags};
use super::inline::parse_inlines;

const MAX_BLOCK_DEPTH: usize = 16;

pub(crate) fn parse_document(input: &str) -> Document {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let normalized = normalized.strip_prefix('\u{feff}').unwrap_or(&normalized);
    Document {
        blocks: parse_blocks(normalized, 0),
    }
}

fn parse_blocks(source: &str, depth: usize) -> Vec<Block> {
    if depth > MAX_BLOCK_DEPTH {
        return vec![Block::Paragraph {
            align: Align::Left,
            content: vec![Inline::Text(source.to_owned())],
        }];
    }
    let mut lines: Vec<String> = source.split('\n').map(str::to_owned).collect();
    let mut blocks = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        let Some(line) = lines.get(index).cloned() else {
            break;
        };
        if line.trim().is_empty() {
            index += 1;
            continue;
        }

        // Indented code block: four leading columns.
        if indent_cols(&line) >= 4 {
            let mut code_lines = Vec::new();
            let mut cursor = index;
            while let Some(current) = lines.get(cursor) {
                if current.trim().is_empty() {
                    code_lines.push(String::new());
                    cursor += 1;
                } else if indent_cols(current) >= 4 {
                    code_lines.push(strip_indent(current, 4));
                    cursor += 1;
                } else {
                    break;
                }
            }
            while code_lines.last().is_some_and(|line| line.trim().is_empty()) {
                code_lines.pop();
            }
            let text = decode_entities(&code_lines.join("\n"));
            blocks.push(Block::CodeBlock { lang: None, text });
            index = cursor;
            continue;
        }

        // Fenced code block (backticks, as AniList documents).
        if let Some((fence, lang)) = fence_open(&line) {
            let mut code_lines = Vec::new();
            let mut cursor = index + 1;
            while let Some(current) = lines.get(cursor) {
                if fence_close(current, fence) {
                    cursor += 1;
                    break;
                }
                code_lines.push(current.clone());
                cursor += 1;
            }
            let text = decode_entities(&code_lines.join("\n"));
            blocks.push(Block::CodeBlock { lang, text });
            index = cursor;
            continue;
        }

        // HTML block elements, including AniList's pre-rendered HTML.
        if let Some(mut parsed) = parse_html_block(&mut lines, &mut index, depth) {
            blocks.append(&mut parsed);
            continue;
        }

        // A setext heading sits directly above its underline.
        if let Some(next) = lines.get(index + 1)
            && let Some(level) = setext_underline(next)
        {
            let (content, align) = heading_content(&line);
            let inlines = parse_inlines(&content, 0);
            if !inlines.is_empty() {
                blocks.push(Block::Heading {
                    level,
                    align,
                    content: inlines,
                });
            }
            index += 2;
            continue;
        }

        // ATX heading (`#` through `#####`; AniList has no h6).
        if let Some((level, content)) = atx_heading(&line) {
            let (content, align) = heading_content(&content);
            let inlines = parse_inlines(&content, 0);
            if !inlines.is_empty() {
                blocks.push(Block::Heading {
                    level,
                    align,
                    content: inlines,
                });
            }
            index += 1;
            continue;
        }

        // Horizontal rule.
        if is_rule(&line) {
            blocks.push(Block::Rule);
            index += 1;
            continue;
        }

        // Blockquote.
        if quote_line(&line).is_some() {
            let mut inner = String::new();
            let mut cursor = index;
            while let Some(current) = lines.get(cursor) {
                if let Some(stripped) = quote_line(current) {
                    if !inner.is_empty() {
                        inner.push('\n');
                    }
                    inner.push_str(&stripped);
                    cursor += 1;
                } else {
                    break;
                }
            }
            let quoted = parse_blocks(&inner, depth + 1);
            if !quoted.is_empty() {
                blocks.push(Block::Quote { blocks: quoted });
            }
            index = cursor;
            continue;
        }

        // Pipe table (GFM-style extension; requires a delimiter row so
        // ordinary lines containing `|` stay prose).
        if let Some((table, consumed)) = parse_table(&lines, index) {
            blocks.push(table);
            index += consumed;
            continue;
        }

        // Lists.
        if list_marker(&line).is_some() {
            if let Some((list, consumed)) = parse_list(&lines, index, depth) {
                blocks.push(list);
                index = consumed;
            } else {
                index += 1;
            }
            continue;
        }

        // A line wrapped in `~~~...~~~` is a centered block on its own, even
        // without blank lines around it.
        if strip_center_markers(line.trim()).is_some() {
            blocks.extend(paragraph_blocks(&line, Align::Left, depth));
            index += 1;
            continue;
        }

        // Paragraph: consecutive lines until a blank line or a new block.
        let mut paragraph_lines = Vec::new();
        let mut cursor = index;
        while let Some(current) = lines.get(cursor) {
            if current.trim().is_empty() {
                break;
            }
            if cursor > index && line_starts_block(current) {
                break;
            }
            paragraph_lines.push(current.trim().to_owned());
            cursor += 1;
        }
        let paragraph = paragraph_lines.join("\n");
        blocks.extend(paragraph_blocks(&paragraph, Align::Left, depth));
        index = cursor;
    }
    blocks
}

fn indent_cols(line: &str) -> usize {
    let mut cols = 0;
    for ch in line.chars() {
        match ch {
            ' ' => cols += 1,
            '\t' => cols += 4,
            _ => break,
        }
    }
    cols
}

fn strip_indent(line: &str, cols: usize) -> String {
    let mut used = 0;
    let mut cut = 0;
    for (index, ch) in line.char_indices() {
        let width = match ch {
            ' ' => 1,
            '\t' => 4,
            _ => break,
        };
        if used >= cols {
            cut = index;
            return line.get(cut..).unwrap_or_default().to_owned();
        }
        used += width;
        cut = index + ch.len_utf8();
    }
    line.get(cut..).unwrap_or_default().to_owned()
}

fn line_starts_block(line: &str) -> bool {
    if indent_cols(line) >= 4 {
        return false;
    }
    if is_rule(line)
        || atx_heading(line).is_some()
        || quote_line(line).is_some()
        || fence_open(line).is_some()
        || list_marker(line).is_some()
        || strip_center_markers(line.trim()).is_some()
    {
        return true;
    }
    let trimmed = line.trim_start_matches(' ');
    if let Some((tag, consumed)) = parse_tag(trimmed)
        && is_block_tag(&tag)
    {
        let rest = trimmed.get(consumed..).unwrap_or_default();
        return tag.self_closing
            || !rest.trim().is_empty()
            || matches!(
                tag.name.as_str(),
                "p" | "div"
                    | "center"
                    | "blockquote"
                    | "ul"
                    | "ol"
                    | "pre"
                    | "hr"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
            );
    }
    false
}

fn fence_open(line: &str) -> Option<(usize, Option<String>)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let run = trimmed.bytes().take_while(|byte| *byte == b'`').count();
    if run < 3 {
        return None;
    }
    let info = trimmed.get(run..)?.trim();
    let lang = info
        .split_whitespace()
        .next()
        .map(str::trim)
        .filter(|lang| !lang.is_empty())
        .map(|lang| {
            lang.trim_matches(|ch: char| {
                !ch.is_ascii_alphanumeric() && !matches!(ch, '+' | '-' | '#' | '_')
            })
            .to_owned()
        })
        .filter(|lang| !lang.is_empty());
    Some((run, lang))
}

fn fence_close(line: &str, fence: usize) -> bool {
    let trimmed = line.trim();
    let run = trimmed.bytes().take_while(|byte| *byte == b'`').count();
    run >= fence
        && trimmed
            .get(run..)
            .is_some_and(|rest| rest.trim().is_empty())
}

fn is_rule(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.chars().filter(|ch| !ch.is_whitespace()).count() < 3 {
        return false;
    }
    let mut marker = None;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if !matches!(ch, '-' | '*' | '_') {
            return false;
        }
        match marker {
            None => marker = Some(ch),
            Some(existing) if existing != ch => return false,
            Some(_) => {}
        }
    }
    marker.is_some()
}

fn atx_heading(line: &str) -> Option<(u8, String)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let hashes = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    if hashes == 0 || hashes > 5 {
        return None;
    }
    let rest = trimmed.get(hashes..)?;
    // AniList's tokenizer allows `#text` as well as `# text`.
    let content = rest.trim();
    if content.is_empty() {
        return None;
    }
    let content = content.trim_end_matches('#').trim_end();
    Some((hashes as u8, content.to_owned()))
}

fn setext_underline(line: &str) -> Option<u8> {
    let trimmed = line.trim();
    if trimmed.is_empty() || line.len() - line.trim_start_matches(' ').len() > 3 {
        return None;
    }
    if trimmed.len() >= 2 && trimmed.chars().all(|ch| ch == '=') {
        Some(1)
    } else if trimmed.len() >= 2 && trimmed.chars().all(|ch| ch == '-') {
        Some(2)
    } else {
        None
    }
}

fn quote_line(line: &str) -> Option<String> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let rest = trimmed.strip_prefix('>')?;
    let rest = rest.strip_prefix(' ').unwrap_or(rest);
    Some(rest.to_owned())
}

/// `strip` and `~~~` wrappers around centered content, including the
/// doubled-tilde variants AniList users write.
fn strip_center_markers(text: &str) -> Option<&str> {
    let leading = text.bytes().take_while(|byte| *byte == b'~').count();
    let trailing = text.bytes().rev().take_while(|byte| *byte == b'~').count();
    if leading < 3 || trailing < 3 || leading + trailing >= text.len() {
        return None;
    }
    let inner = text.get(leading..text.len() - trailing)?;
    if inner.trim().is_empty() {
        None
    } else {
        Some(inner)
    }
}

fn strip_center_tag(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    let rest = trimmed.strip_prefix("<center>").or_else(|| {
        let lower = trimmed.get(..8)?.to_ascii_lowercase();
        if lower == "<center>" {
            trimmed.get(8..)
        } else {
            None
        }
    })?;
    let lower_tail = rest.to_ascii_lowercase();
    if lower_tail.ends_with("</center>") {
        rest.get(..rest.len() - 9)
    } else {
        None
    }
}

fn heading_content(line: &str) -> (String, Align) {
    let trimmed = line.trim();
    if let Some(inner) = strip_center_markers(trimmed).or_else(|| strip_center_tag(trimmed)) {
        (inner.trim().to_owned(), Align::Center)
    } else {
        (trimmed.to_owned(), Align::Left)
    }
}

#[derive(Clone, Copy, Debug)]
struct ListMarker {
    ordered: bool,
    indent: usize,
    content_start: usize,
}

fn list_marker(line: &str) -> Option<ListMarker> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = line.get(indent..)?;
    let bytes = rest.as_bytes();
    let (ordered, marker_len) = match bytes.first().copied() {
        Some(b'-' | b'*' | b'+') => (false, 1usize),
        Some(byte) if byte.is_ascii_digit() => {
            let digits = bytes
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            if digits == 0 || digits > 9 {
                return None;
            }
            match bytes.get(digits) {
                Some(b'.' | b')') => (true, digits + 1),
                _ => return None,
            }
        }
        _ => return None,
    };
    let after_marker = rest.get(marker_len..)?;
    let first = after_marker.chars().next();
    if first.is_some_and(|ch| !ch.is_whitespace()) {
        return None;
    }
    let spaces = after_marker
        .chars()
        .take_while(|ch| ch.is_whitespace() && *ch != '\n')
        .map(char::len_utf8)
        .sum::<usize>();
    let content_start = indent + marker_len + spaces;
    Some(ListMarker {
        ordered,
        indent,
        content_start,
    })
}

fn parse_list(lines: &[String], start_index: usize, depth: usize) -> Option<(Block, usize)> {
    let first_line = lines.get(start_index)?;
    let first = list_marker(first_line)?;
    let ordered = first.ordered;
    let base_indent = first.indent;
    let mut items = Vec::new();
    let mut cursor = start_index;

    while cursor < lines.len() {
        let Some(line) = lines.get(cursor) else {
            break;
        };
        let Some(marker) = list_marker(line) else {
            break;
        };
        if marker.indent != base_indent || marker.ordered != ordered {
            break;
        }
        let content_indent = marker.content_start.max(base_indent + 2);
        let mut item_lines: Vec<String> = Vec::new();
        let first_content = line
            .get(marker.content_start..)
            .unwrap_or_default()
            .trim_end();
        item_lines.push(first_content.to_owned());
        cursor += 1;

        while cursor < lines.len() {
            let Some(current) = lines.get(cursor) else {
                break;
            };
            if current.trim().is_empty() {
                // A blank line belongs to the item only when the list goes on.
                let mut look = cursor + 1;
                let mut continues = false;
                while let Some(next) = lines.get(look) {
                    if next.trim().is_empty() {
                        look += 1;
                        continue;
                    }
                    let next_indent = indent_cols(next);
                    let next_marker = list_marker(next);
                    continues = next_indent > base_indent
                        || next_marker
                            .is_some_and(|m| m.indent == base_indent && m.ordered == ordered);
                    break;
                }
                if !continues {
                    break;
                }
                item_lines.push(String::new());
                cursor += 1;
                continue;
            }
            let indent = indent_cols(current);
            if indent > base_indent {
                item_lines.push(strip_indent(current, content_indent));
                cursor += 1;
                continue;
            }
            if let Some(next_marker) = list_marker(current)
                && next_marker.indent == base_indent
                && next_marker.ordered == ordered
            {
                break;
            }
            break;
        }

        let item_source = item_lines.join("\n");
        let item_blocks = parse_blocks(&item_source, depth + 1);
        items.push(item_blocks);
    }

    if items.is_empty() {
        return None;
    }
    Some((
        Block::List {
            ordered,
            start: 1,
            items,
        },
        cursor,
    ))
}

fn parse_table(lines: &[String], index: usize) -> Option<(Block, usize)> {
    let header_line = lines.get(index)?;
    if !header_line.contains('|') {
        return None;
    }
    let delimiter_line = lines.get(index + 1)?;
    if !delimiter_line.contains('|') {
        return None;
    }
    let delimiter_cells = split_table_row(delimiter_line);
    if delimiter_cells.is_empty() {
        return None;
    }
    let mut align = Vec::with_capacity(delimiter_cells.len());
    for cell in &delimiter_cells {
        let trimmed = cell.trim();
        if trimmed.len() < 2 {
            return None;
        }
        let left = trimmed.starts_with(':');
        let right = trimmed.ends_with(':');
        let dashes = trimmed.trim_matches(':');
        if dashes.is_empty() || !dashes.chars().all(|ch| ch == '-') {
            return None;
        }
        align.push(match (left, right) {
            (true, true) => Align::Center,
            (true, false) => Align::Left,
            (false, true) => Align::Right,
            (false, false) => Align::Left,
        });
    }
    let head_cells = split_table_row(header_line);
    if head_cells.is_empty() || head_cells.len() > align.len() {
        return None;
    }
    let columns = align.len();
    let mut head = Vec::with_capacity(columns);
    for cell in head_cells {
        head.push(parse_inlines(cell.trim(), 0));
    }
    while head.len() < columns {
        head.push(Vec::new());
    }
    let mut rows = Vec::new();
    let mut cursor = index + 2;
    while let Some(line) = lines.get(cursor) {
        if line.trim().is_empty() || !line.contains('|') {
            break;
        }
        let cells = split_table_row(line);
        let mut row = Vec::with_capacity(columns);
        for cell in cells.into_iter().take(columns) {
            row.push(parse_inlines(cell.trim(), 0));
        }
        while row.len() < columns {
            row.push(Vec::new());
        }
        rows.push(row);
        cursor += 1;
    }
    Some((Block::Table { align, head, rows }, cursor - index))
}

fn split_table_row(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let mut cells: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    let chars: Vec<char> = trimmed.chars().collect();
    let mut end = chars.len();
    if chars.last() == Some(&'|') {
        // A trailing unescaped pipe closes the row.
        let pipe_escaped = chars.len() >= 2 && chars.get(chars.len() - 2) == Some(&'\\');
        if !pipe_escaped {
            end -= 1;
        }
    }
    let mut start = 0;
    if chars.first() == Some(&'|') {
        start = 1;
    }
    for ch in chars
        .into_iter()
        .skip(start)
        .take(end.saturating_sub(start))
    {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' => {
                escaped = true;
                current.push('\\');
            }
            '|' => {
                cells.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    if escaped {
        // leave trailing backslash
    }
    cells.push(current);
    cells
}

fn paragraph_blocks(text: &str, align: Align, depth: usize) -> Vec<Block> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Some(inner) = strip_center_markers(trimmed) {
        let blocks = parse_blocks(inner, depth + 1);
        if !blocks.is_empty() {
            return vec![Block::Aligned {
                align: Align::Center,
                blocks,
            }];
        }
    }
    make_paragraph(trimmed, align, depth)
}

fn make_paragraph(text: &str, align: Align, _depth: usize) -> Vec<Block> {
    let mut inlines = parse_inlines(text, 0);
    trim_inline_edges(&mut inlines);
    if inlines.is_empty() {
        return Vec::new();
    }
    if contains_media(&inlines) && only_media(&inlines) {
        let mut blocks = Vec::new();
        for inline in &inlines {
            match inline {
                Inline::Image(image) => blocks.push(Block::Image(image.clone())),
                Inline::Embed(embed) => blocks.push(Block::Embed(embed.clone())),
                Inline::Text(text) if text.trim().is_empty() => {}
                Inline::LineBreak => {}
                _ => {}
            }
        }
        if !blocks.is_empty() {
            return match align {
                Align::Left | Align::Justify => blocks,
                other => vec![Block::Aligned {
                    align: other,
                    blocks,
                }],
            };
        }
    }
    vec![Block::Paragraph {
        align,
        content: inlines,
    }]
}

fn contains_media(inlines: &[Inline]) -> bool {
    inlines
        .iter()
        .any(|inline| matches!(inline, Inline::Image(_) | Inline::Embed(_)))
}

fn only_media(inlines: &[Inline]) -> bool {
    inlines.iter().all(|inline| match inline {
        Inline::Text(text) => text.trim().is_empty(),
        Inline::LineBreak | Inline::Image(_) | Inline::Embed(_) => true,
        _ => false,
    })
}

fn trim_inline_edges(inlines: &mut Vec<Inline>) {
    while matches!(inlines.first(), Some(Inline::LineBreak)) {
        inlines.remove(0);
    }
    while matches!(inlines.last(), Some(Inline::LineBreak)) {
        inlines.pop();
    }
    if let Some(Inline::Text(first)) = inlines.first_mut() {
        let trimmed = first.trim_start().to_owned();
        *first = trimmed;
        if first.is_empty() {
            inlines.remove(0);
        }
    }
    if let Some(Inline::Text(last)) = inlines.last_mut() {
        let trimmed = last.trim_end().to_owned();
        *last = trimmed;
        if last.is_empty() {
            inlines.pop();
        }
    }
}

fn is_block_tag(tag: &RawTag) -> bool {
    matches!(
        tag.name.as_str(),
        "p" | "div"
            | "center"
            | "blockquote"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "ul"
            | "ol"
            | "pre"
            | "hr"
    )
}

fn parse_html_block(lines: &mut [String], index: &mut usize, depth: usize) -> Option<Vec<Block>> {
    let line = lines.get(*index)?.clone();
    let leading = line.len() - line.trim_start().len();
    let trimmed = line.trim_start();
    if !trimmed.starts_with('<') {
        return None;
    }
    let (tag, tag_len) = parse_tag(trimmed)?;
    if tag.closing || !is_block_tag(&tag) {
        return None;
    }
    if tag.name == "hr" {
        let after = trimmed.get(tag_len..).unwrap_or_default();
        if !after.trim().is_empty() {
            return None;
        }
        *index += 1;
        return Some(vec![Block::Rule]);
    }
    if tag.self_closing {
        let after = trimmed.get(tag_len..).unwrap_or_default();
        if !after.trim().is_empty() {
            return None;
        }
        *index += 1;
        return Some(Vec::new());
    }

    let first_offset = leading + tag_len;
    let mut inner = String::new();
    let mut end_line = None;
    let mut after_close = String::new();
    let mut cursor = *index;
    while cursor < lines.len() {
        let current = lines.get(cursor)?;
        let content = if cursor == *index {
            current.get(first_offset..).unwrap_or_default()
        } else {
            current.as_str()
        };
        if let Some((inner_len, close_len)) = find_close(content, &tag.name) {
            if cursor != *index {
                inner.push('\n');
            }
            inner.push_str(content.get(..inner_len).unwrap_or_default());
            after_close = content
                .get(inner_len + close_len..)
                .unwrap_or_default()
                .to_owned();
            end_line = Some(cursor);
            break;
        }
        if cursor != *index {
            inner.push('\n');
        }
        inner.push_str(content);
        cursor += 1;
    }
    let end_line = end_line?;
    if after_close.trim().is_empty() {
        *index = end_line + 1;
    } else {
        lines[end_line] = after_close;
        *index = end_line;
    }

    let blocks = match tag.name.as_str() {
        "center" => {
            let inner_blocks = parse_blocks(&inner, depth + 1);
            if inner_blocks.is_empty() {
                return Some(Vec::new());
            }
            vec![Block::Aligned {
                align: Align::Center,
                blocks: inner_blocks,
            }]
        }
        "p" => {
            let align = tag
                .attr("align")
                .and_then(Align::from_attr)
                .unwrap_or(Align::Left);
            let collapsed = inner.replace(['\r', '\n'], " ");
            make_paragraph(collapsed.trim(), align, depth)
        }
        "div" => {
            if tag.has_class("youtube") {
                if let Some(raw) = tag.attr("id").or_else(|| tag.attr("src"))
                    && let Some(id) = youtube_id(raw)
                {
                    return Some(vec![Block::Embed(Embed::YouTube {
                        url: youtube_url(&id),
                        id,
                    })]);
                }
                return Some(Vec::new());
            }
            if tag
                .attr("rel")
                .is_some_and(|rel| rel.eq_ignore_ascii_case("spoiler"))
            {
                let inner_blocks = parse_blocks(&inner, depth + 1);
                if inner_blocks.is_empty() {
                    return Some(Vec::new());
                }
                return Some(vec![Block::Spoiler {
                    blocks: inner_blocks,
                }]);
            }
            let align = tag
                .attr("align")
                .and_then(Align::from_attr)
                .unwrap_or(Align::Left);
            let inner_blocks = parse_blocks(&inner, depth + 1);
            if inner_blocks.is_empty() {
                Vec::new()
            } else if align == Align::Left {
                inner_blocks
            } else {
                vec![Block::Aligned {
                    align,
                    blocks: inner_blocks,
                }]
            }
        }
        "blockquote" => {
            let inner_blocks = parse_blocks(&inner, depth + 1);
            if inner_blocks.is_empty() {
                Vec::new()
            } else {
                vec![Block::Quote {
                    blocks: inner_blocks,
                }]
            }
        }
        "h1" | "h2" | "h3" | "h4" | "h5" => {
            let level = tag
                .name
                .get(1..)
                .and_then(|digit| digit.parse::<u8>().ok())
                .unwrap_or(1);
            let align = tag
                .attr("align")
                .and_then(Align::from_attr)
                .unwrap_or(Align::Left);
            let collapsed = inner.replace(['\r', '\n'], " ");
            let trimmed = collapsed.trim();
            let (content_text, inner_align) = if let Some(inner_content) =
                strip_center_markers(trimmed).or_else(|| strip_center_tag(trimmed))
            {
                (inner_content.trim(), Align::Center)
            } else {
                (trimmed, align)
            };
            let content = parse_inlines(content_text, 0);
            if content.is_empty() {
                Vec::new()
            } else {
                vec![Block::Heading {
                    level,
                    align: if align == Align::Left {
                        inner_align
                    } else {
                        align
                    },
                    content,
                }]
            }
        }
        "pre" => {
            let trimmed = inner.trim_start();
            let mut lang = None;
            let mut code_body = inner.as_str();
            if let Some((code_tag, code_len)) = parse_tag(trimmed)
                && code_tag.name == "code"
                && !code_tag.closing
            {
                let after = trimmed.get(code_len..).unwrap_or_default();
                if let Some((inner_len, _close_len)) = find_close(after, "code") {
                    code_body = after.get(..inner_len).unwrap_or_default();
                } else {
                    code_body = after;
                }
                lang = code_tag
                    .attr("class")
                    .and_then(|class| {
                        class
                            .split_whitespace()
                            .find_map(|part| part.strip_prefix("language-"))
                    })
                    .map(str::to_owned)
                    .filter(|lang| !lang.is_empty());
            }
            let text = strip_tags(code_body);
            let text = text.trim_matches('\n').to_owned();
            vec![Block::CodeBlock { lang, text }]
        }
        "ul" | "ol" => {
            let ordered = tag.name == "ol";
            let items = parse_html_list(&inner, depth);
            if items.is_empty() {
                Vec::new()
            } else {
                vec![Block::List {
                    ordered,
                    start: 1,
                    items,
                }]
            }
        }
        _ => Vec::new(),
    };
    Some(blocks)
}

fn parse_html_list(inner: &str, depth: usize) -> Vec<Vec<Block>> {
    let mut items = Vec::new();
    let mut cursor = 0;
    while cursor < inner.len() {
        let rest = inner.get(cursor..).unwrap_or_default();
        let Some(open_offset) = rest.find('<') else {
            break;
        };
        let tag_start = cursor + open_offset;
        let from_tag = inner.get(tag_start..).unwrap_or_default();
        let Some((tag, consumed)) = parse_tag(from_tag) else {
            cursor = tag_start + 1;
            continue;
        };
        if tag.name == "li" && !tag.closing {
            let after = inner.get(tag_start + consumed..).unwrap_or_default();
            if let Some((inner_len, close_len)) = find_close(after, "li") {
                let item_inner = after.get(..inner_len).unwrap_or_default();
                items.push(parse_blocks(item_inner, depth + 1));
                cursor = tag_start + consumed + inner_len + close_len;
                continue;
            }
        }
        cursor = tag_start + consumed.max(1);
    }
    items
}
