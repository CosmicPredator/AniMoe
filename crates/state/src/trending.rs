//! The trending shelf: what AniList reports as trending right now, as
//! reactive state.
//!
//! Built on first use into a [`Global`], shaped like
//! [`ActivityFeed`](crate::ActivityFeed) but for public data: no session
//! drives it and nothing clears it on sign-out. The store fetches both
//! kinds on one `ensure` — the two `Page.media(sort: [TRENDING_DESC])`
//! calls the existing Trending query defines — and interleaves the answers
//! so a shelf reads as one mixed list. `ensure` fires when the Home screen
//! shows; a loaded feed is kept, a failed one is retried from the page.

use std::sync::Arc;

use anilist::error::ApiError;
use anilist::model::media::Media;
use anilist::model::paging::Page;
use anilist::{AniList, MediaOps};
use gpui::{App, AppContext as _, Context, Entity, Global, Task};

use crate::AniListApp;
use crate::io::Io;
use crate::network::Network;
use crate::session::Session;

/// How many entries one kind's trending call asks for; the Home shelf shows
/// a slice of the two answers interleaved.
const PER_KIND: Page = Page {
    page: 1,
    per_page: 5,
};

/// Both kinds' trending answers, as one load carries them.
type Fetched = Result<(Vec<Media>, Vec<Media>), ApiError>;

/// Load lifecycle of the shelf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrendingState {
    /// A load is under way — or none ever started because no page asked.
    Loading,
    /// The shelf is loaded.
    Ready,
    /// The last load failed for this reason.
    Failed(String),
}

/// What AniList reports as trending right now, anime and manga interleaved.
pub struct Trending {
    io: Io,
    api: Arc<AniList>,
    session: Entity<Session>,
    state: TrendingState,
    items: Vec<Media>,
    /// Whether a load ever landed; `ensure` fetches only while it is false
    /// or the last load failed, so a revisit costs no request.
    loaded: bool,
    /// Bumped on every load so a late reply never applies.
    generation: u64,
    task: Option<Task<()>>,
}

struct Installed(Entity<Trending>);

impl Global for Installed {}

impl Trending {
    /// The trending store of the running app, built on first use.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(installed) = cx.try_global::<Installed>() {
            return installed.0.clone();
        }
        let (io, api, session) = {
            let app = AniListApp::global(cx);
            (app.io.clone(), app.api.clone(), app.session.clone())
        };
        let entity = cx.new(|_| Self {
            io,
            api,
            session,
            state: TrendingState::Loading,
            items: Vec::new(),
            loaded: false,
            generation: 0,
            task: None,
        });
        cx.set_global(Installed(entity.clone()));
        entity
    }

    // -------------------------------------------------------------- status

    pub fn state(&self) -> &TrendingState {
        &self.state
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.state, TrendingState::Loading)
    }

    /// Why the last load failed, if it did.
    pub fn error(&self) -> Option<&str> {
        match &self.state {
            TrendingState::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// The trending entries, anime and manga interleaved, newest heat first.
    pub fn items(&self) -> &[Media] {
        &self.items
    }

    // ---------------------------------------------------------------- load

    /// Makes sure the shelf has something to show: the first ask loads, a
    /// failed load retries, and a load already in flight is left alone. A
    /// loaded shelf is kept as it is.
    pub fn ensure(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, TrendingState::Ready) && self.loaded {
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

    /// Fetches both kinds' trending pages and interleaves them. Two requests
    /// ride on one load; the throttler budgets them with everything else.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.state = TrendingState::Loading;
        cx.notify();
        self.generation += 1;
        let generation = self.generation;
        let api = self.api.clone();
        let prefetched = self.session.read(cx).take_prefetched_trending();
        self.task = Some(self.io.load(
            async move {
                Ok::<Fetched, anyhow::Error>(match prefetched {
                    Some((anime, manga)) => Ok((anime, manga)),
                    None => {
                        let anime = api.trending(anilist::MediaKind::Anime, PER_KIND);
                        let manga = api.trending(anilist::MediaKind::Manga, PER_KIND);
                        let (anime, manga) = futures::future::join(anime, manga).await;
                        anime.and_then(|anime| manga.map(|manga| (anime.items, manga.items)))
                    }
                })
            },
            move |this, result, cx| this.apply_load(generation, result, cx),
            cx,
        ));
    }

    fn apply_load(
        &mut self,
        generation: u64,
        result: anyhow::Result<Fetched>,
        cx: &mut Context<Self>,
    ) {
        // A superseded load is stale; drop it without touching state.
        if generation != self.generation {
            return;
        }
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok((anime, manga)) => {
                self.items = interleave(anime, manga);
                self.loaded = true;
                self.state = TrendingState::Ready;
                Network::reached(cx);
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.state = TrendingState::Failed(reason);
            }
        }
        cx.notify();
    }
}

/// Weaves two kinds' lists into one, round-robin, keeping each list's own
/// order and whatever tail the shorter one leaves behind.
fn interleave(anime: Vec<Media>, manga: Vec<Media>) -> Vec<Media> {
    let mut anime = anime.into_iter();
    let mut manga = manga.into_iter();
    let mut mixed = Vec::new();
    loop {
        match (anime.next(), manga.next()) {
            (None, None) => break,
            (anime, manga) => {
                mixed.extend(anime);
                mixed.extend(manga);
            }
        }
    }
    mixed
}
