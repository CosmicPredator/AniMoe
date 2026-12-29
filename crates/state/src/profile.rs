//! The Profile entity: one profile page's data as reactive state.
//!
//! A profile page is opened for `"me"` (the signed-in viewer, resolved through
//! the [`Session`]) or for a user name; the destination carries the name and
//! the store keys its cache by exactly that string. Each key loads the user's
//! profile and — best effort, because the page must survive without it — the
//! user's recent activity feed, through the canonical [`Io::load`] pattern.
//! A small map of the last few pages stays ready so Back is instant.
//!
//! Follows are toggle mutations: the store flips `isFollowing` optimistically
//! and reverts it (and reports a [`ProfileEvent::FollowFailed`]) when the API
//! refuses.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anilist::error::ApiError;
use anilist::model::activity::Activity;
use anilist::model::paging::Page;
use anilist::model::user::User;
use anilist::{ActivityOps, UserOps, UserRef};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};
use tracing as log;

use crate::AniListApp;
use crate::io::Io;
use crate::network::{Network, Reconnected};
use crate::session::{Session, SessionEvent};

/// The destination name that stands for the signed-in user.
pub const ME: &str = "me";

/// How many activity entries one profile page shows.
const ACTIVITY_PER_PAGE: u32 = 12;

/// How many ready profiles the cache keeps; the least recently touched falls
/// out first. The page on screen is always the most recent one.
const CACHE_LIMIT: usize = 4;

/// One profile page's data: the user and their recent activity. `activity` is
/// `None` when the feed could not load, which the page reports honestly
/// instead of reading as "no activity".
#[derive(Clone, Debug, PartialEq)]
pub struct ProfilePage {
    pub user: User,
    pub activity: Option<Vec<Activity>>,
}

/// Load lifecycle of one profile. A key absent from the store has never been
/// asked for and reads as `Loading`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileState {
    Loading,
    Ready,
    Failed(String),
}

/// What the profile tells its subscribers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileEvent {
    /// A follow toggle could not land; the optimistic flip was reverted.
    FollowFailed { key: String, reason: String },
}

/// The data behind every profile page.
pub struct Profile {
    io: Io,
    api: Arc<anilist::AniList>,
    session: Entity<Session>,
    /// Ready pages keyed by the requested name.
    pages: HashMap<String, ProfilePage>,
    /// Lifecycle per key; a key absent here is unknown and loads on `show`.
    states: HashMap<String, ProfileState>,
    /// The keys in cache, most recently touched first.
    order: Vec<String>,
    /// One load per key; replacing it cancels the previous one.
    tasks: HashMap<String, Task<()>>,
    /// Bumped per key on every load so a late reply from a superseded call
    /// never applies.
    generations: HashMap<String, u64>,
    /// Follow toggles in flight, keyed like the pages.
    follow_tasks: HashMap<String, Task<()>>,
    /// The keys whose `isFollowing` was flipped optimistically and waits for
    /// the API's answer.
    following: HashSet<String>,
}

impl EventEmitter<ProfileEvent> for Profile {}

/// Loads one profile page's data: the user, then their recent activity
/// (best effort, because a page without its feed is still a page — the
/// section says so).
async fn fetch_page(api: &anilist::AniList, user: UserRef) -> Result<ProfilePage, ApiError> {
    let user = api.profile(user).await?;
    let activity = match api
        .user_feed(user.id, Page::new(1, ACTIVITY_PER_PAGE))
        .await
    {
        Ok(feed) => Some(feed.items),
        Err(error) => {
            log::warn!(%error, user = user.id.get(), "the activity feed failed");
            None
        }
    };
    Ok(ProfilePage { user, activity })
}

/// The registered profile entity, so `global` builds it once.
struct Installed(Entity<Profile>);

impl Global for Installed {}

impl Profile {
    /// Builds the store and wires its subscriptions: a session change tears
    /// every cached page down (a new account's "me" is a different person),
    /// and a reconnect retries a failed load.
    fn new(
        io: Io,
        api: Arc<anilist::AniList>,
        session: Entity<Session>,
        network: Entity<Network>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.subscribe(&session, |this, _, event: &SessionEvent, cx| match event {
            SessionEvent::SignedIn
            | SessionEvent::SignedOut
            | SessionEvent::AuthFailed { .. }
            | SessionEvent::Expired => this.clear(cx),
            SessionEvent::ExpiringSoon { .. } | SessionEvent::RestoreFailed { .. } => {}
        })
        .detach();
        cx.subscribe(&network, |this, _, _: &Reconnected, cx| {
            // A failed profile recovers on its own; a loading or ready one has
            // nothing to retry.
            let failed: Vec<String> = this
                .states
                .iter()
                .filter(|(_, state)| matches!(state, ProfileState::Failed(_)))
                .map(|(key, _)| key.clone())
                .collect();
            for key in failed {
                this.begin(&key, cx);
            }
        })
        .detach();
        Self {
            io,
            api,
            session,
            pages: HashMap::new(),
            states: HashMap::new(),
            order: Vec::new(),
            tasks: HashMap::new(),
            generations: HashMap::new(),
            follow_tasks: HashMap::new(),
            following: HashSet::new(),
        }
    }

    /// The profile entity of the running app, built on first use.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(installed) = cx.try_global::<Installed>() {
            return installed.0.clone();
        }
        let (io, api, session, network) = {
            let app = AniListApp::global(cx);
            (
                app.io.clone(),
                app.api.clone(),
                app.session.clone(),
                app.network.clone(),
            )
        };
        let entity = cx.new(|cx| Self::new(io, api, session, network, cx));
        cx.set_global(Installed(entity.clone()));
        entity
    }

    // -------------------------------------------------------------- status

    /// The load lifecycle of `requested`; a never-asked key reads as
    /// [`ProfileState::Loading`].
    pub fn state(&self, requested: &str) -> ProfileState {
        self.states
            .get(requested)
            .cloned()
            .unwrap_or(ProfileState::Loading)
    }

    /// The ready page for `requested`, if one is loaded.
    pub fn page(&self, requested: &str) -> Option<&ProfilePage> {
        self.pages.get(requested)
    }

    /// Whether a follow toggle for `requested` is in flight.
    pub fn is_toggling(&self, requested: &str) -> bool {
        self.following.contains(requested)
    }

    // ---------------------------------------------------------------- show

    /// Asks for `requested`'s page: a load starts only when the key is
    /// unknown, so a navigation onto a loading or ready page is a no-op and
    /// Back never refetches. A failed key stays failed — the page's retry
    /// is [`Self::retry`].
    pub fn show(&mut self, requested: &str, cx: &mut Context<Self>) {
        if !self.states.contains_key(requested) {
            self.begin(requested, cx);
            return;
        }
        self.touch(requested);
    }

    /// Reloads after a failure. A no-op while `requested` is not `Failed`.
    pub fn retry(&mut self, requested: &str, cx: &mut Context<Self>) {
        if matches!(self.state(requested), ProfileState::Failed(_)) {
            self.begin(requested, cx);
        }
    }

    /// Starts the load for `requested`, resolving `"me"` through the session.
    /// Signed out, a "me" page stays `Loading` and waits for the session's
    /// `SignedIn` event like a library does.
    fn begin(&mut self, requested: &str, cx: &mut Context<Self>) {
        self.touch(requested);
        self.states
            .insert(requested.to_owned(), ProfileState::Loading);
        cx.notify();
        let Some(user) = self.user_ref(requested, cx) else {
            return;
        };
        let generation = self.generations.get(requested).copied().unwrap_or(0) + 1;
        self.generations.insert(requested.to_owned(), generation);
        let api = self.api.clone();
        let key = requested.to_owned();
        self.tasks.insert(
            key.clone(),
            self.io.load(
                async move {
                    Ok::<Result<ProfilePage, ApiError>, anyhow::Error>(fetch_page(&api, user).await)
                },
                move |this, result, cx| this.apply_load(key, generation, result, cx),
                cx,
            ),
        );
    }

    /// The [`UserRef`] a page is opened for: the viewer's id for `"me"`, the
    /// name itself otherwise. `None` while no viewer is signed in and `"me"`
    /// was asked.
    fn user_ref(&self, requested: &str, cx: &Context<Self>) -> Option<UserRef> {
        if requested == ME {
            let viewer = self.session.read(cx).viewer()?;
            Some(UserRef::Id(viewer.user.id))
        } else {
            Some(UserRef::Name(requested.to_owned()))
        }
    }

    fn apply_load(
        &mut self,
        key: String,
        generation: u64,
        result: anyhow::Result<Result<ProfilePage, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        // A superseded load (a retry started, or the session cleared the
        // store) is stale; drop it without touching state.
        if self.generations.get(&key) != Some(&generation) {
            return;
        }
        // A task that died (cancelled or panicked) reads as a parse failure.
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(page) => {
                self.pages.insert(key.clone(), page);
                self.states.insert(key.clone(), ProfileState::Ready);
                self.touch(&key);
                Network::reached(cx);
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.states.insert(key, ProfileState::Failed(reason));
            }
        }
        cx.notify();
    }

    /// Sign-out teardown: cancels every in-flight load and toggle and drops
    /// the cache.
    fn clear(&mut self, cx: &mut Context<Self>) {
        self.tasks.clear();
        self.follow_tasks.clear();
        self.following.clear();
        self.generations.clear();
        self.pages.clear();
        self.states.clear();
        self.order.clear();
        cx.notify();
    }

    /// Moves `key` to the front of the cache's order and evicts the oldest
    /// page past the limit. The page on screen is always the most recent.
    fn touch(&mut self, key: &str) {
        self.order.retain(|other| other != key);
        self.order.insert(0, key.to_owned());
        while self.order.len() > CACHE_LIMIT {
            let evicted = self.order.pop();
            if let Some(key) = evicted {
                self.pages.remove(&key);
                self.states.remove(&key);
                self.generations.remove(&key);
            }
        }
    }

    // -------------------------------------------------------------- follow

    /// Toggles the follow state of `requested`'s user: applies the flip
    /// optimistically, sends the mutation and reverts on failure.
    /// Single-flight per key — a toggle while one is pending is ignored.
    pub fn toggle_follow(&mut self, requested: &str, cx: &mut Context<Self>) {
        if self.following.contains(requested) {
            return;
        }
        let Some(page) = self.pages.get_mut(requested) else {
            return;
        };
        let user_id = page.user.id;
        let base = page.user.is_following;
        page.user.is_following = Some(!base.unwrap_or(false));
        self.following.insert(requested.to_owned());
        cx.notify();

        let api = self.api.clone();
        let key = requested.to_owned();
        self.follow_tasks.insert(
            key.clone(),
            self.io.load(
                async move {
                    Ok::<Result<bool, ApiError>, anyhow::Error>(api.toggle_follow(user_id).await)
                },
                move |this, result, cx| this.apply_follow(key, base, result, cx),
                cx,
            ),
        );
    }

    fn apply_follow(
        &mut self,
        key: String,
        base: Option<bool>,
        result: anyhow::Result<Result<bool, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        // A superseded toggle (a retry, or the session cleared the store) is
        // stale; the optimistic flip is already gone with the cache.
        if !self.following.remove(&key) {
            return;
        }
        self.follow_tasks.remove(&key);
        // A task that died (cancelled or panicked) reads as a refusal.
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(now) => {
                Network::reached(cx);
                if let Some(page) = self.pages.get_mut(&key) {
                    page.user.is_following = Some(now);
                }
            }
            Err(error) => {
                let reason = error.to_string();
                log::warn!(%reason, key = %key, "the follow toggle failed");
                if let Some(page) = self.pages.get_mut(&key) {
                    page.user.is_following = base;
                }
                cx.emit(ProfileEvent::FollowFailed { key, reason });
            }
        }
        cx.notify();
    }
}
