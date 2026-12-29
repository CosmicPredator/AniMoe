//! The global search: the query the title bar holds, and the page of results
//! the Search screen shows, as reactive state.
//!
//! Built on first use into a [`Global`], shaped like [`Trending`] but for a
//! query that changes under it. The title bar's field hands its text to
//! [`Search::set_query`] on Enter and navigates to the Search screen — the
//! store itself fetches nothing there. The screen asks [`Search::ensure`]
//! while it is on view: a query not answered yet loads, a kind re-pick loads
//! at once through [`Search::set_kind`], a failed load retries from the
//! page, and `Load more` asks [`Search::load_more`] to append the next page.

use std::sync::Arc;

use anilist::error::ApiError;
use anilist::model::media::Media;
use anilist::model::paging::{Page, Paged};
use anilist::{AniList, MediaOps, SearchQuery};
use gpui::{App, AppContext as _, Context, Entity, Global, Task};

use crate::AniListApp;
use crate::MediaKind;
use crate::io::Io;
use crate::network::Network;

/// How many results one page asks for: a grid page reads well at, one page
/// under the API's own 50 ceiling.
const PER_PAGE: u32 = 24;

/// One page of results, as a load carries it.
type Fetched = Result<Paged<Vec<Media>>, ApiError>;

/// Load lifecycle of the results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchState {
    /// A load is under way — or none ever started because no page asked.
    Loading,
    /// The results are loaded.
    Ready,
    /// The last load failed for this reason.
    Failed(String),
}

/// What the title bar's query found on AniList, one page at a time.
pub struct Search {
    io: Io,
    api: Arc<AniList>,
    /// The query the bar last handed over, trimmed; empty until one did.
    query: String,
    /// The kind filter in force: `None` is All.
    kind: Option<MediaKind>,
    /// What the loaded answers reply to: the query and kind of the last
    /// landed load. `ensure` fetches only while this is behind.
    answered: Option<(String, Option<MediaKind>)>,
    /// The page the loaded tail reaches, 1-based, so `load_more` asks for
    /// the one after it.
    page: u32,
    /// Whether the load in flight appends, which the page's tail reflects.
    appending: bool,
    state: SearchState,
    items: Vec<Media>,
    /// Whether AniList reports a page after the one loaded.
    has_next: bool,
    /// Bumped on every new question so a superseded reply never applies.
    generation: u64,
    task: Option<Task<()>>,
}

struct Installed(Entity<Search>);

impl Global for Installed {}

impl Search {
    /// The search store of the running app, built on first use.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(installed) = cx.try_global::<Installed>() {
            return installed.0.clone();
        }
        let (io, api) = {
            let app = AniListApp::global(cx);
            (app.io.clone(), app.api.clone())
        };
        let entity = cx.new(|_| Self {
            io,
            api,
            query: String::new(),
            kind: None,
            answered: None,
            page: 1,
            appending: false,
            state: SearchState::Loading,
            items: Vec::new(),
            has_next: false,
            generation: 0,
            task: None,
        });
        cx.set_global(Installed(entity.clone()));
        entity
    }

    // -------------------------------------------------------------- status

    /// The query the bar last handed over, trimmed.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The kind filter in force: `None` is All.
    pub fn kind(&self) -> Option<MediaKind> {
        self.kind
    }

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

    /// The results loaded so far, one page or the pages appended so far.
    pub fn items(&self) -> &[Media] {
        &self.items
    }

    /// Whether AniList reports a page after the one loaded.
    pub fn has_next(&self) -> bool {
        self.has_next
    }

    // --------------------------------------------------------------- input

    /// Takes the bar's typed query. No fetch runs here: the store only
    /// drops the answers the previous question was given, so the screen's
    /// next `ensure` asks for the new one. An unchanged query costs
    /// nothing.
    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        let query = query.trim();
        if self.query == query {
            return;
        }
        self.query = query.to_owned();
        self.invalidate(cx);
    }

    /// Sets the kind filter and asks for the results again at once — the
    /// control that changed it sits on the screen that is showing.
    pub fn set_kind(&mut self, kind: Option<MediaKind>, cx: &mut Context<Self>) {
        if self.kind == kind {
            return;
        }
        self.kind = kind;
        self.invalidate(cx);
        self.ensure(cx);
    }

    /// Makes sure the screen on show has something to read: a question not
    /// answered yet loads, a loaded one is kept. A failed load waits for
    /// its retry — `ensure` runs on every repaint, so it must not turn one
    /// failure into a refetch loop.
    pub fn ensure(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() || self.query.is_empty() {
            return;
        }
        if matches!(self.state, SearchState::Ready) && self.answered() {
            return;
        }
        if !matches!(self.state, SearchState::Loading) {
            return;
        }
        self.load(Page::new(1, PER_PAGE), false, cx);
    }

    /// Loads again from the first page, whatever `ensure` would have kept.
    /// A failed load answers nothing, so this is its way back.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() {
            return;
        }
        self.load(Page::new(1, PER_PAGE), false, cx);
    }

    /// Appends the page after the one loaded, while AniList reports more.
    /// A failed tail keeps the results it stands behind and retries here.
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() || !self.has_next || self.query.is_empty() {
            return;
        }
        self.load(Page::new(self.page + 1, PER_PAGE), true, cx);
    }

    /// Whether the loaded answers reply to the query and kind in force.
    fn answered(&self) -> bool {
        let current = (self.query.clone(), self.kind);
        self.answered.as_ref() == Some(&current)
    }

    /// Drops the answers the question in force was last given, so a load
    /// goes out on the screen's next ask. A load in flight is cancelled:
    /// its reply would answer a superseded question.
    fn invalidate(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.items.clear();
        self.has_next = false;
        self.answered = None;
        self.appending = false;
        self.state = SearchState::Loading;
        self.generation += 1;
        cx.notify();
    }

    // ---------------------------------------------------------------- load

    /// Fetches one page of the query in force. A first page replaces the
    /// results and speaks through the store's state; a later one appends
    /// and speaks through the page's tail.
    fn load(&mut self, page: Page, appending: bool, cx: &mut Context<Self>) {
        self.task = None;
        if appending {
            self.appending = true;
        } else {
            self.appending = false;
            self.items.clear();
            self.has_next = false;
            self.state = SearchState::Loading;
        }
        cx.notify();
        self.generation += 1;
        let generation = self.generation;
        let text = self.query.clone();
        let kind = self.kind;
        let api = self.api.clone();
        self.task = Some(self.io.load(
            async move {
                Ok::<Fetched, anyhow::Error>(api.search(SearchQuery { text, kind }, page).await)
            },
            move |this, result, cx| this.apply(generation, page.page, appending, result, cx),
            cx,
        ));
    }

    fn apply(
        &mut self,
        generation: u64,
        page: u32,
        appending: bool,
        result: anyhow::Result<Fetched>,
        cx: &mut Context<Self>,
    ) {
        // The slot is this load's to free, whatever its answer is worth.
        self.task = None;
        // A superseded load is stale; drop it without touching state.
        if generation != self.generation {
            return;
        }
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(landing) => {
                if appending {
                    self.items.extend(landing.items);
                } else {
                    self.items = landing.items;
                }
                self.has_next = landing.has_next;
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
