//! The persisted start-page preference: the page a signed-in session opens
//! on. Home is the default; the tracker's pattern carries the persistence —
//! one kv row loaded in the background at `init` and rewritten on change,
//! with an unknown saved value reading as Home.

use gpui::{App, Context, Entity};
use storage::Database;
use tracing as log;

use crate::AniListApp;
use crate::io::Io;

/// The page a signed-in session opens on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartPage {
    /// The signed-in dashboard.
    #[default]
    Home,
    /// The anime library's current list.
    AnimeLibrary,
    /// The manga library's current list.
    MangaLibrary,
    /// The search page.
    Search,
}

impl StartPage {
    /// Every value, in the order the Settings picker lists them.
    pub const ALL: [StartPage; 4] = [
        StartPage::Home,
        StartPage::AnimeLibrary,
        StartPage::MangaLibrary,
        StartPage::Search,
    ];

    /// The words the picker shows.
    pub fn label(self) -> &'static str {
        match self {
            StartPage::Home => "Home",
            StartPage::AnimeLibrary => "Anime library",
            StartPage::MangaLibrary => "Manga library",
            StartPage::Search => "Search",
        }
    }

    /// The token the value persists as.
    fn token(self) -> &'static str {
        match self {
            StartPage::Home => "home",
            StartPage::AnimeLibrary => "anime",
            StartPage::MangaLibrary => "manga",
            StartPage::Search => "search",
        }
    }

    /// The saved token's value. Anything absent or unknown — a value an
    /// older build wrote, a hand-edited row — reads as Home.
    fn parse(text: Option<&str>) -> Self {
        match text {
            Some("anime") => StartPage::AnimeLibrary,
            Some("manga") => StartPage::MangaLibrary,
            Some("search") => StartPage::Search,
            _ => StartPage::Home,
        }
    }
}

/// The kv row the value persists under.
const KEY: &str = "app.start_page";

/// The start-page preference store: the value in force plus the write to
/// its kv row.
pub struct StartPageStore {
    io: Io,
    db: Database,
    page: StartPage,
}

impl StartPageStore {
    /// Builds the store over the default value and loads the saved one in
    /// the background. Built once by `state::init`, so a start-up landing
    /// on the saved page reads a warm value.
    pub(crate) fn new(io: Io, db: Database, cx: &mut Context<Self>) -> Self {
        let load = io.spawn_blocking({
            let db = db.clone();
            move || db.state().kv_get(KEY)
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(text)) = load.await {
                let page = StartPage::parse(text.as_deref());
                this.update(cx, |this, cx| this.loaded(page, cx)).ok();
            }
        })
        .detach();

        Self {
            io,
            db,
            page: StartPage::default(),
        }
    }

    /// The store of the running app.
    pub fn global(cx: &App) -> Entity<Self> {
        AniListApp::global(cx).start_page.clone()
    }

    /// The preference in force.
    pub fn page(&self) -> StartPage {
        self.page
    }

    /// Applies the loaded value without a write.
    fn loaded(&mut self, page: StartPage, cx: &mut Context<Self>) {
        if page == self.page {
            return;
        }
        self.page = page;
        cx.notify();
    }

    /// Sets the preference and persists it. A write failure keeps the value
    /// in force for this run and is logged; the next run reads the last
    /// row that landed.
    pub fn set(&mut self, page: StartPage, cx: &mut Context<Self>) {
        if page == self.page {
            return;
        }
        self.page = page;
        cx.notify();

        let db = self.db.clone();
        let body = page.token().to_owned();
        // Dropping the handle detaches the write; a failure is logged inside.
        drop(self.io.spawn_blocking(move || {
            if let Err(error) = db.state().kv_set(KEY, &body) {
                log::warn!(%error, "persisting the start page failed");
            }
        }));
    }
}
