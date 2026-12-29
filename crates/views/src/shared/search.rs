//! The search field every page that filters keeps, built from the input as one component.

use gpui::{App, AppContext, Entity};
use ui::Input;

/// The search input: a single-line field with the search glyph and a clear button, hinted in
/// the app's own words.
pub(crate) fn search_input(cx: &mut App) -> Entity<Input> {
    cx.new(|cx| {
        Input::new("Search anime, manga, users…", cx)
            .name("Search")
            .icon(icons::path("icons/search.svg"))
            .clearable()
    })
}
