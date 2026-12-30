//! The Explore page's in-page search: one query across anime, manga,
//! characters, staff and users, as reactive state.
//!
//! Built on first use into a [`Global`], like [`Search`](crate::Search) but
//! with one active kind at a time: [`ExploreKind`] picks the channel, and a
//! query is answered for that kind only. The page keeps its [`ExploreShelf`]
//! shelves for browsing; this store only answers a non-empty search. `ensure`
//! fetches a query not answered for the current kind, `set_kind` refetches at
//! once, `retry` starts a failed load over and `load_more` appends the next
//! page. An empty query never fetches.

use std::sync::Arc;

use anilist::error::ApiError;
use anilist::model::activity::UserSummary;
use anilist::model::media::Media;
use anilist::model::paging::{Page, Paged};
use anilist::model::people::{CharacterSummary, StaffSummary};
use anilist::{AniList, MediaOps, PeopleOps, SearchQuery};
use gpui::{App, AppContext as _, Context, Entity, Global, Task};

use crate::AniListApp;
use crate::MediaKind;
use crate::io::Io;
use crate::network::Network;
use crate::search::SearchState;

/// How many results one page asks for.
const PER_PAGE: u32 = 24;

/// Which channel the Explore search is querying.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExploreKind {
    Anime,
    Manga,
    Characters,
    Staff,
    Users,
}

impl ExploreKind {
    /// Every kind, in the search bar's order.
    pub const ALL: [Self; 5] = [
        Self::Anime,
        Self::Manga,
        Self::Characters,
        Self::Staff,
        Self::Users,
    ];

    /// The kind's name in the search kind switcher.
    pub fn label(self) -> &'static str {
        match self {
            Self::Anime => "Anime",
            Self::Manga => "Manga",
            Self::Characters => "Characters",
            Self::Staff => "Staff",
            Self::Users => "Users",
        }
    }

    /// The media-kind filter for the two media kinds; `None` for people.
    pub fn media_kind(self) -> Option<MediaKind> {
        match self {
            Self::Anime => Some(MediaKind::Anime),
            Self::Manga => Some(MediaKind::Manga),
            Self::Characters | Self::Staff | Self::Users => None,
        }
    }
}

/// One page of results across the five kinds, as a load carries it.
enum FetchedPage {
    Media(Paged<Vec<Media>>),
    Characters(Paged<Vec<CharacterSummary>>),
    Staff(Paged<Vec<StaffSummary>>),
    Users(Paged<Vec<UserSummary>>),
}

impl FetchedPage {
    fn has_next(&self) -> bool {
        match self {
            Self::Media(page) => page.has_next,
            Self::Characters(page) => page.has_next,
            Self::Staff(page) => page.has_next,
            Self::Users(page) => page.has_next,
        }
    }
}

/// What the Explore page's search found on AniList for one kind, one page at
/// a time.
pub struct ExploreSearch {
    io: Io,
    api: Arc<AniList>,
    /// The query typed in the Explore search field, trimmed.
    query: String,
    /// The kind the results belong to.
    kind: ExploreKind,
    /// What the loaded results reply to: the query and kind of the last
    /// landed load. `ensure` fetches only while this is behind.
    answered: Option<(String, ExploreKind)>,
    /// The page the loaded tail reaches, 1-based.
    page: u32,
    has_next: bool,
    appending: bool,
    state: SearchState,
    media: Vec<Media>,
    characters: Vec<CharacterSummary>,
    staff: Vec<StaffSummary>,
    users: Vec<UserSummary>,
    /// Bumped on every new question so a superseded reply never applies.
    generation: u64,
    task: Option<Task<()>>,
}

struct Installed(Entity<ExploreSearch>);

impl Global for Installed {}

impl ExploreSearch {
    /// Builds the store with an empty query; it fetches nothing until the
    /// page asks.
    pub fn new(io: Io, api: Arc<AniList>, cx: &mut Context<Self>) -> Self {
        let _ = cx;
        Self {
            io,
            api,
            query: String::new(),
            kind: ExploreKind::Anime,
            answered: None,
            page: 1,
            has_next: false,
            appending: false,
            state: SearchState::Loading,
            media: Vec::new(),
            characters: Vec::new(),
            staff: Vec::new(),
            users: Vec::new(),
            generation: 0,
            task: None,
        }
    }

    /// The Explore search store of the running app, built on first use.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(installed) = cx.try_global::<Installed>() {
            return installed.0.clone();
        }
        let (io, api) = {
            let app = AniListApp::global(cx);
            (app.io.clone(), app.api.clone())
        };
        let entity = cx.new(|cx| Self::new(io, api, cx));
        cx.set_global(Installed(entity.clone()));
        entity
    }

    // -------------------------------------------------------------- status

    /// The query the field handed over, trimmed.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The kind the results (or the next load) belong to.
    pub fn kind(&self) -> ExploreKind {
        self.kind
    }

    /// The load lifecycle of the current query and kind.
    pub fn state(&self) -> &SearchState {
        &self.state
    }

    /// Whether a first page is under way.
    pub fn is_loading(&self) -> bool {
        matches!(self.state, SearchState::Loading) && !self.appending
    }

    /// Whether a load-more is under way, which the page's tail reflects.
    pub fn is_appending(&self) -> bool {
        self.appending
    }

    /// Why the last load failed, if it did.
    pub fn error(&self) -> Option<&str> {
        match &self.state {
            SearchState::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// Whether AniList reports a page after the one loaded.
    pub fn has_next(&self) -> bool {
        self.has_next
    }

    /// The anime results loaded so far; empty while another kind is active.
    pub fn media(&self) -> &[Media] {
        &self.media
    }

    /// The character results loaded so far; empty while another kind is
    /// active.
    pub fn characters(&self) -> &[CharacterSummary] {
        &self.characters
    }

    /// The staff results loaded so far; empty while another kind is active.
    pub fn staff(&self) -> &[StaffSummary] {
        &self.staff
    }

    /// The user results loaded so far; empty while another kind is active.
    pub fn users(&self) -> &[UserSummary] {
        &self.users
    }

    // --------------------------------------------------------------- input

    /// Takes the field's typed query. No fetch runs here (and an empty query
    /// never fetches): the screen's next `ensure` asks for it. An unchanged
    /// query costs nothing.
    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        let query = query.trim();
        if self.query == query {
            return;
        }
        self.query = query.to_owned();
        self.invalidate(cx);
    }

    /// Sets the kind and asks for the results again at once when a query is
    /// in force.
    pub fn set_kind(&mut self, kind: ExploreKind, cx: &mut Context<Self>) {
        if self.kind == kind {
            return;
        }
        self.kind = kind;
        self.invalidate(cx);
        self.ensure(cx);
    }

    /// Makes sure the screen has the answer to the current query and kind: a
    /// question not answered yet loads, a loaded one is kept, and a failed
    /// one waits for `retry` (or `load_more` for a failed tail). An empty
    /// query never loads.
    pub fn ensure(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() || self.query.is_empty() {
            return;
        }
        let answered = self
            .answered
            .as_ref()
            .is_some_and(|(query, kind)| query == &self.query && *kind == self.kind);
        if matches!(self.state, SearchState::Ready) && answered {
            return;
        }
        if !matches!(self.state, SearchState::Loading) {
            return;
        }
        self.load(1, false, cx);
    }

    /// Loads again from the first page. A failed load answers nothing, so
    /// this is its way back.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() || self.query.is_empty() {
            return;
        }
        self.load(1, false, cx);
    }

    /// Appends the page after the one loaded, while AniList reports more. A
    /// failed tail keeps the results it stands behind and retries here.
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() || !self.has_next || self.query.is_empty() {
            return;
        }
        self.load(self.page + 1, true, cx);
    }

    /// Drops the results of the previous question/kind and cancels a load in
    /// flight, so the next `ensure` asks again.
    fn invalidate(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.clear_results();
        self.has_next = false;
        self.answered = None;
        self.appending = false;
        self.page = 1;
        self.state = SearchState::Loading;
        self.generation += 1;
        cx.notify();
    }

    fn clear_results(&mut self) {
        self.media.clear();
        self.characters.clear();
        self.staff.clear();
        self.users.clear();
    }

    // ---------------------------------------------------------------- load

    /// Fetches one page of the current query and kind. A first page
    /// replaces the results and speaks through the store's state; a later
    /// one appends and speaks through the page's tail.
    fn load(&mut self, page: u32, appending: bool, cx: &mut Context<Self>) {
        self.task = None;
        if appending {
            self.appending = true;
        } else {
            self.appending = false;
            self.clear_results();
            self.has_next = false;
            self.state = SearchState::Loading;
        }
        cx.notify();
        self.generation += 1;
        let generation = self.generation;
        let text = self.query.clone();
        let kind = self.kind;
        let request = Page::new(page, PER_PAGE);
        let api = self.api.clone();
        self.task = Some(self.io.load(
            async move {
                let landing = match kind {
                    ExploreKind::Anime => api
                        .search(
                            SearchQuery {
                                text,
                                kind: Some(MediaKind::Anime),
                            },
                            request,
                        )
                        .await
                        .map(FetchedPage::Media),
                    ExploreKind::Manga => api
                        .search(
                            SearchQuery {
                                text,
                                kind: Some(MediaKind::Manga),
                            },
                            request,
                        )
                        .await
                        .map(FetchedPage::Media),
                    ExploreKind::Characters => api
                        .search_characters(&text, request)
                        .await
                        .map(FetchedPage::Characters),
                    ExploreKind::Staff => api
                        .search_staff(&text, request)
                        .await
                        .map(FetchedPage::Staff),
                    ExploreKind::Users => api
                        .search_users(&text, request)
                        .await
                        .map(FetchedPage::Users),
                };
                Ok::<Result<FetchedPage, ApiError>, anyhow::Error>(landing)
            },
            move |this, result, cx| this.apply(generation, page, appending, result, cx),
            cx,
        ));
    }

    fn apply(
        &mut self,
        generation: u64,
        page: u32,
        appending: bool,
        result: anyhow::Result<Result<FetchedPage, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        // A superseded load is stale; drop it without touching state.
        if generation != self.generation {
            return;
        }
        // The slot is this load's to free, whatever its answer is worth.
        self.task = None;
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(landing) => {
                let has_next = landing.has_next();
                match landing {
                    FetchedPage::Media(landing) => {
                        if appending {
                            self.media.extend(landing.items);
                        } else {
                            self.media = landing.items;
                        }
                    }
                    FetchedPage::Characters(landing) => {
                        if appending {
                            self.characters.extend(landing.items);
                        } else {
                            self.characters = landing.items;
                        }
                    }
                    FetchedPage::Staff(landing) => {
                        if appending {
                            self.staff.extend(landing.items);
                        } else {
                            self.staff = landing.items;
                        }
                    }
                    FetchedPage::Users(landing) => {
                        if appending {
                            self.users.extend(landing.items);
                        } else {
                            self.users = landing.items;
                        }
                    }
                }
                self.has_next = has_next;
                self.page = page;
                self.answered = Some((self.query.clone(), self.kind));
                self.appending = false;
                self.state = SearchState::Ready;
                Network::reached(cx);
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.appending = false;
                self.state = SearchState::Failed(reason);
            }
        }
        cx.notify();
    }
}
