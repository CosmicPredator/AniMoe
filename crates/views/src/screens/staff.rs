//! The Staff screen: one AniList staff member, opened by their AniList id.
//!
//! The screen holds no staff data of its own: everything comes through the
//! [`StaffDetails`] store (which loads `Staff(id:)` and keeps the last pages
//! on a small shelf). It mirrors only the destination it shows: the staff id
//! parsed out of it, or the raw id string that did not parse. Invalid ids
//! show an honest failure without asking the store.
//!
//! Layout: one centred, scrolling column, with the hero (square portrait,
//! name, native/preferred spelling, occupations, personal facts, favourites,
//! AniList link), the description markdown when present, the production
//! credits as poster cards with their role labels, and the voiced characters
//! as clickable rows opening the character page. Loading, failure and
//! invalid-id states stay honest.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, Global, IntoElement,
    Pixels, Render, ScrollHandle, SharedString, Window, div, px, relative,
};
use router::{Destination, MediaKind, navigate};
use state::{DetailsState, Staff, StaffDetails, StaffDetailsEvent, StaffId};
use ui::{
    ActiveTheme as _, Artwork, Badge, Button, LEADING, Label, Room, Scrollbar, Scroller, Skeleton,
    Text, Vacancy,
};

use crate::chrome::Chrome;
use crate::shared::markdown::Markdown;
use crate::shared::media_card::MediaCard;

use super::character::parts;

/// How many times the poster token the hero portrait stands.
const PORTRAIT_SHARE: f32 = 1.5;
/// How many media card skeletons the loading page lays out.
const LOADING_CARDS: usize = 3;
/// How many character credit row skeletons the loading page lays out.
const LOADING_ROWS: usize = 2;

/// The screen the shell holds, reachable by the harness through
/// [`StaffView::global`].
struct Registered(Entity<StaffView>);

impl Global for Registered {}

/// The Staff screen. The shell builds it once; the router lands on it for
/// every `Destination::Staff`.
pub struct StaffView {
    details: Entity<StaffDetails>,
    /// The destination id on screen, kept so a re-show of the same page does
    /// not restart anything.
    shown: Option<SharedString>,
    /// The id parsed out of the destination, when it is one.
    parsed: Option<StaffId>,
    /// The raw destination id when it did not parse; the page answers its own
    /// failure then and never asks the store.
    invalid: Option<SharedString>,
    bar: Entity<Scrollbar>,
    focus: FocusHandle,
}

impl Focusable for StaffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl StaffView {
    /// Builds the screen over the running app's staff details store,
    /// registering it as the crate's one staff screen.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let details = StaffDetails::global(cx);
        let me = cx.entity_id();
        let bar = cx.new(|_| Scrollbar::new(ScrollHandle::new()).watching(me));

        cx.observe(&details, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&details, |this, _, event: &StaffDetailsEvent, cx| {
            // A freshly loaded page starts at its top, every time.
            if let StaffDetailsEvent::Loaded(_) = event {
                this.bar.update(cx, |bar, _| bar.place(px(0.)));
            }
            cx.notify();
        })
        .detach();
        // The page margins the chrome publishes move the content column.
        let chrome = Chrome::entity(cx);
        cx.observe(&chrome, |_, _, cx| cx.notify()).detach();

        let view = Self {
            details,
            shown: None,
            parsed: None,
            invalid: None,
            bar,
            focus: cx.focus_handle(),
        };
        // The harness reaches the screen through this registration.
        cx.set_global(Registered(cx.entity()));
        view
    }

    /// The staff screen the shell built.
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<Registered>().0.clone()
    }

    /// The page's scrollbar, for the harness.
    pub fn scrollbar(&self) -> Entity<Scrollbar> {
        self.bar.clone()
    }

    /// Shows the page `destination` names: the raw staff id string. An id
    /// that does not parse shows the honest failure page without ever asking
    /// the store. A new destination rewinds the scroll.
    pub fn show(&mut self, destination: &Destination, cx: &mut Context<Self>) {
        let Destination::Staff(id) = destination else {
            return;
        };
        if self.shown.as_ref() == Some(id) {
            return;
        }
        self.shown = Some(id.clone());
        match id.trim().parse::<u32>() {
            Ok(raw) => {
                let id = StaffId(raw);
                self.parsed = Some(id);
                self.invalid = None;
                self.details.update(cx, |store, cx| store.show(id, cx));
                // A new page starts at its top, even when it comes from the
                // shelf and no load event follows.
                self.bar.update(cx, |bar, _| bar.place(px(0.)));
            }
            Err(_) => {
                self.parsed = None;
                self.invalid = Some(id.clone());
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------------- page

    /// The loaded staff member: one centred column through a scrolling
    /// region with the fade bands a long page reads by.
    fn page(&self, staff: &Staff, content_w: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let mut column = div()
            .flex()
            .flex_col()
            .w(content_w)
            .min_w_0()
            .py(theme.metrics.inset)
            .pb(pad * 4.)
            .gap(pad * 2.)
            .child(self.hero(staff, cx));
        if let Some(description) = description_section(staff, cx) {
            column = column.child(description);
        }
        column = column
            .child(parts::section(
                "staff-media",
                "Media credits",
                media_credits_content(staff, cx),
                cx,
            ))
            .child(parts::section(
                "staff-characters",
                "Character credits",
                character_credits_content(staff, content_w, cx),
                cx,
            ));
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                Scroller::new("staff-scroll", &self.bar)
                    .hold()
                    .fade_scrolled(theme.metrics.inset)
                    .fade_remaining(theme.metrics.inset)
                    .child(div().flex().w_full().justify_center().child(column)),
            )
            .into_any_element()
    }

    /// The hero: the square portrait beside the name, native and preferred
    /// spellings, primary occupations, the facts that are present, the
    /// favourites count and the AniList link.
    fn hero(&self, staff: &Staff, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let name = parts::staff_name(&staff.name);
        let secondary = parts::staff_secondary_name(&staff.name, &name);
        let image = parts::image_url(staff.image.large.as_deref(), staff.image.medium.as_deref());
        let portrait = theme.metrics.poster * PORTRAIT_SHARE;

        let occupations: Vec<AnyElement> = staff
            .primary_occupations
            .iter()
            .map(|occupation| occupation.trim())
            .filter(|occupation| !occupation.is_empty())
            .map(|occupation| parts::chip(occupation.to_owned(), cx))
            .collect();
        let has_occupations = !occupations.is_empty();

        let mut facts: Vec<AnyElement> = Vec::new();
        if let Some(language) = staff
            .language_v2
            .as_deref()
            .map(str::trim)
            .filter(|language| !language.is_empty())
        {
            facts.push(parts::chip(format!("Language: {language}"), cx));
        }
        if let Some(gender) = staff
            .gender
            .as_deref()
            .map(str::trim)
            .filter(|gender| !gender.is_empty())
        {
            facts.push(parts::chip(format!("Gender: {gender}"), cx));
        }
        if let Some(born) = parts::date_label(staff.date_of_birth) {
            facts.push(parts::chip(format!("Born {born}"), cx));
        }
        if let Some(died) = parts::date_label(staff.date_of_death) {
            facts.push(parts::chip(format!("Died {died}"), cx));
        }
        if let Some(age) = staff.age {
            facts.push(parts::chip(format!("Age {age}"), cx));
        }
        if let Some(active) = parts::years_active_label(&staff.years_active) {
            facts.push(parts::chip(active, cx));
        }
        if let Some(home_town) = staff
            .home_town
            .as_deref()
            .map(str::trim)
            .filter(|town| !town.is_empty())
        {
            facts.push(parts::chip(format!("From {home_town}"), cx));
        }
        if let Some(blood) = staff
            .blood_type
            .as_deref()
            .map(str::trim)
            .filter(|blood| !blood.is_empty())
        {
            facts.push(parts::chip(format!("Blood type {blood}"), cx));
        }
        let has_facts = !facts.is_empty();

        let favourites = staff.favourites.map(|count| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .min_w_0()
                .gap(pad / 2.)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(pad / 2.)
                        .text_size(theme.text(Text::Small))
                        .text_color(theme.muted_foreground)
                        .child(parts::favourite_glyph(staff.is_favourite, cx))
                        .child(parts::favourites_text(count)),
                )
                .when(staff.is_favourite, |row| {
                    row.child(Badge::text("Favourited"))
                })
        });

        let site_url = staff.site_url.trim().to_owned();
        let site = Button::new("staff-open-browser")
            .secondary()
            .icon(icons::path("icons/external-link.svg"))
            .label("Open on AniList")
            .disabled(site_url.is_empty())
            .on_click({
                let url = SharedString::from(site_url);
                move |_, _, cx| cx.open_url(&url)
            });

        let mut title_column = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .items_start()
            .gap(pad)
            .child(
                Label::new(name)
                    .heading("staff-title", 1)
                    .text_size(theme.text(Text::Display))
                    .line_height(relative(LEADING))
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0(),
            );
        if let Some(secondary) = secondary {
            title_column = title_column.child(
                div()
                    .min_w_0()
                    .text_size(theme.text(Text::Small))
                    .text_color(theme.muted_foreground)
                    .child(secondary),
            );
        }
        if has_occupations {
            title_column = title_column.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .min_w_0()
                    .gap(pad / 2.)
                    .children(occupations),
            );
        }
        if has_facts {
            title_column = title_column.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .min_w_0()
                    .gap(pad / 2.)
                    .children(facts),
            );
        }
        if let Some(favourites) = favourites {
            title_column = title_column.child(favourites);
        }
        title_column =
            title_column.child(div().flex().flex_wrap().items_center().gap(pad).child(site));

        let touch = ui::compact_app(cx);
        div()
            .flex()
            .when_else(touch, |row| row.flex_col(), |row| row.flex_row())
            .items_start()
            .w_full()
            .min_w_0()
            .gap(pad * 2.)
            .child(
                Artwork::new(image)
                    .id("staff-image")
                    .size(portrait)
                    .wide(portrait)
                    .corner_radius(theme.radius)
                    .fallback(icons::path("icons/user.svg"))
                    .flex_none(),
            )
            .child(title_column.when(touch, |col| col.w_full()))
            .into_any_element()
    }

    // -------------------------------------------------------- states

    /// The skeleton a loading page shows, shaped like the sections to come.
    fn loading_page(&self, content_w: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let poster = theme.metrics.poster;
        let portrait = poster * PORTRAIT_SHARE;
        let card_w = parts::tile_width(cx);
        let thumb = theme.metrics.control * 2.;
        let column = div()
            .flex()
            .flex_col()
            .w(content_w)
            .min_w_0()
            .py(theme.metrics.inset)
            .pb(pad * 4.)
            .gap(pad * 2.)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(pad * 2.)
                    .child(
                        Skeleton::new()
                            .w(portrait)
                            .h(portrait)
                            .rounded(theme.radius),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(pad)
                            .child(Skeleton::new().w(poster * 2.5).h(theme.text(Text::Display)))
                            .child(Skeleton::new().w(poster * 1.5).h(theme.text(Text::Small)))
                            .child(Skeleton::new().w(poster * 2.).h(theme.text(Text::Small))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(pad)
                    .child(Skeleton::new().w(poster * 1.5).h(theme.text(Text::Small)))
                    .child(Skeleton::new().w_full().h(theme.text(Text::Body)))
                    .child(Skeleton::new().w_full().h(theme.text(Text::Body)))
                    .child(Skeleton::new().w(poster * 3.).h(theme.text(Text::Body))),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(pad * 2.)
                    .children((0..LOADING_CARDS).map(|index| {
                        MediaCard::new(("staff-loading-media", index), MediaKind::Anime, "")
                            .width(card_w)
                            .loading()
                    })),
            )
            .child(
                div()
                    .grid()
                    .grid_cols(match ui::compact_app(cx) {
                        true => 1,
                        false => 2,
                    })
                    .w_full()
                    .min_w_0()
                    .gap(pad * 2.)
                    .children((0..LOADING_ROWS).map(|index| {
                        div()
                            .id(("staff-loading-character", index))
                            .flex()
                            .items_center()
                            .min_w_0()
                            .gap(pad)
                            .p(pad)
                            .rounded(theme.radius)
                            .bg(theme.muted)
                            .child(Skeleton::new().size(thumb))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(pad / 2.)
                                    .child(Skeleton::new().w(poster).h(theme.text(Text::Small)))
                                    .child(
                                        Skeleton::new().w(poster / 2.).h(theme.text(Text::Tiny)),
                                    ),
                            )
                    })),
            );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                Scroller::new("staff-scroll", &self.bar)
                    .child(div().flex().w_full().justify_center().child(column)),
            )
            .into_any_element()
    }

    /// The vacancy a failed load shows, with the reason and a retry.
    fn failure_page(&self, reason: &str, _cx: &Context<Self>) -> AnyElement {
        let details = self.details.clone();
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(
                Vacancy::new("This staff member did not load")
                    .detail(reason)
                    .icon(icons::path("icons/wifi-off.svg"))
                    .spoken("staff-failed-vacancy")
                    .action(
                        Button::new("staff-retry")
                            .secondary()
                            .label("Try again")
                            .on_click(move |_, _, cx| {
                                details.update(cx, |details, cx| details.retry(cx));
                            }),
                    ),
            )
            .into_any_element()
    }

    /// The vacancy a destination that never parsed shows: nothing was asked
    /// of the API, so there is nothing to retry.
    fn invalid_page(&self, raw: &SharedString, _cx: &Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(
                Vacancy::new("That is not an AniList staff id")
                    .detail(format!("“{raw}” does not name a staff page."))
                    .icon(icons::path("icons/info.svg"))
                    .spoken("staff-invalid-vacancy"),
            )
            .into_any_element()
    }
}

impl Render for StaffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let sides = Chrome::sides(theme.metrics.pad, window, cx);
        let content_w = parts::content_width(window, cx);

        let state = self.details.read(cx).state().cloned();
        let staff = self.parsed.and_then(|id| self.details.read(cx).staff(id));

        let body: AnyElement = if let Some(raw) = self.invalid.clone() {
            self.invalid_page(&raw, cx)
        } else if let (Some(_), Some(DetailsState::Ready)) = (self.parsed, state.as_ref()) {
            match staff {
                Some(staff) => self.page(staff.as_ref(), content_w, cx),
                None => self.failure_page("The page was not ready.", cx),
            }
        } else if let Some(DetailsState::Failed(reason)) = state.as_ref() {
            self.failure_page(reason, cx)
        } else {
            self.loading_page(content_w, cx)
        };

        div()
            .id("staff-screen")
            .role(Role::Main)
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .h_full()
            .min_h_0()
            .min_w_0()
            .text_color(theme.foreground)
            .track_focus(&self.focus)
            .pl(sides.left)
            .pr(sides.right)
            .pt(theme.metrics.pad * 1.5)
            .pb(theme.metrics.pad * 3.)
            .child(body)
    }
}

/// The description: AniList's markdown, drawn natively. Absent or empty text
/// shows no section.
fn description_section(staff: &Staff, cx: &App) -> Option<AnyElement> {
    let source = staff.description.as_deref()?;
    if source.trim().is_empty() {
        return None;
    }
    let theme = *cx.theme();
    Some(parts::section(
        "staff-description",
        "About",
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(theme.metrics.pad)
            .child(Markdown::new(format!("staff-description-{}", staff.id.get()), source).muted()),
        cx,
    ))
}

/// The production credits: one media card per credit with its staff role
/// label when the API carries one.
fn media_credits_content(staff: &Staff, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    if staff.staff_media.is_empty() {
        return parts::quiet(
            "No production credits are listed for this staff member.",
            cx,
        );
    }
    let card_w = parts::tile_width(cx);
    let tiles: Vec<AnyElement> = staff
        .staff_media
        .iter()
        .enumerate()
        .map(|(index, credit)| {
            let mut tile = div()
                .flex()
                .flex_col()
                .w(card_w)
                .min_w_0()
                .gap(pad / 2.)
                .child(parts::appearance_card(
                    ("staff-media-card", index),
                    &credit.media,
                    card_w,
                ));
            if let Some(role) = credit
                .staff_role
                .as_deref()
                .map(str::trim)
                .filter(|role| !role.is_empty())
            {
                tile = tile.child(
                    div()
                        .min_w_0()
                        .text_size(theme.text(Text::Tiny))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(SharedString::from(role.to_owned())),
                );
            }
            tile.into_any_element()
        })
        .collect();
    div()
        .flex()
        .flex_wrap()
        .w_full()
        .min_w_0()
        .gap_x(pad * 2.)
        .gap_y(pad * 2.)
        .children(tiles)
        .into_any_element()
}

/// The voiced characters: two columns of clickable rows on roomy pages, one
/// on narrow ones, each opening the character page.
fn character_credits_content(staff: &Staff, content_w: Pixels, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    if staff.character_credits.is_empty() {
        return parts::quiet("No character credits are listed for this staff member.", cx);
    }
    let thumb = theme.metrics.control * 2.;
    let rows: Vec<AnyElement> = staff
        .character_credits
        .iter()
        .enumerate()
        .map(|(index, credit)| {
            let character = &credit.character;
            let name = parts::character_name(&character.name);
            let image = parts::image_url(
                character.image.large.as_deref(),
                character.image.medium.as_deref(),
            );
            let character_id = character.id.get().to_string();
            let label = format!("Open {name}");
            div()
                .id(("staff-character", index))
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .min_w_0()
                .gap(pad)
                .p(pad)
                .rounded(theme.radius)
                .bg(theme.muted)
                .cursor_pointer()
                .hover(move |style| style.bg(theme.table_hover))
                .on_click(move |_, _, cx| {
                    navigate(
                        Destination::Character(SharedString::from(character_id.clone())),
                        cx,
                    )
                })
                .child(
                    Artwork::new(image)
                        .id(("staff-character-image", index))
                        .size(thumb)
                        .corner_radius(theme.radius)
                        .fallback(icons::path("icons/user.svg"))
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
                                .truncate()
                                .text_size(theme.text(Text::Small))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child(name),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.text(Text::Tiny))
                                .text_color(theme.muted_foreground)
                                .child(parts::role_label(credit.character_role)),
                        ),
                )
                .into_any_element()
        })
        .collect();
    let columns: u16 = match Room::of(content_w).fits(Room::Roomy) {
        true => 2,
        false => 1,
    };
    div()
        .grid()
        .grid_cols(columns)
        .w_full()
        .min_w_0()
        .gap(pad * 2.)
        .children(rows)
        .into_any_element()
}
