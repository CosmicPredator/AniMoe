//! Keyboard shortcuts and input handling: the app's own actions, the key
//! bindings every screen shares, and the rebindable shortcut table the
//! future Keybinds page drives.

use std::collections::BTreeMap;

use gpui::{App, KeyBinding, actions};
use ui::{
    Activate, Backspace, BackspaceToStart, BackspaceWord, Copy, Cut, Delete, DeleteToEnd,
    DeleteWord, Deselect, Dismiss, End, FORM_CONTEXT, Home, INPUT_CONTEXT, Left, MENU_CONTEXT,
    NextField, PageDown, PageUp, Paste, PreviousField, Right, SelectAll, SelectAllRows, SelectEnd,
    SelectFirst, SelectHome, SelectLast, SelectLeft, SelectNext, SelectPrevious, SelectRight,
    SelectWordLeft, SelectWordRight, ShowCharacterPalette, Space, Submit, TABLE_CONTEXT,
    TableSelectNext, TableSelectPrevious, WordLeft, WordRight,
};

mod shortcuts;
mod throttle;

pub use shortcuts::{
    Section, Shortcut, assign, clear, keystroke_of, reset, shortcut, shortcuts, shown,
};
pub use throttle::Throttle;

actions!(
    anilist,
    [
        Quit,
        CloseWindow,
        MinimizeWindow,
        ZoomWindow,
        ToggleWindowFullscreen,
        ToggleSidebar,
        NavigateBack,
        NavigateForward,
        OpenHome,
        OpenShowcase,
        OpenSearch,
        OpenSettings,
        Refresh,
        IncreaseFontSize,
        DecreaseFontSize,
        ResetFontSize,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ToggleLibraryView,
        NextLibraryStatus,
        PreviousLibraryStatus,
        OpenNotifications,
        OpenActivity
    ]
);

pub const WORKSPACE_CONTEXT: &str = "Workspace";
pub const SEARCH_CONTEXT: &str = "Search";
/// The context of the open page filter, the field `/` drops into. Phase 1 pages
/// bind their list keys here; nothing does yet.
pub const FILTER_CONTEXT: &str = "Filter";
/// The context of the sign-in gate: Escape answers the page itself while no field is
/// focused, cancelling an authorizing sign-in or clearing the paste field's state.
pub const SIGNIN_CONTEXT: &str = "SignIn";
/// The context of the Library screen's root. It binds the status-tab walk and the
/// grid/table toggle away from every inner owner: the table keeps its own row keys
/// while it holds the focus, and a text field, menu or form answers first.
pub const LIBRARY_CONTEXT: &str = "Library";
/// The context a Library page's bindings listen in: its own root, but never one of
/// the owners that gives a key a more local meaning.
pub(crate) const LIBRARY_ROOT: &str = "Library && !Form && !Input && !Menu && !Table";

/// Every key binding, in precedence order: GPUI prefers the deepest matching context and,
/// within one, the binding registered last, so the rebindable shortcuts come before the
/// shared set and a key a screen takes for itself keeps its own binding. `overrides` holds
/// the keys the user chose under Settings, Keybinds, by shortcut id. A shortcut missing from
/// it keeps its defaults, and an empty list unbinds it.
pub fn bindings(overrides: &BTreeMap<String, Vec<String>>, cx: &App) -> Vec<KeyBinding> {
    let mut bindings = shortcuts::bindings(overrides, cx);
    bindings.extend(shared());
    if cfg!(target_os = "macos") {
        bindings.extend(macos());
    }
    bindings
}

/// The fixed bindings every platform gets: menus, forms, tables, text editing,
/// the Library page's own keys, plus quitting. Both `cmd-` and `ctrl-` are
/// registered for each shortcut.
fn shared() -> Vec<KeyBinding> {
    let editing = Some(INPUT_CONTEXT);
    let form = Some(FORM_CONTEXT);
    let menu = Some(MENU_CONTEXT);
    let table = Some(TABLE_CONTEXT);
    let library = Some(LIBRARY_ROOT);

    vec![
        // Menus: the keys that walk a menu's rows and answer the open menu.
        KeyBinding::new("down", SelectNext, menu),
        KeyBinding::new("up", SelectPrevious, menu),
        KeyBinding::new("tab", SelectNext, menu),
        KeyBinding::new("shift-tab", SelectPrevious, menu),
        KeyBinding::new("enter", Submit, menu),
        KeyBinding::new("escape", Dismiss, menu),
        // Tables: the row walk, the paging and the answers, with the shift
        // variants bound to the same actions — the walk extends its pick by
        // reading the held modifiers itself.
        KeyBinding::new("down", TableSelectNext, table),
        KeyBinding::new("shift-down", TableSelectNext, table),
        KeyBinding::new("up", TableSelectPrevious, table),
        KeyBinding::new("shift-up", TableSelectPrevious, table),
        KeyBinding::new("pagedown", PageDown, table),
        KeyBinding::new("shift-pagedown", PageDown, table),
        KeyBinding::new("pageup", PageUp, table),
        KeyBinding::new("shift-pageup", PageUp, table),
        KeyBinding::new("home", SelectFirst, table),
        KeyBinding::new("shift-home", SelectFirst, table),
        KeyBinding::new("end", SelectLast, table),
        KeyBinding::new("shift-end", SelectLast, table),
        KeyBinding::new("cmd-a", SelectAllRows, table),
        KeyBinding::new("ctrl-a", SelectAllRows, table),
        KeyBinding::new("enter", Activate, table),
        KeyBinding::new("escape", Deselect, table),
        // The Library page: the status-tab walk and the grid/table toggle, heard
        // only while no table, field, menu or form inside the page holds the keys.
        KeyBinding::new("up", PreviousLibraryStatus, library),
        KeyBinding::new("down", NextLibraryStatus, library),
        KeyBinding::new("ctrl-shift-v", ToggleLibraryView, library),
        KeyBinding::new("cmd-shift-v", ToggleLibraryView, library),
        // Quitting.
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("ctrl-q", Quit, None),
        // Text editing.
        KeyBinding::new("backspace", Backspace, editing),
        KeyBinding::new("ctrl-backspace", BackspaceWord, editing),
        KeyBinding::new("delete", Delete, editing),
        KeyBinding::new("ctrl-delete", DeleteWord, editing),
        KeyBinding::new("left", Left, editing),
        KeyBinding::new("right", Right, editing),
        KeyBinding::new("ctrl-left", WordLeft, editing),
        KeyBinding::new("ctrl-right", WordRight, editing),
        KeyBinding::new("shift-left", SelectLeft, editing),
        KeyBinding::new("shift-right", SelectRight, editing),
        KeyBinding::new("shift-ctrl-left", SelectWordLeft, editing),
        KeyBinding::new("shift-ctrl-right", SelectWordRight, editing),
        KeyBinding::new("home", Home, editing),
        KeyBinding::new("end", End, editing),
        KeyBinding::new("cmd-left", Home, editing),
        KeyBinding::new("cmd-right", End, editing),
        KeyBinding::new("shift-home", SelectHome, editing),
        KeyBinding::new("shift-end", SelectEnd, editing),
        KeyBinding::new("shift-cmd-left", SelectHome, editing),
        KeyBinding::new("shift-cmd-right", SelectEnd, editing),
        KeyBinding::new("cmd-a", SelectAll, editing),
        KeyBinding::new("ctrl-a", SelectAll, editing),
        KeyBinding::new("cmd-v", Paste, editing),
        KeyBinding::new("ctrl-v", Paste, editing),
        KeyBinding::new("cmd-c", Copy, editing),
        KeyBinding::new("ctrl-c", Copy, editing),
        KeyBinding::new("cmd-x", Cut, editing),
        KeyBinding::new("ctrl-x", Cut, editing),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, editing),
        KeyBinding::new("space", Space, editing),
        KeyBinding::new("escape", Dismiss, editing),
        // Forms: a field answers with the form it belongs to.
        KeyBinding::new("enter", Submit, form),
        KeyBinding::new("escape", Dismiss, form),
        KeyBinding::new("tab", NextField, form),
        KeyBinding::new("shift-tab", PreviousField, form),
        // The title-bar search field: Enter hands the typed line to the
        // results page; Escape clears it or lets the page take the keyboard
        // back. Both are answered by the field's wrapper in the bar.
        KeyBinding::new("enter", Submit, Some(SEARCH_CONTEXT)),
        // The sign-in gate: Escape answers the page itself while no field holds it.
        KeyBinding::new("escape", Dismiss, Some(SIGNIN_CONTEXT)),
        // The design showcase is unlisted; it opens through this dev binding alone, which the
        // Keybinds page does not offer.
        KeyBinding::new("ctrl-alt-shift-s", OpenShowcase, None),
        KeyBinding::new("cmd-alt-shift-s", OpenShowcase, None),
    ]
}

/// What a Mac user expects on top of the shared set: the standard window and application
/// shortcuts, and the Cocoa text-field conventions, `alt` for words, `cmd` for the line and the
/// Emacs control keys.
fn macos() -> Vec<KeyBinding> {
    let editing = Some(INPUT_CONTEXT);
    let table = Some(TABLE_CONTEXT);

    vec![
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-m", MinimizeWindow, None),
        // Tables: the Cocoa line ends, which jump the pick to the first or the
        // last row, plain or extending it.
        KeyBinding::new("cmd-up", SelectFirst, table),
        KeyBinding::new("shift-cmd-up", SelectFirst, table),
        KeyBinding::new("cmd-down", SelectLast, table),
        KeyBinding::new("shift-cmd-down", SelectLast, table),
        KeyBinding::new("alt-left", WordLeft, editing),
        KeyBinding::new("alt-right", WordRight, editing),
        KeyBinding::new("shift-alt-left", SelectWordLeft, editing),
        KeyBinding::new("shift-alt-right", SelectWordRight, editing),
        KeyBinding::new("alt-backspace", BackspaceWord, editing),
        KeyBinding::new("alt-delete", DeleteWord, editing),
        KeyBinding::new("cmd-backspace", BackspaceToStart, editing),
        KeyBinding::new("cmd-delete", DeleteToEnd, editing),
        KeyBinding::new("cmd-up", Home, editing),
        KeyBinding::new("cmd-down", End, editing),
        KeyBinding::new("shift-cmd-up", SelectHome, editing),
        KeyBinding::new("shift-cmd-down", SelectEnd, editing),
        KeyBinding::new("ctrl-a", Home, editing),
        KeyBinding::new("ctrl-e", End, editing),
        KeyBinding::new("ctrl-b", Left, editing),
        KeyBinding::new("ctrl-f", Right, editing),
        KeyBinding::new("ctrl-h", Backspace, editing),
        KeyBinding::new("ctrl-d", Delete, editing),
        KeyBinding::new("ctrl-k", DeleteToEnd, editing),
    ]
}
