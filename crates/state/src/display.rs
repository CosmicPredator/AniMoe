//! Display helpers that read the signed-in viewer's preferences: the title
//! language the media titles follow.

use anilist::model::media::MediaTitle;
use anilist::model::user::UserTitleLanguage;
use gpui::App;

use crate::session::Session;

/// The title to show for a media title struct, honouring the account's
/// chosen title language: the chosen field first (a stylised variant reads
/// its base field, since the query selects the plain three), then the API's
/// own `userPreferred`, then romaji, english and native in the wire's
/// order. Without a preference this is `userPreferred`, exactly as the
/// model's own `Media::display_title` does.
///
/// The cached collection's titles carry whatever the server chose when it
/// was loaded; they refresh on the next library reload, because AniList's
/// `userPreferred` follows the saved option server-side.
pub fn display_title(title: &MediaTitle, language: Option<UserTitleLanguage>) -> Option<String> {
    let mut candidates: Vec<Option<&String>> = Vec::with_capacity(4);
    match language {
        Some(UserTitleLanguage::Romaji | UserTitleLanguage::RomajiStylised) => {
            candidates.push(title.romaji.as_ref());
        }
        Some(UserTitleLanguage::English | UserTitleLanguage::EnglishStylised) => {
            candidates.push(title.english.as_ref());
        }
        Some(UserTitleLanguage::Native | UserTitleLanguage::NativeStylised) => {
            candidates.push(title.native.as_ref());
        }
        Some(UserTitleLanguage::Unknown) | None => {}
    }
    candidates.push(title.user_preferred.as_ref());
    candidates.push(title.romaji.as_ref());
    candidates.push(title.english.as_ref());
    candidates.push(title.native.as_ref());
    candidates.into_iter().flatten().next().cloned()
}

/// The account's chosen title language, straight from the signed-in viewer;
/// `None` where there is no viewer or no stored preference.
pub fn title_language(cx: &App) -> Option<UserTitleLanguage> {
    Session::global(cx)
        .read(cx)
        .viewer()
        .and_then(|viewer| viewer.options.title_language)
}
