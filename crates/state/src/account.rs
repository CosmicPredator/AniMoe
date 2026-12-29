//! The account options save: the AniList settings the Accounts pane writes
//! through `UpdateUser`, with the library save's discipline — optimistic
//! local apply, revert on failure, and an event the pane turns into a toast.
//!
//! The patch carries only the options that changed, so the mutation's
//! variables hold just those (verified against docs.anilist.co: `UpdateUser`
//! takes the options as flat arguments). A save that lands rewrites the
//! signed-in viewer's options in place, so every reader of the score format
//! or the title language sees the new preference at once.

use std::sync::Arc;

use anilist::error::ApiError;
use anilist::model::user::UserOptionsPatch;
use anilist::{AniList, UserOps};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};

use crate::AniListApp;
use crate::io::Io;
use crate::network::Network;
use crate::session::Session;

/// What an options save concluded; the pane answers with a toast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountEvent {
    /// The mutation landed and the local options match it.
    Saved,
    /// The mutation failed; the local options were put back.
    SaveFailed { reason: String },
}

/// The options as they were before the save in flight, for the revert.
#[derive(Clone, Debug, PartialEq)]
struct SavedOptions {
    title_language: Option<anilist::model::user::UserTitleLanguage>,
    display_adult_content: Option<bool>,
    airing_notifications: Option<bool>,
    score_format: Option<anilist::model::user::ScoreFormat>,
    timezone: Option<String>,
}

impl SavedOptions {
    fn take(viewer: &anilist::model::user::Viewer) -> Self {
        Self {
            title_language: viewer.options.title_language,
            display_adult_content: viewer.options.display_adult_content,
            airing_notifications: viewer.options.airing_notifications,
            score_format: viewer.options.score_format,
            timezone: viewer.options.timezone.clone(),
        }
    }

    fn restore(self, viewer: &mut anilist::model::user::Viewer) {
        viewer.options.title_language = self.title_language;
        viewer.options.display_adult_content = self.display_adult_content;
        viewer.options.airing_notifications = self.airing_notifications;
        viewer.options.score_format = self.score_format;
        viewer.options.timezone = self.timezone;
    }
}

/// The account options store, built on first use into a [`Global`].
pub struct AccountSettings {
    io: Io,
    api: Arc<AniList>,
    session: Entity<Session>,
    /// The options as they were before the save in flight, for the revert.
    before: Option<SavedOptions>,
    /// Bumped on every save so a late reply never applies.
    generation: u64,
    /// The save; replacing it cancels the previous one.
    task: Option<Task<()>>,
}

struct Installed(Entity<AccountSettings>);

impl Global for Installed {}

impl EventEmitter<AccountEvent> for AccountSettings {}

impl AccountSettings {
    /// The account options store of the running app, built on first use.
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
            before: None,
            generation: 0,
            task: None,
        });
        cx.set_global(Installed(entity.clone()));
        entity
    }

    /// Whether a save is under way.
    pub fn is_saving(&self) -> bool {
        self.task.is_some()
    }

    /// Saves `patch`: applies it to the signed-in viewer at once, runs the
    /// `UpdateUser` mutation, and reverts on failure. A no-op signed out.
    pub fn save(&mut self, patch: UserOptionsPatch, cx: &mut Context<Self>) {
        let Some(viewer) = self.session.read(cx).viewer() else {
            return;
        };
        let before = SavedOptions::take(viewer);
        self.task = None;
        self.generation += 1;
        let generation = self.generation;
        self.before = Some(before);
        // Optimistic apply: the local options hold the new values while the
        // mutation is on its way, so the panes and the library render them
        // without waiting on the network.
        self.session.update(cx, |session, cx| {
            session.update_viewer(
                |viewer| {
                    if let Some(language) = patch.title_language {
                        viewer.options.title_language = Some(language);
                    }
                    if let Some(adult) = patch.display_adult_content {
                        viewer.options.display_adult_content = Some(adult);
                    }
                    if let Some(airing) = patch.airing_notifications {
                        viewer.options.airing_notifications = Some(airing);
                    }
                    if let Some(format) = patch.score_format {
                        viewer.options.score_format = Some(format);
                    }
                    if let Some(timezone) = patch.timezone.clone() {
                        viewer.options.timezone = Some(timezone);
                    }
                },
                cx,
            );
        });
        let api = self.api.clone();
        let patch = patch.clone();
        self.task =
            Some(self.io.load(
                async move {
                    Ok::<Result<(), ApiError>, anyhow::Error>(api.update_options(&patch).await)
                },
                move |this, result, cx| this.apply_save(generation, result, cx),
                cx,
            ));
    }

    fn apply_save(
        &mut self,
        generation: u64,
        result: anyhow::Result<Result<(), ApiError>>,
        cx: &mut Context<Self>,
    ) {
        self.task = None;
        // A superseded save (a newer one started) leaves its revert behind;
        // the newer save owns the options now.
        if generation != self.generation {
            return;
        }
        let outcome = result.unwrap_or_else(|error| Err(ApiError::Parse(format!("{error:#}"))));
        let before = self.before.take();
        match outcome {
            Ok(()) => {
                Network::reached(cx);
                cx.emit(AccountEvent::Saved);
            }
            Err(error) => {
                let reason = crate::blamed(&error, cx);
                // Revert: the local options go back exactly as they were.
                if let Some(before) = before {
                    self.session.update(cx, |session, cx| {
                        session.update_viewer(|viewer| before.restore(viewer), cx);
                    });
                }
                cx.emit(AccountEvent::SaveFailed { reason });
            }
        }
        cx.notify();
    }
}
