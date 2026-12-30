//! The Character Details store: one reactive window into the
//! `Character(id:)` query, shared by every character page the shell shows.
//!
//! Mirrors [`MediaDetails`](crate::MediaDetails): the store holds the details
//! of the character page on screen (`current`) plus a small shelf of recent
//! pages so Back is instant. A load follows the canonical [`Io::load`]
//! pattern with a generation counter: showing another id supersedes every
//! reply still in flight, and a superseded reply is dropped without touching
//! state. Character data is public, so no session is involved.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use anilist::PeopleOps;
use anilist::error::ApiError;
use anilist::model::ids::CharacterId;
use anilist::model::people::Character;
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};
use tracing as log;

use crate::AniListApp;
use crate::io::Io;
use crate::media_details::DetailsState;

/// How many recently loaded character pages stay in memory.
const CACHE_CAPACITY: usize = 8;

/// What the store tells its subscribers: the character page on screen
/// changed state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharacterDetailsEvent {
    /// A load landed for this id.
    Loaded(CharacterId),
    /// A load failed for this id; the reason sits in `state()`.
    Failed(CharacterId),
}

/// The character details of the page on screen, with a small shelf of
/// recently loaded pages behind it.
pub struct CharacterDetails {
    io: Io,
    api: Arc<anilist::AniList>,
    state: DetailsState,
    /// The id the page on screen asks for.
    current: Option<CharacterId>,
    cache: HashMap<CharacterId, Arc<Character>>,
    /// The cache's eviction order, oldest first.
    order: VecDeque<CharacterId>,
    /// Bumped on every load so a late reply from a superseded call never applies.
    generation: u64,
    task: Option<Task<()>>,
}

impl EventEmitter<CharacterDetailsEvent> for CharacterDetails {}

struct Installed(Entity<CharacterDetails>);

impl Global for Installed {}

impl CharacterDetails {
    /// Builds the store. It loads nothing on its own: a page shows only once
    /// the screen asks for its id.
    pub fn new(io: Io, api: Arc<anilist::AniList>, cx: &mut Context<Self>) -> Self {
        let _ = cx;
        Self {
            io,
            api,
            state: DetailsState::Loading,
            current: None,
            cache: HashMap::new(),
            order: VecDeque::new(),
            generation: 0,
            task: None,
        }
    }

    /// The store entity of the running app, built on first use.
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

    /// The lifecycle of the page on screen. `None` while no page was asked
    /// for yet.
    pub fn state(&self) -> Option<&DetailsState> {
        self.current.as_ref().map(|_| &self.state)
    }

    /// Why the last load failed, if it did.
    pub fn error(&self) -> Option<&str> {
        match self.state()? {
            DetailsState::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// The loaded details of the character on screen, once they are in.
    pub fn item(&self) -> Option<&Character> {
        self.current
            .and_then(|id| self.cache.get(&id))
            .map(|character| character.as_ref())
    }

    /// The loaded details of `id`, straight from the cache. Answers for any
    /// cached page, not just the one on screen.
    pub fn character(&self, id: CharacterId) -> Option<Arc<Character>> {
        self.cache.get(&id).cloned()
    }

    /// The id the page on screen asks for, if one does.
    pub fn current(&self) -> Option<CharacterId> {
        self.current
    }

    // ---------------------------------------------------------------- show

    /// Shows the page for `id`: instant from the cache, a load otherwise.
    /// Asking for the id already on screen is a no-op — a failure stands
    /// until its retry is pressed, and a re-show of the same page must not
    /// restart a load.
    pub fn show(&mut self, id: CharacterId, cx: &mut Context<Self>) {
        if self.current == Some(id) {
            return;
        }
        if self.cache.contains_key(&id) {
            // Cancel any load for the page we are leaving.
            self.task = None;
            self.generation += 1;
            self.current = Some(id);
            self.state = DetailsState::Ready;
            self.touch(id);
            cx.notify();
            return;
        }
        self.current = Some(id);
        self.load(id, cx);
    }

    /// Loads `current` again. A no-op while the page on screen is not failed.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if let (DetailsState::Failed(_), Some(id)) = (&self.state.clone(), self.current) {
            self.load(id, cx);
        }
    }

    // ---------------------------------------------------------------- load

    fn load(&mut self, id: CharacterId, cx: &mut Context<Self>) {
        self.task = None;
        self.state = DetailsState::Loading;
        self.generation += 1;
        let generation = self.generation;
        let api = self.api.clone();
        self.task =
            Some(
                self.io.load(
                    async move {
                        Ok::<Result<Character, ApiError>, anyhow::Error>(api.character(id).await)
                    },
                    move |this, result, cx| this.apply(id, generation, result, cx),
                    cx,
                ),
            );
        cx.notify();
    }

    fn apply(
        &mut self,
        id: CharacterId,
        generation: u64,
        result: anyhow::Result<Result<Character, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        // A superseded load (a newer page was asked for) is stale; drop it.
        if generation != self.generation || self.current != Some(id) {
            return;
        }
        // A task that died (cancelled or panicked) reads as a parse failure;
        // stale generations were handled above.
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(character) => {
                self.remember(id, character);
                self.state = DetailsState::Ready;
                crate::Network::reached(cx);
                cx.emit(CharacterDetailsEvent::Loaded(id));
                log::debug!(character = id.get(), "character details loaded");
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.state = DetailsState::Failed(reason);
                cx.emit(CharacterDetailsEvent::Failed(id));
            }
        }
        cx.notify();
    }

    // --------------------------------------------------------------- cache

    /// Puts a freshly loaded page on the shelf, evicting the oldest one past
    /// the capacity.
    fn remember(&mut self, id: CharacterId, character: Character) {
        self.cache.insert(id, Arc::new(character));
        self.touch(id);
        while self.order.len() > CACHE_CAPACITY {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if Some(oldest) != self.current {
                self.cache.remove(&oldest);
            }
        }
    }

    /// Touches `id` as the most recently used page.
    fn touch(&mut self, id: CharacterId) {
        self.order.retain(|seen| *seen != id);
        self.order.push_back(id);
    }
}
