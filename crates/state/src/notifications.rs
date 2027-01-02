//! The notifications feed: the signed-in viewer's recent notifications as
//! reactive state.
//!
//! A small store, built on first use into a [`Global`] so the top bar's bell
//! and any other reader share one copy. It loads through the canonical
//! [`Io::load`] pattern with a generation counter, follows the [`Session`]
//! (signed in loads, signed out tears down) and retries a failed load on
//! reconnect, exactly as [`Library`](crate::Library) does.
//!
//! The unread badge answers the viewer's `unreadNotificationCount` — the
//! field the `Viewer` query already selects — until the panel has been
//! opened once, after which the dot stays off until the next sign-in or
//! restore. The API has no local read flags to mirror (see
//! `anilist::model::notify`), so this is the honest local reading.
//!
//! While the app runs, the feed also polls itself: a background loop asks
//! the store's own [`Notifications::refresh`] every [`NOTIFICATION_POLL`]
//! while the session is signed in — one request per tick, far inside the
//! client's throttle budget, and skipped while a load is already in flight
//! (the next tick makes it up). Each successful load diffs its items
//! against the shared seen-set: ids never seen before are new, and while
//! [`NotificationPrefs::desktop_popups`] is on they are handed to the app
//! layer as [`NotificationsEvent::NewItems`] — the API's own objects, at
//! most [`POPUP_CAP`] per event, the rest of a burst only raising the
//! badge. The first successful load after a sign-in is the silent
//! baseline, so a start-up never replays the feed; afterwards every id
//! pops exactly once, and the panel's mark-seen pins the ids it showed
//! into the same seen-set, so what the user has read never fires again.
//! The preference persists in `app_state.kv` like the tracker's
//! configuration; the loop always runs, only the event is gated. A failed
//! poll is silent: the feed keeps its own `Failed` state for the panel,
//! and the reconnect subscription retries it as before.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use anilist::error::ApiError;
use anilist::model::notify::{Notification, NotificationKind};
use anilist::model::paging::{Page, Paged};
use anilist::{AniList, NotifyOps};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};
use storage::Database;
use tracing as log;

use crate::AniListApp;
use crate::io::Io;
use crate::network::{Network, Reconnected};
use crate::session::{Session, SessionEvent, SessionState};

/// The one-line summary of a notification, built per type in this one place
/// and reused by every consumer (the top bar's panel today). The schema
/// (docs.anilist.co, verified against the per-type reference pages) gives
/// the actor (`user { name }`) on the activity, thread and following types
/// and the work's preferred title plus `episode` on the media-typed ones,
/// so the lines are complete sentences:
///
/// | kind | with its fields | fallbacks |
/// |---|---|---|
/// | Activity like | "{actor} liked your activity." | context / kind line |
/// | Reply like | "{actor} liked your reply." | context / kind line |
/// | Reply | "{actor} replied to your activity." | context / kind line |
/// | Mention | "{actor} mentioned you." | context / kind line |
/// | Message | "{actor} sent you a message." | context / kind line |
/// | Subscribed reply | "{actor} commented in your subscribed activity." | context / kind line |
/// | Thread subscribed | "{actor} commented in your subscribed thread." | context / kind line |
/// | Thread reply | "{actor} replied to your forum comment." | context / kind line |
/// | Thread mention | "{actor} mentioned you in a thread." | context / kind line |
/// | Thread like | "{actor} liked your forum comment." | context / kind line |
/// | Following | "{actor} started following you." | context / kind line |
/// | Airing | "EP {episode} of {media} aired." / "New episode of {media} aired." | context / kind line |
/// | Media added | "{media} was recently added to the site." | context / kind line |
/// | Media data change | "{media} was updated." | context / kind line |
/// | Media merge | "{media} was merged into another media." | context / kind line |
/// | Media deletion | "{media} was deleted from the site." | context / kind line |
/// | Submissions | context (the API's own text) | kind line |
///
/// A missing piece never leaves an empty slot: without the actor or the
/// title the raw `context` string stands in, and without that too the
/// kind's own slot-free line does.
pub fn notification_summary(notification: &Notification) -> String {
    // The raw context text, verbatim, for the fallbacks.
    let raw = notification.context.join(" · ");
    let context = match raw.is_empty() {
        true => None,
        false => Some(raw.as_str()),
    };
    let actor = notification
        .actor
        .as_ref()
        .map(|user| user.name.as_str())
        .filter(|name| !name.is_empty());
    let media = notification.media_title.as_deref();

    // One sentence from the actor, or the fallbacks when there is none.
    let from_actor = |sentence: &str| {
        actor
            .map(|actor| format!("{actor} {sentence}"))
            .or_else(|| context.map(str::to_owned))
            .unwrap_or_else(|| format!("Someone {sentence}"))
    };
    // One sentence from the work, or the fallbacks when there is none.
    let from_media = |sentence: &dyn Fn(&str) -> String, bare: &str| {
        media
            .map(sentence)
            .or_else(|| context.map(str::to_owned))
            .unwrap_or_else(|| bare.to_owned())
    };

    match notification.kind {
        NotificationKind::ActivityLike => from_actor("liked your activity."),
        NotificationKind::ActivityReplyLike => from_actor("liked your reply."),
        NotificationKind::ActivityReply => from_actor("replied to your activity."),
        NotificationKind::ActivityMention => from_actor("mentioned you."),
        NotificationKind::ActivityMessage => from_actor("sent you a message."),
        NotificationKind::ActivityReplySubscribed => {
            from_actor("commented in your subscribed activity.")
        }
        NotificationKind::ThreadSubscribed => from_actor("commented in your subscribed thread."),
        NotificationKind::ThreadCommentReply => from_actor("replied to your forum comment."),
        NotificationKind::ThreadCommentMention => from_actor("mentioned you in a thread."),
        NotificationKind::ThreadCommentLike | NotificationKind::ThreadLike => {
            from_actor("liked your forum comment.")
        }
        NotificationKind::Follow => from_actor("started following you."),
        NotificationKind::MediaSubmissionUpdate => from_actor("updated a media submission."),
        NotificationKind::Airing => match (media, notification.episode) {
            (Some(media), Some(episode)) => {
                format!("EP {episode} of {media} aired.")
            }
            (Some(media), None) => format!("New episode of {media} aired."),
            _ => context
                .map(str::to_owned)
                .unwrap_or_else(|| "A new episode aired.".to_owned()),
        },
        NotificationKind::RelatedMediaAddition => from_media(
            &|media| format!("{media} was recently added to the site."),
            "A related work was added.",
        ),
        NotificationKind::MediaDataChange => from_media(
            &|media| format!("{media} was updated."),
            "A media entry was updated.",
        ),
        NotificationKind::MediaMerge => from_media(
            &|media| format!("{media} was merged into another media."),
            "A media entry was merged.",
        ),
        NotificationKind::MediaDeletion => from_media(
            &|media| format!("{media} was deleted from the site."),
            "A media entry was deleted.",
        ),
        // The API carries the staff's or character's own update text in
        // `contexts`; it is the honest line when it came.
        NotificationKind::StaffSubmissionUpdate | NotificationKind::CharacterSubmissionUpdate => {
            context
                .map(str::to_owned)
                .unwrap_or_else(|| "A submission was updated.".to_owned())
        }
        NotificationKind::Unknown => context
            .map(str::to_owned)
            .unwrap_or_else(|| "A notification arrived.".to_owned()),
    }
}

/// The action line of a notification without its actor's name, so a row can
/// show the actor as its heading and the action beneath it without repeating
/// the name. When the summary fell back to context (no actor) the summary
/// stands as it is.
pub fn notification_action(notification: &Notification) -> String {
    let summary = notification_summary(notification);
    let Some(actor) = notification
        .actor
        .as_ref()
        .map(|user| user.name.as_str())
        .filter(|name| !name.is_empty())
    else {
        return summary;
    };
    match summary
        .strip_prefix(actor)
        .and_then(|rest| rest.strip_prefix(' '))
    {
        Some(action) => action.to_owned(),
        None => summary,
    }
}

/// The extra context a notification carries — the liked or replied-to text,
/// a thread comment, or a submission note — when it adds something beyond
/// the one-line summary. Rows show it as a detail line under the action;
/// `None` when the API sent nothing or the summary already is that text.
pub fn notification_context(notification: &Notification) -> Option<String> {
    let raw = notification.context.join(" · ");
    let context = raw.trim();
    if context.is_empty() || context == notification_summary(notification) {
        return None;
    }
    let plain = plain_context(context);
    match plain.is_empty() {
        true => None,
        false => Some(plain),
    }
}

/// Flattens a context preview to plain text: tags dropped, the common HTML
/// entities decoded, and runs of whitespace collapsed so a multi-line post
/// reads as one snippet under the notification's action line.
fn plain_context(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    let decoded = text
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#039;", "'")
        .replace("&nbsp;", " ");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The heading a desktop notification shows for a notification's type.
pub fn notification_heading(kind: NotificationKind) -> &'static str {
    match kind {
        NotificationKind::ActivityMessage => "New Activity Message",
        NotificationKind::ActivityReply => "New Activity Reply",
        NotificationKind::Follow => "New Follower",
        NotificationKind::ActivityMention => "New Activity Mention",
        NotificationKind::ThreadCommentMention => "New Thread Mention",
        NotificationKind::ThreadSubscribed => "New Thread Activity",
        NotificationKind::ThreadCommentReply => "New Thread Reply",
        NotificationKind::Airing => "New Airing",
        NotificationKind::ActivityLike => "New Activity Like",
        NotificationKind::ActivityReplyLike => "New Reply Like",
        NotificationKind::ThreadLike => "New Thread Like",
        NotificationKind::ThreadCommentLike => "New Comment Like",
        NotificationKind::ActivityReplySubscribed => "New Activity Reply",
        NotificationKind::RelatedMediaAddition => "New Related Media",
        NotificationKind::MediaDataChange => "Media Updated",
        NotificationKind::MediaMerge => "Media Merged",
        NotificationKind::MediaDeletion => "Media Deleted",
        NotificationKind::MediaSubmissionUpdate => "Media Submission Updated",
        NotificationKind::StaffSubmissionUpdate => "Staff Submission Updated",
        NotificationKind::CharacterSubmissionUpdate => "Character Submission Updated",
        NotificationKind::Unknown => "New Notification",
    }
}

/// How often the signed-in feed is polled while the app runs. One request
/// every minute keeps the badge and desktop popups timely while staying
/// inside the client's per-minute throttle budget; the panel can always
/// force a sooner refresh itself.
pub const NOTIFICATION_POLL: Duration = Duration::from_secs(60);

/// The most notifications one poll may hand the app layer as popups. A
/// burst longer than this — a return from a long offline stretch — pops
/// the newest few and leaves the rest to the unread badge and the panel.
pub const POPUP_CAP: usize = 3;

/// How many recently seen notification ids the seen-set keeps. A page
/// holds [`PAGE`] items, so a hundred covers a few refreshes with room.
const KNOWN_LIMIT: usize = 100;

/// The `app_state.kv` key the notification preferences persist under,
/// next to the other `app_state` records.
const PREFS_KEY: &str = "notifications.prefs";

/// The notification preferences, persisted next to the other `app_state`
/// records. The poll loop itself always runs — it keeps the feed and the
/// unread badge fresh — so this gates only the desktop-popup event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotificationPrefs {
    /// Whether new notifications are handed to the app layer as desktop
    /// popups. Default on: the feature exists to be seen.
    pub desktop_popups: bool,
}

impl Default for NotificationPrefs {
    fn default() -> Self {
        Self {
            desktop_popups: true,
        }
    }
}

impl NotificationPrefs {
    fn to_json(self) -> serde_json::Value {
        serde_json::json!({
            "version": 1,
            "desktopPopups": self.desktop_popups,
        })
    }

    /// Reads a persisted configuration back. Unknown or malformed parts
    /// fall back to the default, so an older or hand-edited saved shape
    /// never wedges the preference.
    fn from_json(value: &serde_json::Value) -> Self {
        let mut prefs = Self::default();
        if let Some(desktop_popups) = value
            .get("desktopPopups")
            .and_then(serde_json::Value::as_bool)
        {
            prefs.desktop_popups = desktop_popups;
        }
        prefs
    }
}

/// What the notifications store tells its subscribers.
///
/// The items are the API's own notification objects, sent as they came —
/// the consumer builds the popup line with [`notification_summary`] and
/// picks the face (cover, avatar, kind icon) from the same fields the
/// panel's rows use.
#[derive(Clone, Debug, PartialEq)]
pub enum NotificationsEvent {
    /// The notifications that arrived since the last successful feed
    /// load, newest first, at most [`POPUP_CAP`] of them. Emitted only
    /// while [`NotificationPrefs::desktop_popups`] is on.
    NewItems { items: Vec<Notification> },
}

/// How many notifications one refresh asks for. The panel is a summary, not
/// the archive.
const PAGE: Page = Page {
    page: 1,
    per_page: 30,
};

/// Load lifecycle of the feed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeedState {
    /// A load is under way — or none ever started because nobody signed in.
    Loading,
    /// The feed is loaded.
    Ready,
    /// The last load failed for this reason; earlier data stays available.
    Failed(String),
}

/// The signed-in viewer's recent notifications.
pub struct Notifications {
    io: Io,
    db: Database,
    api: Arc<AniList>,
    session: Entity<Session>,
    state: FeedState,
    items: Vec<Notification>,
    /// Whether the panel has been opened since the last sign-in or restore,
    /// so the unread dot rests until something new turns up.
    seen: bool,
    /// The desktop-popup preference, loaded from storage at start-up.
    prefs: NotificationPrefs,
    /// The shared seen-set: every notification id this app run has already
    /// presented — as a popup, in a baseline, or read in the panel. An id
    /// pops exactly once, and never again once the user has read it.
    known: HashSet<u64>,
    /// The ids of `known` in the order they were seen, so a pruning pass
    /// can retire the oldest beyond [`KNOWN_LIMIT`].
    known_order: VecDeque<u64>,
    /// Whether a successful load has run since the last sign-in; the first
    /// one after it is the silent baseline.
    baseline: bool,
    /// Bumped on every load and clear so a late reply never applies.
    generation: u64,
    /// The feed load; replacing it cancels the previous one.
    task: Option<Task<()>>,
}

impl EventEmitter<NotificationsEvent> for Notifications {}

struct Installed(Entity<Notifications>);

impl Global for Installed {}

impl Notifications {
    /// The notifications store of the running app, built on first use.
    ///
    /// Building it also starts the two background loops the feed needs:
    /// the preference read from storage, and the poll that asks for a
    /// refresh every [`NOTIFICATION_POLL`] until the entity is gone.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(installed) = cx.try_global::<Installed>() {
            return installed.0.clone();
        }
        let (io, db, api, session, network) = {
            let app = AniListApp::global(cx);
            (
                app.io.clone(),
                app.db.clone(),
                app.api.clone(),
                app.session.clone(),
                app.network.clone(),
            )
        };
        let entity = cx.new(|cx| {
            let mut this = Self {
                io: io.clone(),
                db,
                api,
                session: session.clone(),
                state: FeedState::Loading,
                items: Vec::new(),
                seen: false,
                prefs: NotificationPrefs::default(),
                known: HashSet::new(),
                known_order: VecDeque::new(),
                baseline: false,
                generation: 0,
                task: None,
            };
            cx.subscribe(
                &session,
                |this: &mut Self, _, event: &SessionEvent, cx| match event {
                    SessionEvent::SignedIn => this.load(cx),
                    SessionEvent::SignedOut
                    | SessionEvent::AuthFailed { .. }
                    | SessionEvent::Expired => this.clear(cx),
                    SessionEvent::ExpiringSoon { .. } | SessionEvent::RestoreFailed { .. } => {}
                },
            )
            .detach();
            cx.subscribe(&network, |this, _, _: &Reconnected, cx| {
                if matches!(this.state, FeedState::Failed(_)) {
                    this.load(cx);
                }
            })
            .detach();
            // The popup preference, read off the blocking pool like the
            // tracker's configuration. A stored shape that parses at all
            // wins; anything else keeps the default.
            let prefs_db = this.db.clone();
            let load = io.spawn_blocking(move || prefs_db.state().kv_get(PREFS_KEY));
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(text))) = load.await
                    && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
                {
                    let prefs = NotificationPrefs::from_json(&value);
                    this.update(cx, |this, cx| this.set_prefs(prefs, cx)).ok();
                }
            })
            .detach();

            // The poll loop: one refresh attempt every [`NOTIFICATION_POLL`],
            // delayed through the io runtime so the wait is real time even on
            // a test executor. Signed out the tick is a no-op — the session's
            // own events load and tear the feed down — and the loop dies with
            // the entity.
            let poll_io = io.clone();
            cx.spawn(async move |this, cx| {
                loop {
                    let _ = poll_io.sleep(NOTIFICATION_POLL).await;
                    if this.update(cx, |this, cx| this.poll(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            // A store built against an already signed-in session loads at once.
            if session.read(cx).viewer().is_some() {
                this.load(cx);
            }
            this
        });
        cx.set_global(Installed(entity.clone()));
        entity
    }

    // -------------------------------------------------------------- status

    pub fn state(&self) -> &FeedState {
        &self.state
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.state, FeedState::Loading)
    }

    /// Why the last load failed, if it did.
    pub fn error(&self) -> Option<&str> {
        match &self.state {
            FeedState::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// The loaded notifications, newest first.
    pub fn items(&self) -> &[Notification] {
        &self.items
    }

    /// The viewer's unread count, straight from the session.
    pub fn unread(&self, cx: &App) -> u32 {
        self.session
            .read(cx)
            .viewer()
            .and_then(|viewer| viewer.user.unread_notification_count)
            .unwrap_or(0)
    }

    /// Whether the unread dot should show: unread items exist and the panel
    /// has not been opened since the last sign-in or restore.
    pub fn unread_dot(&self, cx: &App) -> bool {
        !self.seen && self.unread(cx) > 0
    }

    /// The desktop-popup preference in force.
    pub fn prefs(&self) -> NotificationPrefs {
        self.prefs
    }

    /// Replaces the preference and persists it. The poll loop always runs
    /// either way; only the [`NotificationsEvent::NewItems`] emission
    /// follows the toggle, so turning popups off never costs a feed a
    /// refresh.
    pub fn set_prefs(&mut self, prefs: NotificationPrefs, cx: &mut Context<Self>) {
        if self.prefs == prefs {
            return;
        }
        self.prefs = prefs;
        cx.notify();

        let db = self.db.clone();
        let body = self.prefs.to_json().to_string();
        // Dropping the handle detaches the write; a failure is logged inside.
        drop(self.io.spawn_blocking(move || {
            if let Err(error) = db.state().kv_set(PREFS_KEY, &body) {
                log::warn!(%error, "persisting the notification preferences failed");
            }
        }));
    }

    /// Notes the panel was opened, so the dot rests until new unread arrive.
    /// The ids the panel showed are pinned into the shared seen-set as well,
    /// so a poll can never fire a popup for what the user has read.
    pub fn mark_seen(&mut self, cx: &mut Context<Self>) {
        for item in &self.items {
            if self.known.insert(item.id) {
                self.known_order.push_back(item.id);
            }
        }
        self.prune_known();
        if !self.seen {
            self.seen = true;
            cx.notify();
        }
    }

    // ---------------------------------------------------------------- poll

    /// One poll tick: signed out there is nothing to poll — the session's
    /// own events load and tear the feed down, so the loop simply idles
    /// until the next sign-in. Signed in, the feed refreshes through
    /// [`Self::refresh`], the very path the panel's opening uses, so
    /// detection, the badge and the panel share one load and one seen-set.
    /// A refresh under way makes the tick a no-op; the next one makes it up.
    fn poll(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.session.read(cx).state(), SessionState::SignedIn(_)) {
            return;
        }
        // The badge reads the viewer's `unreadNotificationCount`, which only
        // the Viewer query refreshes — ask for one alongside the feed, so a
        // minute-old badge never outlives a poll.
        self.session
            .update(cx, |session, cx| session.refresh_viewer(cx));
        self.refresh(cx);
    }

    /// Drives one poll tick immediately (testkit-only). The production loop
    /// awaits [`NOTIFICATION_POLL`] between ticks; a headless fixture calls
    /// this to run the very same handler on demand.
    #[cfg(feature = "testkit")]
    pub fn poll_now(&mut self, cx: &mut Context<Self>) {
        self.poll(cx);
    }

    // ---------------------------------------------------------------- load

    /// Loads the signed-in viewer's notifications. Without a viewer the feed
    /// stays `Loading` and waits for the session's `SignedIn` event.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.state = FeedState::Loading;
        cx.notify();
        if self.session.read(cx).viewer().is_none() {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        let api = self.api.clone();
        let prefetched = self.session.read(cx).take_prefetched_notifications();
        self.task = Some(self.io.load(
            async move {
                Ok::<Result<Paged<Vec<Notification>>, ApiError>, anyhow::Error>(match prefetched {
                    Some(page) => Ok(page),
                    None => api.notifications(PAGE).await,
                })
            },
            move |this, result, cx| this.apply_load(generation, result, cx),
            cx,
        ));
    }

    /// Reads afresh whatever the feed's state: a failed load retries, a
    /// loaded one refetches, a loading one is a no-op. This is what opening
    /// the panel asks for.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        match self.state {
            FeedState::Loading => {}
            FeedState::Ready | FeedState::Failed(_) => self.load(cx),
        }
    }

    /// Sign-out teardown: cancels the in-flight load and drops the data.
    /// The seen-set survives — it belongs to the app run, not the session,
    /// so a re-sign-in never re-fires what the user already read — but the
    /// baseline does not: the first load of the new session is silent,
    /// whatever arrived while signed out.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.generation += 1; // every in-flight reply is stale from now on
        self.task = None;
        self.items = Vec::new();
        self.seen = false;
        self.baseline = false;
        self.state = FeedState::Loading;
        cx.notify();
    }

    fn apply_load(
        &mut self,
        generation: u64,
        result: anyhow::Result<Result<Paged<Vec<Notification>>, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        // A superseded load (a newer one started, or the session signed out)
        // is stale; drop it without touching state.
        if generation != self.generation {
            return;
        }
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(page) => {
                // Diff first: the ids of this load join the seen-set inside
                // `arrivals`, so a load never counts as its own news.
                let fresh = self.arrivals(&page.items);
                self.items = page.items;
                self.state = FeedState::Ready;
                Network::reached(cx);
                if fresh.is_empty() {
                    return;
                }
                if self.prefs.desktop_popups {
                    // At most [`POPUP_CAP`] popups per poll, newest first;
                    // the rest of a burst stays in the panel and the badge.
                    cx.emit(NotificationsEvent::NewItems {
                        items: fresh.into_iter().take(POPUP_CAP).collect(),
                    });
                } else {
                    log::debug!("new notifications arrived with popups off");
                }
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                self.state = FeedState::Failed(reason);
            }
        }
        cx.notify();
    }

    /// The items of one successful load that are new since the last one:
    /// the ids the seen-set has never held. The first successful load after
    /// a sign-in is the baseline and answers nothing — its ids are recorded,
    /// so a poll can only ever surface ids that appeared after it.
    fn arrivals(&mut self, items: &[Notification]) -> Vec<Notification> {
        let fresh = match self.baseline {
            true => items
                .iter()
                .filter(|item| !self.known.contains(&item.id))
                .cloned()
                .collect(),
            false => Vec::new(),
        };
        self.baseline = true;
        for item in items {
            if self.known.insert(item.id) {
                self.known_order.push_back(item.id);
            }
        }
        self.prune_known();
        fresh
    }

    /// Retires the oldest seen ids beyond [`KNOWN_LIMIT`], so the seen-set
    /// stays a "recently seen" guard rather than an ever-growing archive.
    fn prune_known(&mut self) {
        while self.known.len() > KNOWN_LIMIT {
            let Some(oldest) = self.known_order.pop_front() else {
                break;
            };
            self.known.remove(&oldest);
        }
    }
}
