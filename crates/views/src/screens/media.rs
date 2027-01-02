//! The Media Details screen: one anime or manga, opened by its AniList id.
//!
//! The screen holds no details of its own: everything comes through the
//! [`MediaDetails`] store (which loads `Media(id:)` and keeps the last pages
//! it showed on a small shelf), and the viewer's own entry comes through the
//! per-kind [`Library`]. Saves ride the library's `EntryEdit` path exactly
//! like the library screen's progress step does. The screen mirrors only
//! presentation state: the destination it shows, the open tab, the spoiler
//! toggle and the voice-actor language. Reviews open on their own page.
//!
//! Layout: the content opens with the segmented tab bar over the bento
//! dashboard — a left rail holding the tall cover, titles and links, with
//! title and scores cards, synopsis and details, and progress and a
//! characters preview in the main column, and the tags below. On narrow
//! windows the same cards stack into one column, with the cover beside the
//! scores while there is room; the dashboard never falls back to a separate
//! legacy page. Other tabs keep a compact cover-and-title header over their
//! sections. Overview holds the description, titles, details, genre and tag
//! pills (spoilers behind a toggle) and external links; Characters is a
//! responsive grid of horizontal character rows with a Japanese/English
//! voice-actor toggle when a dub cast exists; Staff and Social are their own
//! shelves; Reviews and Stats render what the details query carried.

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, Global, IntoElement,
    Pixels, Render, SharedString, WeakEntity, Window, div, px, relative, svg,
};
use router::{Destination, MediaKind, navigate};
use state::{
    CharacterRole, DetailsState, EntryEdit, FuzzyDate, Library, LibraryState, Media, MediaActivity,
    MediaDetails, MediaDetailsEvent, MediaId, MediaListEntry, MediaListStatus, MediaRelation,
    MediaSource, MediaTag, NextAiring, Review, ScoreDistribution, Trailer,
};
use ui::{
    ActiveTheme as _, Artwork, Avatar, Button, Checkbox, Entrance, Glowing as _, Input, Label,
    POSTER_RATIO, Room, Scrollbar, Scroller, Skeleton, TabBar, Text, Theme, Vacancy, Veiled as _,
    tabular,
};

use crate::chrome::Chrome;
use crate::shared::date::relative_time;
use crate::shared::entry_editor::{self, EntryEditorHost, EntryEditorState};
use crate::shared::markdown::Markdown;
use crate::shared::media_card::MediaCard;
use crate::shared::status::Status;

use super::library_filter::{country_label, format_label, season_label, status_label};

/// The widest the details content column grows on a widescreen window; the
/// extra room stays as even page margins so the bento cards keep a readable
/// measure instead of stretching across the whole workspace.
const DETAILS_MAX_WIDTH: Pixels = px(1120.);

/// The width the page's content column takes, kept at a poster-width floor
/// for narrow windows and capped for widescreen ones.
fn content_width(window: &mut Window, cx: &App) -> Pixels {
    let theme = *cx.theme();
    let floor = theme.metrics.poster * 2.;
    (Chrome::page(window, cx) - theme.metrics.pad * 2.)
        .min(DETAILS_MAX_WIDTH.max(floor))
        .max(floor)
}

/// How wide a tile in a shelf stands: a share of the poster token, so every
/// tile scales with the interface the way the library grid does.
fn tile_width(share: f32, cx: &App) -> Pixels {
    cx.theme().metrics.poster * share
}

/// The card's share of the poster width in the relations shelf.
const RELATION_TILE: f32 = 0.7;
/// The staff tile's share of the poster width; staff cards run smaller.
const STAFF_TILE: f32 = 0.55;
/// The blocks of a review body a card previews; the full review opens on
/// its own page.
const REVIEW_PREVIEW: usize = 3;
/// The narrowest content column that lays out the bento dashboard's side
/// rail; narrower windows stack the same cards in one column.
const BENTO_WIDE_WIDTH: Pixels = px(900.);
/// The bento dashboard's right rail share of the content width.
const BENTO_RIGHT_SHARE: f32 = 0.27;

/// A section of the media page, under the hero's tab bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaTab {
    Overview,
    Characters,
    Staff,
    Social,
    Reviews,
    Stats,
    Relations,
}

impl MediaTab {
    /// Every tab, in bar order.
    pub const ALL: [Self; 7] = [
        Self::Overview,
        Self::Characters,
        Self::Staff,
        Self::Social,
        Self::Reviews,
        Self::Stats,
        Self::Relations,
    ];

    /// The tab's label in the bar.
    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Characters => "Characters",
            Self::Staff => "Staff",
            Self::Social => "Social",
            Self::Reviews => "Reviews",
            Self::Stats => "Stats",
            Self::Relations => "Relations",
        }
    }
}

/// The dub language the Characters tab credits. The toggle only appears
/// while the media carries English actors at all; while it is hidden the
/// Japanese cast stands alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaLanguage {
    Japanese,
    English,
}

impl VaLanguage {
    /// Every choice, in bar order.
    pub const ALL: [Self; 2] = [Self::Japanese, Self::English];

    /// The choice's label in the bar and under each VA's name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Japanese => "Japanese",
            Self::English => "English",
        }
    }
}

/// The screen the shell holds, reachable by the harness through
/// [`MediaView::global`].
struct Registered(Entity<MediaView>);

impl Global for Registered {}

/// The Media Details screen. The shell builds it once; the router lands on
/// it for every `Destination::Media`.
pub struct MediaView {
    details: Entity<MediaDetails>,
    /// The library of the kind on screen; its entry panel reads and saves
    /// through it.
    library: Entity<Library>,
    /// The list activity around the media on screen, loaded when the Social
    /// tab opens.
    social: Entity<MediaActivity>,
    kind: MediaKind,
    /// The destination payload on screen, kept so a re-show of the same page
    /// does not reset anything.
    shown: Option<(MediaKind, SharedString)>,
    /// The id parsed out of the destination, when it is one.
    parsed: Option<MediaId>,
    /// The raw destination id when it did not parse; the page answers its
    /// own failure then and never asks the store.
    invalid: Option<SharedString>,
    /// The open tab. A new destination opens on Overview again.
    tab: MediaTab,
    /// Whether spoiler tags show in the Overview's tags row.
    spoilers: bool,
    /// The dub language the Characters tab credits. Only in force while the
    /// media carries an English cast at all (see [`VaLanguage`]).
    va_language: VaLanguage,
    /// The shared list-entry editor modal, over the details page.
    editor: EntryEditorState,
    /// The entrance playing while the tab's content swaps in.
    tab_transition: Option<Entrance>,
    bar: Entity<Scrollbar>,
    focus: FocusHandle,
}

impl EntryEditorHost for MediaView {
    fn editor_state(&self) -> &EntryEditorState {
        &self.editor
    }

    fn editor_state_mut(&mut self) -> &mut EntryEditorState {
        &mut self.editor
    }

    fn editor_kind(&self) -> MediaKind {
        self.kind
    }

    fn save_editor(&mut self, media_id: MediaId, edit: EntryEdit, cx: &mut Context<Self>) {
        self.library
            .update(cx, |library, cx| library.save_entry(media_id, edit, cx));
    }

    fn save_new_editor(&mut self, media: &Media, edit: EntryEdit, cx: &mut Context<Self>) {
        self.library
            .update(cx, |library, cx| library.save_new_entry(media, edit, cx));
    }
}

impl Focusable for MediaView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl MediaView {
    /// Builds the screen over the running app's details store, registering
    /// it as the crate's one media screen.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let details = MediaDetails::global(cx);
        let kind = MediaKind::Anime;
        let me = cx.entity_id();
        let bar = cx.new(|_| Scrollbar::new(gpui::ScrollHandle::new()).watching(me));

        // The store's changes are the page's content; the library's are the
        // entry panel's, and the social store's are the Social tab's.
        cx.observe(&details, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&details, |this, _, event: &MediaDetailsEvent, cx| {
            // A freshly loaded page starts at its top, every time.
            if let MediaDetailsEvent::Loaded(_) = event {
                this.bar.update(cx, |bar, _| bar.place(px(0.)));
            }
            cx.notify();
        })
        .detach();

        let library = Library::for_kind(cx, state_kind(kind));
        cx.observe(&library, |_, _, cx| cx.notify()).detach();

        let social = MediaActivity::global(cx);
        cx.observe(&social, |_, _, cx| cx.notify()).detach();

        // The page margins the chrome publishes move the content column.
        let chrome = Chrome::entity(cx);
        cx.observe(&chrome, |_, _, cx| cx.notify()).detach();

        let view = Self {
            details,
            library,
            social,
            kind,
            shown: None,
            parsed: None,
            invalid: None,
            tab: MediaTab::Overview,
            spoilers: false,
            va_language: VaLanguage::Japanese,
            editor: EntryEditorState::new(cx),
            tab_transition: None,
            bar,
            focus: cx.focus_handle(),
        };
        // The harness reaches the screen through this registration.
        cx.set_global(Registered(cx.entity()));
        view
    }

    /// The media screen the shell built.
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<Registered>().0.clone()
    }

    /// The page's scrollbar, for the harness: a capture scrolls the page
    /// through it rather than synthesizing wheel input.
    pub fn scrollbar(&self) -> Entity<Scrollbar> {
        self.bar.clone()
    }

    /// The tab the page shows.
    pub fn tab(&self) -> MediaTab {
        self.tab
    }

    /// Whether spoiler tags currently show.
    pub fn spoilers(&self) -> bool {
        self.spoilers
    }

    /// Opens `tab`, loading the Social tab's feed the first time it opens.
    pub fn set_tab(&mut self, tab: MediaTab, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        if tab == MediaTab::Social
            && let Some(id) = self.parsed
        {
            self.social.update(cx, |social, cx| social.show(id, cx));
        }
        self.tab_transition = match cx.reduce_motion() {
            true => None,
            false => Some(Entrance::start()),
        };
        cx.notify();
    }

    /// How far the tab transition is from resting, from 1 at the swap to 0
    /// once it lands. Asks for another frame while it runs and retires the
    /// finished entrance so the content returns to an unfiltered layer.
    fn tab_hidden(&mut self, window: &mut Window, cx: &App) -> f32 {
        if cx.reduce_motion() {
            self.tab_transition = None;
            return 0.;
        }
        let Some(entrance) = self.tab_transition else {
            return 0.;
        };
        if entrance.running() {
            window.request_animation_frame();
            return entrance.hidden();
        }
        self.tab_transition = None;
        0.
    }

    /// Flips the spoiler toggle, which reshapes the Overview's tags row.
    pub fn toggle_spoilers(&mut self, cx: &mut Context<Self>) {
        self.spoilers = !self.spoilers;
        cx.notify();
    }

    /// The voice-actor language the Characters tab credits.
    pub fn va_language(&self) -> VaLanguage {
        self.va_language
    }

    /// Picks the voice-actor language the Characters tab credits; switching
    /// is instant because both casts ride the details query.
    pub fn set_va_language(&mut self, language: VaLanguage, cx: &mut Context<Self>) {
        if self.va_language == language {
            return;
        }
        self.va_language = language;
        cx.notify();
    }

    /// Shows the page `destination` names: the kind and the raw id string.
    /// A destination that does not parse shows the honest failure page
    /// without ever asking the store.
    pub fn show(&mut self, kind: MediaKind, id: SharedString, cx: &mut Context<Self>) {
        if self.shown.as_ref() == Some(&(kind, id.clone())) {
            return;
        }
        self.shown = Some((kind, id.clone()));
        self.kind = kind;
        // A new page opens on Overview; the spoiler choice stays with the
        // reader across pages, and an open entry editor closes with the page.
        self.tab = MediaTab::Overview;
        self.tab_transition = None;
        self.editor.dismiss();
        match id.trim().parse::<u32>() {
            Ok(raw) => {
                let id = MediaId(raw);
                self.parsed = Some(id);
                self.invalid = None;
                self.details.update(cx, |store, cx| store.show(id, cx));
                // A new page starts at its top, even when it comes from the
                // shelf and no load event follows.
                self.bar.update(cx, |bar, _| bar.place(px(0.)));
            }
            Err(_) => {
                self.parsed = None;
                self.invalid = Some(id);
            }
        }
        if Library::for_kind(cx, state_kind(kind)) != self.library {
            self.library = Library::for_kind(cx, state_kind(kind));
            cx.observe(&self.library, |_, _, cx| cx.notify()).detach();
        }
        cx.notify();
    }

    // ------------------------------------------------------- list editor

    /// Whether the list-entry editor holds an entry or draft open.
    pub fn is_editing_entry(&self) -> bool {
        self.editor.is_editing()
    }

    /// The progress/chapters field of the open editor, for the harness.
    pub fn editing_progress(&self) -> Option<Entity<Input>> {
        self.editor.editing_progress()
    }

    /// The volumes field of the open editor (manga only), for the harness.
    pub fn editing_volumes(&self) -> Option<Entity<Input>> {
        self.editor.editing_volumes()
    }

    /// The score field of the open editor, for the harness.
    pub fn editing_score(&self) -> Option<Entity<Input>> {
        self.editor.editing_score()
    }

    /// Opens the list-entry editor for the media on screen without touching
    /// focus — for callers with no window. A media already on the viewer's
    /// list edits that entry; otherwise a new `Planning` draft is prepared.
    pub fn begin_entry_edit(&mut self, cx: &mut Context<Self>) {
        if self.editor.is_editing() {
            return;
        }
        let Some(id) = self.parsed else {
            return;
        };
        let Some(media) = self.details.read(cx).media(id) else {
            return;
        };
        let existing = {
            let library = self.library.read(cx);
            let existing = library.entry(media.id).cloned();
            let list_names = library.custom_list_names(cx);
            let baseline = existing
                .is_none()
                .then(|| library.new_entry_baseline(&media, cx));
            (existing, list_names, baseline)
        };
        let (existing, list_names, baseline) = existing;
        match (existing, baseline) {
            (Some(entry), _) => {
                entry_editor::open_existing(self, media.id, &entry, list_names, cx);
            }
            (None, Some(baseline)) => {
                entry_editor::open_create(self, &media, &baseline, list_names, cx);
            }
            (None, None) => return,
        }
        cx.notify();
    }

    /// Opens the list-entry editor for the media on screen and takes focus —
    /// the "Add to List" / "Edit Entry" buttons and the editor harness.
    pub fn edit_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_editing() {
            return;
        }
        self.begin_entry_edit(cx);
        if self.editor.is_editing() {
            self.editor.enter_focus(window, cx);
        }
    }

    /// Commits the open editor: a create for a media not on the list yet, an
    /// update for an existing entry. Validation failures hold the modal open.
    pub fn commit_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        entry_editor::commit_editor(self, window, cx);
    }

    // ------------------------------------------------------------- page

    /// The page for a loaded media: the bento dashboard (or the compact
    /// context header and tab content on the other tabs) inside the page's
    /// own scroller. The bento overview switches from its two-column rail
    /// layout to a stacked card flow when the content column is narrow.
    fn page(
        &self,
        media: &Media,
        content_w: Pixels,
        hidden: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.bento_page(media, content_w, hidden, cx)
    }

    /// The open tab's content, as the page flow's last child.
    fn tab_content(&self, media: &Media, content_w: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let sections: Vec<AnyElement> = match self.tab {
            MediaTab::Overview => {
                let mut sections = Vec::new();
                sections.extend(description_section(media, cx));
                sections.extend(titles_section(media, cx));
                sections.extend(self.tags_section(media, cx));
                sections.extend(metadata_section(media, cx));
                sections.extend(links_section(media, cx));
                sections
            }
            MediaTab::Characters => {
                vec![
                    self.characters_section(media, content_w, cx)
                        .unwrap_or_else(|| {
                            section(
                                "Characters & Voice Actors",
                                quiet("No characters are listed for this title.", cx),
                                cx,
                            )
                        }),
                ]
            }
            MediaTab::Staff => {
                vec![self.staff_section(media, cx).unwrap_or_else(|| {
                    section("Staff", quiet("No staff is listed for this title.", cx), cx)
                })]
            }
            MediaTab::Social => vec![self.social_section(cx)],
            MediaTab::Reviews => vec![self.reviews_section(media, cx)],
            MediaTab::Stats => vec![self.stats_section(media, cx)],
            MediaTab::Relations => {
                vec![self.relations_section(media, cx).unwrap_or_else(|| {
                    section(
                        "Relations",
                        quiet("No related titles are listed for this one.", cx),
                        cx,
                    )
                })]
            }
        };
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .gap(theme.metrics.pad * 2.)
            .children(sections)
            .into_any_element()
    }

    /// The bento dashboard page: the tab bar at the top, then either the
    /// Overview bento grid or a compact context header over the other tabs'
    /// sections. The same scroller owns both layouts.
    fn bento_page(
        &self,
        media: &Media,
        content_w: Pixels,
        hidden: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let me: WeakEntity<Self> = cx.weak_entity();
        let tab_bar = TabBar::segmented(
            "media-tabs",
            MediaTab::ALL.map(|tab| (tab, tab.label())),
            self.tab,
            move |tab, _, cx| {
                let Some(view) = me.upgrade() else {
                    return;
                };
                view.update(cx, |view, cx| view.set_tab(*tab, cx));
            },
        )
        .max_w(relative(1.));
        let content: AnyElement = match self.tab {
            MediaTab::Overview => self.bento_overview(media, content_w, cx),
            _ => div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(pad * 2.)
                .child(
                    div()
                        .px(pad * 2.)
                        .w_full()
                        .child(self.bento_compact_header(media, cx)),
                )
                .child(self.tab_content(media, content_w, cx))
                .into_any_element(),
        };
        let body = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(pad * 2.)
            .child(content);
        let body: AnyElement = match hidden > 0.001 {
            true => body
                .relative()
                .top(pad * 2. * hidden)
                .entering(hidden)
                .into_any_element(),
            false => body.into_any_element(),
        };
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                Scroller::new("media-scroll", &self.bar)
                    .hold()
                    .fade_scrolled(theme.metrics.inset)
                    .fade_remaining(theme.metrics.inset)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(content_w)
                            .min_w_0()
                            .pb(pad * 4.)
                            .gap(pad * 2.)
                            .child(
                                div()
                                    .flex()
                                    .px(pad * 2.)
                                    .w_full()
                                    .flex_none()
                                    .child(tab_bar),
                            )
                            .child(body),
                    ),
            )
            .into_any_element()
    }

    /// The Overview tab's bento grid: title and scores over a tall cover,
    /// synopsis and details across the middle, progress and a characters
    /// preview along the bottom, and titles and links in the right rail,
    /// with the tags section underneath.
    fn bento_overview(&self, media: &Media, content_w: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let gap = pad * 2.;
        let inner_w = (content_w - pad * 4.).max(px(1.));

        let grid: AnyElement = if content_w >= BENTO_WIDE_WIDTH {
            let rail_w = (inner_w * BENTO_RIGHT_SHARE)
                .min(px(350.))
                .max(px(220.))
                .min(inner_w);
            let main_w = (inner_w - gap - rail_w).max(px(1.));
            let synopsis_w = (main_w * 0.6).max(px(200.)).min(main_w);
            let details_w = (main_w - synopsis_w - gap).max(px(180.));
            let cover_h = rail_w * POSTER_RATIO;

            let left_column = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(gap)
                .child(self.bento_synopsis_card(media, synopsis_w, cx))
                .child(self.bento_tags_card(media, synopsis_w, cx));
            let right_column = div()
                .flex()
                .flex_col()
                .w(details_w)
                .flex_none()
                .min_w_0()
                .gap(gap)
                .child(self.bento_details_card(media, details_w, cx))
                .child(self.bento_external_links_card(media, details_w, cx));
            let row2 = div()
                .flex()
                .items_start()
                .w_full()
                .min_w_0()
                .gap(gap)
                .child(left_column)
                .child(right_column);
            let main = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(gap)
                .child(self.bento_title_card(media, main_w, cx))
                .child(row2);
            let rail = div()
                .flex()
                .flex_col()
                .w(rail_w)
                .flex_none()
                .min_h_0()
                .gap(gap)
                .child(self.bento_cover_card(media, rail_w, cover_h, cx))
                .child(self.bento_titles_card(media, rail_w, cx));
            div()
                .flex()
                .items_start()
                .w_full()
                .min_w_0()
                .gap(gap)
                .child(rail)
                .child(main)
                .into_any_element()
        } else {
            let cover_w = (theme.metrics.poster * 2.).min(inner_w);
            let cover_h = cover_w * POSTER_RATIO;
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(gap)
                .child(self.bento_title_card(media, inner_w, cx))
                .child(
                    div()
                        .flex()
                        .w_full()
                        .justify_center()
                        .child(self.bento_cover_card(media, cover_w, cover_h, cx)),
                )
                .child(self.bento_synopsis_card(media, inner_w, cx))
                .child(self.bento_tags_card(media, inner_w, cx))
                .child(self.bento_details_card(media, inner_w, cx))
                .child(self.bento_external_links_card(media, inner_w, cx))
                .child(self.bento_titles_card(media, inner_w, cx))
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(gap)
            .child(div().px(pad * 2.).w_full().child(grid))
            .into_any_element()
    }

    /// The bento title card: eyebrow, title, genre pills, meta line and
    /// countdown, with the primary list action and browser/trailer buttons.
    fn bento_title_card(&self, media: &Media, width: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let inset = theme.metrics.inset;
        let title = media.display_title().unwrap_or("Unknown").to_owned();
        let mut eyebrow_parts: Vec<String> = vec![format_label(media.format).to_string()];
        eyebrow_parts.push(status_label(media.status).to_string());
        if media.season.is_some() || media.season_year.is_some() {
            let season = media
                .season
                .map(|season| season_label(season).to_string())
                .unwrap_or_default();
            let year = media
                .season_year
                .map(|year| year.to_string())
                .unwrap_or_default();
            let line = [season, year]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !line.is_empty() {
                eyebrow_parts.push(line);
            }
        }
        let eyebrow = eyebrow_parts.join(" · ").to_uppercase();
        let genres = (!media.genres.is_empty()).then(|| {
            div().flex().flex_wrap().min_w_0().gap(pad / 2.).children(
                media
                    .genres
                    .iter()
                    .map(|genre| chip(genre.clone(), None, cx)),
            )
        });
        let countdown = media
            .next_airing
            .as_ref()
            .map(countdown_label)
            .map(SharedString::from);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(width)
            .min_w_0()
            .gap(pad)
            .p(inset)
            .rounded(theme.radius)
            .bg(bento_surface(&theme))
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_size(theme.text(Text::Tiny))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.primary)
                    .child(eyebrow),
            )
            .child(
                Label::new(title)
                    .heading("media-title", 1)
                    .text_size(theme.text(Text::Title))
                    .min_w_0(),
            )
            .children(genres)
            .child(meta_line(media, cx))
            .children(countdown.map(|countdown| {
                div()
                    .text_size(theme.text(Text::Small))
                    .font_features(tabular())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.status_info)
                    .child(countdown)
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(pad)
                    .child(self.bento_primary_action(media, cx))
                    .child(
                        Button::new("media-open-browser")
                            .secondary()
                            .icon(icons::path("icons/external-link.svg"))
                            .label("Open in Browser")
                            .disabled(media.site_url.is_empty())
                            .on_click({
                                let url = SharedString::from(media.site_url.clone());
                                move |_, _, cx| cx.open_url(&url)
                            }),
                    )
                    .children(self.trailer_button(media)),
            )
            .into_any_element()
    }

    /// The title card's primary action: Add to List while the media is not
    /// on the list, otherwise a status-and-progress button that opens the
    /// entry editor.
    fn bento_primary_action(&self, media: &Media, cx: &Context<Self>) -> AnyElement {
        let library = Library::for_kind(cx, state_kind(self.kind));
        let entry = library.read(cx).entry(media.id).cloned();
        match entry {
            Some(entry) => {
                let status = entry_status(entry.status).unwrap_or(Status::Planning);
                let total = total_length(Some(media), &entry, self.kind).filter(|total| *total > 0);
                let label = match total {
                    Some(total) => format!("{} · {} / {}", status.name(), entry.progress, total),
                    None => format!("{} · {}", status.name(), entry.progress),
                };
                Button::new("media-edit-entry")
                    .primary()
                    .label(SharedString::from(label))
                    .on_click(cx.listener(|this, _, window, cx| this.edit_entry(window, cx)))
                    .into_any_element()
            }
            None => {
                let ready = matches!(library.read(cx).state(), LibraryState::Ready);
                Button::new("media-add-to-list")
                    .primary()
                    .label("Add to List")
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, window, cx| this.edit_entry(window, cx)))
                    .into_any_element()
            }
        }
    }

    /// The tall cover card: plain artwork at the poster's aspect ratio.
    fn bento_cover_card(
        &self,
        media: &Media,
        width: Pixels,
        height: Pixels,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = *cx.theme();
        div()
            .relative()
            .flex_none()
            .w(width)
            .h(height)
            .min_w_0()
            .rounded(theme.radius)
            .overflow_hidden()
            .border_1()
            .border_color(theme.border)
            .child(
                Artwork::new(cover_url(media))
                    .id("media-cover")
                    .size(width)
                    .wide(height)
                    .corner_radius(theme.radius)
                    .fallback(icons::path(match self.kind {
                        MediaKind::Anime => "icons/tv.svg",
                        MediaKind::Manga => "icons/library-big.svg",
                    })),
            )
            .into_any_element()
    }
    /// The synopsis card: the description rendered natively in the card.
    fn bento_synopsis_card(&self, media: &Media, width: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let inset = theme.metrics.inset;
        let body = match media
            .description
            .as_deref()
            .filter(|source| !source.trim().is_empty())
        {
            Some(source) => div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    Markdown::new(format!("media-description-{}", media.id.get()), source)
                        .muted()
                        .size(Text::Small),
                )
                .into_any_element(),
            None => quiet("No description.", cx),
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(width)
            .min_w_0()
            .gap(pad)
            .p(inset)
            .rounded(theme.radius)
            .bg(bento_surface(&theme))
            .border_1()
            .border_color(theme.border)
            .child(
                Label::new("Description")
                    .eyebrow()
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(body)
            .into_any_element()
    }

    /// The details card: the page's label/value metadata as compact rows.
    fn bento_details_card(&self, media: &Media, width: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let inset = theme.metrics.inset;
        let (scores, rest): (Vec<_>, Vec<_>) = metadata_items(media)
            .into_iter()
            .partition(|(label, _)| matches!(*label, "Average Score" | "Mean Score"));
        let rows = scores
            .into_iter()
            .chain(rest)
            .map(|(label, value)| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_w_0()
                    .gap(pad)
                    .child(
                        div()
                            .flex_none()
                            .text_size(theme.text(Text::Tiny))
                            .text_color(theme.muted_foreground)
                            .child(label),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.text(Text::Tiny))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(value),
                    )
                    .into_any_element()
            })
            .collect::<Vec<AnyElement>>();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(width)
            .min_w_0()
            .gap(pad / 2.)
            .p(inset)
            .rounded(theme.radius)
            .bg(bento_surface(&theme))
            .border_1()
            .border_color(theme.border)
            .child(
                Label::new("Details")
                    .eyebrow()
                    .font_weight(FontWeight::MEDIUM),
            )
            .children(rows)
            .into_any_element()
    }

    /// The titles card in the bento rail: alternate titles and synonyms.
    fn bento_titles_card(&self, media: &Media, width: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let inset = theme.metrics.inset;
        let mut card = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(width)
            .min_w_0()
            .gap(pad)
            .p(inset)
            .rounded(theme.radius)
            .bg(bento_surface(&theme))
            .border_1()
            .border_color(theme.border)
            .child(
                Label::new("Titles")
                    .eyebrow()
                    .font_weight(FontWeight::MEDIUM),
            );
        let mut shown_title = false;
        for (label, value) in [
            ("Romaji", media.title.romaji.as_deref()),
            ("English", media.title.english.as_deref()),
            ("Native", media.title.native.as_deref()),
        ] {
            let Some(value) = value.filter(|value| !value.is_empty()) else {
                continue;
            };
            shown_title = true;
            card = card.child(
                div()
                    .flex()
                    .flex_col()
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
                            .min_w_0()
                            .truncate()
                            .text_size(theme.text(Text::Small))
                            .text_color(theme.foreground)
                            .child(value.to_owned()),
                    ),
            );
        }
        let synonyms: Vec<SharedString> = media
            .synonyms
            .iter()
            .filter(|synonym| !synonym.is_empty())
            .cloned()
            .map(SharedString::from)
            .collect();
        if !synonyms.is_empty() {
            shown_title = true;
            card =
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .gap(pad / 4.)
                        .child(
                            div()
                                .text_size(theme.text(Text::Tiny))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.muted_foreground)
                                .child("Synonyms"),
                        )
                        .child(
                            div().flex().flex_wrap().gap(pad / 2.).children(
                                synonyms.into_iter().map(|synonym| chip(synonym, None, cx)),
                            ),
                        ),
                );
        }
        if !shown_title {
            card = card.child(quiet("No alternate titles.", cx));
        }
        card.into_any_element()
    }

    /// The external links card: one clickable row per link, opening in the
    /// browser. Kept separate from the Titles and Tags cards.
    fn bento_external_links_card(
        &self,
        media: &Media,
        width: Pixels,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let inset = theme.metrics.inset;
        let links: Vec<AnyElement> = media
            .external_links
            .iter()
            .enumerate()
            .filter_map(|(index, link)| {
                let url = SharedString::from(link.url.clone()?);
                Some(
                    div()
                        .id(("media-link", index))
                        .role(Role::Button)
                        .aria_label(link.site.clone())
                        .flex()
                        .items_center()
                        .justify_between()
                        .min_w_0()
                        .gap(pad)
                        .rounded(theme.radius)
                        .px(pad)
                        .py(pad / 2.)
                        .cursor_pointer()
                        .hover(move |style| style.bg(theme.muted))
                        .on_click(move |_, _, cx| cx.open_url(&url))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.text(Text::Small))
                                .text_color(theme.foreground)
                                .child(link.site.clone()),
                        )
                        .child(
                            svg()
                                .path(icons::path("icons/external-link.svg"))
                                .size(theme.text(Text::Small))
                                .flex_none()
                                .text_color(theme.muted_foreground),
                        )
                        .into_any_element(),
                )
            })
            .collect();
        let mut card = div()
            .flex()
            .flex_col()
            .w(width)
            .min_w_0()
            .gap(pad)
            .p(inset)
            .rounded(theme.radius)
            .bg(bento_surface(&theme))
            .border_1()
            .border_color(theme.border)
            .child(
                Label::new("External Links")
                    .eyebrow()
                    .font_weight(FontWeight::MEDIUM),
            );
        card = match links.is_empty() {
            true => card.child(quiet("No external links.", cx)),
            false => card.child(div().flex().flex_col().gap(pad / 2.).children(links)),
        };
        card.into_any_element()
    }

    /// The tags card: ranked tag pills with spoilers behind the toggle.
    fn bento_tags_card(&self, media: &Media, width: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let inset = theme.metrics.inset;
        let all_tags: Vec<&MediaTag> = media
            .tags
            .iter()
            .filter(|tag| !tag.name.is_empty())
            .collect();
        let spoilers = all_tags
            .iter()
            .any(|tag| tag.is_media_spoiler || tag.is_general_spoiler);
        let visible: Vec<&MediaTag> = all_tags
            .iter()
            .copied()
            .filter(|tag| self.spoilers || !(tag.is_media_spoiler || tag.is_general_spoiler))
            .collect();
        let me: WeakEntity<Self> = cx.weak_entity();
        let toggle = Checkbox::new("media-spoiler-toggle", self.spoilers)
            .label("Show spoiler tags")
            .on_click(move |_, _, cx| {
                let Some(view) = me.upgrade() else {
                    return;
                };
                view.update(cx, |view, cx| view.toggle_spoilers(cx));
            });
        let body: AnyElement = if all_tags.is_empty() {
            quiet("No tags are listed for this title.", cx)
        } else if visible.is_empty() {
            div()
                .text_size(theme.text(Text::Small))
                .text_color(theme.muted_foreground)
                .child("Spoiler tags are hidden.")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap(pad / 2.)
                .children(
                    visible
                        .into_iter()
                        .map(|tag| chip(tag_text(tag), tag_tint(tag, &theme), cx)),
                )
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(width)
            .min_w_0()
            .gap(pad)
            .p(inset)
            .rounded(theme.radius)
            .bg(bento_surface(&theme))
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_w_0()
                    .gap(pad * 2.)
                    .child(Label::new("Tags").eyebrow().font_weight(FontWeight::MEDIUM))
                    .when(spoilers, |row| row.child(div().flex_none().child(toggle))),
            )
            .child(body)
            .into_any_element()
    }

    /// The compact title header shown above the non-Overview tabs in the
    /// bento layout, so switching tabs keeps the work's cover and title.
    fn bento_compact_header(&self, media: &Media, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let thumb_w = theme.metrics.control * 2.;
        let thumb_h = thumb_w * POSTER_RATIO;
        let title = media.display_title().unwrap_or("Unknown").to_owned();
        div()
            .flex()
            .items_center()
            .gap(theme.metrics.inset)
            .w_full()
            .min_w_0()
            .p(pad * 2.)
            .rounded(theme.radius)
            .bg(bento_surface(&theme))
            .border_1()
            .border_color(theme.border)
            .child(
                Artwork::new(cover_url(media))
                    .id("media-cover")
                    .size(thumb_w)
                    .wide(thumb_h)
                    .corner_radius(theme.radius)
                    .fallback(icons::path(match self.kind {
                        MediaKind::Anime => "icons/tv.svg",
                        MediaKind::Manga => "icons/library-big.svg",
                    }))
                    .flex_none(),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(pad / 2.)
                    .child(
                        Label::new(title)
                            .heading("media-title", 1)
                            .text_size(theme.text(Text::Large))
                            .min_w_0(),
                    )
                    .child(meta_line(media, cx)),
            )
            .into_any_element()
    }

    /// The Watch Trailer action, only while the media has a trailer a
    /// browser can open.
    fn trailer_button(&self, media: &Media) -> Option<AnyElement> {
        let url = trailer_url(media.trailer.as_ref()?)?;
        Some(
            Button::new("media-trailer")
                .secondary()
                .icon(icons::path("icons/play.svg"))
                .label("Watch Trailer")
                .on_click(move |_, _, cx| cx.open_url(&url))
                .into_any_element(),
        )
    }

    /// The tags pills: the one chip style the hero's genre row shares, the
    /// tags ranked, spoilers behind the heading's toggle. Genres live in the
    /// hero, so this section holds tags only, and disappears when the media
    /// has none at all.
    fn tags_section(&self, media: &Media, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let all_tags: Vec<&MediaTag> = media
            .tags
            .iter()
            .filter(|tag| !tag.name.is_empty())
            .collect();
        if all_tags.is_empty() {
            return None;
        }
        let spoilers = all_tags
            .iter()
            .any(|tag| tag.is_media_spoiler || tag.is_general_spoiler);
        let visible: Vec<&MediaTag> = all_tags
            .iter()
            .copied()
            .filter(|tag| self.spoilers || !(tag.is_media_spoiler || tag.is_general_spoiler))
            .collect();

        let me: WeakEntity<Self> = cx.weak_entity();
        let toggle = Checkbox::new("media-spoiler-toggle", self.spoilers)
            .label("Show spoiler tags")
            .on_click(move |_, _, cx| {
                let Some(view) = me.upgrade() else {
                    return;
                };
                view.update(cx, |view, cx| view.toggle_spoilers(cx));
            });

        let mut column = div().flex().flex_col().min_w_0().gap(pad);
        if visible.is_empty() {
            column = column.child(
                div()
                    .text_size(theme.text(Text::Small))
                    .text_color(theme.muted_foreground)
                    .child("Spoiler tags are hidden."),
            );
        } else {
            column = column.child(
                div().flex().flex_wrap().gap(pad / 2.).children(
                    visible
                        .into_iter()
                        .map(|tag| chip(tag_text(tag), tag_tint(tag, &theme), cx)),
                ),
            );
        }

        // The toggle rides at the end of the heading row, only while there
        // is anything for it to reveal.
        Some(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .px(pad * 2.)
                .gap(pad)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .min_w_0()
                        .gap(pad * 2.)
                        .child(Label::new("Tags").eyebrow().font_weight(FontWeight::MEDIUM))
                        .when(spoilers, |row| row.child(div().flex_none().child(toggle))),
                )
                .child(column)
                .into_any_element(),
        )
    }

    /// The characters grid: two columns of horizontal rows on roomy pages,
    /// one on narrow ones. Each row pairs the character's square portrait,
    /// name and role with the selected language's voice actor — name,
    /// language and square portrait — on the right. Manga rows carry no
    /// voice-actor column, and the Japanese/English toggle only appears while
    /// at least one character has an English actor. A character row opens its
    /// character page; a voice actor on the right opens their staff page.
    fn characters_section(
        &self,
        media: &Media,
        content_w: Pixels,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if media.characters.is_empty() {
            return None;
        }
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        // Manga characters carry no cast at all; anime rows credit the
        // selected language's voice actor when that character has one.
        let has_cast = matches!(media.kind, state::MediaKind::Anime);
        let has_english = has_cast
            && media
                .characters
                .iter()
                .any(|edge| !edge.english_voice_actors.is_empty());
        let language = match has_english {
            true => self.va_language,
            false => VaLanguage::Japanese,
        };

        let toggle = has_english.then(|| {
            let me: WeakEntity<Self> = cx.weak_entity();
            TabBar::segmented(
                "media-va-language",
                VaLanguage::ALL.map(|language| (language, language.label())),
                language,
                move |language, _, cx| {
                    let Some(view) = me.upgrade() else {
                        return;
                    };
                    view.update(cx, |view, cx| view.set_va_language(*language, cx));
                },
            )
            .name("Voice actor language")
            .self_start()
        });

        let rows = media
            .characters
            .iter()
            .enumerate()
            .map(|(index, edge)| {
                // No Japanese fallback under the English choice: a character
                // without the selected language shows no voice actor, the
                // way AniList leaves the slot empty.
                let actor = has_cast
                    .then(|| match language {
                        VaLanguage::Japanese => edge.voice_actors.first(),
                        VaLanguage::English => edge.english_voice_actors.first(),
                    })
                    .flatten();
                let credit = actor.map(|actor| CharacterCredit {
                    staff_id: actor.id,
                    name: actor
                        .name
                        .full
                        .clone()
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| "Unknown".into()),
                    image: actor
                        .image
                        .large
                        .as_deref()
                        .or(actor.image.medium.as_deref())
                        .map(SharedString::from),
                    language: language.label(),
                });
                character_row(
                    ("media-character", index),
                    edge.character.id,
                    edge.character
                        .image
                        .large
                        .as_deref()
                        .or(edge.character.image.medium.as_deref())
                        .map(SharedString::from),
                    edge.character
                        .name
                        .full
                        .clone()
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| "Unknown".into()),
                    role_label(edge.role),
                    credit,
                    cx,
                )
            })
            .collect::<Vec<AnyElement>>();

        // Two columns keep a row wide enough for both portraits and both
        // names; a narrower page stacks them into one column.
        let inner_w = content_w - pad * 4.;
        let columns: u16 = match Room::of(inner_w).fits(Room::Roomy) {
            true => 2,
            false => 1,
        };
        let grid = div()
            .grid()
            .grid_cols(columns)
            .w_full()
            .min_w_0()
            .gap(pad * 2.)
            .children(rows);
        let content = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(pad * 1.5)
            .children(toggle)
            .child(grid);
        Some(section("Characters & Voice Actors", content, cx))
    }

    /// The staff shelf: smaller portrait tiles with name and role.
    fn staff_section(&self, media: &Media, cx: &Context<Self>) -> Option<AnyElement> {
        if media.staff.is_empty() {
            return None;
        }
        let width = tile_width(STAFF_TILE, cx);
        let tiles = media
            .staff
            .iter()
            .enumerate()
            .map(|(index, edge)| {
                person_tile(
                    ("media-staff", index),
                    edge.staff.id,
                    edge.staff
                        .image
                        .large
                        .as_deref()
                        .or(edge.staff.image.medium.as_deref())
                        .map(SharedString::from),
                    edge.staff
                        .name
                        .full
                        .clone()
                        .unwrap_or_else(|| "Unknown".into()),
                    edge.role
                        .clone()
                        .filter(|role| !role.is_empty())
                        .unwrap_or_else(|| "Staff".to_owned()),
                    width,
                    cx,
                )
            })
            .collect();
        Some(section("Staff", wrap(tiles, cx), cx))
    }

    /// The relations shelf: small media cards, each opening its own media
    /// page through the router.
    fn relations_section(&self, media: &Media, cx: &Context<Self>) -> Option<AnyElement> {
        if media.relations.is_empty() {
            return None;
        }
        let width = tile_width(RELATION_TILE, cx);
        let cards = media
            .relations
            .iter()
            .enumerate()
            .map(|(index, edge)| {
                let node = &edge.node;
                MediaCard::new(
                    ("media-relation", index),
                    view_kind(node.kind),
                    node.display_title().unwrap_or("Unknown"),
                )
                .width(width)
                .cover(cover_url(node))
                .eyebrow(SharedString::from(format!(
                    "{} · {}",
                    format_label(node.format),
                    status_label(node.status),
                )))
                .badge(relation_label(edge.relation_type))
                .on_open({
                    let id = node.id;
                    let kind = view_kind(node.kind);
                    move |_, _, cx| {
                        navigate(Destination::Media(kind, id.get().to_string().into()), cx)
                    }
                })
                .into_any_element()
            })
            .collect();
        Some(section("Relations", wrap(cards, cx), cx))
    }

    /// The Social tab: the list activity around this media, loaded when the
    /// tab first opens. Each row names who did what and when.
    fn social_section(&self, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let social = self.social.read(cx);
        let rows: Vec<AnyElement> = match social.state() {
            state::ActivityFeedState::Loading => (0..4)
                .map(|index| {
                    div()
                        .id(("media-social-loading", index as usize))
                        .flex()
                        .items_center()
                        .min_w_0()
                        .gap(pad)
                        .py(pad / 2.)
                        .child(Skeleton::new().circle().size(theme.metrics.thumb))
                        .child(
                            Skeleton::new()
                                .w(theme.metrics.poster * 2.)
                                .h(theme.text(Text::Small)),
                        )
                        .into_any_element()
                })
                .collect(),
            state::ActivityFeedState::Failed(reason) => {
                let social = self.social.clone();
                vec![
                    Vacancy::new("The activity did not load")
                        .detail(reason.clone())
                        .icon(icons::path("icons/wifi-off.svg"))
                        .spoken("media-social-failed")
                        .action(
                            Button::new("media-social-retry")
                                .secondary()
                                .label("Try again")
                                .on_click(move |_, _, cx| {
                                    social.update(cx, |social, cx| social.retry(cx));
                                }),
                        )
                        .into_any_element(),
                ]
            }
            state::ActivityFeedState::Ready => social
                .items()
                .iter()
                .enumerate()
                .filter_map(|(index, activity)| {
                    let (user, line, at) = activity_row(activity)?;
                    Some(
                        div()
                            .id(("media-social-row", index))
                            .flex()
                            .items_center()
                            .min_w_0()
                            .gap(pad)
                            .py(pad / 2.)
                            .child(
                                Avatar::new(
                                    user.avatar
                                        .large
                                        .as_deref()
                                        .or(user.avatar.medium.as_deref())
                                        .map(SharedString::from),
                                )
                                .size(theme.metrics.thumb)
                                .fallback(icons::path("icons/user.svg")),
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
                                            .text_color(theme.foreground)
                                            .child(user.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(theme.text(Text::Small))
                                            .text_color(theme.muted_foreground)
                                            .child(line),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(theme.text(Text::Tiny))
                                    .font_features(tabular())
                                    .text_color(theme.muted_foreground)
                                    .child(relative_time(at)),
                            )
                            .into_any_element(),
                    )
                })
                .collect(),
        };
        let content = match rows.is_empty() {
            false => div()
                .flex()
                .flex_col()
                .min_w_0()
                .children(rows)
                .into_any_element(),
            true => quiet("No list activity around this title yet.", cx),
        };
        section("Social", content, cx)
    }

    /// The Reviews tab: one teaser card per review — title (AniList's
    /// `summary`), author with relative date, score, and a short body
    /// preview. The whole card opens the review's own page.
    fn reviews_section(&self, media: &Media, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        if media.reviews.is_empty() {
            return section("Reviews", quiet("No reviews yet.", cx), cx);
        }
        let cards: Vec<AnyElement> = media
            .reviews
            .iter()
            .enumerate()
            .map(|(index, review)| review_card(review, media, index, cx))
            .collect();
        section(
            "Reviews",
            div().flex().flex_col().min_w_0().gap(pad).children(cards),
            cx,
        )
    }

    /// The Stats tab: the site's score and status distributions as plain
    /// bar rows — quads only, token colours.
    fn stats_section(&self, media: &Media, cx: &Context<Self>) -> AnyElement {
        let Some(stats) = media.statistics.as_ref() else {
            return section("Stats", quiet("No statistics yet.", cx), cx);
        };
        if stats.score_distribution.is_empty() && stats.status_distribution.is_empty() {
            return section("Stats", quiet("No statistics yet.", cx), cx);
        }
        let theme = *cx.theme();
        let pad = theme.metrics.pad;

        let score_max = stats
            .score_distribution
            .iter()
            .filter_map(|bucket| bucket.amount)
            .max()
            .unwrap_or(0);
        let status_max = stats
            .status_distribution
            .iter()
            .filter_map(|bucket| bucket.amount)
            .max()
            .unwrap_or(0);

        let mut scores: Vec<&ScoreDistribution> = stats.score_distribution.iter().collect();
        scores.sort_by_key(|bucket| bucket.score.unwrap_or(0));
        let score_rows: Vec<AnyElement> = scores
            .iter()
            .filter(|bucket| bucket.amount.is_some_and(|amount| amount > 0))
            .map(|bucket| {
                bar_row(
                    match bucket.score {
                        Some(score) => format!("{score}%"),
                        None => "—".to_owned(),
                    },
                    bar_share(bucket.amount, score_max),
                    theme.primary,
                    bucket.amount.unwrap_or(0),
                    cx,
                )
            })
            .collect();

        let status_rows: Vec<AnyElement> = stats
            .status_distribution
            .iter()
            .filter(|bucket| bucket.amount.is_some_and(|amount| amount > 0))
            .map(|bucket| {
                let status = entry_status(bucket.status);
                bar_row(
                    status
                        .map(|status| status.name().to_owned())
                        .unwrap_or_else(|| "Unlisted".to_owned()),
                    bar_share(bucket.amount, status_max),
                    status
                        .map(|status| status.color(cx))
                        .unwrap_or(theme.muted_foreground),
                    bucket.amount.unwrap_or(0),
                    cx,
                )
            })
            .collect();

        let mut column = div().flex().flex_col().min_w_0().gap(pad * 2.);
        if !score_rows.is_empty() {
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(pad)
                    .child(
                        div()
                            .text_size(theme.text(Text::Small))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child("Score distribution"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .gap(pad / 2.)
                            .children(score_rows),
                    ),
            );
        }
        if !status_rows.is_empty() {
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(pad)
                    .child(
                        div()
                            .text_size(theme.text(Text::Small))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child("Status distribution"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .gap(pad / 2.)
                            .children(status_rows),
                    ),
            );
        }
        section("Stats", column, cx)
    }
}

// ---------------------------------------------------------------------------
// Section helpers (free functions so the shelf widths stay local to them)
// ---------------------------------------------------------------------------

/// A section heading over `content`, at the page's content inset.
fn section(title: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .px(theme.metrics.pad * 2.)
        .gap(theme.metrics.pad)
        .child(Label::new(title).eyebrow().font_weight(FontWeight::MEDIUM))
        .child(content)
        .into_any_element()
}

/// A quiet line, for a tab with nothing to show.
fn quiet(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    div()
        .min_w_0()
        .text_size(theme.text(Text::Small))
        .text_color(theme.muted_foreground)
        .child(text.into())
        .into_any_element()
}

/// A wrapping row of tiles, the gap two pads wide like the library grid's.
fn wrap(children: Vec<AnyElement>, cx: &App) -> AnyElement {
    let gap = cx.theme().metrics.pad * 2.;
    div()
        .flex()
        .flex_wrap()
        .gap(gap)
        .children(children)
        .into_any_element()
}

/// The bento cards' surface: a subtle lift off the page background using
/// the theme's muted surface, so it follows every theme and tint.
fn bento_surface(theme: &Theme) -> gpui::Hsla {
    ui::motion::mix(theme.background, theme.muted, 0.45)
}

/// One pill, the single style the page's chips share: genres, tags and
/// synonyms all render through this. `tint` mixes into the ground for a
/// mark (an adult tag), `None` keeps the plain muted pill.
fn chip(text: impl Into<SharedString>, tint: Option<gpui::Hsla>, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let text = text.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .min_w_0()
        .max_w_full()
        .h(theme.metrics.control_small)
        .px(theme.metrics.pad / 2.)
        .rounded(theme.radius)
        .bg(tint
            .map(|tint| ui::motion::mix(theme.muted, tint, 0.35))
            .unwrap_or(theme.muted))
        .text_size(theme.text(Text::Tiny))
        .text_color(theme.muted_foreground)
        .child(div().min_w_0().max_w_full().truncate().child(text))
        .into_any_element()
}

/// One person tile of a shelf: a portrait, a name and a role. Clicking the
/// tile opens the staff page.
fn person_tile(
    id: (&'static str, usize),
    staff_id: u32,
    image: Option<SharedString>,
    name: String,
    role: String,
    width: Pixels,
    cx: &App,
) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let label = format!("Open {name}");
    let destination_id = staff_id.to_string();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_col()
        .flex_none()
        .w(width)
        .rounded(theme.radius)
        .cursor_pointer()
        .hover(move |style| style.bg(theme.table_hover))
        .on_click(move |_, _, cx| {
            navigate(
                Destination::Staff(SharedString::from(destination_id.clone())),
                cx,
            )
        })
        .gap(pad / 4.)
        .child(
            Artwork::new(image)
                .id(id)
                .size(width)
                .wide(width * POSTER_RATIO)
                .fallback(icons::path("icons/user.svg")),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(theme.text(Text::Small))
                .text_color(theme.foreground)
                .child(name),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(theme.text(Text::Tiny))
                .text_color(theme.muted_foreground)
                .child(role),
        )
        .into_any_element()
}

/// The voice actor a character row credits for the chosen language.
struct CharacterCredit {
    staff_id: u32,
    name: String,
    image: Option<SharedString>,
    language: &'static str,
}

/// One row of the Characters grid: the character's square portrait, name
/// over role, then — when the chosen language credits one — the voice
/// actor's name over the language and their square portrait on the right.
/// Clicking the row opens the character page; clicking the voice actor opens
/// their staff page.
fn character_row(
    id: (&'static str, usize),
    character_id: u32,
    image: Option<SharedString>,
    name: String,
    role: &'static str,
    credit: Option<CharacterCredit>,
    cx: &App,
) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let thumb = theme.metrics.control * 2.;
    let label = format!("Open {name}");
    let destination_id = character_id.to_string();

    let mut row = div()
        .id(id)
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
                Destination::Character(SharedString::from(destination_id.clone())),
                cx,
            )
        })
        .child(
            Artwork::new(image)
                .id(("media-character-image", id.1))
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
                        .child(role),
                ),
        );

    if let Some(credit) = credit {
        let staff_id = credit.staff_id.to_string();
        let label = format!("Open {}", credit.name);
        let va = div()
            .id(("media-character-va-block", id.1))
            .role(Role::Button)
            .aria_label(label)
            .flex()
            .items_center()
            .min_w_0()
            .gap(pad)
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(move |style| style.bg(theme.table_hover))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                navigate(Destination::Staff(SharedString::from(staff_id.clone())), cx);
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_end()
                    .min_w_0()
                    .gap(pad / 4.)
                    .child(
                        div()
                            .max_w_full()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.text(Text::Small))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(credit.name),
                    )
                    .child(
                        div()
                            .max_w_full()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.text(Text::Tiny))
                            .text_color(theme.muted_foreground)
                            .child(credit.language),
                    ),
            )
            .child(
                Artwork::new(credit.image)
                    .id(("media-character-va", id.1))
                    .size(thumb)
                    .corner_radius(theme.radius)
                    .fallback(icons::path("icons/user.svg"))
                    .flex_none(),
            );
        row = row.child(va);
    }

    row.into_any_element()
}

/// The role a character edge credits, as the Characters tab names it.
fn role_label(role: CharacterRole) -> &'static str {
    match role {
        CharacterRole::Main => "Main",
        CharacterRole::Supporting => "Supporting",
        CharacterRole::Background => "Background",
        CharacterRole::Unknown => "Character",
    }
}

/// The description: AniList's pre-rendered HTML, parsed into the markdown
/// document tree and drawn natively.
fn description_section(media: &Media, cx: &App) -> Option<AnyElement> {
    let source = media.description.as_deref()?;
    if source.trim().is_empty() {
        return None;
    }
    let theme = *cx.theme();
    Some(section(
        "Description",
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(theme.metrics.pad)
            .child(Markdown::new(format!("media-description-{}", media.id.get()), source).muted()),
        cx,
    ))
}

/// The titles beyond the hero's: the romaji and native spellings and the
/// community's synonyms, as chips. The user-preferred and English titles
/// stay in the hero.
fn titles_section(media: &Media, cx: &App) -> Option<AnyElement> {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let preferred = media.display_title().unwrap_or_default();
    let english = media.title.english.as_deref();
    let mut rows: Vec<(SharedString, SharedString)> = Vec::new();
    for (name, value) in [
        ("Romaji", media.title.romaji.as_deref()),
        ("Native", media.title.native.as_deref()),
    ] {
        let Some(value) = value else {
            continue;
        };
        if value == preferred || rows.iter().any(|(_, seen)| seen.as_ref() == value) {
            continue;
        }
        rows.push((name.into(), value.into()));
    }
    let synonyms: Vec<SharedString> = media
        .synonyms
        .iter()
        .filter(|synonym| {
            synonym != &preferred && !english.is_some_and(|english| english == *synonym)
        })
        .map(|synonym| synonym.clone().into())
        .collect();
    if rows.is_empty() && synonyms.is_empty() {
        return None;
    }

    let mut column = div().flex().flex_col().min_w_0().gap(pad / 2.);
    for (name, value) in rows {
        column = column.child(
            div()
                .flex()
                .min_w_0()
                .gap(pad / 2.)
                .text_size(theme.text(Text::Small))
                .text_color(theme.muted_foreground)
                .child(div().flex_none().child(name))
                .child(div().min_w_0().truncate().child(value)),
        );
    }
    if !synonyms.is_empty() {
        column = column.child(
            div()
                .flex()
                .flex_wrap()
                .gap(pad / 2.)
                .children(synonyms.into_iter().map(|synonym| chip(synonym, None, cx))),
        );
    }
    Some(section("Titles", column, cx))
}

/// The label/value metadata rows shared by the classic Details section and
/// the bento Details card.
fn metadata_items(media: &Media) -> Vec<(&'static str, SharedString)> {
    let mut items: Vec<(&'static str, SharedString)> = Vec::new();

    items.push(("Format", format_label(media.format)));
    if let Some(source) = media.source {
        items.push(("Source", source_label(source)));
    }
    items.push(("Status", status_label(media.status)));
    let dates_label = match media.kind {
        state::MediaKind::Anime => "Aired",
        state::MediaKind::Manga => "Published",
    };
    items.push((dates_label, aired_label(media)));
    match media.kind {
        state::MediaKind::Anime => {
            if let Some(episodes) = media.episodes {
                let length = match media.duration {
                    Some(duration) => format!("{episodes} × {duration} min"),
                    None => format!("{episodes}"),
                };
                items.push(("Episodes", length.into()));
            }
        }
        state::MediaKind::Manga => {
            if let Some(chapters) = media.chapters {
                items.push(("Chapters", chapters.to_string().into()));
            }
            if let Some(volumes) = media.volumes {
                items.push(("Volumes", volumes.to_string().into()));
            }
        }
    }
    let main: Vec<&str> = media
        .studios
        .iter()
        .filter(|studio| studio.is_main)
        .map(|studio| studio.name.as_str())
        .collect();
    if !main.is_empty() {
        items.push(("Studios", main.join(", ").into()));
    }
    let producers: Vec<&str> = media
        .studios
        .iter()
        .filter(|studio| !studio.is_main)
        .map(|studio| studio.name.as_str())
        .collect();
    if !producers.is_empty() {
        items.push(("Producers", producers.join(", ").into()));
    }
    if let Some(country) = media.country_of_origin.as_deref() {
        items.push(("Country", country_label(country)));
    }
    if let Some(score) = media.average_score {
        items.push(("Average Score", format!("{score}%").into()));
    }
    if let Some(score) = media.mean_score {
        items.push(("Mean Score", format!("{score}%").into()));
    }
    if let Some(popularity) = media.popularity {
        items.push((
            "Popularity",
            format!("{} users", thousands(popularity)).into(),
        ));
    }
    if let Some(favourites) = media.favourites {
        items.push((
            "Favourites",
            format!("{} favourites", thousands(favourites)).into(),
        ));
    }
    items
}

/// The details grid: label/value pairs, two columns wide.
fn metadata_section(media: &Media, cx: &App) -> Option<AnyElement> {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let items = metadata_items(media);

    let grid = div()
        .grid()
        .grid_cols(match ui::compact_app(cx) {
            true => 1,
            false => 2,
        })
        .gap_x(pad * 3.)
        .gap_y(pad)
        .min_w_0()
        .children(items.into_iter().map(|(label, value)| {
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_size(theme.text(Text::Tiny))
                        .text_color(theme.muted_foreground)
                        .child(label),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(theme.text(Text::Small))
                        .text_color(theme.foreground)
                        .child(value),
                )
        }));
    Some(section("Details", grid, cx))
}

/// The tag a chip reads, ranked when the API gave one.
fn tag_text(tag: &MediaTag) -> SharedString {
    match tag.rank {
        Some(rank) if rank > 0 => format!("{} · {}%", tag.name, rank).into(),
        _ => tag.name.clone().into(),
    }
}

/// The tint a tag marks itself with: a spoiler tag wears the error-red
/// shade, an adult tag the warning tint, and a plain tag keeps the plain
/// pill.
fn tag_tint(tag: &MediaTag, theme: &Theme) -> Option<gpui::Hsla> {
    if tag.is_media_spoiler || tag.is_general_spoiler {
        Some(theme.status_error)
    } else {
        tag.is_adult.then_some(theme.status_warning)
    }
}

/// The external links: one row per link, opening in the browser.
fn links_section(media: &Media, cx: &App) -> Option<AnyElement> {
    if media.external_links.is_empty() {
        return None;
    }
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let rows: Vec<AnyElement> = media
        .external_links
        .iter()
        .enumerate()
        .filter_map(|(index, link)| {
            let url = SharedString::from(link.url.clone()?);
            let said = url.clone();
            Some(
                div()
                    .id(("media-link", index))
                    .role(Role::Button)
                    .aria_label(link.site.clone())
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_w_0()
                    .gap(pad)
                    .rounded(theme.radius)
                    .px(pad)
                    .py(pad / 2.)
                    .cursor_pointer()
                    .hover(move |style| style.bg(theme.muted))
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .child(
                        div()
                            .flex_none()
                            .text_size(theme.text(Text::Small))
                            .text_color(theme.foreground)
                            .child(link.site.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .min_w_0()
                            .gap(pad / 2.)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(theme.text(Text::Tiny))
                                    .text_color(theme.muted_foreground)
                                    .child(said),
                            )
                            .child(
                                svg()
                                    .path(icons::path("icons/external-link.svg"))
                                    .size(theme.text(Text::Small))
                                    .flex_none()
                                    .text_color(theme.muted_foreground),
                            ),
                    )
                    .into_any_element(),
            )
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    Some(section(
        "External Links",
        div().flex().flex_col().min_w_0().children(rows),
        cx,
    ))
}

/// One review card: a teaser that opens the review's own page on click.
/// The title is AniList's `summary`, over the author row (avatar, name,
/// relative date, score), the first [`REVIEW_PREVIEW`] body blocks and a
/// "Read review" hint. The whole card is the click target with the hover
/// glow; a review without an id stays informational.
fn review_card(review: &Review, media: &Media, index: usize, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    let doc = ui::markdown::parse(review.body.as_deref().unwrap_or_default());
    let shown: Vec<ui::markdown::Block> = doc.blocks.into_iter().take(REVIEW_PREVIEW).collect();
    let markdown_id = format!(
        "media-review-{}-{}",
        media.id.get(),
        review.id.unwrap_or(index as u32)
    );
    let kind = view_kind(media.kind);
    let target = review.id.map(|id| SharedString::from(id.to_string()));
    let title = review
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|summary| !summary.is_empty());
    let user = review.user.as_ref();

    div()
        .id(("media-review-card", index))
        .role(Role::Button)
        .aria_label(title.unwrap_or("Review").to_owned())
        .flex()
        .flex_col()
        .min_w_0()
        .gap(pad / 2.)
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .p(pad)
        .when(target.is_some(), |card| card.cursor_pointer())
        .when_some(target, |card, id| {
            card.on_click(move |_, _, cx| navigate(Destination::Review(kind, id.clone()), cx))
        })
        .child(
            div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(pad)
                .child(
                    Avatar::new(user.and_then(|user| {
                        user.avatar
                            .large
                            .as_deref()
                            .or(user.avatar.medium.as_deref())
                    }))
                    .size(theme.metrics.thumb)
                    .fallback(icons::path("icons/user.svg")),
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
                                .text_color(theme.foreground)
                                .child(
                                    user.map(|user| user.name.clone())
                                        .unwrap_or_else(|| "Someone".into()),
                                ),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.text(Text::Tiny))
                                .text_color(theme.muted_foreground)
                                .child(relative_time(review.created_at)),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(theme.text(Text::Small))
                        .font_features(tabular())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(match review.score {
                            Some(score) => SharedString::from(format!("{score} / 100")),
                            None => SharedString::from("Unscored"),
                        }),
                ),
        )
        .when_some(title, |card, title| {
            card.child(
                div()
                    .min_w_0()
                    .text_size(theme.text(Text::Body))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(title.to_owned()),
            )
        })
        .when(!shown.is_empty(), |card| {
            card.child(
                div().flex().flex_col().min_w_0().gap(pad / 2.).child(
                    Markdown::from_blocks(markdown_id, shown)
                        .muted()
                        .size(Text::Small),
                ),
            )
        })
        .when(review.id.is_some(), |card| {
            card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .min_w_0()
                    .gap(pad / 2.)
                    .text_size(theme.text(Text::Small))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.primary)
                    .child("Read review")
                    .child(
                        svg()
                            .path(icons::path("icons/chevron-right.svg"))
                            .size(theme.text(Text::Small))
                            .flex_none()
                            .text_color(theme.primary),
                    ),
            )
        })
        .glowed(theme.table_hover)
        .into_any_element()
}

/// One bar row of the Stats tab: the label, the quad scaled to the group's
/// largest amount, and the count.
fn bar_row(label: String, share: f32, tint: gpui::Hsla, amount: u32, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let pad = theme.metrics.pad;
    div()
        .flex()
        .items_center()
        .min_w_0()
        .gap(pad)
        .child(
            div()
                .w(theme.metrics.control_small * 2.5)
                .flex_none()
                .text_size(theme.text(Text::Tiny))
                .font_features(tabular())
                .text_color(theme.muted_foreground)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h(theme.metrics.control_small / 2.)
                .rounded(theme.radius)
                .bg(theme.muted)
                .child(
                    div()
                        .h_full()
                        .w(relative(share.clamp(0.02, 1.)))
                        .rounded(theme.radius)
                        .bg(tint),
                ),
        )
        .child(
            div()
                .flex_none()
                .w(theme.metrics.control_small * 2.)
                .text_size(theme.text(Text::Tiny))
                .font_features(tabular())
                .text_color(theme.muted_foreground)
                .child(thousands(amount)),
        )
        .into_any_element()
}

/// A bar's share of its group: the bucket's amount over the largest one in
/// the same distribution, with zero amounts reading as a sliver.
fn bar_share(amount: Option<u32>, max: u32) -> f32 {
    match (amount.unwrap_or(0), max) {
        (amount, max) if max > 0 && amount > 0 => amount as f32 / max as f32,
        _ => 0.,
    }
}

/// What one activity row reads: the author, the line under their name and
/// the stamp. `None` for an activity kind the tab does not show.
fn activity_row(activity: &state::Activity) -> Option<(&state::UserSummary, String, Option<u64>)> {
    match activity {
        state::Activity::List {
            user,
            status,
            progress,
            created_at,
            ..
        } => {
            let mut line = status.clone().unwrap_or_default();
            if let Some(progress) = progress {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(progress);
            }
            if line.is_empty() {
                line = "updated their list".to_owned();
            }
            Some((user.as_ref()?, line, Some(*created_at)))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// The honest empty states
// ---------------------------------------------------------------------------

impl MediaView {
    /// The skeleton a loading page shows, shaped like the bento dashboard to
    /// come: tab bar strip, then the same rail-and-main cards (or the narrow
    /// stacked order) with placeholder lines and controls inside the same
    /// surfaces.
    fn loading_page(&self, content_w: Pixels, cx: &Context<Self>) -> AnyElement {
        let theme = *cx.theme();
        let pad = theme.metrics.pad;
        let inset = theme.metrics.inset;
        let poster = theme.metrics.poster;
        let gap = pad * 2.;
        let inner_w = (content_w - pad * 4.).max(px(1.));
        let surface = bento_surface(&theme);

        let panel = |width: Pixels| {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(width)
                .min_w_0()
                .gap(pad)
                .p(inset)
                .rounded(theme.radius)
                .bg(surface)
                .border_1()
                .border_color(theme.border)
        };

        let cover_card = |width: Pixels, height: Pixels| {
            div()
                .flex()
                .flex_none()
                .w(width)
                .h(height)
                .min_w_0()
                .rounded(theme.radius)
                .overflow_hidden()
                .border_1()
                .border_color(theme.border)
                .child(Skeleton::new().w(width).h(height).rounded(theme.radius))
                .into_any_element()
        };

        let title_card = |width: Pixels| {
            let body = (width - inset * 2.).max(px(1.));
            panel(width)
                .child(
                    Skeleton::new()
                        .w((body * 0.25).min(poster))
                        .h(theme.text(Text::Tiny)),
                )
                .child(
                    Skeleton::new()
                        .w((body * 0.65).min(body))
                        .h(theme.text(Text::Title)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(pad / 2.)
                        .children((0..4).map(|_| {
                            Skeleton::new()
                                .w(poster * 0.45)
                                .h(theme.metrics.control_small)
                        })),
                )
                .child(
                    Skeleton::new()
                        .w((body * 0.45).min(body))
                        .h(theme.text(Text::Small)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(pad)
                        .child(
                            Skeleton::new()
                                .w(theme.metrics.control * 5.)
                                .h(theme.metrics.control),
                        )
                        .child(
                            Skeleton::new()
                                .w(theme.metrics.control * 6.)
                                .h(theme.metrics.control),
                        ),
                )
                .into_any_element()
        };

        let synopsis_card = |width: Pixels| {
            let body = (width - inset * 2.).max(px(1.));
            panel(width)
                .child(
                    Skeleton::new()
                        .w((body * 0.3).min(poster))
                        .h(theme.text(Text::Tiny)),
                )
                .children((0..5).map(|index| {
                    let share = if index == 4 { 0.58 } else { 0.94 };
                    Skeleton::new().w(body * share).h(theme.text(Text::Small))
                }))
                .into_any_element()
        };

        let tags_card = |width: Pixels| {
            let body = (width - inset * 2.).max(px(1.));
            let chip_w = (body / 3.6).max(px(28.));
            panel(width)
                .child(
                    Skeleton::new()
                        .w((body * 0.22).min(poster))
                        .h(theme.text(Text::Tiny)),
                )
                .children((0..2).map(|_| {
                    div().flex().gap(pad / 2.).children(
                        (0..3).map(|_| Skeleton::new().w(chip_w).h(theme.metrics.control_small)),
                    )
                }))
                .into_any_element()
        };

        let details_card = |width: Pixels| {
            let body = (width - inset * 2.).max(px(1.));
            let label_w = (body * 0.3).max(px(36.)).min(body);
            let value_w = (body * 0.4).max(px(48.)).min(body);
            panel(width)
                .child(
                    Skeleton::new()
                        .w((body * 0.22).min(poster))
                        .h(theme.text(Text::Tiny)),
                )
                .children((0..6).map(|_| {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .gap(pad)
                        .child(Skeleton::new().w(label_w).h(theme.text(Text::Tiny)))
                        .child(Skeleton::new().w(value_w).h(theme.text(Text::Tiny)))
                }))
                .into_any_element()
        };

        let links_card = |width: Pixels| {
            let body = (width - inset * 2.).max(px(1.));
            panel(width)
                .child(
                    Skeleton::new()
                        .w((body * 0.28).min(poster))
                        .h(theme.text(Text::Tiny)),
                )
                .children((0..2).map(|_| {
                    div()
                        .flex()
                        .items_center()
                        .gap(pad)
                        .child(
                            Skeleton::new()
                                .w(theme.metrics.control_small)
                                .h(theme.metrics.control_small),
                        )
                        .child(
                            Skeleton::new()
                                .w((body * 0.55).min(body))
                                .h(theme.text(Text::Small)),
                        )
                }))
                .into_any_element()
        };

        let titles_card = |width: Pixels| {
            let body = (width - inset * 2.).max(px(1.));
            panel(width)
                .child(
                    Skeleton::new()
                        .w((body * 0.22).min(poster))
                        .h(theme.text(Text::Tiny)),
                )
                .children((0..3).map(|_| {
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .gap(pad / 4.)
                        .child(
                            Skeleton::new()
                                .w((body * 0.25).min(body))
                                .h(theme.text(Text::Tiny)),
                        )
                        .child(
                            Skeleton::new()
                                .w((body * 0.72).min(body))
                                .h(theme.text(Text::Small)),
                        )
                }))
                .into_any_element()
        };

        let grid: AnyElement = if content_w >= BENTO_WIDE_WIDTH {
            let rail_w = (inner_w * BENTO_RIGHT_SHARE)
                .min(px(350.))
                .max(px(220.))
                .min(inner_w);
            let main_w = (inner_w - gap - rail_w).max(px(1.));
            let synopsis_w = (main_w * 0.6).max(px(200.)).min(main_w);
            let details_w = (main_w - synopsis_w - gap).max(px(180.));
            let cover_h = rail_w * POSTER_RATIO;

            let left_column = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(gap)
                .child(synopsis_card(synopsis_w))
                .child(tags_card(synopsis_w));
            let right_column = div()
                .flex()
                .flex_col()
                .w(details_w)
                .flex_none()
                .min_w_0()
                .gap(gap)
                .child(details_card(details_w))
                .child(links_card(details_w));
            let row2 = div()
                .flex()
                .items_start()
                .w_full()
                .min_w_0()
                .gap(gap)
                .child(left_column)
                .child(right_column);
            let main = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(gap)
                .child(title_card(main_w))
                .child(row2);
            let rail = div()
                .flex()
                .flex_col()
                .w(rail_w)
                .flex_none()
                .min_h_0()
                .gap(gap)
                .child(cover_card(rail_w, cover_h))
                .child(titles_card(rail_w));
            div()
                .flex()
                .items_start()
                .w_full()
                .min_w_0()
                .gap(gap)
                .child(rail)
                .child(main)
                .into_any_element()
        } else {
            let cover_w = (poster * 2.).min(inner_w);
            let cover_h = cover_w * POSTER_RATIO;
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(gap)
                .child(title_card(inner_w))
                .child(
                    div()
                        .flex()
                        .w_full()
                        .justify_center()
                        .child(cover_card(cover_w, cover_h)),
                )
                .child(synopsis_card(inner_w))
                .child(tags_card(inner_w))
                .child(details_card(inner_w))
                .child(links_card(inner_w))
                .child(titles_card(inner_w))
                .into_any_element()
        };

        let tabs = Skeleton::new()
            .w(poster * 3.)
            .max_w(relative(1.))
            .h(theme.metrics.control);
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                Scroller::new("media-scroll", &self.bar)
                    .hold()
                    .fade_scrolled(theme.metrics.inset)
                    .fade_remaining(theme.metrics.inset)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(content_w)
                            .min_w_0()
                            .pb(pad * 4.)
                            .gap(gap)
                            .child(div().flex().px(pad * 2.).w_full().flex_none().child(tabs))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .w_full()
                                    .min_w_0()
                                    .gap(gap)
                                    .child(div().px(pad * 2.).w_full().child(grid)),
                            ),
                    ),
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
                Vacancy::new("This title did not load")
                    .detail(reason)
                    .icon(icons::path("icons/wifi-off.svg"))
                    .spoken("media-failed-vacancy")
                    .action(
                        Button::new("media-retry")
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
                Vacancy::new("That is not an AniList id")
                    .detail(format!("“{raw}” does not name a media page."))
                    .icon(icons::path("icons/info.svg"))
                    .spoken("media-invalid-vacancy"),
            )
            .into_any_element()
    }
}

impl Render for MediaView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        let sides = Chrome::sides(theme.metrics.pad, window, cx);
        let content_w = content_width(window, cx);
        let available =
            (Chrome::page(window, cx) - theme.metrics.pad * 2.).max(theme.metrics.poster * 2.);
        let extra = ((available - content_w) / 2.).max(Pixels::ZERO);
        let hidden = self.tab_hidden(window, cx);

        let state = self.details.read(cx).state().cloned();
        let media = self.parsed.and_then(|id| self.details.read(cx).media(id));

        let body: AnyElement = if let Some(raw) = self.invalid.clone() {
            self.invalid_page(&raw, cx)
        } else if let (Some(_), Some(DetailsState::Ready)) = (self.parsed, state.as_ref()) {
            match media {
                Some(media) => self.page(&media, content_w, hidden, cx),
                None => self.failure_page("The page was not ready.", cx),
            }
        } else if let Some(DetailsState::Failed(reason)) = state.as_ref() {
            self.failure_page(reason, cx)
        } else {
            self.loading_page(content_w, cx)
        };

        let editor = self
            .editor
            .is_editing()
            .then(|| entry_editor::editor_modal(self, window, cx));

        div()
            .id("media-screen")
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
            .pl(sides.left + extra)
            .pr(sides.right + extra)
            .pt(theme.metrics.pad * 1.5)
            .pb(theme.metrics.pad * 3.)
            .child(body)
            .children(editor)
    }
}

// ---------------------------------------------------------------------------
// Small vocabularies and label builders
// ---------------------------------------------------------------------------

/// The view kind a wire kind stands for: the wire's `Media.kind` and the
/// router's `MediaKind` are two spellings of the same two choices.
fn view_kind(kind: state::MediaKind) -> MediaKind {
    match kind {
        state::MediaKind::Anime => MediaKind::Anime,
        state::MediaKind::Manga => MediaKind::Manga,
    }
}

/// The wire kind a view kind stands for — the other way of [`view_kind`].
fn state_kind(kind: MediaKind) -> state::MediaKind {
    match kind {
        MediaKind::Anime => state::MediaKind::Anime,
        MediaKind::Manga => state::MediaKind::Manga,
    }
}

/// The cover address of a media, best size first.
fn cover_url(media: &Media) -> Option<SharedString> {
    let cover = &media.cover_image;
    cover
        .extra_large
        .as_deref()
        .or(cover.large.as_deref())
        .or(cover.medium.as_deref())
        .map(SharedString::from)
}

/// The one-line metadata under the title: format · length · status · season.
fn meta_line(media: &Media, cx: &App) -> AnyElement {
    let theme = *cx.theme();
    let mut parts: Vec<String> = vec![format_label(media.format).to_string()];
    match media.kind {
        state::MediaKind::Anime => {
            if let Some(episodes) = media.episodes {
                parts.push(match media.duration {
                    Some(duration) => format!("{episodes} × {duration} min"),
                    None => format!("{episodes} episodes"),
                });
            }
        }
        state::MediaKind::Manga => {
            let mut length = Vec::new();
            if let Some(chapters) = media.chapters {
                length.push(format!("{chapters} chapters"));
            }
            if let Some(volumes) = media.volumes {
                length.push(format!("{volumes} volumes"));
            }
            if !length.is_empty() {
                parts.push(length.join(" · "));
            }
        }
    }
    parts.push(status_label(media.status).to_string());
    if media.season.is_some() || media.season_year.is_some() {
        let season = media
            .season
            .map(|season| season_label(season).to_string())
            .unwrap_or_default();
        let year = media
            .season_year
            .map(|year| year.to_string())
            .unwrap_or_default();
        parts.push(match (season.is_empty(), year.is_empty()) {
            (false, false) => format!("{season} {year}"),
            (false, true) => season,
            (true, false) => year,
            (true, true) => String::new(),
        });
    }
    parts.retain(|part| !part.is_empty());
    div()
        .min_w_0()
        .text_size(theme.text(Text::Small))
        .text_color(theme.muted_foreground)
        .child(parts.join(" · "))
        .into_any_element()
}

/// The countdown a next airing reads as: "EP 12 in 2d 4h 46m", dropping the
/// parts that are zero past the largest running one.
pub(crate) fn countdown_label(next: &NextAiring) -> String {
    let seconds = next.countdown_seconds;
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    let tail = match (days, hours, minutes) {
        (d, h, m) if d > 0 => format!("{d}d {h}h {m}m"),
        (0, h, m) if h > 0 => format!("{h}h {m}m"),
        (0, 0, m) => format!("{m}m"),
        _ => String::new(),
    };
    format!("EP {} in {}", next.episode, tail)
}

/// An airing/publishing range: both dates, or the honest hole where one is
/// missing ("ongoing" only while the API says the media is still releasing).
fn aired_label(media: &Media) -> SharedString {
    let start = date_label(media.start_date);
    match (media.start_date.is_some(), media.end_date) {
        (true, Some(end)) => format!("{start} → {}", date_label(Some(end))).into(),
        (true, None) if media.status == state::MediaStatus::Releasing => {
            format!("{start} → ongoing").into()
        }
        (true, None) => format!("{start} → ?").into(),
        (false, _) if media.status == state::MediaStatus::NotYetReleased => "Not yet aired".into(),
        _ => "Unknown".into(),
    }
}

/// A fuzzy date as AniList spells it: "Oct 2, 2026", "Oct 2026", "2026",
/// "TBA" when nothing is known.
fn date_label(date: Option<FuzzyDate>) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let Some(date) = date else {
        return "TBA".to_owned();
    };
    let year = match date.year {
        Some(year) => year.to_string(),
        None => return "TBA".to_owned(),
    };
    let month = date
        .month
        .and_then(|month| MONTHS.get((month as usize).clamp(1, 12) - 1).copied());
    let day = date.day;
    match (month, day) {
        (Some(month), Some(day)) => format!("{month} {day}, {year}"),
        (Some(month), None) => format!("{month} {year}"),
        (None, _) => year,
    }
}

/// Groups a number with thousands separators, so "128430" reads as a count.
fn thousands(value: u32) -> String {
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

/// The relation's label, as the details page names it.
fn relation_label(relation: MediaRelation) -> &'static str {
    match relation {
        MediaRelation::Adaptation => "Adaptation",
        MediaRelation::Prequel => "Prequel",
        MediaRelation::Sequel => "Sequel",
        MediaRelation::Parent => "Parent",
        MediaRelation::SideStory => "Side story",
        MediaRelation::Character => "Character",
        MediaRelation::Summary => "Summary",
        MediaRelation::Alternative => "Alternative",
        MediaRelation::SpinOff => "Spin-off",
        MediaRelation::Source => "Source",
        MediaRelation::Compilation => "Compilation",
        MediaRelation::Contains => "Contains",
        MediaRelation::SameUniverse => "Same universe",
        MediaRelation::Other | MediaRelation::Unknown => "Related",
    }
}

/// The adaptation source's label.
fn source_label(source: MediaSource) -> SharedString {
    match source {
        MediaSource::Original => "Original",
        MediaSource::Manga => "Manga",
        MediaSource::LightNovel => "Light novel",
        MediaSource::VisualNovel => "Visual novel",
        MediaSource::VideoGame => "Video game",
        MediaSource::Novel => "Novel",
        MediaSource::Doujinshi => "Doujinshi",
        MediaSource::Anime => "Anime",
        MediaSource::WebNovel => "Web novel",
        MediaSource::LiveAction => "Live action",
        MediaSource::Game => "Game",
        MediaSource::Comic => "Comic",
        MediaSource::MultimediaProject => "Multimedia project",
        MediaSource::PictureBook => "Picture book",
        MediaSource::Other | MediaSource::Unknown => "Other",
    }
    .into()
}

/// The address a trailer opens in the browser, for the two hosts the API
/// documents. Anything else stays unopened rather than guessed at.
fn trailer_url(trailer: &Trailer) -> Option<SharedString> {
    let id = trailer.id.as_deref()?.trim();
    if id.is_empty() {
        return None;
    }
    let url = match trailer
        .site
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("youtube") => format!("https://www.youtube.com/watch?v={id}"),
        Some("dailymotion") => format!("https://www.dailymotion.com/video/{id}"),
        _ => return None,
    };
    Some(url.into())
}

/// The view-side status a list status stands for, or `None` for the unknown
/// one — the same mapping the library screen runs.
fn entry_status(status: MediaListStatus) -> Option<Status> {
    Some(match status {
        MediaListStatus::Current => Status::Current,
        MediaListStatus::Planning => Status::Planning,
        MediaListStatus::Completed => Status::Completed,
        MediaListStatus::Paused => Status::Paused,
        MediaListStatus::Dropped => Status::Dropped,
        MediaListStatus::Repeating => Status::Repeating,
        MediaListStatus::Unknown => return None,
    })
}

/// The length the progress counts against for a kind: the details page's
/// number when it is on hand, the entry's own otherwise.
fn total_length(media: Option<&Media>, entry: &MediaListEntry, kind: MediaKind) -> Option<u32> {
    let from_page = media.map(|media| match kind {
        MediaKind::Anime => media.episodes,
        MediaKind::Manga => media.chapters,
    });
    from_page.flatten().or_else(|| {
        entry.media.as_ref().and_then(|media| match kind {
            MediaKind::Anime => media.episodes,
            MediaKind::Manga => media.chapters,
        })
    })
}
