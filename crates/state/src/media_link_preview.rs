//! Compact previews for AniList media links in user markdown.
//!
//! A markdown document can link to anime or manga (`anilist.co/anime/9253/…`)
//! anywhere user text is rendered. The renderer upgrades those links into
//! small cards, which need a title, cover, format and length. This store is
//! the cache behind those cards, keyed by `(kind, id)`: the first ask for a
//! set of keys queues them in one `MediaPreviews` batch, results stay in
//! memory for the session, and missing or failed ids are remembered as failed
//! so the renderer can degrade them to plain links without retrying forever.

use std::collections::HashMap;
use std::sync::Arc;

use anilist::error::ApiError;
use anilist::model::ids::MediaId;
use anilist::model::media::{Media, MediaFormat, MediaKind, MediaStatus};
use anilist::{AniList, MediaOps};
use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use tracing as log;

use crate::AniListApp;
use crate::io::Io;
use crate::network::Network;

/// The API's `Page.perPage` ceiling: how many ids one preview request takes.
const PREVIEW_BATCH: usize = 50;

/// What a media-link card shows, resolved from the preview selection.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaPreview {
    pub kind: MediaKind,
    pub id: MediaId,
    /// The display title (`userPreferred` → romaji → english), empty when
    /// the API returned no title at all.
    pub title: String,
    pub cover: Option<String>,
    pub format: MediaFormat,
    pub status: MediaStatus,
    pub episodes: Option<u32>,
    pub chapters: Option<u32>,
}

impl MediaPreview {
    fn of(media: &Media) -> Self {
        Self {
            kind: media.kind,
            id: media.id,
            title: media.display_title().unwrap_or_default().to_owned(),
            cover: media
                .cover_image
                .medium
                .clone()
                .filter(|url| !url.is_empty()),
            format: media.format,
            status: media.status,
            episodes: media.episodes,
            chapters: media.chapters,
        }
    }
}

/// The state of one `(kind, id)` preview lookup.
#[derive(Clone, Debug, PartialEq)]
pub enum MediaPreviewStatus {
    /// Queued or requested; the card shows its skeleton shape.
    Loading,
    /// Resolved; the card shows the preview.
    Ready(MediaPreview),
    /// The request failed or the API did not return this id; the renderer
    /// degrades the link to a plain link.
    Failed,
}

/// The session cache of media-link previews, shared by every markdown
/// document. Built into a [`Global`] on first use like the other public
/// stores.
pub struct MediaLinkPreview {
    io: Io,
    api: Arc<AniList>,
    slots: HashMap<(MediaKind, MediaId), MediaPreviewStatus>,
    /// Keys not yet sent: a batch queued while another request is in flight
    /// waits for the next pump so each document still travels in one call.
    pending: Vec<(MediaKind, MediaId)>,
    task: Option<Task<()>>,
}

struct Installed(Entity<MediaLinkPreview>);

impl Global for Installed {}

impl MediaLinkPreview {
    /// The preview store of the running app, built on first use.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(installed) = cx.try_global::<Installed>() {
            return installed.0.clone();
        }
        let (io, api) = {
            let app = AniListApp::global(cx);
            (app.io.clone(), app.api.clone())
        };
        let entity = cx.new(|_| Self {
            io,
            api,
            slots: HashMap::new(),
            pending: Vec::new(),
            task: None,
        });
        cx.set_global(Installed(entity.clone()));
        entity
    }

    /// The cached lookup for `(kind, id)`, if one was ever requested. `None`
    /// means nobody asked for it yet.
    pub fn preview(&self, kind: MediaKind, id: MediaId) -> Option<MediaPreviewStatus> {
        self.slots.get(&(kind, id)).cloned()
    }

    /// Ensures previews for `keys` are requested or already known. Unknown
    /// keys are marked loading immediately and queued together; known keys
    /// (loading, ready or failed) are skipped, so repeated calls from a
    /// render loop never re-request anything.
    pub fn ensure(&mut self, keys: &[(MediaKind, MediaId)], cx: &mut Context<Self>) {
        let mut queued = false;
        for &(kind, id) in keys {
            let key = (kind, id);
            if let std::collections::hash_map::Entry::Vacant(slot) = self.slots.entry(key) {
                slot.insert(MediaPreviewStatus::Loading);
                self.pending.push(key);
                queued = true;
            }
        }
        if queued {
            self.pump(cx);
        }
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() || self.pending.is_empty() {
            return;
        }
        let take = self.pending.len().min(PREVIEW_BATCH);
        let batch: Vec<(MediaKind, MediaId)> = self.pending.drain(..take).collect();
        let mut ids: Vec<MediaId> = Vec::new();
        for &(_, id) in &batch {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let api = self.api.clone();
        self.task = Some(self.io.load(
            async move {
                Ok::<Result<Vec<Media>, ApiError>, anyhow::Error>(api.media_previews(&ids).await)
            },
            move |this, result, cx| this.apply(batch, result, cx),
            cx,
        ));
    }

    fn apply(
        &mut self,
        batch: Vec<(MediaKind, MediaId)>,
        result: anyhow::Result<Result<Vec<Media>, ApiError>>,
        cx: &mut Context<Self>,
    ) {
        self.task = None;
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        match outcome {
            Ok(media) => {
                Network::reached(cx);
                for (kind, id) in batch {
                    let status = media
                        .iter()
                        .find(|item| item.id == id && item.kind == kind)
                        .map(|item| MediaPreviewStatus::Ready(MediaPreview::of(item)))
                        .unwrap_or(MediaPreviewStatus::Failed);
                    self.slots.insert((kind, id), status);
                }
            }
            Err(error) => {
                crate::noted(&error, cx);
                log::debug!(reason = %error, "media link previews failed");
                for key in batch {
                    self.slots.insert(key, MediaPreviewStatus::Failed);
                }
            }
        }
        self.pump(cx);
        cx.notify();
    }
}
