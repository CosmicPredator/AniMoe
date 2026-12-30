//! The Explore page's in-page search: one query across anime, manga,
//! characters, staff and users, with media advanced filters and a today's
//! birthday filter for people, as reactive state.
//!
//! Built on first use into a [`Global`], like [`Search`](crate::Search) but
//! with one active kind at a time: [`ExploreKind`] picks the channel, and a
//! query is answered for that kind only. The page keeps its [`ExploreShelf`]
//! shelves for browsing; this store answers a live search or filter:
//!
//! - Anime and Manga fetch when the query is non-empty **or** the
//!   [`MediaSearchFilters`] are active (even with an empty query), through
//!   `MediaOps::advanced_search` with the optional text query and the full
//!   filter variable set.
//! - Characters and Staff fetch when the query is non-empty **or** the
//!   `birthday` toggle is on (even with an empty query), combining both when
//!   present (`isBirthday: true` plus `search` when the text is non-empty).
//! - Users fetch only for a non-empty query.
//!
//! An empty query with no filters (and no birthday for people) never
//! fetches. `ensure` fetches a question not answered for the current kind,
//! `set_kind` refetches at once, `set_filters`/`clear_filters` and
//! `set_birthday` reload immediately for the active kind, `retry` starts a
//! failed load over and `load_more` appends the next page. The tag catalogue
//! for the filter dialog loads lazily through `ensure_tags`, cached on this
//! store, with a curated fallback if the request fails.

use std::sync::{Arc, LazyLock};

use anilist::error::ApiError;
use anilist::model::activity::UserSummary;
use anilist::model::media::{Media, MediaAdvancedQuery, MediaSearchFilters, MediaTag};
use anilist::model::paging::{Page, Paged};
use anilist::model::people::{CharacterSummary, StaffSummary};
use anilist::{AniList, MediaOps, PeopleOps};
use gpui::{App, AppContext as _, Context, Entity, Global, Task};

use crate::AniListApp;
use crate::MediaKind;
use crate::io::Io;
use crate::network::Network;
use crate::search::SearchState;

/// How many results one page asks for.
const PER_PAGE: u32 = 24;

/// The curated tag fallback shown when the live `MediaTagCollection` fetch
/// fails. Names and categories mirror AniList's own tag vocabulary so a
/// selection made from the fallback still maps to real `tag_in`/`tag_not_in`
/// values.
fn fallback_tag(name: &str, category: &str) -> MediaTag {
    MediaTag {
        id: 0,
        name: name.to_owned(),
        description: None,
        category: Some(category.to_owned()),
        rank: None,
        is_general_spoiler: false,
        is_media_spoiler: false,
        is_adult: false,
    }
}

static FALLBACK_TAGS: LazyLock<Vec<MediaTag>> = LazyLock::new(|| {
    vec![
        fallback_tag("Action", "Theme-Action"),
        fallback_tag("Adventure", "Theme-Fantasy"),
        fallback_tag("Anti-Hero", "Cast-Main Cast"),
        fallback_tag("Coming of Age", "Theme-Drama"),
        fallback_tag("Cooking", "Theme-Slice of Life"),
        fallback_tag("Crime", "Theme-Drama"),
        fallback_tag("Cyberpunk", "Setting-Universe"),
        fallback_tag("Delinquents", "Cast-Traits"),
        fallback_tag("Demons", "Theme-Fantasy"),
        fallback_tag("Ensemble Cast", "Cast-Traits"),
        fallback_tag("Female Protagonist", "Cast-Main Cast"),
        fallback_tag("Found Family", "Theme-Drama"),
        fallback_tag("Game", "Theme-Game"),
        fallback_tag("Historical", "Setting-Time"),
        fallback_tag("Isekai", "Setting-Universe"),
        fallback_tag("Iyashikei", "Theme-Slice of Life"),
        fallback_tag("Magic", "Theme-Fantasy"),
        fallback_tag("Male Protagonist", "Cast-Main Cast"),
        fallback_tag("Mecha", "Theme-Game-Sport"),
        fallback_tag("Military", "Theme-Action"),
        fallback_tag("Monsters", "Theme-Fantasy"),
        fallback_tag("Music", "Theme-Arts-Music"),
        fallback_tag("Mystery", "Theme-Drama"),
        fallback_tag("Post-Apocalyptic", "Setting-Universe"),
        fallback_tag("Psychological", "Theme-Drama"),
        fallback_tag("Revenge", "Theme-Drama"),
        fallback_tag("Romance", "Theme-Romance"),
        fallback_tag("School", "Setting-Scene"),
        fallback_tag("Sci-Fi", "Setting-Universe"),
        fallback_tag("Sports", "Theme-Game-Sport"),
        fallback_tag("Super Power", "Theme-Action"),
        fallback_tag("Supernatural", "Theme-Fantasy"),
        fallback_tag("Survival", "Theme-Drama"),
        fallback_tag("Swordplay", "Theme-Action"),
        fallback_tag("Time Skip", "Setting-Time"),
        fallback_tag("Tragedy", "Theme-Drama"),
        fallback_tag("Urban Fantasy", "Setting-Universe"),
        fallback_tag("Virtual World", "Setting-Universe"),
    ]
});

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

/// The question a loaded page answers: the query, kind and the kind's
/// relevant filters (media filters for Anime/Manga, birthday for
/// Characters/Staff). Fields outside a kind's channel are normalised to
/// their defaults so changing a filter for another category never marks the
/// current kind unanswered.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Question {
    query: String,
    kind: ExploreKind,
    filters: MediaSearchFilters,
    birthday: bool,
}

impl Question {
    /// Whether this question asks AniList for anything. An empty query with
    /// no filters (media) or no birthday (people) is a browse/prompt state.
    fn needs_fetch(&self) -> bool {
        match self.kind {
            ExploreKind::Anime | ExploreKind::Manga => {
                !self.query.is_empty() || !self.filters.is_empty()
            }
            ExploreKind::Characters | ExploreKind::Staff => !self.query.is_empty() || self.birthday,
            ExploreKind::Users => !self.query.is_empty(),
        }
    }
}

/// Where the tag catalogue for the filter dialog stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TagsState {
    /// Not asked for yet; the first filter dialog open asks.
    Idle,
    Loading,
    Ready,
    Failed,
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
    /// The advanced filters for Anime and Manga, kept across category
    /// switches so returning to a media category restores them.
    filters: MediaSearchFilters,
    /// Whether Characters and Staff are narrowed to today's birthdays; kept
    /// across category switches and ignored by the other kinds.
    birthday: bool,
    /// What the loaded results reply to: the query, kind, filters and
    /// birthday of the last landed load. `ensure` fetches only while this is
    /// behind.
    answered: Option<Question>,
    /// The page the loaded tail reaches, 1-based.
    page: u32,
    has_next: bool,
    appending: bool,
    state: SearchState,
    media: Vec<Media>,
    characters: Vec<CharacterSummary>,
    staff: Vec<StaffSummary>,
    users: Vec<UserSummary>,
    /// The live tag catalogue for the filter dialog, cached once fetched.
    tags: Vec<MediaTag>,
    tags_state: TagsState,
    tags_task: Option<Task<()>>,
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
            filters: MediaSearchFilters::default(),
            birthday: false,
            answered: None,
            page: 1,
            has_next: false,
            appending: false,
            state: SearchState::Loading,
            media: Vec::new(),
            characters: Vec::new(),
            staff: Vec::new(),
            users: Vec::new(),
            tags: Vec::new(),
            tags_state: TagsState::Idle,
            tags_task: None,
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

    /// The advanced media filters in force (kept across category switches).
    pub fn filters(&self) -> &MediaSearchFilters {
        &self.filters
    }

    /// How many advanced filter criteria are set, for the Filters button's
    /// active badge.
    pub fn active_filter_count(&self) -> usize {
        self.filters.active_count()
    }

    /// Whether the Characters/Staff birthday-today filter is on. The toggle
    /// is store state and persists across category switches.
    pub fn is_birthday(&self) -> bool {
        self.birthday
    }

    /// Whether the active category is showing search/filter results rather
    /// than its browse shelves or people prompt: a non-empty query, active
    /// media filters for Anime/Manga, or the birthday toggle for
    /// Characters/Staff.
    pub fn is_searching(&self) -> bool {
        self.question().needs_fetch()
    }

    /// The load lifecycle of the current query, kind and filters.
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

    /// The tag choices the advanced filter dialog offers: the fetched AniList
    /// catalogue when ready, the curated fallback when the fetch failed (or
    /// came back empty), and empty while the first request is still loading.
    pub fn tag_collection(&self) -> &[MediaTag] {
        match self.tags_state {
            TagsState::Ready if !self.tags.is_empty() => &self.tags,
            TagsState::Ready | TagsState::Failed => FALLBACK_TAGS.as_slice(),
            TagsState::Idle | TagsState::Loading => &[],
        }
    }

    /// Whether the tag catalogue request is under way.
    pub fn tags_loading(&self) -> bool {
        self.tags_state == TagsState::Loading
    }

    /// Whether the tag catalogue request failed and the curated fallback is
    /// standing in.
    pub fn tags_failed(&self) -> bool {
        self.tags_state == TagsState::Failed
    }

    // --------------------------------------------------------------- input

    /// Takes the field's typed query. No fetch runs here (an empty query
    /// still searches when filters or the birthday toggle are active): the
    /// screen's next `ensure` asks for it. An unchanged query costs nothing.
    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        let query = query.trim();
        if self.query == query {
            return;
        }
        self.query = query.to_owned();
        self.invalidate(cx);
    }

    /// Sets the kind and asks for the results again at once when the new
    /// kind's question fetches (a query, media filters, or birthday).
    pub fn set_kind(&mut self, kind: ExploreKind, cx: &mut Context<Self>) {
        if self.kind == kind {
            return;
        }
        self.kind = kind;
        self.invalidate(cx);
        self.ensure(cx);
    }

    /// Takes the applied advanced filters. For Anime/Manga this cancels any
    /// load in flight, drops the previous results and reloads from page 1 at
    /// once (or returns to shelves when the query is empty and the filters
    /// are cleared); other kinds keep their results and only notify, since
    /// media filters do not constrain them. Kept across category switches.
    pub fn set_filters(&mut self, filters: MediaSearchFilters, cx: &mut Context<Self>) {
        if self.filters == filters {
            return;
        }
        self.filters = filters;
        if self.kind.media_kind().is_some() {
            self.invalidate(cx);
            self.ensure(cx);
        } else {
            cx.notify();
        }
    }

    /// Clears every advanced media filter, reloading the active media kind
    /// (or returning to its shelves when no query is present). Other kinds
    /// only clear the stored filters and notify.
    pub fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.filters = MediaSearchFilters::default();
        if self.kind.media_kind().is_some() {
            self.invalidate(cx);
            self.ensure(cx);
        } else {
            cx.notify();
        }
    }

    /// Sets the Characters/Staff birthday-today filter. With Characters or
    /// Staff active this cancels any people load in flight, drops previous
    /// results and reloads from page 1 at once (unchecking with an empty
    /// query leaves the store back on its people prompt); other kinds keep
    /// their state and only notify. Kept across category switches.
    pub fn set_birthday(&mut self, birthday: bool, cx: &mut Context<Self>) {
        if self.birthday == birthday {
            return;
        }
        self.birthday = birthday;
        if matches!(self.kind, ExploreKind::Characters | ExploreKind::Staff) {
            self.invalidate(cx);
            self.ensure(cx);
        } else {
            cx.notify();
        }
    }

    /// Loads the tag catalogue the first time the advanced filter dialog
    /// asks; a ready, in-flight or failed fetch is left alone (the failed
    /// case uses the curated fallback).
    pub fn ensure_tags(&mut self, cx: &mut Context<Self>) {
        if self.tags_task.is_some() || !matches!(self.tags_state, TagsState::Idle) {
            return;
        }
        self.tags_state = TagsState::Loading;
        cx.notify();
        let api = self.api.clone();
        self.tags_task = Some(self.io.load(
            async move {
                Ok::<Result<Vec<MediaTag>, ApiError>, anyhow::Error>(api.tag_collection().await)
            },
            |this, result, cx| this.apply_tags(result, cx),
            cx,
        ));
    }

    /// Makes sure the screen has the answer to the current question: a
    /// question not answered yet loads, a loaded one is kept, and a failed
    /// one waits for `retry` (or `load_more` for a failed tail). A question
    /// that asks for nothing (empty query, no filters, no birthday) never
    /// loads.
    pub fn ensure(&mut self, cx: &mut Context<Self>) {
        let question = self.question();
        if self.task.is_some() || !question.needs_fetch() {
            return;
        }
        if matches!(self.state, SearchState::Ready) && self.answered.as_ref() == Some(&question) {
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
        if self.task.is_some() || !self.question().needs_fetch() {
            return;
        }
        self.load(1, false, cx);
    }

    /// Appends the page after the one loaded, while AniList reports more. A
    /// failed tail keeps the results it stands behind and retries here.
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() || !self.has_next || !self.question().needs_fetch() {
            return;
        }
        self.load(self.page + 1, true, cx);
    }

    /// The question the store currently asks, with only the active kind's
    /// filters and birthday carried.
    fn question(&self) -> Question {
        let media = self.kind.media_kind().is_some();
        let people = matches!(self.kind, ExploreKind::Characters | ExploreKind::Staff);
        Question {
            query: self.query.clone(),
            kind: self.kind,
            filters: if media {
                self.filters.clone()
            } else {
                MediaSearchFilters::default()
            },
            birthday: people && self.birthday,
        }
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

    /// Fetches one page of the current question. A first page replaces the
    /// results and speaks through the store's state; a later one appends and
    /// speaks through the page's tail.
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
        let question = self.question();
        let text = question.query;
        let kind = question.kind;
        let filters = question.filters;
        let birthday = question.birthday;
        let request = Page::new(page, PER_PAGE);
        let api = self.api.clone();
        self.task = Some(self.io.load(
            async move {
                let landing = match kind {
                    ExploreKind::Anime => api
                        .advanced_search(
                            MediaAdvancedQuery::new(text, Some(MediaKind::Anime), filters),
                            request,
                        )
                        .await
                        .map(FetchedPage::Media),
                    ExploreKind::Manga => api
                        .advanced_search(
                            MediaAdvancedQuery::new(text, Some(MediaKind::Manga), filters),
                            request,
                        )
                        .await
                        .map(FetchedPage::Media),
                    ExploreKind::Characters => api
                        .search_characters_birthday(&text, birthday, request)
                        .await
                        .map(FetchedPage::Characters),
                    ExploreKind::Staff => api
                        .search_staff_birthday(&text, birthday, request)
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

    fn apply_tags(
        &mut self,
        result: anyhow::Result<Result<Vec<MediaTag>, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        self.tags_task = None;
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(tags) => {
                self.tags = tags;
                self.tags_state = TagsState::Ready;
                Network::reached(cx);
            }
            Err(error) => {
                let _ = crate::blamed(&error, cx);
                self.tags_state = TagsState::Failed;
            }
        }
        cx.notify();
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
                self.answered = Some(self.question());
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
