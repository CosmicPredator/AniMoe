//! The Character screen: one AniList character, opened by its AniList id.
//!
//! The screen holds no character data of its own: everything comes through
//! the [`CharacterDetails`] store (which loads `Character(id:)` and keeps the
//! last pages on a small shelf). It mirrors only the destination it shows:
//! the character id parsed out of it, or the raw id string that did not
//! parse. Invalid ids show an honest failure without asking the store.
//!
//! Layout: one centred, scrolling column, with the hero (square portrait,
//! name, native/alternative names, facts, favourites, AniList link), the
//! description markdown when present, and the media appearances as poster
//! cards with their role and Japanese/English voice actors (each opening the
//! staff page). Loading, failure and invalid-id states stay honest.

pub(crate) mod parts;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, Global, IntoElement,
    Pixels, Render, ScrollHandle, SharedString, Window, div, px, relative,
};
use router::{Destination, MediaKind};
use state::{Character, CharacterDetails, CharacterDetailsEvent, CharacterId, DetailsState};
use ui::{
    ActiveTheme as _, Artwork, Badge, Button, LEADING, Label, Scrollbar, Scroller, Skeleton, Text,
    Vacancy,
};

use crate::chrome::Chrome;
use crate::shared::markdown::Markdown;
use crate::shared::media_card::MediaCard;

/// How many times the poster token the hero portrait stands.
const PORTRAIT_SHARE: f32 = 1.5;
/// How many appearance cards the loading skeleton lays out.
const LOADING_CARDS: usize = 3;

/// The screen the shell holds, reachable by the harness through
/// [`CharacterView::global`].
struct Registered(Entity<CharacterView>);

impl Global for Registered {}

/// The Character screen. The shell builds it once; the router lands on it for
/// every `Destination::Character`.
pub struct CharacterView {
    details: Entity<CharacterDetails>,
    /// The destination id on screen, kept so a re-show of the same page does
    /// not restart anything.
    shown: Option<SharedString>,
    /// The id parsed out of the destination, when it is one.
    parsed: Option<CharacterId>,
    /// The raw destination id when it did not parse; the page answers its own
    /// failure then and never asks the store.
    invalid: Option<SharedString>,
    bar: Entity<Scrollbar>,
    focus: FocusHandle,
}

impl Focusable for CharacterView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl CharacterView {
    /// Builds the screen over the running app's character details store,
    /// registering it as the crate's one character screen.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let details = CharacterDetails::global(cx);
        let me = cx.entity_id();
        let bar = cx.new(|_| Scrollbar::new(ScrollHandle::new()).watching(me));

        cx.observe(&details, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&details, |this, _, event: &CharacterDetailsEvent, cx| {
            // A freshly loaded page starts at its top, every time.
            if let CharacterDetailsEvent::Loaded(_) = event {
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

    /// The character screen the shell built.
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<Registered>().0.clone()
    }

    /// The page's scrollbar, for the harness.
    pub fn scrollbar(&self) -> Entity<Scrollbar> {
        self.bar.clone()
    }

    /// Shows the page `destination` names: the raw character id string. An id
    /// that does not parse shows the honest failure page without ever asking
    /// the store. A new destination rewinds the scroll.
    pub fn show(&mut self, destination: &Destination, cx: &mut Context<Self>) {
        let Destination::Character(id) = destination else {
            return;
        };
        if self.shown.as_ref() == Some(id) {
            return;
        }
        self.shown = Some(id.clone());
        match id.trim().parse::<u32>() {
            Ok(raw) => {
                let id = CharacterId(raw);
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

    /// The loaded character: one centred column through a scrolling region
    /// with the fade bands a long page reads by.
    fn page(&self, character: &Character, content_w: Pixels, cx: &Context<Self>) -> AnyElement {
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
            .child(self.hero(character, cx));
        if let Some(description) = description_section(character, cx) {
            column = column.child(description);
        }
        column = column.child(parts::section(
            "character-appearances",
            "Appearances",
            appearances_content(character, cx),
            cx,
        ));
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                Scroller::new("character-scroll", &self.bar)
                    .hold()
                    .fade_scrolled(theme.metrics.inset)
                    .fade_remaining(theme.metrics.inset)
                    .child(div().flex().w_full().justify_center().child(column)),
            )
            .into_any_element()
    }

    /// The hero: the square portrait beside the name, native and alternative
    /// spellings, the facts that are present, the favourites count and the
    /// AniList link.
    fn hero(&self, character: &Character, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let name = parts::character_name(&character.name);
        let native = parts::native_character_name(&character.name, &name);
        let alternatives = parts::alternative_names(&character.name, &name);
        let has_alternatives = !alternatives.is_empty();
        let image = parts::image_url(
            character.image.large.as_deref(),
            character.image.medium.as_deref(),
        );
        let portrait = theme.metrics.poster * PORTRAIT_SHARE;

        let mut facts: Vec<AnyElement> = Vec::new();
        if let Some(gender) = character
            .gender
            .as_deref()
            .map(str::trim)
            .filter(|gender| !gender.is_empty())
        {
            facts.push(parts::chip(format!("Gender: {gender}"), cx));
        }
        if let Some(born) = parts::date_label(character.date_of_birth) {
            facts.push(parts::chip(format!("Born {born}"), cx));
        }
        if let Some(age) = character
            .age
            .as_deref()
            .map(str::trim)
            .filter(|age| !age.is_empty())
        {
            facts.push(parts::chip(format!("Age {age}"), cx));
        }
        if let Some(blood) = character
            .blood_type
            .as_deref()
            .map(str::trim)
            .filter(|blood| !blood.is_empty())
        {
            facts.push(parts::chip(format!("Blood type {blood}"), cx));
        }
        let has_facts = !facts.is_empty();

        let favourites = character.favourites.map(|count| {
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
                        .child(parts::favourite_glyph(character.is_favourite, cx))
                        .child(parts::favourites_text(count)),
                )
                .when(character.is_favourite, |row| {
                    row.child(Badge::text("Favourited"))
                })
        });

        let site_url = character.site_url.trim().to_owned();
        let site = Button::new("character-open-browser")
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
                    .heading("character-title", 1)
                    .text_size(theme.text(Text::Display))
                    .line_height(relative(LEADING))
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0(),
            );
        if let Some(native) = native {
            title_column = title_column.child(
                div()
                    .min_w_0()
                    .text_size(theme.text(Text::Small))
                    .text_color(theme.muted_foreground)
                    .child(native),
            );
        }
        if has_alternatives {
            title_column = title_column.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .min_w_0()
                    .gap(pad / 2.)
                    .children(
                        alternatives
                            .into_iter()
                            .map(|alternative| parts::chip(alternative, cx)),
                    ),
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
                    .id("character-image")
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
                        MediaCard::new(("character-loading", index), MediaKind::Anime, "")
                            .width(card_w)
                            .loading()
                    })),
            );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                Scroller::new("character-scroll", &self.bar)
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
                Vacancy::new("This character did not load")
                    .detail(reason)
                    .icon(icons::path("icons/wifi-off.svg"))
                    .spoken("character-failed-vacancy")
                    .action(
                        Button::new("character-retry")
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
                Vacancy::new("That is not an AniList character id")
                    .detail(format!("“{raw}” does not name a character page."))
                    .icon(icons::path("icons/info.svg"))
                    .spoken("character-invalid-vacancy"),
            )
            .into_any_element()
    }
}

impl Render for CharacterView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let sides = Chrome::sides(theme.metrics.pad, window, cx);
        let content_w = parts::content_width(window, cx);

        let state = self.details.read(cx).state().cloned();
        let character = self
            .parsed
            .and_then(|id| self.details.read(cx).character(id));

        let body: AnyElement = if let Some(raw) = self.invalid.clone() {
            self.invalid_page(&raw, cx)
        } else if let (Some(_), Some(DetailsState::Ready)) = (self.parsed, state.as_ref()) {
            match character {
                Some(character) => self.page(character.as_ref(), content_w, cx),
                None => self.failure_page("The page was not ready.", cx),
            }
        } else if let Some(DetailsState::Failed(reason)) = state.as_ref() {
            self.failure_page(reason, cx)
        } else {
            self.loading_page(content_w, cx)
        };

        div()
            .id("character-screen")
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
fn description_section(character: &Character, cx: &App) -> Option<AnyElement> {
    let source = character.description.as_deref()?;
    if source.trim().is_empty() {
        return None;
    }
    let theme = *cx.theme();
    Some(parts::section(
        "character-description",
        "About",
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(theme.metrics.pad)
            .child(
                Markdown::new(
                    format!("character-description-{}", character.id.get()),
                    source,
                )
                .muted(),
            ),
        cx,
    ))
}

/// The appearances: one card per media credit with its role label and the
/// Japanese/English voice actors, each voice actor opening their staff page.
fn appearances_content(character: &Character, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    if character.media.is_empty() {
        return parts::quiet("No media appearances are listed for this character.", cx);
    }
    let card_w = parts::tile_width(cx);
    let tiles: Vec<AnyElement> = character
        .media
        .iter()
        .enumerate()
        .map(|(index, credit)| {
            let mut voice_actors: Vec<AnyElement> = Vec::new();
            if let Some(group) = parts::voice_actor_group(
                "Japanese",
                &format!("character-va-{}-{index}-ja", character.id.get()),
                &credit.voice_actors,
                cx,
            ) {
                voice_actors.push(group);
            }
            if let Some(group) = parts::voice_actor_group(
                "English",
                &format!("character-va-{}-{index}-en", character.id.get()),
                &credit.english_voice_actors,
                cx,
            ) {
                voice_actors.push(group);
            }
            let mut tile = div()
                .flex()
                .flex_col()
                .w(card_w)
                .min_w_0()
                .gap(pad / 2.)
                .child(parts::appearance_card(
                    ("character-appearance", index),
                    &credit.media,
                    card_w,
                ))
                .child(
                    div()
                        .min_w_0()
                        .text_size(theme.text(Text::Tiny))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(parts::role_label(credit.character_role)),
                );
            if !voice_actors.is_empty() {
                tile = tile.child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .min_w_0()
                        .gap(pad / 2.)
                        .children(voice_actors),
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
