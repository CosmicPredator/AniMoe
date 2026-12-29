//! Small HTML pieces AniList markup shares between block and inline parsing:
//! entity decoding and a forgiving tag scanner.

/// Decodes the named and numeric entities AniList's renderer emits.
pub(crate) fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        let rest = input.get(index..).unwrap_or_default();
        if let Some(ch) = rest.chars().next()
            && ch == '&'
            && let Some((decoded, consumed)) = decode_entity_at(rest)
        {
            out.push_str(&decoded);
            index += consumed;
            continue;
        }
        if let Some(ch) = rest.chars().next() {
            out.push(ch);
            index += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

/// Parses one entity at the start of `input` (which begins with `&`),
/// returning the replacement text and how many bytes it consumed.
pub(crate) fn parse_entity(input: &str) -> Option<(&'static str, usize)> {
    let bytes = input.as_bytes();
    if bytes.first() != Some(&b'&') {
        return None;
    }
    let limit = input.len().min(48);
    let semicolon = input.get(..limit)?.find(';')?;
    if semicolon < 2 {
        return None;
    }
    let name = input.get(1..semicolon)?;
    if name.starts_with('#') {
        return None;
    }
    let text = match name {
        "amp" | "AMP" => "&",
        "lt" | "LT" => "<",
        "gt" | "GT" => ">",
        "quot" | "QUOT" => "\"",
        "apos" => "'",
        "nbsp" => "\u{00a0}",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "…",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "laquo" => "«",
        "raquo" => "»",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "deg" => "°",
        "middot" => "·",
        "bull" => "•",
        "lpar" => "(",
        "rpar" => ")",
        "colon" => ":",
        "sol" => "/",
        "ast" => "*",
        "num" => "#",
        "excl" => "!",
        "quest" => "?",
        "period" => ".",
        "comma" => ",",
        "tilde" => "~",
        "lowbar" => "_",
        "equals" => "=",
        "plus" => "+",
        "percnt" => "%",
        "dollar" => "$",
        "commat" => "@",
        "bsol" => "\\",
        "vert" => "|",
        "heart" => "♥",
        "star" => "☆",
        "times" => "×",
        "divide" => "÷",
        "euro" => "€",
        "pound" => "£",
        "yen" => "¥",
        _ => return None,
    };
    Some((text, semicolon + 1))
}

/// Like [`parse_entity`], but also decodes numeric entities into owned text.
pub(crate) fn decode_entity_at(input: &str) -> Option<(String, usize)> {
    if let Some(&b'#') = input.as_bytes().get(1) {
        let limit = input.len().min(24);
        let semicolon = input.get(..limit)?.find(';')?;
        let body = input.get(2..semicolon)?;
        let code = match body.strip_prefix('x').or_else(|| body.strip_prefix('X')) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => body.parse::<u32>().ok()?,
        };
        let ch = char::from_u32(code).filter(|ch| *ch != '\0')?;
        return Some((ch.to_string(), semicolon + 1));
    }
    parse_entity(input).map(|(text, consumed)| (text.to_owned(), consumed))
}

/// One scanned tag. Attribute names are lower-cased, values entity-decoded.
#[derive(Clone, Debug, Default)]
pub(crate) struct RawTag {
    pub name: String,
    pub closing: bool,
    pub self_closing: bool,
    pub attrs: Vec<(String, String)>,
}

impl RawTag {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.attr("class")
            .is_some_and(|classes| classes.split_whitespace().any(|name| name == class))
    }
}

/// Scans a tag starting at `input[0] == '<'`. Returns `None` for comments,
/// declarations, malformed tags and anything without a closing `>`.
pub(crate) fn parse_tag(input: &str) -> Option<(RawTag, usize)> {
    let bytes = input.as_bytes();
    if bytes.first() != Some(&b'<') {
        return None;
    }
    if input.starts_with("<!--") || input.starts_with("<!") || input.starts_with("<?") {
        return None;
    }
    let mut index = 1;
    let mut closing = false;
    if bytes.get(index) == Some(&b'/') {
        closing = true;
        index += 1;
    }
    let name_start = index;
    while let Some(&byte) = bytes.get(index) {
        if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' || byte == b':' {
            index += 1;
        } else {
            break;
        }
    }
    if index == name_start {
        return None;
    }
    let name = input.get(name_start..index)?.to_ascii_lowercase();
    let mut tag = RawTag {
        name,
        closing,
        self_closing: false,
        attrs: Vec::new(),
    };
    // Keep tag scanning bounded so a stray '<' in huge prose cannot cost the
    // rest of the document.
    let scan_limit = input.len().min(16_384);
    let mut done = false;
    while index < scan_limit {
        let byte = *bytes.get(index)?;
        match byte {
            b'>' => {
                index += 1;
                done = true;
                break;
            }
            b'/' => {
                if bytes.get(index + 1) == Some(&b'>') {
                    tag.self_closing = true;
                    index += 2;
                    done = true;
                    break;
                }
                index += 1;
            }
            b if b.is_ascii_whitespace() => {
                index += 1;
            }
            _ if closing => {
                return None;
            }
            _ => {
                let attr_start = index;
                while let Some(&attr_byte) = bytes.get(index) {
                    if attr_byte.is_ascii_whitespace()
                        || attr_byte == b'='
                        || attr_byte == b'>'
                        || attr_byte == b'/'
                    {
                        break;
                    }
                    index += 1;
                }
                if index == attr_start {
                    return None;
                }
                let attr_name = input.get(attr_start..index)?.to_ascii_lowercase();
                while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
                    index += 1;
                }
                let mut value = String::new();
                if bytes.get(index) == Some(&b'=') {
                    index += 1;
                    while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
                        index += 1;
                    }
                    match bytes.get(index) {
                        Some(&quote @ (b'"' | b'\'')) => {
                            index += 1;
                            let value_start = index;
                            while let Some(&value_byte) = bytes.get(index) {
                                if value_byte == quote {
                                    break;
                                }
                                if value_byte == b'<' {
                                    return None;
                                }
                                index += 1;
                            }
                            if bytes.get(index) != Some(&quote) {
                                return None;
                            }
                            value = input.get(value_start..index)?.to_owned();
                            index += 1;
                        }
                        Some(_) => {
                            let value_start = index;
                            while let Some(&value_byte) = bytes.get(index) {
                                if value_byte.is_ascii_whitespace()
                                    || value_byte == b'>'
                                    || value_byte == b'<'
                                {
                                    break;
                                }
                                index += 1;
                            }
                            value = input.get(value_start..index)?.to_owned();
                        }
                        None => return None,
                    }
                }
                tag.attrs.push((attr_name, decode_entities(value.trim())));
            }
        }
    }
    if !done {
        return None;
    }
    Some((tag, index))
}

/// Finds the closing tag matching an opening tag whose name is `name`.
///
/// `input` begins just after the opening tag. Returns `(inner_len,
/// bytes_consumed)` so the caller can slice the inner content and continue
/// after the close. Nested tags of the same name are balanced.
pub(crate) fn find_close(input: &str, name: &str) -> Option<(usize, usize)> {
    let mut depth = 1usize;
    let mut index = 0;
    while index < input.len() {
        let rest = input.get(index..)?;
        let next = rest.find('<')?;
        index += next;
        let from_tag = input.get(index..)?;
        let Some((tag, consumed)) = parse_tag(from_tag) else {
            index += 1;
            continue;
        };
        if tag.name == name {
            if tag.closing {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((index, consumed));
                }
            } else if !tag.self_closing {
                depth += 1;
            }
        }
        index += consumed;
    }
    None
}

/// Strips tags from an HTML fragment while keeping its text, decoding entities.
pub(crate) fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        let rest = input.get(index..).unwrap_or_default();
        if let Some(ch) = rest.chars().next() {
            if ch == '<' {
                if let Some((_, consumed)) = parse_tag(rest) {
                    index += consumed;
                    continue;
                }
                if rest.starts_with("<!--")
                    && let Some(end) = rest.find("-->")
                {
                    index += end + 3;
                    continue;
                }
            }
            out.push(ch);
            index += ch.len_utf8();
        } else {
            break;
        }
    }
    decode_entities(&out)
}
