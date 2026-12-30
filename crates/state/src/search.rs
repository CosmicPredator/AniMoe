//! The global search: the query the title bar holds, and the pages of results
//! the Search screen shows, as reactive state.
//!
//! Built on first use into a [`Global`], shaped like [`Trending`] but for a
//! query that changes under it. The title bar's field hands its text to
//! [`Search::set_query`] on Enter and navigates to the Search screen — the
//! store itself fetches nothing there. The screen asks [`Search::ensure`]
//! while it is on view: a query not answered yet loads, a scope re-pick loads
//! at once through [`Search::set_scope`], a failed load retries from the
//! page, and `Load more` asks [`Search::load_more`] to append the next page.
//!
//! Results live in four independent channels — media, characters, staff and
//! users — so one slow or failing people search never blanks the other
//! channels. [`SearchScope::All`] fetches all four in parallel; the other
//! scopes fetch only the channel they name. A channel answers a question of
//! `(query, media kind)`; `ensure` only fetches a channel whose question is
//! behind, so switching scopes back to a loaded one costs nothing.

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

/// How many results one page asks for: a grid page reads well at, one page
/// under the API's own 50 ceiling.
const PER_PAGE: u32 = 24;

/// One page of results, as a load carries it.
type Fetched<T> = Result<Paged<Vec<T>>, ApiError>;

/// What the search screen is narrow to. `All` is an unfiltered media search
/// beside people search; the other scopes fetch only their own channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchScope {
    All,
    Anime,
    Manga,
    Characters,
    Staff,
    Users,
}

impl SearchScope {
    /// Every scope, in the screen's bar order.
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Anime,
        Self::Manga,
        Self::Characters,
        Self::Staff,
        Self::Users,
    ];

    /// The scope's name in the search filter bar.
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Anime => "Anime",
            Self::Manga => "Manga",
            Self::Characters => "Characters",
            Self::Staff => "Staff",
            Self::Users => "Users",
        }
    }

    /// The media-kind filter the scope asks for: `None` for All and for the
    /// people scopes, which do not query media.
    pub fn media_kind(self) -> Option<MediaKind> {
        match self {
            Self::Anime => Some(MediaKind::Anime),
            Self::Manga => Some(MediaKind::Manga),
            Self::All | Self::Characters | Self::Staff | Self::Users => None,
        }
    }
}

/// One of the search store's four independent result channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SearchChannel {
    Media,
    Characters,
    Staff,
    Users,
}

impl SearchChannel {
    /// Every channel, in the All screen's section order.
    pub const ALL: [Self; 4] = [Self::Media, Self::Characters, Self::Staff, Self::Users];
}

/// Load lifecycle of a result channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchState {
    /// A load is under way — or none ever started because no page asked.
    Loading,
    /// The results are loaded.
    Ready,
    /// The last load failed for this reason.
    Failed(String),
}

/// The question a channel's loaded answers reply to: the query and, for
/// media, the media-kind filter.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Question {
    query: String,
    kind: Option<MediaKind>,
}

/// One result channel: its paged items, lifecycle, in-flight load and
/// generation guard, so every channel loads, appends, fails and retries on
/// its own.
struct Channel<T> {
    items: Vec<T>,
    state: SearchState,
    /// The question the loaded answers reply to. `None` until one lands.
    answered: Option<Question>,
    /// The page the loaded tail reaches, 1-based, so `load_more` asks for
    /// the one after it.
    page: u32,
    has_next: bool,
    /// Whether the load in flight appends, which the page's tail reflects.
    appending: bool,
    /// Bumped on every new question so a superseded reply never applies.
    generation: u64,
    task: Option<Task<()>>,
}

impl<T> Channel<T> {
    fn new() -> Self {
        Self {
            items: Vec::new(),
            state: SearchState::Loading,
            answered: None,
            page: 1,
            has_next: false,
            appending: false,
            generation: 0,
            task: None,
        }
    }

    fn is_loading(&self) -> bool {
        matches!(self.state, SearchState::Loading) && !self.appending
    }

    fn error(&self) -> Option<&str> {
        match &self.state {
            SearchState::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// Whether the loaded answers reply to `question`.
    fn answered(&self, question: &Question) -> bool {
        self.answered.as_ref() == Some(question)
    }

    /// Cancels a load in flight and drops the answers, so the next `ensure`
    /// asks the current question again.
    fn reset(&mut self) {
        self.task = None;
        self.items.clear();
        self.has_next = false;
        self.answered = None;
        self.appending = false;
        self.page = 1;
        self.state = SearchState::Loading;
        self.generation += 1;
    }

    /// Prepares a load of `page`, bumping the generation so a superseded
    /// reply never applies. A subsequent page keeps the loaded items; a
    /// first page clears them.
    fn prepare(&mut self, appending: bool) -> u64 {
        self.task = None;
        if appending {
            self.appending = true;
        } else {
            self.appending = false;
            self.items.clear();
            self.has_next = false;
            self.state = SearchState::Loading;
        }
        self.generation += 1;
        self.generation
    }
}

/// What the title bar's query found on AniList, one page at a time, per
/// result channel.
pub struct Search {
    io: Io,
    api: Arc<AniList>,
    /// The query the bar last handed over, trimmed; empty until one did.
    query: String,
    /// The scope in force: All, one media kind, or one people channel.
    scope: SearchScope,
    media: Channel<Media>,
    characters: Channel<CharacterSummary>,
    staff: Channel<StaffSummary>,
    users: Channel<UserSummary>,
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
            scope: SearchScope::All,
            media: Channel::new(),
            characters: Channel::new(),
            staff: Channel::new(),
            users: Channel::new(),
        });
        cx.set_global(Installed(entity.clone()));
        entity
    }

    // -------------------------------------------------------------- status

    /// The query the bar last handed over, trimmed.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The scope in force.
    pub fn scope(&self) -> SearchScope {
        self.scope
    }

    /// The media-kind filter in force: `None` is All (and also the people
    /// scopes, which do not filter media).
    pub fn kind(&self) -> Option<MediaKind> {
        self.scope.media_kind()
    }

    /// The media channel's lifecycle. Kept for the media-only search screen;
    /// use [`Self::state_of`] to read another channel.
    pub fn state(&self) -> &SearchState {
        &self.media.state
    }

    /// Whether the media channel's first page is under way.
    pub fn is_loading(&self) -> bool {
        self.media.is_loading()
    }

    /// Whether the media channel is loading-more, which the page's tail reflects.
    pub fn is_appending(&self) -> bool {
        self.media.appending
    }

    /// Why the media channel's last load failed, if it did.
    pub fn error(&self) -> Option<&str> {
        self.media.error()
    }

    /// The media results loaded so far, one page or the pages appended so far.
    pub fn items(&self) -> &[Media] {
        &self.media.items
    }

    /// Whether AniList reports a media page after the one loaded.
    pub fn has_next(&self) -> bool {
        self.media.has_next
    }

    /// The characters loaded so far.
    pub fn characters(&self) -> &[CharacterSummary] {
        &self.characters.items
    }

    /// The staff members loaded so far.
    pub fn staff(&self) -> &[StaffSummary] {
        &self.staff.items
    }

    /// The users loaded so far.
    pub fn users(&self) -> &[UserSummary] {
        &self.users.items
    }

    /// The lifecycle of one channel.
    pub fn state_of(&self, channel: SearchChannel) -> &SearchState {
        match channel {
            SearchChannel::Media => &self.media.state,
            SearchChannel::Characters => &self.characters.state,
            SearchChannel::Staff => &self.staff.state,
            SearchChannel::Users => &self.users.state,
        }
    }

    /// Whether one channel reports a page after the one loaded.
    pub fn has_next_of(&self, channel: SearchChannel) -> bool {
        match channel {
            SearchChannel::Media => self.media.has_next,
            SearchChannel::Characters => self.characters.has_next,
            SearchChannel::Staff => self.staff.has_next,
            SearchChannel::Users => self.users.has_next,
        }
    }

    /// Whether one channel has a first-page load under way.
    pub fn is_loading_channel(&self, channel: SearchChannel) -> bool {
        match channel {
            SearchChannel::Media => self.media.is_loading(),
            SearchChannel::Characters => self.characters.is_loading(),
            SearchChannel::Staff => self.staff.is_loading(),
            SearchChannel::Users => self.users.is_loading(),
        }
    }

    /// Whether one channel has a load-more under way.
    pub fn is_appending_channel(&self, channel: SearchChannel) -> bool {
        match channel {
            SearchChannel::Media => self.media.appending,
            SearchChannel::Characters => self.characters.appending,
            SearchChannel::Staff => self.staff.appending,
            SearchChannel::Users => self.users.appending,
        }
    }

    /// Why one channel's last load failed, if it did.
    pub fn error_of(&self, channel: SearchChannel) -> Option<&str> {
        match channel {
            SearchChannel::Media => self.media.error(),
            SearchChannel::Characters => self.characters.error(),
            SearchChannel::Staff => self.staff.error(),
            SearchChannel::Users => self.users.error(),
        }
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
        self.media.reset();
        self.characters.reset();
        self.staff.reset();
        self.users.reset();
        cx.notify();
    }

    /// Sets the scope and asks for the results again at once — the control
    /// that changed it sits on the screen that is showing. A media-kind
    /// change drops the media channel's answers; the other channels keep
    /// their answers while their question is unchanged.
    pub fn set_scope(&mut self, scope: SearchScope, cx: &mut Context<Self>) {
        if self.scope == scope {
            return;
        }
        let old_kind = self.scope.media_kind();
        self.scope = scope;
        if old_kind != scope.media_kind() {
            self.media.reset();
        }
        cx.notify();
        self.ensure(cx);
    }

    /// Sets the media-kind filter and asks for the results again at once.
    /// `None` selects [`SearchScope::All`], `Some(Anime)`/`Some(Manga)` the
    /// matching media scope; the people scopes are selected through
    /// [`Self::set_scope`].
    pub fn set_kind(&mut self, kind: Option<MediaKind>, cx: &mut Context<Self>) {
        let scope = match kind {
            Some(MediaKind::Anime) => SearchScope::Anime,
            Some(MediaKind::Manga) => SearchScope::Manga,
            None => SearchScope::All,
        };
        self.set_scope(scope, cx);
    }

    /// Makes sure the screen on show has something to read: every channel
    /// the scope needs that has not answered the current question loads in
    /// parallel, and a loaded one is kept. A failed channel waits for its
    /// retry — `ensure` runs on every repaint, so it must not turn one
    /// failure into a refetch loop.
    pub fn ensure(&mut self, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            return;
        }
        match self.scope {
            SearchScope::All => {
                self.ensure_media(cx);
                self.ensure_characters(cx);
                self.ensure_staff(cx);
                self.ensure_users(cx);
            }
            SearchScope::Anime | SearchScope::Manga => self.ensure_media(cx),
            SearchScope::Characters => self.ensure_characters(cx),
            SearchScope::Staff => self.ensure_staff(cx),
            SearchScope::Users => self.ensure_users(cx),
        }
    }

    /// Retries every failed channel the current scope needs, from its first
    /// page. A channel with a load in flight or one that has not failed is
    /// left alone.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            return;
        }
        match self.scope {
            SearchScope::All => {
                for channel in SearchChannel::ALL {
                    self.retry_channel(channel, cx);
                }
            }
            SearchScope::Anime | SearchScope::Manga => {
                self.retry_channel(SearchChannel::Media, cx);
            }
            SearchScope::Characters => self.retry_channel(SearchChannel::Characters, cx),
            SearchScope::Staff => self.retry_channel(SearchChannel::Staff, cx),
            SearchScope::Users => self.retry_channel(SearchChannel::Users, cx),
        }
    }

    /// Retries one channel from its first page, when it is in the current
    /// scope and its last load failed.
    pub fn retry_channel(&mut self, channel: SearchChannel, cx: &mut Context<Self>) {
        if self.query.is_empty() || !self.applies(channel) {
            return;
        }
        match channel {
            SearchChannel::Media => {
                if self.media.task.is_none() && matches!(self.media.state, SearchState::Failed(_)) {
                    self.load_media(1, false, cx);
                }
            }
            SearchChannel::Characters => {
                if self.characters.task.is_none()
                    && matches!(self.characters.state, SearchState::Failed(_))
                {
                    self.load_characters(1, false, cx);
                }
            }
            SearchChannel::Staff => {
                if self.staff.task.is_none() && matches!(self.staff.state, SearchState::Failed(_)) {
                    self.load_staff(1, false, cx);
                }
            }
            SearchChannel::Users => {
                if self.users.task.is_none() && matches!(self.users.state, SearchState::Failed(_)) {
                    self.load_users(1, false, cx);
                }
            }
        }
    }

    /// Appends the next page for every applicable channel in the current
    /// scope that has one: all four in `All`, only the scope's channel in
    /// every other scope. `All` screen sections can append independently
    /// through [`Self::load_more_channel`].
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            return;
        }
        match self.scope {
            SearchScope::All => {
                for channel in SearchChannel::ALL {
                    self.load_more_channel(channel, cx);
                }
            }
            SearchScope::Anime | SearchScope::Manga => {
                self.load_more_channel(SearchChannel::Media, cx);
            }
            SearchScope::Characters => self.load_more_channel(SearchChannel::Characters, cx),
            SearchScope::Staff => self.load_more_channel(SearchChannel::Staff, cx),
            SearchScope::Users => self.load_more_channel(SearchChannel::Users, cx),
        }
    }

    /// Appends the page after the loaded tail of one channel, while AniList
    /// reports more. Only a channel in the current scope answers. A failed
    /// tail keeps the results it stands behind and retries here.
    pub fn load_more_channel(&mut self, channel: SearchChannel, cx: &mut Context<Self>) {
        if self.query.is_empty() || !self.applies(channel) {
            return;
        }
        match channel {
            SearchChannel::Media => {
                if self.media.task.is_some() || !self.media.has_next {
                    return;
                }
                let page = self.media.page + 1;
                self.load_media(page, true, cx);
            }
            SearchChannel::Characters => {
                if self.characters.task.is_some() || !self.characters.has_next {
                    return;
                }
                let page = self.characters.page + 1;
                self.load_characters(page, true, cx);
            }
            SearchChannel::Staff => {
                if self.staff.task.is_some() || !self.staff.has_next {
                    return;
                }
                let page = self.staff.page + 1;
                self.load_staff(page, true, cx);
            }
            SearchChannel::Users => {
                if self.users.task.is_some() || !self.users.has_next {
                    return;
                }
                let page = self.users.page + 1;
                self.load_users(page, true, cx);
            }
        }
    }

    /// Whether `channel` is one the scope in force fetches and shows.
    fn applies(&self, channel: SearchChannel) -> bool {
        match self.scope {
            SearchScope::All => true,
            SearchScope::Anime | SearchScope::Manga => channel == SearchChannel::Media,
            SearchScope::Characters => channel == SearchChannel::Characters,
            SearchScope::Staff => channel == SearchChannel::Staff,
            SearchScope::Users => channel == SearchChannel::Users,
        }
    }

    fn media_question(&self) -> Question {
        Question {
            query: self.query.clone(),
            kind: self.scope.media_kind(),
        }
    }

    fn people_question(&self) -> Question {
        Question {
            query: self.query.clone(),
            kind: None,
        }
    }

    // ---------------------------------------------------------------- ensure

    fn ensure_media(&mut self, cx: &mut Context<Self>) {
        let question = self.media_question();
        if self.media.task.is_some()
            || (matches!(self.media.state, SearchState::Ready) && self.media.answered(&question))
        {
            return;
        }
        if !matches!(self.media.state, SearchState::Loading) {
            return;
        }
        self.load_media(1, false, cx);
    }

    fn ensure_characters(&mut self, cx: &mut Context<Self>) {
        let question = self.people_question();
        if self.characters.task.is_some()
            || (matches!(self.characters.state, SearchState::Ready)
                && self.characters.answered(&question))
        {
            return;
        }
        if !matches!(self.characters.state, SearchState::Loading) {
            return;
        }
        self.load_characters(1, false, cx);
    }

    fn ensure_staff(&mut self, cx: &mut Context<Self>) {
        let question = self.people_question();
        if self.staff.task.is_some()
            || (matches!(self.staff.state, SearchState::Ready) && self.staff.answered(&question))
        {
            return;
        }
        if !matches!(self.staff.state, SearchState::Loading) {
            return;
        }
        self.load_staff(1, false, cx);
    }

    fn ensure_users(&mut self, cx: &mut Context<Self>) {
        let question = self.people_question();
        if self.users.task.is_some()
            || (matches!(self.users.state, SearchState::Ready) && self.users.answered(&question))
        {
            return;
        }
        if !matches!(self.users.state, SearchState::Loading) {
            return;
        }
        self.load_users(1, false, cx);
    }

    // ---------------------------------------------------------------- load

    /// Fetches one page of media for the query and kind in force. A first
    /// page replaces the results and speaks through the channel's state; a
    /// later one appends and speaks through the page's tail.
    fn load_media(&mut self, page: u32, appending: bool, cx: &mut Context<Self>) {
        let generation = self.media.prepare(appending);
        cx.notify();
        let text = self.query.clone();
        let kind = self.scope.media_kind();
        let api = self.api.clone();
        let task = self.io.load(
            async move {
                Ok::<Fetched<Media>, anyhow::Error>(
                    api.search(SearchQuery { text, kind }, Page::new(page, PER_PAGE))
                        .await,
                )
            },
            move |this, result, cx| this.apply_media(generation, page, appending, result, cx),
            cx,
        );
        self.media.task = Some(task);
    }

    fn load_characters(&mut self, page: u32, appending: bool, cx: &mut Context<Self>) {
        let generation = self.characters.prepare(appending);
        cx.notify();
        let text = self.query.clone();
        let api = self.api.clone();
        let task = self.io.load(
            async move {
                Ok::<Fetched<CharacterSummary>, anyhow::Error>(
                    api.search_characters(&text, Page::new(page, PER_PAGE))
                        .await,
                )
            },
            move |this, result, cx| this.apply_characters(generation, page, appending, result, cx),
            cx,
        );
        self.characters.task = Some(task);
    }

    fn load_staff(&mut self, page: u32, appending: bool, cx: &mut Context<Self>) {
        let generation = self.staff.prepare(appending);
        cx.notify();
        let text = self.query.clone();
        let api = self.api.clone();
        let task = self.io.load(
            async move {
                Ok::<Fetched<StaffSummary>, anyhow::Error>(
                    api.search_staff(&text, Page::new(page, PER_PAGE)).await,
                )
            },
            move |this, result, cx| this.apply_staff(generation, page, appending, result, cx),
            cx,
        );
        self.staff.task = Some(task);
    }

    fn load_users(&mut self, page: u32, appending: bool, cx: &mut Context<Self>) {
        let generation = self.users.prepare(appending);
        cx.notify();
        let text = self.query.clone();
        let api = self.api.clone();
        let task = self.io.load(
            async move {
                Ok::<Fetched<UserSummary>, anyhow::Error>(
                    api.search_users(&text, Page::new(page, PER_PAGE)).await,
                )
            },
            move |this, result, cx| this.apply_users(generation, page, appending, result, cx),
            cx,
        );
        self.users.task = Some(task);
    }

    fn apply_media(
        &mut self,
        generation: u64,
        page: u32,
        appending: bool,
        result: anyhow::Result<Fetched<Media>>,
        cx: &mut Context<Self>,
    ) {
        let question = self.media_question();
        apply_channel(
            &mut self.media,
            question,
            generation,
            page,
            appending,
            result,
            cx,
        );
    }

    fn apply_characters(
        &mut self,
        generation: u64,
        page: u32,
        appending: bool,
        result: anyhow::Result<Fetched<CharacterSummary>>,
        cx: &mut Context<Self>,
    ) {
        let question = self.people_question();
        apply_channel(
            &mut self.characters,
            question,
            generation,
            page,
            appending,
            result,
            cx,
        );
    }

    fn apply_staff(
        &mut self,
        generation: u64,
        page: u32,
        appending: bool,
        result: anyhow::Result<Fetched<StaffSummary>>,
        cx: &mut Context<Self>,
    ) {
        let question = self.people_question();
        apply_channel(
            &mut self.staff,
            question,
            generation,
            page,
            appending,
            result,
            cx,
        );
    }

    fn apply_users(
        &mut self,
        generation: u64,
        page: u32,
        appending: bool,
        result: anyhow::Result<Fetched<UserSummary>>,
        cx: &mut Context<Self>,
    ) {
        let question = self.people_question();
        apply_channel(
            &mut self.users,
            question,
            generation,
            page,
            appending,
            result,
            cx,
        );
    }
}

/// Applies one channel's load result: frees its task slot, drops a
/// superseded reply, and either extends/replaces the items and marks the
/// channel `Ready`, or stores the failure without blanking the other
/// channels.
fn apply_channel<T>(
    channel: &mut Channel<T>,
    question: Question,
    generation: u64,
    page: u32,
    appending: bool,
    result: anyhow::Result<Fetched<T>>,
    cx: &mut Context<Search>,
) {
    // A superseded load is stale; drop it without touching state.
    if generation != channel.generation {
        return;
    }
    // The slot is this load's to free, whatever its answer is worth.
    channel.task = None;
    let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
    match outcome {
        Ok(landing) => {
            if appending {
                channel.items.extend(landing.items);
            } else {
                channel.items = landing.items;
            }
            channel.has_next = landing.has_next;
            channel.page = page;
            channel.answered = Some(question);
            channel.appending = false;
            channel.state = SearchState::Ready;
            Network::reached(cx);
        }
        Err(error) => {
            let reason = crate::blamed(&error, cx);
            channel.appending = false;
            channel.state = SearchState::Failed(reason);
        }
    }
    cx.notify();
}
