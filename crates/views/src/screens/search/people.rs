//! The people result cards shared by the Search screen's All/Characters/Staff/Users
//! scopes and the Explore screen's in-page search: compact tiles for characters,
//! staff members and users. Each card is the media card's frame at a square image
//! size (the poster metric wide), with the name over an optional subtitle and an
//! optional favourites line, and opens its own destination on click.
//!
//! The cards are `RenderOnce` components like [`MediaCard`](crate::shared::media_card::MediaCard),
//! so the grids that hold them only need `&App` and the cards read the theme and
//! window animation state when they render.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Div, ElementId, IntoElement, Pixels, RenderOnce, SharedString, Stateful,
    Window, div, relative, svg,
};
use router::{Destination, navigate};
use state::{CharacterName, CharacterSummary, StaffName, StaffSummary, UserSummary};
use ui::{
    ActiveTheme as _, Artwork, Avatar, Badge, Glowing as _, PRESS_SCALE_CARD, Pressing as _,
    Skeleton, Text, tabular,
};

/// The title's line height, as a share of its text size, matching the media card.
const TITLE_LEADING: f32 = 1.25;
/// The glyphs that stand in when a person has no picture.
const PERSON_FALLBACK: &str = "icons/user-round.svg";

// ---------------------------------------------------------------------------
// Shared card pieces
// ---------------------------------------------------------------------------

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// The name a character card leads with: the viewer's preferred form, then the
/// full name, the native name, and finally the first alternative.
fn character_name(name: &CharacterName) -> String {
    non_empty(name.user_preferred.as_deref())
        .or_else(|| non_empty(name.full.as_deref()))
        .or_else(|| non_empty(name.native.as_deref()))
        .or_else(|| {
            name.alternative
                .iter()
                .map(String::as_str)
                .find_map(|alternative| non_empty(Some(alternative)))
        })
        .unwrap_or("Unknown character")
        .to_owned()
}

/// The character's second line: the native name when it differs from the one
/// shown, else the first distinct alternative.
fn character_subtitle(name: &CharacterName, primary: &str) -> Option<String> {
    if let Some(native) = non_empty(name.native.as_deref()).filter(|native| *native != primary) {
        return Some(native.to_owned());
    }
    name.alternative
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .find(|alternative| !alternative.is_empty() && *alternative != primary)
        .map(str::to_owned)
}

/// The name a staff card leads with: preferred, full, then native.
fn staff_name(name: &StaffName) -> String {
    non_empty(name.user_preferred.as_deref())
        .or_else(|| non_empty(name.full.as_deref()))
        .or_else(|| non_empty(name.native.as_deref()))
        .unwrap_or("Unknown staff member")
        .to_owned()
}

/// The staff card's subtitle: the first two primary occupations joined, or the
/// language when no occupation is listed.
fn staff_subtitle(staff: &StaffSummary) -> Option<String> {
    let occupations: Vec<&str> = staff
        .primary_occupations
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|occupation| !occupation.is_empty())
        .take(2)
        .collect();
    if !occupations.is_empty() {
        return Some(occupations.join(" · "));
    }
    non_empty(staff.language_v2.as_deref()).map(str::to_owned)
}

/// The user's display name, falling back to a generic label for an unnamed result.
fn user_name(user: &UserSummary) -> String {
    non_empty(Some(user.name.as_str()))
        .unwrap_or("Unknown user")
        .to_owned()
}

/// The card's frame: clickable, glowing on hover and pressing in place, like a
/// media card. The caller appends the image and text block.
fn frame(
    id: ElementId,
    width: Pixels,
    name: SharedString,
    about: String,
    destination: Destination,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let theme = *cx.theme();
    div()
        .id(id.clone())
        .relative()
        .role(Role::Button)
        .aria_label(name)
        .when(!about.is_empty(), |card| card.aria_description(about))
        .group("people-card")
        .w(width)
        .flex()
        .flex_col()
        .flex_none()
        .rounded(theme.radius)
        .glow(theme.table_hover, window, cx)
        .cursor_pointer()
        .on_click(move |_, _, cx| navigate(destination.clone(), cx))
        .pressing(&id, PRESS_SCALE_CARD, window, cx)
}

/// The card's text block: the name, the quiet secondary lines under it, and
/// an optional trailing row (the favourites count or a follow badge).
fn text_block(
    name: SharedString,
    secondary: Vec<SharedString>,
    trailing: Option<AnyElement>,
    cx: &App,
) -> Div {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .px(pad / 2.)
        .py(pad / 3.)
        .gap(pad / 4.)
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(theme.text(Text::Small))
                .line_height(relative(TITLE_LEADING))
                .text_color(theme.foreground)
                .child(name),
        )
        .children(secondary.into_iter().map(|line| {
            div()
                .min_w_0()
                .truncate()
                .text_size(theme.text(Text::Tiny))
                .line_height(relative(TITLE_LEADING))
                .text_color(theme.muted_foreground)
                .child(line)
        }))
        .when_some(trailing, |block, trailing| block.child(trailing))
}

/// A square artwork frame at the card's inner width, with the poster-metric
/// rounding and the person fallback glyph.
fn image_slot(id: &ElementId, url: Option<String>, width: Pixels, cx: &App) -> Div {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let side = width - pad;
    div().w_full().px(pad / 2.).pt(pad / 2.).child(
        Artwork::new(url)
            .id((id.clone(), "artwork"))
            .size(side)
            .w_full()
            .h(side)
            .corner_radius(theme.radius)
            .fallback(icons::path(PERSON_FALLBACK)),
    )
}

/// The quiet favourites line with the heart glyph, when AniList counted any.
fn favourites_line(count: Option<u32>, cx: &App) -> Option<AnyElement> {
    let count = count?;
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    Some(
        div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(pad / 4.)
            .text_size(theme.text(Text::Tiny))
            .line_height(relative(TITLE_LEADING))
            .text_color(theme.muted_foreground)
            .font_features(tabular())
            .child(
                svg()
                    .path(icons::path("icons/heart.svg"))
                    .size(theme.text(Text::Tiny))
                    .flex_none()
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(format!("{count} favourites")),
            )
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// Cards
// ---------------------------------------------------------------------------

/// A character result: square portrait, preferred name, native/alternative
/// subtitle and favourites count. Opens the character page.
#[derive(IntoElement)]
pub(crate) struct CharacterCard {
    id: ElementId,
    character: CharacterSummary,
    width: Pixels,
}

impl CharacterCard {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        character: &CharacterSummary,
        width: Pixels,
    ) -> Self {
        Self {
            id: id.into(),
            character: character.clone(),
            width,
        }
    }
}

impl RenderOnce for CharacterCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let name = character_name(&self.character.name);
        let subtitle = character_subtitle(&self.character.name, &name);
        let mut about = Vec::new();
        if let Some(native) = non_empty(self.character.name.native.as_deref())
            && native != name
        {
            about.push(native.to_owned());
        }
        if let Some(subtitle) = subtitle.as_deref() {
            about.push(subtitle.to_owned());
        }
        if let Some(count) = self.character.favourites {
            about.push(format!("{count} favourites"));
        }
        let image = self
            .character
            .image
            .large
            .clone()
            .or_else(|| self.character.image.medium.clone());
        let destination = Destination::Character(self.character.id.get().to_string().into());
        let id = self.id.clone();
        let trailing = favourites_line(self.character.favourites, cx);
        let block = text_block(
            name.clone().into(),
            subtitle.into_iter().map(SharedString::from).collect(),
            trailing,
            cx,
        );
        frame(
            id.clone(),
            self.width,
            name.into(),
            about.join(", "),
            destination,
            window,
            cx,
        )
        .child(image_slot(&id, image, self.width, cx))
        .child(block)
    }
}

/// A staff result: square portrait, preferred name, primary occupations (or
/// language) subtitle, native name when distinct and favourites count. Opens
/// the staff page.
#[derive(IntoElement)]
pub(crate) struct StaffCard {
    id: ElementId,
    staff: StaffSummary,
    width: Pixels,
}

impl StaffCard {
    pub(crate) fn new(id: impl Into<ElementId>, staff: &StaffSummary, width: Pixels) -> Self {
        Self {
            id: id.into(),
            staff: staff.clone(),
            width,
        }
    }
}

impl RenderOnce for StaffCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let name = staff_name(&self.staff.name);
        let subtitle = staff_subtitle(&self.staff);
        let mut about = Vec::new();
        if let Some(native) = non_empty(self.staff.name.native.as_deref())
            && native != name
        {
            about.push(native.to_owned());
        }
        if let Some(subtitle) = subtitle.as_deref() {
            about.push(subtitle.to_owned());
        }
        if let Some(count) = self.staff.favourites {
            about.push(format!("{count} favourites"));
        }
        let image = self
            .staff
            .image
            .large
            .clone()
            .or_else(|| self.staff.image.medium.clone());
        let destination = Destination::Staff(self.staff.id.get().to_string().into());
        let id = self.id.clone();
        let trailing = favourites_line(self.staff.favourites, cx);
        let mut secondary: Vec<SharedString> =
            subtitle.into_iter().map(SharedString::from).collect();
        if let Some(native) = non_empty(self.staff.name.native.as_deref())
            && native != name
        {
            secondary.push(SharedString::from(native.to_owned()));
        }
        let block = text_block(name.clone().into(), secondary, trailing, cx);
        frame(
            id.clone(),
            self.width,
            name.into(),
            about.join(", "),
            destination,
            window,
            cx,
        )
        .child(image_slot(&id, image, self.width, cx))
        .child(block)
    }
}

/// A user result: a square banner panel (or muted ground) with the round
/// avatar over it, the name, its `@name` handle, and a Following badge when
/// the viewer follows them. Opens the user's profile page.
#[derive(IntoElement)]
pub(crate) struct UserCard {
    id: ElementId,
    user: UserSummary,
    width: Pixels,
}

impl UserCard {
    pub(crate) fn new(id: impl Into<ElementId>, user: &UserSummary, width: Pixels) -> Self {
        Self {
            id: id.into(),
            user: user.clone(),
            width,
        }
    }
}

impl RenderOnce for UserCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let side = self.width - pad;
        let name = user_name(&self.user);
        let avatar = self
            .user
            .avatar
            .large
            .clone()
            .or_else(|| self.user.avatar.medium.clone());
        let banner = self
            .user
            .banner_image
            .clone()
            .filter(|banner| !banner.is_empty());
        let handle = non_empty(Some(self.user.name.as_str()))
            .map(|raw| SharedString::from(format!("@{}", raw.trim_start_matches('@'))));
        let following = self.user.is_following == Some(true);
        let about = match handle.as_deref() {
            Some(handle) if following => format!("{handle}, Following"),
            Some(handle) => handle.to_owned(),
            None if following => "Following".to_owned(),
            None => String::new(),
        };
        let destination = Destination::Profile(self.user.name.clone().into());
        let id = self.id.clone();
        let avatar_size = theme.metrics.control * 2.;
        let banner_node: AnyElement = match banner {
            Some(banner) => Artwork::new(Some(banner))
                .id((id.clone(), "banner"))
                .wide(side)
                .w_full()
                .h_full()
                .corner_radius(theme.radius)
                .into_any_element(),
            None => div()
                .size_full()
                .rounded(theme.radius)
                .bg(theme.muted)
                .into_any_element(),
        };
        let header = div().w_full().px(pad / 2.).pt(pad / 2.).child(
            div()
                .relative()
                .w_full()
                .h(side)
                .rounded(theme.radius)
                .overflow_hidden()
                .child(banner_node)
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div().p(pad / 4.).rounded_full().bg(theme.background).child(
                                Avatar::new(avatar)
                                    .size(avatar_size)
                                    .fallback(icons::path(PERSON_FALLBACK)),
                            ),
                        ),
                ),
        );
        let trailing = following.then(|| {
            div()
                .flex()
                .items_center()
                .min_w_0()
                .child(Badge::text("Following"))
                .into_any_element()
        });
        let block = text_block(
            name.clone().into(),
            handle.into_iter().collect(),
            trailing,
            cx,
        );
        frame(id, self.width, name.into(), about, destination, window, cx)
            .child(header)
            .child(block)
    }
}

// ---------------------------------------------------------------------------
// Grids and skeletons
// ---------------------------------------------------------------------------

/// The shared responsive wrap: poster-wide tiles with the media grid's gutters.
fn grid_frame(cx: &App) -> Div {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_wrap()
        .w_full()
        .gap_x(theme.metrics.pad * 2.)
        .gap_y(theme.metrics.pad)
}

/// A character results grid: one card per summary, indexed under `prefix`.
pub(crate) fn character_grid(
    items: &[CharacterSummary],
    prefix: &'static str,
    poster: Pixels,
    cx: &App,
) -> AnyElement {
    grid_frame(cx)
        .children(items.iter().enumerate().map(|(index, character)| {
            CharacterCard::new((prefix, index), character, poster).into_any_element()
        }))
        .into_any_element()
}

/// A staff results grid: one card per summary, indexed under `prefix`.
pub(crate) fn staff_grid(
    items: &[StaffSummary],
    prefix: &'static str,
    poster: Pixels,
    cx: &App,
) -> AnyElement {
    grid_frame(cx)
        .children(items.iter().enumerate().map(|(index, staff)| {
            StaffCard::new((prefix, index), staff, poster).into_any_element()
        }))
        .into_any_element()
}

/// A user results grid: one card per summary, indexed under `prefix`.
pub(crate) fn user_grid(
    items: &[UserSummary],
    prefix: &'static str,
    poster: Pixels,
    cx: &App,
) -> AnyElement {
    grid_frame(cx)
        .children(
            items.iter().enumerate().map(|(index, user)| {
                UserCard::new((prefix, index), user, poster).into_any_element()
            }),
        )
        .into_any_element()
}

/// One people-shaped skeleton tile: the square artwork placeholder over the
/// title and detail lines.
pub(crate) fn skeleton_card(id: impl Into<ElementId>, width: Pixels, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let side = width - pad;
    let id = id.into();
    div()
        .id(id)
        .w(width)
        .flex()
        .flex_col()
        .flex_none()
        .child(
            div()
                .w_full()
                .px(pad / 2.)
                .pt(pad / 2.)
                .child(Skeleton::new().w_full().h(side)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .px(pad / 2.)
                .py(pad / 3.)
                .gap(pad / 4.)
                .child(
                    Skeleton::new()
                        .w_full()
                        .h(theme.text(Text::Small) * TITLE_LEADING),
                )
                .child(Skeleton::new().w_full().h(theme.text(Text::Tiny))),
        )
        .into_any_element()
}

/// A loading grid of people-shaped skeleton tiles.
pub(crate) fn skeleton_grid(
    prefix: &'static str,
    count: usize,
    poster: Pixels,
    cx: &App,
) -> AnyElement {
    grid_frame(cx)
        .children((0..count).map(|index| skeleton_card((prefix, index), poster, cx)))
        .into_any_element()
}
