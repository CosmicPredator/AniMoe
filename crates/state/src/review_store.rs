//! The Review store: one reactive window into the `Review(id:)` query,
//! shared by every review page the shell shows.
//!
//! Shaped like the media details store: the review on screen (`current`)
//! plus the last [`CACHE_CAPACITY`] reviews it loaded, so Back to a
//! just-visited review is instant. A load follows the canonical
//! [`Io::load`] pattern with a generation counter, so a reply from a
//! superseded page is dropped without touching state. A malformed
//! destination id never reaches the store — the screen parses it first and
//! answers its own failure page.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use anilist::ReviewOps;
use anilist::error::ApiError;
use anilist::model::ids::ReviewId;
use anilist::model::media::ReviewFull;
use gpui::{App, Context, Entity, Task};
use tracing as log;

use crate::AniListApp;
use crate::io::Io;

/// How many recently loaded reviews stay in memory. Four covers stepping
/// back through the reviews of a media page.
const CACHE_CAPACITY: usize = 4;

/// Load lifecycle of the review on screen. `Ready` means `review(current)`
/// is the review to show; `Failed` means the last load for `current` did not
/// land and `retry()` is the way out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewState {
    Loading,
    Ready,
    Failed(String),
}

/// The review of the page on screen, with a small shelf of recently loaded
/// reviews behind it.
pub struct ReviewStore {
    io: Io,
    api: Arc<anilist::AniList>,
    state: ReviewState,
    /// The id the page on screen asks for.
    current: Option<ReviewId>,
    cache: HashMap<ReviewId, Arc<ReviewFull>>,
    /// The cache's eviction order, oldest first.
    order: VecDeque<ReviewId>,
    /// Bumped on every load so a late reply from a superseded call never applies.
    generation: u64,
    task: Option<Task<()>>,
}

impl ReviewStore {
    /// Builds the store. It loads nothing on its own: a review shows only
    /// once the screen asks for its id.
    pub fn new(io: Io, api: Arc<anilist::AniList>, cx: &mut Context<Self>) -> Self {
        let _ = cx;
        Self {
            io,
            api,
            state: ReviewState::Loading,
            current: None,
            cache: HashMap::new(),
            order: VecDeque::new(),
            generation: 0,
            task: None,
        }
    }

    /// The store entity of the running app.
    pub fn global(cx: &App) -> Entity<Self> {
        AniListApp::global(cx).review_store.clone()
    }

    /// The lifecycle of the review on screen. `None` while no review was
    /// asked for yet.
    pub fn state(&self) -> Option<&ReviewState> {
        self.current.as_ref().map(|_| &self.state)
    }

    /// The loaded review of `id`, straight from the shelf. Answers for any
    /// cached review, not just the one on screen.
    pub fn review(&self, id: ReviewId) -> Option<Arc<ReviewFull>> {
        self.cache.get(&id).cloned()
    }

    /// The id the page on screen asks for, if one does.
    pub fn current(&self) -> Option<ReviewId> {
        self.current
    }

    /// Shows the page for `id`: instant from the shelf, a load otherwise.
    /// Asking for the id already on screen is a no-op — a failure stands
    /// until its retry is pressed.
    pub fn show(&mut self, id: ReviewId, cx: &mut Context<Self>) {
        if self.current == Some(id) {
            return;
        }
        if self.cache.contains_key(&id) {
            self.current = Some(id);
            self.state = ReviewState::Ready;
            self.touch(id);
            cx.notify();
            return;
        }
        self.current = Some(id);
        self.load(id, cx);
    }

    /// Loads `current` again. A no-op while the review on screen is not failed.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if let (ReviewState::Failed(_), Some(id)) = (&self.state.clone(), self.current) {
            self.load(id, cx);
        }
    }

    // ---------------------------------------------------------------- load

    fn load(&mut self, id: ReviewId, cx: &mut Context<Self>) {
        self.task = None;
        self.state = ReviewState::Loading;
        self.generation += 1;
        let generation = self.generation;
        let api = self.api.clone();
        self.task = Some(self.io.load(
            async move { Ok::<Result<ReviewFull, ApiError>, anyhow::Error>(api.review(id).await) },
            move |this, result, cx| this.apply(id, generation, result, cx),
            cx,
        ));
        cx.notify();
    }

    fn apply(
        &mut self,
        id: ReviewId,
        generation: u64,
        result: anyhow::Result<Result<ReviewFull, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        // A superseded load (a newer review was asked for) is stale; drop it.
        if generation != self.generation || self.current != Some(id) {
            return;
        }
        // A task that died (cancelled or panicked) reads as a parse failure;
        // stale generations were handled above.
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(review) => {
                self.remember(id, review);
                self.state = ReviewState::Ready;
                crate::Network::reached(cx);
                log::debug!(review = id.get(), "review loaded");
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.state = ReviewState::Failed(reason);
            }
        }
        cx.notify();
    }

    // --------------------------------------------------------------- cache

    /// Puts a freshly loaded review on the shelf, evicting the oldest one
    /// past the capacity.
    fn remember(&mut self, id: ReviewId, review: ReviewFull) {
        self.cache.insert(id, Arc::new(review));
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

    /// Touches `id` as the most recently used review.
    fn touch(&mut self, id: ReviewId) {
        self.order.retain(|seen| *seen != id);
        self.order.push_back(id);
    }
}
