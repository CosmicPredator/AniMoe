//! Pieces the Character and Staff pages share: the section frame, pills,
//! names, fuzzy dates, favourites counts and the voice-actor link.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{AnyElement, App, FontWeight, IntoElement, Pixels, SharedString, Window, div, svg};
use router::{Destination, MediaKind, navigate};
use state::{CharacterName, CharacterRole, FuzzyDate, Media, StaffName, StaffSummary};
use ui::{ActiveTheme as _, Avatar, Label, Text};

use crate::chrome::Chrome;
use crate::screens::library_filter::format_label;
use crate::shared::media_card::MediaCard;

/// The share of the poster token one appearance card takes.
const CARD_TILE: f32 = 1.15;

/// The width the page's content column takes, the same arithmetic the media
/// page runs.
pub(crate) fn content_width(window: &mut Window, cx: &App) -> Pixels {
    let theme = *cx.theme();
    let sides = Chrome::sides(theme.metrics.pad, window, cx);
    (Chrome::page(window, cx) - sides.left - sides.right).max(theme.metrics.poster * 2.)
}

/// The width of one appearance or credit card: a share of the poster token so
/// every tile scales with the interface.
pub(crate) fn tile_width(cx: &App) -> Pixels {
    cx.theme().metrics.poster * CARD_TILE
}

/// A section heading over `content`, with the heading's id reachable to
/// assistive tech.
pub(crate) fn section(
    id: &'static str,
    title: &'static str,
    content: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap(theme.metrics.pad)
        .child(Label::new(title).title().heading(id, 2))
        .child(content)
        .into_any_element()
}

/// A quiet line, for a section with nothing to show.
pub(crate) fn quiet(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .min_w_0()
        .text_size(theme.text(Text::Small))
        .text_color(theme.muted_foreground)
        .child(text.into())
        .into_any_element()
}

/// One muted pill, shared by the hero's facts and primary occupations.
pub(crate) fn chip(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(theme.metrics.control_small)
        .px(theme.metrics.pad / 2.)
        .rounded(theme.radius)
        .bg(theme.muted)
        .text_size(theme.text(Text::Tiny))
        .text_color(theme.muted_foreground)
        .child(text.into())
        .into_any_element()
}

/// The first non-empty candidate name.
fn first_name<'a>(candidates: impl IntoIterator<Item = Option<&'a str>>) -> Option<&'a str> {
    candidates
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|name| !name.is_empty())
}

/// The character's display name, full first.
pub(crate) fn character_name(name: &CharacterName) -> String {
    first_name([
        name.full.as_deref(),
        name.user_preferred.as_deref(),
        name.native.as_deref(),
    ])
    .unwrap_or("Unknown")
    .to_owned()
}

/// The character's native name when it adds something beyond the display name.
pub(crate) fn native_character_name(name: &CharacterName, primary: &str) -> Option<SharedString> {
    name.native
        .as_deref()
        .map(str::trim)
        .filter(|native| !native.is_empty() && *native != primary)
        .map(SharedString::from)
}

/// The character's alternative names, without the primary or native spellings.
pub(crate) fn alternative_names(name: &CharacterName, primary: &str) -> Vec<SharedString> {
    let mut seen: Vec<String> = vec![primary.to_owned()];
    if let Some(native) = name.native.as_deref().map(str::trim)
        && !native.is_empty()
        && !seen.iter().any(|name| name == native)
    {
        seen.push(native.to_owned());
    }
    let mut out = Vec::new();
    for alternative in &name.alternative {
        let alternative = alternative.trim();
        if alternative.is_empty() || seen.iter().any(|name| name == alternative) {
            continue;
        }
        seen.push(alternative.to_owned());
        out.push(SharedString::from(alternative));
    }
    out
}

/// The staff member's display name, full first.
pub(crate) fn staff_name(name: &StaffName) -> String {
    first_name([
        name.full.as_deref(),
        name.user_preferred.as_deref(),
        name.native.as_deref(),
    ])
    .unwrap_or("Unknown")
    .to_owned()
}

/// The staff member's native and preferred spellings when they add something
/// beyond the display name.
pub(crate) fn staff_secondary_name(name: &StaffName, primary: &str) -> Option<SharedString> {
    let mut parts: Vec<&str> = Vec::new();
    for candidate in [name.native.as_deref(), name.user_preferred.as_deref()] {
        let Some(candidate) = candidate.map(str::trim).filter(|name| !name.is_empty()) else {
            continue;
        };
        if candidate != primary && !parts.contains(&candidate) {
            parts.push(candidate);
        }
    }
    (!parts.is_empty()).then(|| SharedString::from(parts.join(" · ")))
}

/// A fuzzy date as people write it: "Jan 1, 1990", "Jan 1", "1990". `None`
/// when no part of the date is known.
pub(crate) fn date_label(date: Option<FuzzyDate>) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let date = date?;
    let year = date.year.filter(|year| *year > 0);
    let month = date.month.filter(|month| (1..=12).contains(month));
    let day = date.day.filter(|day| (1..=31).contains(day));
    let month_day = match (month, day) {
        (Some(month), Some(day)) => Some(format!("{} {day}", MONTHS[(month - 1) as usize])),
        (Some(month), None) => Some(MONTHS[(month - 1) as usize].to_owned()),
        (None, Some(day)) => Some(format!("{day}")),
        (None, None) => None,
    };
    match (month_day, year) {
        (Some(text), Some(year)) => Some(format!("{text}, {year}")),
        (Some(text), None) => Some(text),
        (None, Some(year)) => Some(year.to_string()),
        (None, None) => None,
    }
}

/// The years a staff member has been active: `[start, end]`, the end absent
/// while they are still active.
pub(crate) fn years_active_label(years: &[i32]) -> Option<String> {
    let start = *years.first().filter(|year| **year > 0)?;
    match years.get(1).filter(|year| **year > 0) {
        Some(end) => Some(format!("Active {start}–{end}")),
        None => Some(format!("Active {start}–present")),
    }
}

/// Groups a number with thousands separators, so "32000" reads as a count.
pub(crate) fn thousands(value: u32) -> String {
    let digits = value.to_string();
    let mut said = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            said.push(',');
        }
        said.push(digit);
    }
    said
}

/// The favourites count in words.
pub(crate) fn favourites_text(count: u32) -> String {
    let noun = match count {
        1 => "favourite",
        _ => "favourites",
    };
    format!("{} {noun}", thousands(count))
}

/// The role a character credit names.
pub(crate) fn role_label(role: CharacterRole) -> &'static str {
    match role {
        CharacterRole::Main => "Main",
        CharacterRole::Supporting => "Supporting",
        CharacterRole::Background => "Background",
        CharacterRole::Unknown => "Character",
    }
}

/// The view kind a wire kind stands for.
pub(crate) fn view_kind(kind: state::MediaKind) -> MediaKind {
    match kind {
        state::MediaKind::Anime => MediaKind::Anime,
        state::MediaKind::Manga => MediaKind::Manga,
    }
}

/// The cover address of a media, best non-empty size first.
pub(crate) fn cover_url(media: &Media) -> Option<SharedString> {
    let cover = &media.cover_image;
    first_image([
        cover.extra_large.as_deref(),
        cover.large.as_deref(),
        cover.medium.as_deref(),
    ])
}

/// The first non-empty image address out of the size variants.
pub(crate) fn image_url(large: Option<&str>, medium: Option<&str>) -> Option<SharedString> {
    first_image([large, medium])
}

/// The first non-empty candidate URL.
fn first_image<'a>(candidates: impl IntoIterator<Item = Option<&'a str>>) -> Option<SharedString> {
    candidates
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|url| !url.is_empty())
        .map(SharedString::from)
}

/// One media card's eyebrow: its release format and length.
pub(crate) fn media_eyebrow(media: &Media) -> SharedString {
    let mut eyebrow = format_label(media.format).to_string();
    let length = match view_kind(media.kind) {
        MediaKind::Anime => media.episodes.map(|count| format!("{count} episodes")),
        MediaKind::Manga => media
            .chapters
            .map(|count| format!("{count} chapters"))
            .or_else(|| media.volumes.map(|count| format!("{count} volumes"))),
    };
    if let Some(length) = length {
        eyebrow.push_str(" · ");
        eyebrow.push_str(&length);
    }
    SharedString::from(eyebrow)
}

/// A media appearance or production credit card opening the media page.
pub(crate) fn appearance_card(
    id: (&'static str, usize),
    media: &Media,
    width: Pixels,
) -> AnyElement {
    let kind = view_kind(media.kind);
    let media_id = media.id.get().to_string();
    MediaCard::new(id, kind, media.display_title().unwrap_or("Unknown"))
        .width(width)
        .cover(cover_url(media))
        .eyebrow(media_eyebrow(media))
        .on_open(move |_, _, cx| {
            navigate(
                Destination::Media(kind, SharedString::from(media_id.clone())),
                cx,
            )
        })
        .into_any_element()
}

/// One clickable voice actor in a character's cast list, opening the staff
/// page.
pub(crate) fn voice_actor_link(id: SharedString, actor: &StaffSummary, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let name = staff_name(&actor.name);
    let image = image_url(actor.image.large.as_deref(), actor.image.medium.as_deref());
    let staff_id = actor.id.get().to_string();
    let label = format!("Open {name}");
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .items_center()
        .min_w_0()
        .max_w_full()
        .gap(pad / 2.)
        .rounded(theme.radius)
        .px(pad / 2.)
        .py(pad / 4.)
        .cursor_pointer()
        .hover(move |style| style.bg(theme.table_hover))
        .on_click(move |_, _, cx| {
            navigate(Destination::Staff(SharedString::from(staff_id.clone())), cx)
        })
        .child(
            Avatar::new(image)
                .size(theme.metrics.control_small)
                .fallback(icons::path("icons/user.svg")),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(theme.text(Text::Tiny))
                .text_color(theme.foreground)
                .child(name),
        )
        .into_any_element()
}

/// One language's voice-actor list under an appearance card.
pub(crate) fn voice_actor_group(
    label: &'static str,
    id_prefix: &str,
    actors: &[StaffSummary],
    cx: &App,
) -> Option<AnyElement> {
    if actors.is_empty() {
        return None;
    }
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let links = actors
        .iter()
        .enumerate()
        .map(|(index, actor)| {
            let id = SharedString::from(format!("{id_prefix}-{label}-{index}"));
            voice_actor_link(id, actor, cx)
        })
        .collect::<Vec<AnyElement>>();
    Some(
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(pad / 4.)
            .child(
                div()
                    .text_size(theme.text(Text::Tiny))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(pad / 4.)
                    .children(links),
            )
            .into_any_element(),
    )
}

/// The heart icon a favourites readout uses: filled when the viewer has
/// favourited the person.
pub(crate) fn favourite_glyph(favourited: bool, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    svg()
        .path(icons::path(match favourited {
            true => "icons/heart-filled.svg",
            false => "icons/heart.svg",
        }))
        .size(theme.text(Text::Small))
        .flex_none()
        .text_color(match favourited {
            true => theme.primary,
            false => theme.muted_foreground,
        })
        .into_any_element()
}
