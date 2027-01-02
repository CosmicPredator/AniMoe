//! The startup prefetch hand-off: the one combined AniList request made while
//! restoring a session, split into the slots each store consumes once.
//!
//! `Session` installs the bundle before emitting `SignedIn`; each store takes
//! its own slot on first load. A slot the combined response did not carry
//! (partial GraphQL data or an error on that field) stays absent and the
//! store falls back to its individual query, so batching never makes a store
//! less reliable than loading alone.

use std::sync::{Arc, Mutex};

use anilist::StartupBundle;
use anilist::model::activity::Activity;
use anilist::model::list::MediaListCollection;
use anilist::model::media::{Media, MediaKind};
use anilist::model::notify::Notification;
use anilist::model::paging::Paged;

#[derive(Clone, Default)]
pub(crate) struct StartupPrefetch {
    slots: Arc<Mutex<Option<Slots>>>,
}

#[derive(Default)]
struct Slots {
    anime: Option<MediaListCollection>,
    manga: Option<MediaListCollection>,
    trending_anime: Option<Vec<Media>>,
    trending_manga: Option<Vec<Media>>,
    notifications: Option<Paged<Vec<Notification>>>,
    activity: Option<Paged<Vec<Activity>>>,
}

impl StartupPrefetch {
    /// Stores a fresh startup bundle, replacing anything left from a previous
    /// session.
    pub(crate) fn install(&self, bundle: StartupBundle) {
        let StartupBundle {
            anime,
            manga,
            trending_anime,
            trending_manga,
            notifications,
            activity,
            ..
        } = bundle;
        if let Ok(mut slots) = self.slots.lock() {
            *slots = Some(Slots {
                anime,
                manga,
                trending_anime,
                trending_manga,
                notifications,
                activity,
            });
        }
    }

    /// Drops any unconsumed prefetched data on sign-out or a failed restore.
    pub(crate) fn clear(&self) {
        if let Ok(mut slots) = self.slots.lock() {
            *slots = None;
        }
    }

    pub(crate) fn take_collection(&self, kind: MediaKind) -> Option<MediaListCollection> {
        let mut guard = self.slots.lock().ok()?;
        let slots = guard.as_mut()?;
        match kind {
            MediaKind::Anime => slots.anime.take(),
            MediaKind::Manga => slots.manga.take(),
        }
    }

    pub(crate) fn take_notifications(&self) -> Option<Paged<Vec<Notification>>> {
        let mut guard = self.slots.lock().ok()?;
        guard.as_mut()?.notifications.take()
    }

    pub(crate) fn take_activity(&self) -> Option<Paged<Vec<Activity>>> {
        let mut guard = self.slots.lock().ok()?;
        guard.as_mut()?.activity.take()
    }

    /// Takes both trending kinds together: the shelf interleaves them, so a
    /// bundle carrying only one kind falls back to both individual queries.
    pub(crate) fn take_trending(&self) -> Option<(Vec<Media>, Vec<Media>)> {
        let mut guard = self.slots.lock().ok()?;
        let slots = guard.as_mut()?;
        if slots.trending_anime.is_none() || slots.trending_manga.is_none() {
            return None;
        }
        Some((slots.trending_anime.take()?, slots.trending_manga.take()?))
    }
}
