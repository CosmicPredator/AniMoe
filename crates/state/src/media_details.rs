//! The Media Details store: one reactive window into the `Media(id:)` query,
//! shared by every media page the shell shows.
//!
//! The store holds the details of the media page on screen (`current`), plus
//! the last [`CACHE_CAPACITY`] pages it loaded, so Back to a just-visited page
//! is instant. A page load follows the canonical [`Io::load`] pattern with a
//! generation counter: replacing `current` supersedes every reply still in
//! flight, and a superseded reply is dropped without touching state. No
//! SQLite caching this pass: the in-memory shelf is the whole policy, and a
//! restart forgets it.
//!
//! A malformed destination id never reaches the store — the screen parses it
//! first and answers its own failure page — so `current` always holds an id
//! the API was actually asked for.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use anilist::MediaOps;
use anilist::error::ApiError;
use anilist::model::ids::MediaId;
use anilist::model::media::Media;
use gpui::{App, Context, Entity, EventEmitter, Task};
use tracing as log;

use crate::AniListApp;
use crate::io::Io;

/// How many recently loaded pages stay in memory. Eight covers a visitor
/// walking a relations shelf and stepping back through what they opened.
const CACHE_CAPACITY: usize = 8;

/// Load lifecycle of the page on screen. `Ready` means `media(current)` is
/// the page to show; `Failed` means the last load for `current` did not land
/// and `retry()` is the way out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetailsState {
    Loading,
    Ready,
    Failed(String),
}

/// What the store tells its subscribers: the page on screen changed state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaDetailsEvent {
    /// A load landed for this id.
    Loaded(MediaId),
    /// A load failed for this id; the reason sits in `state()`.
    Failed(MediaId),
}

/// The media details of the page on screen, with a small shelf of recently
/// loaded pages behind it.
pub struct MediaDetails {
    io: Io,
    api: Arc<anilist::AniList>,
    state: DetailsState,
    /// The id the page on screen asks for.
    current: Option<MediaId>,
    cache: HashMap<MediaId, Arc<Media>>,
    /// The cache's eviction order, oldest first.
    order: VecDeque<MediaId>,
    /// Bumped on every load so a late reply from a superseded call never applies.
    generation: u64,
    task: Option<Task<()>>,
}

impl EventEmitter<MediaDetailsEvent> for MediaDetails {}

impl MediaDetails {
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

    /// The store entity of the running app.
    pub fn global(cx: &App) -> Entity<Self> {
        AniListApp::global(cx).media_details.clone()
    }

    /// The lifecycle of the page on screen. `None` while no page was asked
    /// for yet.
    pub fn state(&self) -> Option<&DetailsState> {
        self.current.as_ref().map(|_| &self.state)
    }

    /// The loaded details of `id`, straight from the shelf. This answers for
    /// any cached page, not just the one on screen, so a view can prefetch
    /// nothing and still render what it has.
    pub fn media(&self, id: MediaId) -> Option<Arc<Media>> {
        self.cache.get(&id).cloned()
    }

    /// The id the page on screen asks for, if one does.
    pub fn current(&self) -> Option<MediaId> {
        self.current
    }

    /// Shows the page for `id`: instant from the shelf, a load otherwise.
    /// Asking for the id already on screen is a no-op — a failure stands
    /// until its retry is pressed, and a re-show of the same page must not
    /// restart a load.
    pub fn show(&mut self, id: MediaId, cx: &mut Context<Self>) {
        if self.current == Some(id) {
            return;
        }
        if self.cache.contains_key(&id) {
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

    fn load(&mut self, id: MediaId, cx: &mut Context<Self>) {
        self.task = None;
        self.state = DetailsState::Loading;
        self.generation += 1;
        let generation = self.generation;
        let api = self.api.clone();
        self.task = Some(self.io.load(
            async move { Ok::<Result<Media, ApiError>, anyhow::Error>(api.details(id).await) },
            move |this, result, cx| this.apply(id, generation, result, cx),
            cx,
        ));
        cx.notify();
    }

    fn apply(
        &mut self,
        id: MediaId,
        generation: u64,
        result: anyhow::Result<Result<Media, ApiError>>,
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
            Ok(media) => {
                self.remember(id, media);
                self.state = DetailsState::Ready;
                crate::Network::reached(cx);
                cx.emit(MediaDetailsEvent::Loaded(id));
                log::debug!(media = id.get(), "media details loaded");
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.state = DetailsState::Failed(reason);
                cx.emit(MediaDetailsEvent::Failed(id));
            }
        }
        cx.notify();
    }

    // --------------------------------------------------------------- cache

    /// Puts a freshly loaded page on the shelf, evicting the oldest one past
    /// the capacity.
    fn remember(&mut self, id: MediaId, media: Media) {
        self.cache.insert(id, Arc::new(media));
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

    /// Touches `id` as the most recently used page (a shelf hit re-places it
    /// at the eviction order's end).
    fn touch(&mut self, id: MediaId) {
        self.order.retain(|seen| *seen != id);
        self.order.push_back(id);
    }
}
