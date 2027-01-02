pub(crate) mod activity_row;
pub(crate) mod airing;
pub(crate) mod appearance;
pub(crate) mod context_menu;
pub(crate) mod date;
pub(crate) mod entry_editor;
pub(crate) mod font_file;
pub(crate) mod header;
pub(crate) mod markdown;
pub(crate) mod media_card;
pub(crate) mod search;
pub(crate) mod status;

use gpui::prelude::*;
use gpui::{AnyElement, Pixels};
use router::Destination;
use ui::{Artwork, Avatar};

pub(crate) use header::PageHeader;

/// What a feed row draws in its leading slot: the work's cover where the
/// row is about one, the actor's avatar where it is about a person, and the
/// kind's icon otherwise — exactly in that order. The cover goes through
/// the app's artwork machinery (rounded); the avatar is round.
pub(crate) enum RowFace {
    /// A media cover, drawn rounded at the row size.
    Cover(AnyElement),
    /// An actor's avatar, drawn round at the row size.
    Avatar(AnyElement),
    /// The kind's icon path, which the row draws itself.
    Icon(&'static str),
}

/// Builds a row's leading face: `cover` wins over `avatar`, and an empty
/// string counts as absent for both, so a wire `null` or a blank URL falls
/// through the chain to the icon.
pub(crate) fn row_face(
    cover: Option<String>,
    avatar: Option<String>,
    icon: &'static str,
    size: Pixels,
) -> RowFace {
    let present = |url: Option<String>| url.filter(|url| !url.is_empty());
    match present(cover) {
        Some(cover) => RowFace::Cover(
            Artwork::new(Some(cover))
                .size(size)
                .flex_none()
                .into_any_element(),
        ),
        None => match present(avatar) {
            Some(avatar) => RowFace::Avatar(
                Avatar::new(Some(avatar))
                    .size(size)
                    .flex_none()
                    .into_any_element(),
            ),
            None => RowFace::Icon(icon),
        },
    }
}

/// The title a page shows for `destination`, or the page's own name where it has one of its
/// own. A drill-in's name is its own, so the placeholder shows the id or profile name it was
/// opened for.
pub(crate) fn destination_title(destination: &Destination) -> gpui::SharedString {
    match destination {
        Destination::Home => "Home".into(),
        Destination::Discover(kind) => match kind {
            router::MediaKind::Anime => "Anime".into(),
            router::MediaKind::Manga => "Manga".into(),
        },
        Destination::Search => "Search".into(),
        // A media page is opened for a specific work, whose own name the page carries.
        Destination::Media(_, id) => id.clone(),
        Destination::Review(_, _) => "Review".into(),
        // The people pages name their kind in the title bar; the loaded name
        // is the page's own heading, so the bar stays stable before a load.
        Destination::Character(_) => "Character".into(),
        Destination::Staff(_) => "Staff".into(),
        Destination::Profile(name) if name == "me" => "Profile".into(),
        Destination::Profile(name) => name.clone(),
        Destination::Library(kind, _) | Destination::LibraryCustom(kind, _) => match kind {
            router::MediaKind::Anime => "Anime".into(),
            router::MediaKind::Manga => "Manga".into(),
        },
        Destination::Progress(kind) => match kind {
            router::MediaKind::Anime => "Anime Progress".into(),
            router::MediaKind::Manga => "Manga Progress".into(),
        },
        Destination::Activity => "Activity".into(),
        Destination::Notifications => "Notifications".into(),
        Destination::Settings(page) => page.name().into(),
        // The gate and the fullscreen player are chrome without a page of
        // their own under them, so both answer with the app's name.
        Destination::SignIn | Destination::Fullscreen => ui::APP_NAME.into(),
        Destination::Showcase => "Design System Showcase".into(),
    }
}
