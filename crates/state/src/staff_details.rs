//! The Staff Details store: one reactive window into the `Staff(id:)` query,
//! shared by every staff page the shell shows.
//!
//! Mirrors [`MediaDetails`](crate::MediaDetails): the store holds the details
//! of the staff page on screen (`current`) plus a small shelf of recent pages
//! so Back is instant. A load follows the canonical [`Io::load`] pattern with
//! a generation counter: showing another id supersedes every reply still in
//! flight, and a superseded reply is dropped without touching state. Staff
//! data is public, so no session is involved.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use anilist::PeopleOps;
use anilist::error::ApiError;
use anilist::model::ids::StaffId;
use anilist::model::people::Staff;
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};
use tracing as log;

use crate::AniListApp;
use crate::io::Io;
use crate::media_details::DetailsState;

/// How many recently loaded staff pages stay in memory.
const CACHE_CAPACITY: usize = 8;

/// What the store tells its subscribers: the staff page on screen changed
/// state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaffDetailsEvent {
    /// A load landed for this id.
    Loaded(StaffId),
    /// A load failed for this id; the reason sits in `state()`.
    Failed(StaffId),
}

/// The staff details of the page on screen, with a small shelf of recently
/// loaded pages behind it.
pub struct StaffDetails {
    io: Io,
    api: Arc<anilist::AniList>,
    state: DetailsState,
    /// The id the page on screen asks for.
    current: Option<StaffId>,
    cache: HashMap<StaffId, Arc<Staff>>,
    /// The cache's eviction order, oldest first.
    order: VecDeque<StaffId>,
    /// Bumped on every load so a late reply from a superseded call never applies.
    generation: u64,
    task: Option<Task<()>>,
}

impl EventEmitter<StaffDetailsEvent> for StaffDetails {}

struct Installed(Entity<StaffDetails>);

impl Global for Installed {}

impl StaffDetails {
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

    /// The loaded details of the staff member on screen, once they are in.
    pub fn item(&self) -> Option<&Staff> {
        self.current
            .and_then(|id| self.cache.get(&id))
            .map(|staff| staff.as_ref())
    }

    /// The loaded details of `id`, straight from the cache. Answers for any
    /// cached page, not just the one on screen.
    pub fn staff(&self, id: StaffId) -> Option<Arc<Staff>> {
        self.cache.get(&id).cloned()
    }

    /// The id the page on screen asks for, if one does.
    pub fn current(&self) -> Option<StaffId> {
        self.current
    }

    // ---------------------------------------------------------------- show

    /// Shows the page for `id`: instant from the cache, a load otherwise.
    /// Asking for the id already on screen is a no-op — a failure stands
    /// until its retry is pressed, and a re-show of the same page must not
    /// restart a load.
    pub fn show(&mut self, id: StaffId, cx: &mut Context<Self>) {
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

    fn load(&mut self, id: StaffId, cx: &mut Context<Self>) {
        self.task = None;
        self.state = DetailsState::Loading;
        self.generation += 1;
        let generation = self.generation;
        let api = self.api.clone();
        self.task = Some(self.io.load(
            async move { Ok::<Result<Staff, ApiError>, anyhow::Error>(api.staff(id).await) },
            move |this, result, cx| this.apply(id, generation, result, cx),
            cx,
        ));
        cx.notify();
    }

    fn apply(
        &mut self,
        id: StaffId,
        generation: u64,
        result: anyhow::Result<Result<Staff, ApiError>>,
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
            Ok(staff) => {
                self.remember(id, staff);
                self.state = DetailsState::Ready;
                crate::Network::reached(cx);
                cx.emit(StaffDetailsEvent::Loaded(id));
                log::debug!(staff = id.get(), "staff details loaded");
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.state = DetailsState::Failed(reason);
                cx.emit(StaffDetailsEvent::Failed(id));
            }
        }
        cx.notify();
    }

    // --------------------------------------------------------------- cache

    /// Puts a freshly loaded page on the shelf, evicting the oldest one past
    /// the capacity.
    fn remember(&mut self, id: StaffId, staff: Staff) {
        self.cache.insert(id, Arc::new(staff));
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
    fn touch(&mut self, id: StaffId) {
        self.order.retain(|seen| *seen != id);
        self.order.push_back(id);
    }
}
