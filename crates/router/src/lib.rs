//! Navigation destinations and the shared navigation history.
//!
//! The router depends on GPUI only: it knows nothing about views, icons or the
//! API layer. Views read [`Destination`] values and drive them through the free
//! functions (`navigate`, `back`, `forward`, `up`, `open_settings`).

mod navigation;

use gpui::{App, AppContext as _, Entity, Global, SharedString};

pub use navigation::{Navigation, NavigationEvent};

/// Whether a page concerns anime or manga. Anime and manga mirror each other in
/// every screen: discover, library, progress and the media page itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Anime,
    Manga,
}

impl MediaKind {
    pub const ALL: [Self; 2] = [Self::Anime, Self::Manga];

    pub fn id(self) -> &'static str {
        match self {
            Self::Anime => "anime",
            Self::Manga => "manga",
        }
    }

    /// The kind's name. The sidebar and the discover header use their own
    /// contextual labels; this one names the kind itself.
    pub fn name(self) -> &'static str {
        match self {
            Self::Anime => "Anime",
            Self::Manga => "Manga",
        }
    }
}

/// A user's list on AniList, in the order a library page shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryTab {
    Current,
    Planning,
    Completed,
    Paused,
    Dropped,
    Repeating,
}

impl LibraryTab {
    pub const ALL: [Self; 6] = [
        Self::Current,
        Self::Planning,
        Self::Completed,
        Self::Paused,
        Self::Dropped,
        Self::Repeating,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Planning => "planning",
            Self::Completed => "completed",
            Self::Paused => "paused",
            Self::Dropped => "dropped",
            Self::Repeating => "repeating",
        }
    }

    /// The tab's name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Current => "Watching",
            Self::Planning => "Planning",
            Self::Completed => "Completed",
            Self::Paused => "Paused",
            Self::Dropped => "Dropped",
            Self::Repeating => "Rewatching",
        }
    }

    /// The tab's name on `kind`'s page, where watching and reading differ.
    pub fn name_on(self, kind: MediaKind) -> &'static str {
        match kind {
            MediaKind::Anime => self.name(),
            MediaKind::Manga => match self {
                Self::Current => "Reading",
                Self::Planning => "Planning",
                Self::Completed => "Completed",
                Self::Paused => "Paused",
                Self::Dropped => "Dropped",
                Self::Repeating => "Re-reading",
            },
        }
    }
}

/// One page of settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    General,
    Appearance,
    Accounts,
    Tracking,
    Keybinds,
    Storage,
    About,
}

impl SettingsPage {
    pub const ALL: [Self; 7] = [
        Self::General,
        Self::Appearance,
        Self::Accounts,
        Self::Tracking,
        Self::Keybinds,
        Self::Storage,
        Self::About,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Accounts => "accounts",
            Self::Tracking => "tracking",
            Self::Keybinds => "keybinds",
            Self::Storage => "storage",
            Self::About => "about",
        }
    }

    /// The page's name.
    pub fn name(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Accounts => "Accounts",
            Self::Tracking => "Tracking",
            Self::Keybinds => "Keybinds",
            Self::Storage => "Storage",
            Self::About => "About",
        }
    }

    /// The icon before the page's name in the settings sidebar, from the icon pack.
    pub fn icon(self) -> &'static str {
        match self {
            Self::General => "icons/settings.svg",
            Self::Appearance => "icons/sliders-horizontal.svg",
            Self::Accounts => "icons/circle-user-round.svg",
            Self::Tracking => "icons/play.svg",
            Self::Keybinds => "icons/keyboard.svg",
            Self::Storage => "icons/folder.svg",
            Self::About => "icons/info.svg",
        }
    }

    /// The page a stored id names.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|page| page.id() == id)
    }
}

/// One page the window can show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    Home,
    /// The browse page for anime or manga.
    Discover(MediaKind),
    Search,
    /// An anime or a manga by its AniList id.
    Media(MediaKind, SharedString),
    /// One user review by its AniList review id, within the media kind it
    /// was opened from. The review itself carries its media for the way back.
    Review(MediaKind, SharedString),
    /// One character by its AniList id.
    Character(SharedString),
    /// One staff member by its AniList id.
    Staff(SharedString),
    /// A user by their name.
    Profile(SharedString),
    /// One of the user's lists for anime or manga.
    Library(MediaKind, LibraryTab),
    /// One of the user's custom lists for anime or manga, by list name.
    LibraryCustom(MediaKind, SharedString),
    /// The episode/chapter progress page for anime or manga.
    Progress(MediaKind),
    Activity,
    Notifications,
    Settings(SettingsPage),
    /// The sign-in page: the gate shown while signed out, and the account view
    /// with the viewer and a sign-out action once signed in. Sign-out resets
    /// the trail to it; see `router::reset`.
    SignIn,
    /// The fullscreen player of an episode in progress. Going anywhere else
    /// replaces it rather than leaving it in history.
    Fullscreen,
    /// Design-system showcase, reachable only through the dev shortcut
    /// (ctrl-alt-shift-s); it is not listed in the sidebar. Retired in the
    /// Settings/polish group.
    Showcase,
}

impl Destination {
    /// Whether the sidebar row leading to `self` is lit while `other` is open.
    /// Every settings page lights the one Settings row, every library tab lights
    /// the Library row of its own media kind, the one Explore row lights on
    /// either kind's Discover page, and every other row — a review page
    /// included — is lit only on its own page.
    pub fn same_section(&self, other: &Destination) -> bool {
        (self.in_settings() && other.in_settings())
            || (matches!(
                (self, other),
                (Destination::Library(a, _), Destination::Library(b, _))
                    | (Destination::Library(a, _), Destination::LibraryCustom(b, _))
                    | (Destination::LibraryCustom(a, _), Destination::Library(b, _))
                    | (Destination::LibraryCustom(a, _), Destination::LibraryCustom(b, _))
                    if a == b
            ))
            // One Explore row serves the page's two kinds: its kind tab does
            // the switching, so both Discover pages light it.
            || (matches!(
                (self, other),
                (Destination::Discover(_), Destination::Discover(_))
            ))
            || self == other
    }

    /// Whether this destination is a settings page.
    pub fn in_settings(&self) -> bool {
        matches!(self, Destination::Settings(_))
    }

    /// The page a drill-in's back button returns to, or `None` where no
    /// drill-ins exist. Settings has none this phase, so only future pages
    /// (per-media episodes, for instance) can ever name one.
    pub fn parent(&self) -> Option<Destination> {
        None
    }

    /// The settings page this destination belongs to, for the sidebar's lit row.
    pub fn settings_page(&self) -> Option<SettingsPage> {
        match self {
            Destination::Settings(page) => Some(*page),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct Router(Entity<Navigation>);

impl Global for Router {}

pub fn init(start: Destination, cx: &mut App) {
    let navigation = cx.new(|_| Navigation::new(start));
    cx.set_global(Router(navigation));
}

pub fn trail(cx: &App) -> Entity<Navigation> {
    cx.global::<Router>().0.clone()
}

pub fn navigate(destination: Destination, cx: &mut App) {
    trail(cx).update(cx, |navigation, cx| navigation.go(destination, cx));
}

/// Replaces the current destination so Back and Forward do not revisit a page
/// that disappeared.
pub fn replace(destination: Destination, cx: &mut App) {
    trail(cx).update(cx, |navigation, cx| navigation.replace(destination, cx));
}

/// Clears the navigation history and lands on `destination`. Used on sign-out
/// so Back and Forward cannot reopen pages the signed-in session opened.
pub fn reset(destination: Destination, cx: &mut App) {
    trail(cx).update(cx, |navigation, cx| navigation.reset(destination, cx));
}

pub fn back(cx: &mut App) {
    trail(cx).update(cx, |navigation, cx| navigation.back(cx));
}

pub fn forward(cx: &mut App) {
    trail(cx).update(cx, |navigation, cx| navigation.forward(cx));
}

/// Steps up from a drill-in to `parent`, going back when it is the page before
/// so the history holds no loop, and replacing the drill-in otherwise.
pub fn up(parent: Destination, cx: &mut App) {
    trail(cx).update(cx, |navigation, cx| navigation.up(parent, cx));
}

/// Opens settings on the page they last showed, or on General the first time.
pub fn open_settings(cx: &mut App) {
    trail(cx).update(cx, |navigation, cx| navigation.open_settings(cx));
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use gpui::TestAppContext;

    fn anime() -> Destination {
        Destination::Discover(MediaKind::Anime)
    }

    fn manga() -> Destination {
        Destination::Discover(MediaKind::Manga)
    }

    #[gpui::test]
    async fn going_to_a_page_truncates_the_forward_history(cx: &mut TestAppContext) {
        let navigation = cx.new(|_| Navigation::new(Destination::Home));
        navigation.update(cx, |navigation, cx| {
            navigation.go(anime(), cx);
            navigation.go(manga(), cx);
            navigation.back(cx);
            assert!(navigation.can_go_forward());

            navigation.go(Destination::Search, cx);
            assert!(!navigation.can_go_forward());
            assert_eq!(navigation.current(), Destination::Search);
            navigation.forward(cx);
            assert_eq!(navigation.current(), Destination::Search);
        });
    }

    #[gpui::test]
    async fn replacing_leaves_no_stale_page_in_the_trail(cx: &mut TestAppContext) {
        let navigation = cx.new(|_| Navigation::new(Destination::Home));
        navigation.update(cx, |navigation, cx| {
            navigation.go(anime(), cx);
            navigation.replace(Destination::Search, cx);

            assert_eq!(navigation.current(), Destination::Search);
            assert!(!navigation.can_go_forward());
            navigation.back(cx);
            assert_eq!(navigation.current(), Destination::Home);
            // The replaced destination itself is still ahead: replace rewrote
            // the entry rather than adding one, so the trail is two pages long
            // either way.
            assert!(navigation.can_go_forward());
            navigation.forward(cx);
            assert_eq!(navigation.current(), Destination::Search);
        });
    }

    #[gpui::test]
    async fn going_nowhere_is_a_no_op(cx: &mut TestAppContext) {
        let navigation = cx.new(|_| Navigation::new(Destination::Home));
        navigation.update(cx, |navigation, cx| {
            navigation.go(anime(), cx);
            navigation.go(anime(), cx);

            assert_eq!(navigation.current(), anime());
            assert!(!navigation.can_go_forward());
            assert!(navigation.can_go_back());
        });
    }

    #[gpui::test]
    async fn stepping_up_to_the_previous_page_goes_back_instead_of_looping(
        cx: &mut TestAppContext,
    ) {
        // Home -> Settings -> Home ... up(Home) must return by going back, not
        // by pushing Home again, which would let Back reopen the page it left.
        let navigation = cx.new(|_| Navigation::new(Destination::Home));
        navigation.update(cx, |navigation, cx| {
            navigation.go(Destination::Settings(SettingsPage::General), cx);
            navigation.go(Destination::Home, cx);
            navigation.up(Destination::Home, cx);

            assert_eq!(navigation.current(), Destination::Home);
            assert!(!navigation.can_go_forward());
            navigation.back(cx);
            assert_eq!(
                navigation.current(),
                Destination::Settings(SettingsPage::General)
            );
        });
    }

    #[gpui::test]
    async fn stepping_up_from_a_stray_page_replaces_it_so_back_skips_it(cx: &mut TestAppContext) {
        let start = Destination::Settings(SettingsPage::General);
        let navigation = cx.new(|_| Navigation::new(start.clone()));
        navigation.update(cx, |navigation, cx| {
            navigation.go(anime(), cx);
            navigation.up(start.clone(), cx);

            assert_eq!(navigation.current(), start);
            navigation.back(cx);
            assert_ne!(
                navigation.current(),
                anime(),
                "Back must not reopen the replaced page"
            );
        });
    }

    #[gpui::test]
    async fn a_fullscreen_visit_is_replaced_by_the_next_page(cx: &mut TestAppContext) {
        let navigation = cx.new(|_| Navigation::new(Destination::Home));
        navigation.update(cx, |navigation, cx| {
            navigation.go(Destination::Fullscreen, cx);
            assert_eq!(navigation.current(), Destination::Fullscreen);

            navigation.go(anime(), cx);

            assert_eq!(navigation.current(), anime());
            navigation.back(cx);
            assert_eq!(
                navigation.current(),
                Destination::Home,
                "Back must skip the fullscreen page it replaced"
            );
        });
    }

    #[gpui::test]
    async fn stepping_up_from_the_page_before_the_parent_goes_back(cx: &mut TestAppContext) {
        // Home -> Settings, then up(Home): the parent is already the page
        // before, so stepping up walks back instead of pushing a copy.
        let navigation = cx.new(|_| Navigation::new(Destination::Home));
        navigation.update(cx, |navigation, cx| {
            navigation.go(Destination::Settings(SettingsPage::General), cx);
            navigation.up(Destination::Home, cx);

            assert_eq!(navigation.current(), Destination::Home);
            assert!(
                navigation.can_go_forward(),
                "the settings page stays reachable by Forward, it was not pushed again"
            );
            navigation.forward(cx);
            assert_eq!(
                navigation.current(),
                Destination::Settings(SettingsPage::General)
            );
        });
    }

    #[gpui::test]
    fn reset_clears_the_history_and_lands_on_the_destination(cx: &mut TestAppContext) {
        let navigation = cx.new(|_| Navigation::new(Destination::Home));
        navigation.update(cx, |navigation, cx| {
            navigation.go(anime(), cx);
            navigation.go(manga(), cx);
            navigation.open_settings(cx);
            assert!(navigation.can_go_back());
        });

        // Registered in its own turn so the activation flush runs before the
        // reset; the setup emissions above are not captured.
        let moved = Rc::new(RefCell::new(None));
        let sink = moved.clone();
        cx.update(|cx| {
            cx.subscribe(&navigation, move |_, event: &NavigationEvent, _| {
                let mut seen = sink.borrow_mut();
                if seen.is_none() {
                    *seen = Some(event.clone());
                }
            })
            .detach();
        });

        navigation.update(cx, |navigation, cx| {
            navigation.reset(Destination::SignIn, cx);

            assert_eq!(navigation.current(), Destination::SignIn);
            assert!(!navigation.can_go_back());
            assert!(!navigation.can_go_forward());
            navigation.back(cx);
            navigation.forward(cx);
            assert_eq!(
                navigation.current(),
                Destination::SignIn,
                "the cleared trail has no page to revisit"
            );
            // The remembered settings page went with the cleared history.
            navigation.open_settings(cx);
            assert_eq!(
                navigation.current(),
                Destination::Settings(SettingsPage::General)
            );
        });
        assert_eq!(
            moved.borrow().as_ref(),
            Some(&NavigationEvent::Moved(Destination::SignIn)),
            "reset lands like a navigation"
        );
    }

    #[gpui::test]
    async fn open_settings_returns_to_the_last_settings_page(cx: &mut TestAppContext) {
        let navigation = cx.new(|_| Navigation::new(Destination::Home));
        navigation.update(cx, |navigation, cx| {
            navigation.go(Destination::Settings(SettingsPage::Keybinds), cx);
            navigation.open_settings(cx);
            assert_eq!(
                navigation.current(),
                Destination::Settings(SettingsPage::Keybinds),
                "open_settings returns to the last settings page"
            );

            navigation.back(cx);
            navigation.open_settings(cx);
            assert_eq!(
                navigation.current(),
                Destination::Settings(SettingsPage::Keybinds)
            );
        });
    }

    #[test]
    fn the_library_tab_list_has_every_status() {
        assert_eq!(
            LibraryTab::ALL,
            [
                LibraryTab::Current,
                LibraryTab::Planning,
                LibraryTab::Completed,
                LibraryTab::Paused,
                LibraryTab::Dropped,
                LibraryTab::Repeating,
            ]
        );
        for tab in LibraryTab::ALL {
            let id = tab.id();
            let from_id = LibraryTab::ALL.into_iter().find(|tab| tab.id() == id);
            assert_eq!(from_id, Some(tab), "the id `{id}` names its tab");
        }
        assert_eq!(LibraryTab::Repeating.id(), "repeating");
        assert_eq!(LibraryTab::Repeating.name(), "Rewatching");
    }

    #[test]
    fn library_tabs_of_one_kind_light_one_sidebar_row() {
        let anime = |tab| Destination::Library(MediaKind::Anime, tab);
        let manga = |tab| Destination::Library(MediaKind::Manga, tab);
        // Every anime tab lights the anime library row.
        for tab in LibraryTab::ALL {
            assert!(anime(tab).same_section(&anime(LibraryTab::Current)));
            assert!(anime(tab).same_section(&anime(LibraryTab::Repeating)));
            // ...and never the manga row beside it.
            assert!(!anime(tab).same_section(&manga(tab)));
        }
        // A library page does not light the discover page of the same kind.
        assert!(!anime(LibraryTab::Current).same_section(&Destination::Discover(MediaKind::Anime)));
        // The one Explore row lights on either kind's Discover page.
        assert!(
            Destination::Discover(MediaKind::Anime)
                .same_section(&Destination::Discover(MediaKind::Manga))
        );
        // ...and never on a library page.
        assert!(!Destination::Discover(MediaKind::Manga).same_section(&manga(LibraryTab::Current)));
        // Non-library destinations still light only themselves.
        assert!(!Destination::Home.same_section(&Destination::Search));
        assert!(Destination::Search.same_section(&Destination::Search));
    }
}
