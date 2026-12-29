//! Startup destination resolution.

use gpui::App;
use router::{Destination, LibraryTab, MediaKind};
use state::{Session, SessionState, StartPage, StartPageStore};

/// The destination a start-page preference names.
fn destination_of(page: StartPage) -> Destination {
    match page {
        StartPage::Home => Destination::Home,
        StartPage::AnimeLibrary => Destination::Library(MediaKind::Anime, LibraryTab::Current),
        StartPage::MangaLibrary => Destination::Library(MediaKind::Manga, LibraryTab::Current),
        StartPage::Search => Destination::Search,
    }
}

/// Where the window opens: the saved start page for a signed-in account (Home
/// until one was saved, or when the saved value is unknown), the sign-in gate
/// otherwise. The restore is asynchronous in the real app, so a cold start
/// always reads [`SessionState::Restoring`] here and lands on the gate; the
/// [`SessionState::SignedIn`] arm exists for a synchronous session, the test
/// fixtures and the sign-in landing.
pub fn start_destination(cx: &App) -> Destination {
    match Session::global(cx).read(cx).state() {
        SessionState::SignedIn(_) => destination_of(StartPageStore::global(cx).read(cx).page()),
        _ => Destination::SignIn,
    }
}
