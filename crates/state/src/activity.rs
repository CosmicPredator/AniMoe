//! The activity feed: the signed-in user's recent activity as reactive
//! state.
//!
//! The twin of [`Notifications`](crate::Notifications), built on first use
//! into a [`Global`] and driven by the same session and network wiring.
//! The feed answers one of three scopes — the viewer's own entries (the
//! top bar's panel, and the store's default), the entries of the accounts
//! the viewer follows (the Home pane's default), or the whole site's recent
//! activity — each its own `Page.activities` query. Every scope keeps its
//! own cached slice, paging position and generation guard, so switching
//! back to a loaded scope shows its accumulated pages without a request and
//! [`ActivityFeed::load_more`] / [`ActivityFeed::load_more_scope`] append
//! the next page behind a separate load-more status: a failed next page
//! keeps the loaded rows ready and reports an inline retry reason instead.
//! Only `Following` is prefetched when a session signs in: it is the Home
//! pane's default, while `Own` (the top bar's panel) and `Global` load
//! lazily the first time they are selected, so sign-in never fires three
//! heavy activity queries at once.

use std::collections::HashMap;
use std::sync::Arc;

use anilist::error::ApiError;
use anilist::model::activity::Activity;
use anilist::model::ids::{ActivityId, MediaId};
use anilist::model::paging::{Page, Paged};
use anilist::{ActivityOps, AniList};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};

use crate::AniListApp;
use crate::io::Io;
use crate::network::{Network, Reconnected};
use crate::session::{Session, SessionEvent};

/// What a like toggle concluded; the views answer with a toast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActivityEvent {
    /// The like did not land; the row was put back.
    LikeFailed { reason: String },
}

/// How many activity entries one refresh asks for.
const PAGE: Page = Page {
    page: 1,
    per_page: 20,
};

/// Load lifecycle of the feed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActivityFeedState {
    /// A load is under way — or none ever started because nobody signed in.
    Loading,
    /// The feed is loaded.
    Ready,
    /// The last load failed for this reason; earlier data stays available.
    Failed(String),
}

/// Load lifecycle of a scope's next-page request, kept apart from
/// [`ActivityFeedState`] so a failed `load_more` never hides the rows the
/// scope already holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum MoreState {
    /// No next page is being fetched; a previous one (if any) succeeded.
    #[default]
    Idle,
    /// The next page is under way.
    Loading,
    /// The next page failed for this reason; the rows stay and a retry can
    /// ask again.
    Failed(String),
}

/// Which slice of `Page.activities` the feed answers. `Own` is the signed-in
/// user's own entries (the top bar's panel, and the store's default),
/// `Following` is the entries of the accounts the viewer follows
/// (`isFollowing: true`, the Home pane's default), and `Global` is the whole
/// site's recent activity (no filters).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ActivityScope {
    /// The viewer's own entries.
    #[default]
    Own,
    /// The entries of the accounts the viewer follows.
    Following,
    /// The whole site's recent activity.
    Global,
}

impl ActivityScope {
    /// Every scope, in semantic order (the home toggle chooses its own
    /// display order so other consumers keep this one).
    pub const ALL: [Self; 3] = [Self::Own, Self::Following, Self::Global];

    /// The slot this scope occupies in the store's per-scope cache.
    fn index(self) -> usize {
        match self {
            Self::Own => 0,
            Self::Following => 1,
            Self::Global => 2,
        }
    }

    /// The scope's name, as a toggle labels it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Own => "Your activity",
            Self::Following => "Following",
            Self::Global => "Global",
        }
    }

    /// The `isFollowing` argument the scope's query carries: `None` for the
    /// viewer's own feed (which filters by `userId` instead) and for the
    /// unfiltered site feed.
    fn is_following(self) -> Option<bool> {
        match self {
            Self::Own | Self::Global => None,
            Self::Following => Some(true),
        }
    }
}

/// One scope's cached slice: its last loaded entries, paging position, load
/// lifecycle and the request in flight (if any), generation-guarded on its
/// own.
struct ScopeCache {
    state: ActivityFeedState,
    items: Vec<Activity>,
    /// The last loaded 1-based page; 0 until page 1 lands.
    page: u32,
    /// Whether AniList reported a page after `page`.
    has_next: bool,
    /// The next-page request's lifecycle, separate from `state`.
    more: MoreState,
    /// A page-1 request for this scope is under way (a load or a background
    /// refresh).
    in_flight: bool,
    /// Bumped on every page-1 load, refresh and clear of this scope so a late
    /// reply (a page-1 load or a load-more) never applies.
    generation: u64,
    /// The scope's latest load; replacing it cancels the previous one.
    task: Option<Task<()>>,
}

impl Default for ScopeCache {
    fn default() -> Self {
        Self {
            state: ActivityFeedState::Loading,
            items: Vec::new(),
            page: 0,
            has_next: false,
            more: MoreState::Idle,
            in_flight: false,
            generation: 0,
            task: None,
        }
    }
}

/// The signed-in user's recent activity.
pub struct ActivityFeed {
    io: Io,
    api: Arc<AniList>,
    session: Entity<Session>,
    /// The slice the home page currently answers; each scope keeps its own
    /// cache below.
    scope: ActivityScope,
    /// Per-scope caches in [`ActivityScope::index`] order. A `Ready` scope is
    /// kept for the rest of the session, so switching back costs no request;
    /// a failed scope retries when selected again.
    scopes: [ScopeCache; 3],
    /// One like toggle in flight per activity, keyed by its id. A finished
    /// task stays until the next toggle for the same activity replaces it —
    /// a task is never dropped from inside its own apply.
    like_tasks: HashMap<ActivityId, Task<()>>,
}

/// The interactions a feed row renders, as the wire carries them: the like
/// count, whether the authenticated user liked it, and the reply count.
/// An unknown entry carries none.
pub fn activity_interactions(activity: &Activity) -> Option<(u32, bool, u32)> {
    match activity {
        Activity::Text {
            like_count,
            is_liked,
            reply_count,
            ..
        }
        | Activity::List {
            like_count,
            is_liked,
            reply_count,
            ..
        }
        | Activity::Message {
            like_count,
            is_liked,
            reply_count,
            ..
        } => Some((*like_count, *is_liked, *reply_count)),
        Activity::Unknown => None,
    }
}

/// Rewrites one activity's like state in place, as an optimistic apply or a
/// revert does.
fn set_like_state(activity: &mut Activity, like_count: u32, is_liked: bool) {
    match activity {
        Activity::Text {
            like_count: count,
            is_liked: liked,
            ..
        }
        | Activity::List {
            like_count: count,
            is_liked: liked,
            ..
        }
        | Activity::Message {
            like_count: count,
            is_liked: liked,
            ..
        } => {
            *count = like_count;
            *liked = is_liked;
        }
        Activity::Unknown => {}
    }
}

/// The activity's permalink: its own page on AniList, as the API carries it,
/// or the well-known shape built from its id for a row cached before the
/// field was selected.
pub fn activity_permalink(activity: &Activity) -> String {
    match activity {
        Activity::Text { site_url, .. }
        | Activity::List { site_url, .. }
        | Activity::Message { site_url, .. } => match site_url.as_deref() {
            Some(url) if !url.is_empty() => url.to_owned(),
            _ => match activity.id() {
                Some(id) => format!("https://anilist.co/activity/{}", id.get()),
                None => "https://anilist.co".to_owned(),
            },
        },
        Activity::Unknown => "https://anilist.co".to_owned(),
    }
}

impl EventEmitter<ActivityEvent> for ActivityFeed {}

struct Installed(Entity<ActivityFeed>);

impl Global for Installed {}

impl ActivityFeed {
    /// The activity store of the running app, built on first use.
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
        let entity = cx.new(|cx| {
            let mut this = Self {
                io,
                api,
                session: session.clone(),
                scope: ActivityScope::default(),
                scopes: [
                    ScopeCache::default(),
                    ScopeCache::default(),
                    ScopeCache::default(),
                ],
                like_tasks: HashMap::new(),
            };
            cx.subscribe(
                &session,
                |this: &mut Self, _, event: &SessionEvent, cx| match event {
                    SessionEvent::SignedIn => this.prefetch(cx),
                    SessionEvent::SignedOut
                    | SessionEvent::AuthFailed { .. }
                    | SessionEvent::Expired => this.clear(cx),
                    SessionEvent::ExpiringSoon { .. } | SessionEvent::RestoreFailed { .. } => {}
                },
            )
            .detach();
            cx.subscribe(&network, |this, _, _: &Reconnected, cx| {
                for scope in ActivityScope::ALL {
                    if matches!(this.slot(scope).state, ActivityFeedState::Failed(_)) {
                        this.start_load(scope, cx);
                    }
                }
            })
            .detach();
            // A store built against an already signed-in session prefetches
            // the Home default scope only; the other scopes load lazily.
            if session.read(cx).viewer().is_some() {
                this.prefetch(cx);
            }
            this
        });
        cx.set_global(Installed(entity.clone()));
        entity
    }

    // -------------------------------------------------------------- status

    /// The slice the feed answers.
    pub fn scope(&self) -> ActivityScope {
        self.scope
    }

    fn slot(&self, scope: ActivityScope) -> &ScopeCache {
        &self.scopes[scope.index()]
    }

    fn slot_mut(&mut self, scope: ActivityScope) -> &mut ScopeCache {
        &mut self.scopes[scope.index()]
    }

    /// Puts the home feed on `scope`: a scope that already loaded shows its
    /// cached rows at once, a scope in flight is left to land, and only an
    /// empty or failed slice starts its own load. `Global` is never
    /// prefetched, so its first selection starts the request lazily; a
    /// switch back to `Following` shows that cache without a request.
    pub fn set_scope(&mut self, scope: ActivityScope, cx: &mut Context<Self>) {
        if self.scope == scope {
            return;
        }
        self.scope = scope;
        self.ensure_loaded(scope, cx);
        cx.notify();
    }

    pub fn state(&self) -> &ActivityFeedState {
        &self.slot(self.scope).state
    }

    /// The load lifecycle of one scope, whatever the home feed is showing.
    pub fn state_of(&self, scope: ActivityScope) -> &ActivityFeedState {
        &self.slot(scope).state
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.state(), ActivityFeedState::Loading)
    }

    /// Why the last load failed, if it did.
    pub fn error(&self) -> Option<&str> {
        match self.state() {
            ActivityFeedState::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// The loaded activity entries of the scope in force, newest first.
    pub fn items(&self) -> &[Activity] {
        &self.slot(self.scope).items
    }

    /// The loaded activity entries of one scope, newest first.
    pub fn items_of(&self, scope: ActivityScope) -> &[Activity] {
        &self.slot(scope).items
    }

    /// Whether the scope in force can load another page: it is `Ready` and
    /// AniList reported a page after the last one loaded.
    pub fn has_more(&self) -> bool {
        self.has_more_of(self.scope)
    }

    /// Whether `scope` can load another page.
    pub fn has_more_of(&self, scope: ActivityScope) -> bool {
        let slot = self.slot(scope);
        matches!(slot.state, ActivityFeedState::Ready) && slot.has_next
    }

    /// Whether the scope in force has a next-page load under way.
    pub fn is_loading_more(&self) -> bool {
        self.is_loading_more_of(self.scope)
    }

    /// Whether `scope` has a next-page load under way.
    pub fn is_loading_more_of(&self, scope: ActivityScope) -> bool {
        matches!(self.slot(scope).more, MoreState::Loading)
    }

    /// Why the last next-page load of the scope in force failed, if it did;
    /// the already loaded rows stay ready.
    pub fn more_error(&self) -> Option<&str> {
        self.more_error_of(self.scope)
    }

    /// Why the last next-page load of `scope` failed, if it did.
    pub fn more_error_of(&self, scope: ActivityScope) -> Option<&str> {
        match &self.slot(scope).more {
            MoreState::Failed(reason) => Some(reason),
            MoreState::Idle | MoreState::Loading => None,
        }
    }

    // ---------------------------------------------------------------- load

    /// Warms the Home pane's default scope, `Following`, if it has nothing
    /// fresh cached and no request in flight. The other scopes are not
    /// prefetched: `Global` loads when first selected through `set_scope`,
    /// and `Own` when the top bar's panel refreshes it. Prefetching all
    /// three meant three heavy `Page.activities` queries at sign-in, which
    /// could provoke server errors and long stalls before the feed landed.
    ///
    /// `Following` is named explicitly rather than reading `self.scope`:
    /// `clear()` on sign-out returns the scope to the store's default
    /// `Own`, and this store's `SignedIn` subscription runs before the Home
    /// view's, so `self.scope` is still `Own` at that point. Repeated calls
    /// (sign-in, Home showing) dedupe per scope.
    pub fn prefetch(&mut self, cx: &mut Context<Self>) {
        self.ensure_loaded(ActivityScope::Following, cx);
    }

    /// Starts `scope` if it is neither `Ready` (cached for the rest of the
    /// session) nor already in flight.
    fn ensure_loaded(&mut self, scope: ActivityScope, cx: &mut Context<Self>) {
        let slot = self.slot(scope);
        if matches!(slot.state, ActivityFeedState::Ready) || slot.in_flight {
            return;
        }
        if self.session.read(cx).viewer().is_none() {
            return;
        }
        self.start_load(scope, cx);
    }

    /// Loads the active scope. Without a viewer the feed stays `Loading`
    /// and waits for the session's `SignedIn` event; every scope waits for
    /// a viewer, like the library does.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        let scope = self.scope;
        if !self.start_load(scope, cx) {
            let slot = self.slot_mut(scope);
            slot.task = None;
            slot.in_flight = false;
            slot.page = 0;
            slot.has_next = false;
            slot.more = MoreState::Idle;
            slot.state = ActivityFeedState::Loading;
            cx.notify();
        }
    }

    /// Starts one request for `scope`, superseding any earlier request for
    /// that same scope, including a load-more in flight. Paging resets to
    /// the first page: a succeeded refresh replaces the accumulated rows and
    /// its response reports whether more pages follow. A `Ready` slice keeps
    /// its rows on screen while the refresh runs; an empty or failed slice
    /// shows its loading shape.
    fn start_load(&mut self, scope: ActivityScope, cx: &mut Context<Self>) -> bool {
        let Some(user) = self.session.read(cx).viewer().map(|viewer| viewer.user.id) else {
            return false;
        };
        let io = self.io.clone();
        let api = self.api.clone();
        let prefetched = match scope {
            ActivityScope::Following => self.session.read(cx).take_prefetched_activity(),
            ActivityScope::Own | ActivityScope::Global => None,
        };
        let slot = self.slot_mut(scope);
        slot.task = None;
        slot.generation += 1;
        let generation = slot.generation;
        slot.in_flight = true;
        slot.page = 0;
        slot.has_next = false;
        slot.more = MoreState::Idle;
        if !matches!(slot.state, ActivityFeedState::Ready) {
            slot.state = ActivityFeedState::Loading;
        }
        slot.task = Some(io.load(
            async move {
                Ok::<Result<Paged<Vec<Activity>>, ApiError>, anyhow::Error>(match prefetched {
                    Some(page) => Ok(page),
                    None => match scope {
                        ActivityScope::Own => api.user_feed(user, PAGE).await,
                        scope @ (ActivityScope::Following | ActivityScope::Global) => {
                            api.scoped_feed(scope.is_following(), PAGE).await
                        }
                    },
                })
            },
            move |this, result, cx| this.apply_load(scope, generation, result, cx),
            cx,
        ));
        cx.notify();
        true
    }

    /// Loads the page after the one accumulated in the scope in force.
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        self.load_more_scope(self.scope, cx);
    }

    /// Loads the page after the one accumulated in `scope`, appending it to
    /// the scope's existing rows. A no-op unless the scope is `Ready`,
    /// AniList reported another page, no page-1 request is in flight and no
    /// next-page request is already running; a failed next-page load may be
    /// retried here. A refresh of the scope supersedes the request through
    /// the generation guard.
    pub fn load_more_scope(&mut self, scope: ActivityScope, cx: &mut Context<Self>) {
        let (can_load, next) = {
            let slot = self.slot(scope);
            let can_load = matches!(slot.state, ActivityFeedState::Ready)
                && slot.has_next
                && !slot.in_flight
                && !matches!(slot.more, MoreState::Loading);
            (
                can_load,
                Page {
                    page: slot.page + 1,
                    per_page: PAGE.per_page,
                },
            )
        };
        if !can_load {
            return;
        }
        let Some(user) = self.session.read(cx).viewer().map(|viewer| viewer.user.id) else {
            return;
        };
        let io = self.io.clone();
        let api = self.api.clone();
        let slot = self.slot_mut(scope);
        let generation = slot.generation;
        slot.task = None;
        slot.more = MoreState::Loading;
        slot.task = Some(io.load(
            async move {
                Ok::<Result<Paged<Vec<Activity>>, ApiError>, anyhow::Error>(match scope {
                    ActivityScope::Own => api.user_feed(user, next).await,
                    scope @ (ActivityScope::Following | ActivityScope::Global) => {
                        api.scoped_feed(scope.is_following(), next).await
                    }
                })
            },
            move |this, result, cx| this.apply_more(scope, generation, result, cx),
            cx,
        ));
        cx.notify();
    }

    /// Reads the active scope afresh whatever its state: a failed load
    /// retries, a loaded one refreshes in the background, a never-loaded
    /// scope starts its first load, and an in-flight one is a no-op.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_scope(self.scope, cx);
    }

    /// Reads one scope afresh whatever its state: a failed load retries, a
    /// ready one refreshes in the background while its cached rows stay on
    /// screen, a never-loaded scope starts its first load, and a request
    /// already in flight is a no-op. This is what opening the top bar's
    /// panel asks for on `Own`, which is no longer prefetched.
    pub fn refresh_scope(&mut self, scope: ActivityScope, cx: &mut Context<Self>) {
        if self.slot(scope).in_flight {
            return;
        }
        self.start_load(scope, cx);
    }

    /// Sign-out teardown: cancels every in-flight load and drops every
    /// scope's cached slice and paging position, returning to the default
    /// scope.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.scope = ActivityScope::default();
        for slot in &mut self.scopes {
            slot.generation += 1; // every in-flight reply is stale from now on
            slot.task = None;
            slot.items = Vec::new();
            slot.page = 0;
            slot.has_next = false;
            slot.more = MoreState::Idle;
            slot.in_flight = false;
            slot.state = ActivityFeedState::Loading;
        }
        // Like toggles in flight apply by id and are dropped with the data;
        // their tasks go too.
        self.like_tasks.clear();
        cx.notify();
    }

    // --------------------------------------------------------------- likes

    /// Adds or removes the authenticated user's like on one activity of the
    /// loaded feed: the count and state flip at once and the `ToggleLike`
    /// mutation confirms them with its likers list — count is the list's
    /// length, the viewer's state is their membership in it. A failed call
    /// reverts and speaks. Single-flight per activity — a second toggle on
    /// the same row while one is under way is a no-op, exactly like the
    /// library's saves. The same activity may sit in more than one scope's
    /// cache (the panel's Own rows and the home scope), so every cached copy
    /// flips and settles together.
    pub fn toggle_like(&mut self, activity_id: ActivityId, cx: &mut Context<Self>) {
        if self.like_tasks.contains_key(&activity_id) {
            return;
        }
        let Some((count, liked)) = self
            .scopes
            .iter()
            .flat_map(|slot| slot.items.iter())
            .find(|activity| activity.id() == Some(activity_id))
            .and_then(activity_interactions)
            .map(|(count, liked, _)| (count, liked))
        else {
            return;
        };
        // The pre-toggle state, the revert's target if the mutation fails.
        let before = (count, liked);
        // Optimistic apply: the row flips before the mutation is away.
        let next_count = match liked {
            true => count.saturating_sub(1),
            false => count + 1,
        };
        self.set_like_everywhere(activity_id, next_count, !liked);
        cx.notify();

        let api = self.api.clone();
        self.like_tasks.insert(
            activity_id,
            self.io.load(
                async move {
                    Ok::<Result<anilist::model::activity::ActivityLikeEcho, ApiError>, anyhow::Error>(
                        api.toggle_like(activity_id).await,
                    )
                },
                move |this, result, cx| this.apply_like(activity_id, before, result, cx),
                cx,
            ),
        );
    }

    /// Rewrites one activity's like state in every cached scope, answering
    /// whether any copy was found.
    fn set_like_everywhere(&mut self, activity_id: ActivityId, count: u32, liked: bool) -> bool {
        let mut found = false;
        for slot in &mut self.scopes {
            for activity in slot
                .items
                .iter_mut()
                .filter(|activity| activity.id() == Some(activity_id))
            {
                set_like_state(activity, count, liked);
                found = true;
            }
        }
        found
    }

    fn apply_like(
        &mut self,
        activity_id: ActivityId,
        before: (u32, bool),
        result: anyhow::Result<Result<anilist::model::activity::ActivityLikeEcho, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        self.like_tasks.remove(&activity_id);
        // The like apply is not gated on the feed's load generation: a
        // reload that landed meanwhile may have replaced the rows, so the
        // apply finds its activity by id and stands down when it is gone.
        let present = self
            .scopes
            .iter()
            .any(|slot| slot.items.iter().any(|a| a.id() == Some(activity_id)));
        if !present {
            return;
        }
        // The echo's own state is viewer membership; the viewer comes from
        // the session, the same source the feed's Own scope resolves.
        let viewer = self.session.read(cx).viewer().map(|viewer| viewer.user.id);
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(echo) => {
                self.set_like_everywhere(activity_id, echo.like_count(), echo.is_liked(viewer));
                Network::reached(cx);
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                // Revert to the pre-toggle snapshot the optimistic apply
                // had moved the rows away from.
                self.set_like_everywhere(activity_id, before.0, before.1);
                cx.emit(ActivityEvent::LikeFailed { reason });
            }
        }
        cx.notify();
    }

    fn apply_load(
        &mut self,
        scope: ActivityScope,
        generation: u64,
        result: anyhow::Result<Result<Paged<Vec<Activity>>, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        {
            let slot = self.slot_mut(scope);
            // A superseded load (a newer one started, or the session signed
            // out) is stale; drop it without touching state.
            if generation != slot.generation {
                return;
            }
            slot.in_flight = false;
        }
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(page) => {
                let slot = self.slot_mut(scope);
                let Paged {
                    items,
                    page: loaded,
                    has_next,
                    ..
                } = page;
                slot.items.clear();
                append_unique(&mut slot.items, items);
                slot.page = loaded.max(1);
                slot.has_next = has_next;
                slot.more = MoreState::Idle;
                slot.state = ActivityFeedState::Ready;
                Network::reached(cx);
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.slot_mut(scope).state = ActivityFeedState::Failed(reason);
            }
        }
        cx.notify();
    }

    fn apply_more(
        &mut self,
        scope: ActivityScope,
        generation: u64,
        result: anyhow::Result<Result<Paged<Vec<Activity>>, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        {
            let slot = self.slot_mut(scope);
            // A superseded next-page load (a refresh started, or the session
            // signed out) is stale; leave the newer state alone.
            if generation != slot.generation || !matches!(slot.more, MoreState::Loading) {
                return;
            }
        }
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(page) => {
                let slot = self.slot_mut(scope);
                let Paged {
                    items, has_next, ..
                } = page;
                append_unique(&mut slot.items, items);
                slot.page += 1;
                slot.has_next = has_next;
                slot.more = MoreState::Idle;
                Network::reached(cx);
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.slot_mut(scope).more = MoreState::Failed(reason);
            }
        }
        cx.notify();
    }
}

/// Appends `incoming` rows to `items`, keeping the first occurrence of every
/// activity id (AniList activity pages shift as new activities arrive) and
/// dropping duplicates within one page as well. A row without an id (an
/// unknown activity kind) is kept as it comes.
fn append_unique(items: &mut Vec<Activity>, incoming: Vec<Activity>) {
    for activity in incoming {
        let duplicate = match activity.id() {
            Some(id) => items.iter().any(|existing| existing.id() == Some(id)),
            None => false,
        };
        if !duplicate {
            items.push(activity);
        }
    }
}

/// The list activity around one media: `Page.activities(mediaId:, sort:
/// [ID_DESC])`. Public data — no session drives it; the media page asks for
/// its id and the store answers with the same lifecycle vocabulary
/// [`ActivityFeed`] uses. One entity serves every media page: `show(id)`
/// supersedes whatever it was loading.
pub struct MediaActivity {
    io: Io,
    api: Arc<AniList>,
    state: ActivityFeedState,
    /// The media whose activity the store holds, when one does.
    media: Option<MediaId>,
    items: Vec<Activity>,
    /// Bumped on every load so a late reply never applies.
    generation: u64,
    task: Option<Task<()>>,
}

struct InstalledMedia(Entity<MediaActivity>);

impl Global for InstalledMedia {}

/// How many entries the media page's Social tab asks for.
const MEDIA_ACTIVITY_PAGE: Page = Page {
    page: 1,
    per_page: 10,
};

impl MediaActivity {
    /// The store of the running app, built on first use.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(installed) = cx.try_global::<InstalledMedia>() {
            return installed.0.clone();
        }
        let (io, api) = {
            let app = AniListApp::global(cx);
            (app.io.clone(), app.api.clone())
        };
        let entity = cx.new(|_| Self {
            io,
            api,
            state: ActivityFeedState::Loading,
            media: None,
            items: Vec::new(),
            generation: 0,
            task: None,
        });
        cx.set_global(InstalledMedia(entity.clone()));
        entity
    }

    pub fn state(&self) -> &ActivityFeedState {
        &self.state
    }

    /// The media whose activity the store holds, if any.
    pub fn media(&self) -> Option<MediaId> {
        self.media
    }

    /// Why the last load failed, if it did.
    pub fn error(&self) -> Option<&str> {
        match &self.state {
            ActivityFeedState::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// The loaded activity entries, newest first.
    pub fn items(&self) -> &[Activity] {
        &self.items
    }

    /// Shows the activity around `media`: instant when the store already
    /// holds it, a load otherwise. Asking for the id already on file is a
    /// no-op — a failure stands until its retry is pressed.
    pub fn show(&mut self, media: MediaId, cx: &mut Context<Self>) {
        if self.media == Some(media) {
            return;
        }
        self.media = Some(media);
        self.load(media, cx);
    }

    /// Loads `media` again. A no-op while the store is not failed.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if let (ActivityFeedState::Failed(_), Some(media)) = (&self.state.clone(), self.media) {
            self.load(media, cx);
        }
    }

    /// Loads the activity of `media`. Public data: no viewer is needed.
    fn load(&mut self, media: MediaId, cx: &mut Context<Self>) {
        self.task = None;
        self.state = ActivityFeedState::Loading;
        self.generation += 1;
        let generation = self.generation;
        let api = self.api.clone();
        self.task = Some(self.io.load(
            async move {
                Ok::<Result<Paged<Vec<Activity>>, ApiError>, anyhow::Error>(
                    api.media_activity(media, MEDIA_ACTIVITY_PAGE).await,
                )
            },
            move |this, result, cx| this.apply_load(media, generation, result, cx),
            cx,
        ));
        cx.notify();
    }

    fn apply_load(
        &mut self,
        media: MediaId,
        generation: u64,
        result: anyhow::Result<Result<Paged<Vec<Activity>>, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        // A superseded load (a newer page was asked for) is stale; drop it.
        if generation != self.generation || self.media != Some(media) {
            return;
        }
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(page) => {
                self.items = page.items;
                self.state = ActivityFeedState::Ready;
                Network::reached(cx);
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.state = ActivityFeedState::Failed(reason);
            }
        }
        cx.notify();
    }
}
