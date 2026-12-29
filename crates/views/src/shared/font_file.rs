//! Reads the family name out of an OpenType/TrueType font file's `name`
//! table, so a font picked in Settings can be selected by the family GPUI
//! registers it under without a new dependency. Handles single-face TTFs,
//! CFF OpenType files and the first face of a font collection.

/// The preferred `name` table ids: typographic family first, then family.
const TYPOGRAPHIC_FAMILY: u16 = 16;
const FAMILY: u16 = 1;
/// The Windows Unicode BMP platform and its English (United States) language.
const PLATFORM_WINDOWS: u16 = 3;
const PLATFORM_UNICODE: u16 = 0;
const LANGUAGE_ENGLISH_US: u16 = 0x0409;

/// The family name the font file declares, or `None` when the file is not a
/// font this reader understands or the family record is missing.
pub(crate) fn family_name(bytes: &[u8]) -> Option<String> {
    let table = name_table(bytes)?;
    let count = u16_at(table, 2)? as usize;
    let strings = u16_at(table, 4)? as usize;
    let mut best: Option<(u8, String)> = None;

    for index in 0..count {
        let record = 6 + index * 12;
        let platform = u16_at(table, record)?;
        let language = u16_at(table, record + 4)?;
        let name_id = u16_at(table, record + 6)?;
        if name_id != TYPOGRAPHIC_FAMILY && name_id != FAMILY {
            continue;
        }
        let length = u16_at(table, record + 8)? as usize;
        let offset = strings.checked_add(u16_at(table, record + 10)? as usize)?;
        let raw = table.get(offset..offset.checked_add(length)?)?;
        let decoded = match platform {
            PLATFORM_WINDOWS | PLATFORM_UNICODE => decode_utf16be(raw),
            _ => Some(decode_latin(raw)),
        };
        let Some(decoded) = decoded else {
            continue;
        };
        let decoded = decoded
            .trim_matches(|c: char| c == '\0' || c.is_whitespace())
            .to_owned();
        if decoded.is_empty() {
            continue;
        }
        let typographic = name_id == TYPOGRAPHIC_FAMILY;
        let windows = platform == PLATFORM_WINDOWS;
        let english = language == LANGUAGE_ENGLISH_US;
        let score = match (typographic, windows, english) {
            (true, true, true) => 7,
            (true, true, false) => 6,
            (true, false, _) => 5,
            (false, true, true) => 4,
            (false, true, false) => 3,
            (false, false, _) => 2,
        };
        if best.as_ref().is_none_or(|(top, _)| score > *top) {
            best = Some((score, decoded));
        }
    }

    best.map(|(_, family)| family)
}

/// The bytes of the `name` table of the first face in `bytes`.
fn name_table(bytes: &[u8]) -> Option<&[u8]> {
    let base = match bytes.get(..4) {
        Some(b"ttcf") => u32_at(bytes, 12)? as usize,
        _ => 0,
    };
    let count = u16_at(bytes, base + 4)? as usize;
    for index in 0..count {
        let record = base.checked_add(12)?.checked_add(index.checked_mul(16)?)?;
        if bytes.get(record..record.checked_add(4)?)? != b"name" {
            continue;
        }
        let offset = u32_at(bytes, record + 8)? as usize;
        let length = u32_at(bytes, record + 12)? as usize;
        return bytes.get(offset..offset.checked_add(length)?);
    }
    None
}

fn decode_utf16be(raw: &[u8]) -> Option<String> {
    let (pairs, _) = raw.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
    let decoded: String = char::decode_utf16(units).filter_map(Result::ok).collect();
    (!decoded.is_empty()).then_some(decoded)
}

fn decode_latin(raw: &[u8]) -> String {
    raw.iter().map(|byte| char::from(*byte)).collect()
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let pair = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes([pair[0], pair[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let quad = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([quad[0], quad[1], quad[2], quad[3]]))
}
