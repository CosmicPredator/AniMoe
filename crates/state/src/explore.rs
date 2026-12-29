//! The Explore page's shelves: what AniList holds in each browse bucket, as
//! reactive state.
//!
//! Built like [`Trending`](crate::Trending) but one store per shelf: each
//! bucket loads, fails and retries on its own, so one slow or failing call
//! never holds the page. A shelf is keyed by media kind and bucket and built
//! into a [`Global`] registry on first use — eight shelves in all, and the
//! ones a visit never asked for never fetch. `ensure` fires when the Explore
//! screen shows the shelf's kind; a loaded shelf is kept, a failed one is
//! retried from the page.

use std::sync::Arc;

use anilist::error::ApiError;
use anilist::model::media::{Media, MediaKind};
use anilist::model::paging::Page;
use anilist::{AniList, MediaOps};
use gpui::{App, AppContext as _, Context, Entity, Global, Task};

use crate::AniListApp;
use crate::io::Io;
use crate::network::Network;

/// How many entries one shelf's call asks for; the page shows a slice of it.
const PER_SHELF: Page = Page {
    page: 1,
    per_page: 10,
};

/// Which browse bucket a shelf asks AniList for. The buckets and their
/// verified shapes:
///
/// - `Trending`: `media(sort: [TRENDING_DESC])` — the shared Trending
///   query's shape, per kind.
/// - `Popular`: `media(sort: [POPULARITY_DESC])`, all-time favourites by
///   reach.
/// - `Upcoming`: `media(status: NOT_YET_RELEASED, sort: [POPULARITY_DESC])`,
///   with `season` + `seasonYear` on the next season for anime and unset for
///   manga.
/// - `TopRated`: `media(sort: [SCORE_DESC])`, the community's highest rated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shelf {
    Trending,
    Popular,
    Upcoming,
    TopRated,
}

impl Shelf {
    pub const ALL: [Self; 4] = [
        Self::Trending,
        Self::Popular,
        Self::Upcoming,
        Self::TopRated,
    ];

    /// The shelf's slot in the registry, beside a kind's index.
    pub fn index(self) -> usize {
        match self {
            Self::Trending => 0,
            Self::Popular => 1,
            Self::Upcoming => 2,
            Self::TopRated => 3,
        }
    }
}

/// Load lifecycle of one shelf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShelfState {
    /// A load is under way — or none ever started because no page asked.
    Loading,
    /// The shelf is loaded.
    Ready,
    /// The last load failed for this reason.
    Failed(String),
}

/// One Explore shelf: one kind's page of one bucket.
pub struct ExploreShelf {
    io: Io,
    api: Arc<AniList>,
    kind: MediaKind,
    which: Shelf,
    state: ShelfState,
    items: Vec<Media>,
    /// Whether a load ever landed; `ensure` fetches only while it is false
    /// or the last load failed, so a revisit costs no request.
    loaded: bool,
    /// Bumped on every load so a late reply never applies.
    generation: u64,
    task: Option<Task<()>>,
}

/// The shelf registry: each of the two kinds' four shelves at its slot.
struct Installed([Option<Entity<ExploreShelf>>; 8]);

impl Global for Installed {}

impl ExploreShelf {
    /// The shelf `kind` draws `which` from, built on first use. The page
    /// observes the entity it gets back.
    pub fn global(cx: &mut App, kind: MediaKind, which: Shelf) -> Entity<Self> {
        let slot = slot_of(kind, which);
        if let Some(entity) = cx
            .try_global::<Installed>()
            .and_then(|installed| installed.0[slot].as_ref())
        {
            return entity.clone();
        }
        let (io, api) = {
            let app = AniListApp::global(cx);
            (app.io.clone(), app.api.clone())
        };
        let entity = cx.new(|_| Self {
            io,
            api,
            kind,
            which,
            state: ShelfState::Loading,
            items: Vec::new(),
            loaded: false,
            generation: 0,
            task: None,
        });
        if cx.try_global::<Installed>().is_none() {
            cx.set_global(Installed(std::array::from_fn(|_| None)));
        }
        cx.global_mut::<Installed>().0[slot] = Some(entity.clone());
        entity
    }

    // -------------------------------------------------------------- status

    pub fn state(&self) -> &ShelfState {
        &self.state
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.state, ShelfState::Loading)
    }

    /// Why the last load failed, if it did.
    pub fn error(&self) -> Option<&str> {
        match &self.state {
            ShelfState::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// The shelf's entries, in the bucket's own order.
    pub fn items(&self) -> &[Media] {
        &self.items
    }

    // ---------------------------------------------------------------- load

    /// Makes sure the shelf has something to show: the first ask loads, a
    /// failed load retries, and a load already in flight is left alone. A
    /// loaded shelf is kept as it is.
    pub fn ensure(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, ShelfState::Ready) && self.loaded {
            return;
        }
        if self.task.is_some() {
            return;
        }
        self.load(cx);
    }

    /// Loads again, whatever `ensure` would have kept.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
    }

    /// Fetches the bucket's first page. One request rides on the throttler's
    /// budget with everything else.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.state = ShelfState::Loading;
        cx.notify();
        self.generation += 1;
        let generation = self.generation;
        let api = self.api.clone();
        let (kind, which, page) = (self.kind, self.which, PER_SHELF);
        self.task = Some(self.io.load(
            async move {
                Ok::<Result<Vec<Media>, ApiError>, anyhow::Error>(match which {
                    Shelf::Trending => api.trending(kind, page).await.map(|page| page.items),
                    Shelf::Popular => api.popular(kind, page).await.map(|page| page.items),
                    Shelf::Upcoming => api.upcoming(kind, page).await.map(|page| page.items),
                    Shelf::TopRated => api.top_rated(kind, page).await.map(|page| page.items),
                })
            },
            move |this, result, cx| this.apply_load(generation, result, cx),
            cx,
        ));
    }

    fn apply_load(
        &mut self,
        generation: u64,
        result: anyhow::Result<Result<Vec<Media>, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        // A superseded load is stale; drop it without touching state.
        if generation != self.generation {
            return;
        }
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(items) => {
                self.items = items;
                self.loaded = true;
                self.state = ShelfState::Ready;
                Network::reached(cx);
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.state = ShelfState::Failed(reason);
            }
        }
        cx.notify();
    }
}

/// A shelf's slot in the registry: the kind's block first, the bucket's
/// place in it.
fn slot_of(kind: MediaKind, which: Shelf) -> usize {
    let kind_index = match kind {
        MediaKind::Anime => 0,
        MediaKind::Manga => 1,
    };
    kind_index * Shelf::ALL.len() + which.index()
}
