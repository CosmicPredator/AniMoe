//! The shortcuts a user can bind to keys of their own under Settings, Keybinds. Each one names
//! an action, the keys it has out of the box and where it listens. The user's choices are kept
//! as a map from shortcut id to keystrokes, which [`bindings`](crate::bindings) turns into key
//! bindings.

use std::{collections::BTreeMap, rc::Rc};

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate, Keystroke, OperatingSystem};
use ui::{FORM_CONTEXT, INPUT_CONTEXT, MENU_CONTEXT};

use crate::{
    NavigateBack, NavigateForward, OpenHome, OpenSearch, OpenSettings, Refresh, SEARCH_CONTEXT,
    ToggleSidebar, ToggleWindowFullscreen, WORKSPACE_CONTEXT, ZoomIn, ZoomOut, ZoomReset,
};

/// The modifiers that make a keystroke a command rather than typing. A key pressed without any
/// of them would type into a field, so it only works away from text.
const COMMAND_MODIFIERS: [&str; 6] = ["ctrl", "alt", "cmd", "super", "win", "fn"];

/// The system keystrokes are spelled for, which decides whether `secondary-` means ⌘ or Ctrl.
const HOST: OperatingSystem = if cfg!(target_os = "macos") {
    OperatingSystem::Mac
} else if cfg!(target_os = "windows") {
    OperatingSystem::Windows
} else if cfg!(target_os = "freebsd") {
    OperatingSystem::FreeBsd
} else {
    OperatingSystem::Linux
};

/// Builds the binding of one keystroke to a shortcut's action in a context, or `None` when the
/// keystroke does not parse.
type Bind = fn(&str, Option<&str>, &App) -> Option<KeyBinding>;

/// The group a shortcut is listed under in the Keybinds page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Navigation,
    View,
    Appearance,
}

impl Section {
    pub const ALL: [Self; 3] = [Self::Navigation, Self::View, Self::Appearance];

    /// The group's heading.
    pub fn title(self) -> &'static str {
        match self {
            Self::Navigation => "Navigation",
            Self::View => "View",
            Self::Appearance => "Appearance",
        }
    }

    /// The icon before the group's heading.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Navigation => "icons/arrow-right-left.svg",
            Self::View => "icons/layout-grid.svg",
            Self::Appearance => "icons/sliders-horizontal.svg",
        }
    }
}

/// Where a shortcut's keys are heard.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// Anywhere in the app, while typing in a field too.
    Anywhere,
    /// Anywhere in the workspace except a text field, for keys a field would take as typing.
    AwayFromText,
    /// Only where no text field, menu, form or search has the keys, so the page keeps its own
    /// use of arrow keys. Phase 1 pages bind their list keys again.
    Browsing,
}

/// One action the user can bind to keys of their own.
pub struct Shortcut {
    /// The id the user's choice is saved under in `settings.toml`.
    pub id: &'static str,
    /// What the shortcut does, in words.
    pub description: &'static str,
    pub section: Section,
    scope: Scope,
    bind: Bind,
    /// The keys it has out of the box on every platform.
    defaults: &'static [&'static str],
    /// The keys it has out of the box on macOS only, after `defaults`.
    mac: &'static [&'static str],
}

impl Shortcut {
    /// The keys the shortcut has out of the box on this platform.
    pub fn defaults(&self) -> Vec<&'static str> {
        let mut keys = self.defaults.to_vec();
        if cfg!(target_os = "macos") {
            keys.extend(self.mac);
        }
        keys
    }

    /// The keys the shortcut answers to now: the user's own when they chose any, otherwise its
    /// defaults less any the user gave to another shortcut, so a shortcut added later never
    /// takes their key. The Keybinds page shows these, so it never lists a key that does
    /// something else.
    pub fn keys(&self, overrides: &BTreeMap<String, Vec<String>>) -> Vec<String> {
        if let Some(keys) = overrides.get(self.id) {
            return keys.clone();
        }
        let claimed = |key: &str| overrides.values().flatten().any(|own| same(own, key));
        self.defaults()
            .into_iter()
            .filter(|key| !claimed(key))
            .map(str::to_owned)
            .collect()
    }

    /// Whether the user changed the shortcut's keys from its defaults.
    pub fn changed(&self, overrides: &BTreeMap<String, Vec<String>>) -> bool {
        overrides.contains_key(self.id)
    }

    /// The context `keystroke` is bound in. A key with no command modifier only works away from
    /// text whatever the shortcut's scope, so binding a letter never stops it from typing.
    fn context(&self, keystroke: &str) -> Option<String> {
        let plain = !keystroke
            .split('-')
            .any(|part| COMMAND_MODIFIERS.contains(&part));
        match (self.scope, plain) {
            (Scope::Anywhere, false) => None,
            (Scope::Browsing, _) => Some(browsing_context()),
            _ => Some(format!("{WORKSPACE_CONTEXT} && !{INPUT_CONTEXT}")),
        }
    }
}

const SHORTCUTS: &[Shortcut] = &[
    Shortcut {
        id: "navigate-back",
        description: "Go back",
        section: Section::Navigation,
        scope: Scope::Anywhere,
        bind: bind::<NavigateBack>,
        defaults: &["alt-left", "back"],
        mac: &["cmd-["],
    },
    Shortcut {
        id: "navigate-forward",
        description: "Go forward",
        section: Section::Navigation,
        scope: Scope::Anywhere,
        bind: bind::<NavigateForward>,
        defaults: &["alt-right", "forward"],
        mac: &["cmd-]"],
    },
    Shortcut {
        id: "open-home",
        description: "Open home",
        section: Section::Navigation,
        scope: Scope::Anywhere,
        bind: bind::<OpenHome>,
        defaults: &["alt-h"],
        mac: &[],
    },
    Shortcut {
        id: "open-search",
        description: "Open search",
        section: Section::Navigation,
        scope: Scope::Anywhere,
        bind: bind::<OpenSearch>,
        defaults: &["/"],
        mac: &[],
    },
    Shortcut {
        id: "open-settings",
        description: "Open settings",
        section: Section::Navigation,
        scope: Scope::Anywhere,
        bind: bind::<OpenSettings>,
        defaults: &["ctrl-,", "cmd-,"],
        mac: &[],
    },
    Shortcut {
        id: "refresh",
        description: "Refresh",
        section: Section::Navigation,
        scope: Scope::Browsing,
        bind: bind::<Refresh>,
        defaults: &["f5"],
        mac: &["cmd-r"],
    },
    Shortcut {
        id: "toggle-sidebar",
        description: "Toggle sidebar",
        section: Section::View,
        scope: Scope::AwayFromText,
        bind: bind::<ToggleSidebar>,
        defaults: &["cmd-b", "ctrl-b"],
        mac: &[],
    },
    Shortcut {
        id: "toggle-window-fullscreen",
        description: "Toggle fullscreen",
        section: Section::View,
        scope: Scope::Anywhere,
        bind: bind::<ToggleWindowFullscreen>,
        defaults: &["f11"],
        mac: &["ctrl-cmd-f"],
    },
    Shortcut {
        id: "zoom-in",
        description: "Zoom in",
        section: Section::View,
        scope: Scope::Anywhere,
        bind: bind::<ZoomIn>,
        defaults: &["ctrl-=", "cmd-=", "ctrl-+", "cmd-+"],
        mac: &[],
    },
    Shortcut {
        id: "zoom-out",
        description: "Zoom out",
        section: Section::View,
        scope: Scope::Anywhere,
        bind: bind::<ZoomOut>,
        defaults: &["ctrl--", "cmd--"],
        mac: &[],
    },
    Shortcut {
        id: "zoom-reset",
        description: "Reset zoom",
        section: Section::View,
        scope: Scope::Anywhere,
        bind: bind::<ZoomReset>,
        defaults: &["ctrl-0", "cmd-0"],
        mac: &[],
    },
];

/// Every shortcut, in the order the Keybinds page lists them.
pub fn shortcuts() -> &'static [Shortcut] {
    SHORTCUTS
}

/// The shortcut saved under `id`.
pub fn shortcut(id: &str) -> Option<&'static Shortcut> {
    shortcuts().iter().find(|shortcut| shortcut.id == id)
}

/// The keystroke to show for the shortcut `id`: the first of the user's keys, or the default
/// this platform's users know best, which on macOS is the one with ⌘ and elsewhere the one
/// without the Super key, leaving out any the user gave to another shortcut. `None` when the
/// shortcut has no key.
pub fn shown(id: &str, overrides: &BTreeMap<String, Vec<String>>) -> Option<String> {
    let shortcut = shortcut(id)?;
    let keys = shortcut.keys(overrides);
    if shortcut.changed(overrides) {
        return keys.into_iter().next();
    }
    let mac = cfg!(target_os = "macos");
    keys.iter()
        .find(|key| key.split('-').any(|part| part == "cmd") == mac)
        .or_else(|| keys.first())
        .cloned()
}

/// The bindings of every shortcut, each to the keys it is bound to now. A saved key that does
/// not parse, from a hand edit of `settings.toml`, is skipped.
pub(crate) fn bindings(overrides: &BTreeMap<String, Vec<String>>, cx: &App) -> Vec<KeyBinding> {
    shortcuts()
        .iter()
        .flat_map(|shortcut| {
            shortcut
                .keys(overrides)
                .into_iter()
                .filter(|key| parse(key).is_some())
                .filter_map(|key| (shortcut.bind)(&key, shortcut.context(&key).as_deref(), cx))
        })
        .collect()
}

/// The keystroke the shortcut `id` first answers to now: for a `Kbd` hint beside a control
/// that names the shortcut. `None` when the shortcut has no key on this platform.
pub fn keystroke_of(
    id: &str,
    overrides: &BTreeMap<String, Vec<String>>,
    _cx: &App,
) -> Option<String> {
    shown(id, overrides)
}

/// Gives the shortcut `id` the key `keystroke` alone, and takes that key from every other
/// shortcut that had it, so one key never does two things. Returns the shortcuts it was taken
/// from. A shortcut whose keys come back to its defaults drops out of `overrides`.
pub fn assign(
    overrides: &mut BTreeMap<String, Vec<String>>,
    id: &str,
    keystroke: &str,
) -> Vec<&'static Shortcut> {
    let taken = take(overrides, id, &[keystroke]);
    overrides.insert(id.to_owned(), vec![keystroke.to_owned()]);
    settle(overrides);
    taken
}

/// Sets the shortcut `id` back to its defaults, taking them from any other shortcut the user
/// gave one of them to since. Returns the shortcuts they were taken from.
pub fn reset(overrides: &mut BTreeMap<String, Vec<String>>, id: &str) -> Vec<&'static Shortcut> {
    let defaults = shortcut(id).map(Shortcut::defaults).unwrap_or_default();
    let taken = take(overrides, id, &defaults);
    overrides.remove(id);
    settle(overrides);
    taken
}

/// Takes every one of `keystrokes` from each shortcut but `id` that answers to it, and returns
/// those shortcuts. Each shortcut's keys are read as they were before the call, so a key taken
/// from one shortcut never shows up among the defaults of a later one.
fn take(
    overrides: &mut BTreeMap<String, Vec<String>>,
    id: &str,
    keystrokes: &[&str],
) -> Vec<&'static Shortcut> {
    let wanted = |key: &String| keystrokes.iter().any(|keystroke| same(key, keystroke));
    let before = overrides.clone();
    let mut taken = Vec::new();
    for other in shortcuts().iter().filter(|other| other.id != id) {
        let keys = other.keys(&before);
        if keys.iter().any(wanted) {
            let left = keys.into_iter().filter(|key| !wanted(key)).collect();
            overrides.insert(other.id.to_owned(), left);
            taken.push(other);
        }
    }
    taken
}

/// Takes every key from the shortcut `id`, so it does nothing until bound again.
pub fn clear(overrides: &mut BTreeMap<String, Vec<String>>, id: &str) {
    overrides.insert(id.to_owned(), Vec::new());
    settle(overrides);
}

/// Drops every choice that matches its shortcut's defaults again, and any for a shortcut that
/// no longer exists.
fn settle(overrides: &mut BTreeMap<String, Vec<String>>) {
    overrides.retain(|id, keys| {
        let Some(shortcut) = shortcut(id) else {
            return false;
        };
        let defaults = shortcut.defaults();
        let matches = keys.len() == defaults.len()
            && keys
                .iter()
                .all(|key| defaults.iter().any(|default| same(key, default)));
        !matches
    });
}

/// Whether two spelled keystrokes press the same keys, so `secondary-q` and `ctrl-q` match off
/// macOS.
fn same(left: &str, right: &str) -> bool {
    match (parse(left), parse(right)) {
        (Some(left), Some(right)) => left.modifiers == right.modifiers && left.key == right.key,
        _ => left == right,
    }
}

/// The keystroke `key` spells, or `None` when it is not one. A chord of several keystrokes is
/// not a shortcut the settings can record, so it is refused too.
fn parse(key: &str) -> Option<Keystroke> {
    match key.contains(' ') {
        true => None,
        false => Keystroke::parse_with_os(key, HOST).ok(),
    }
}

/// Binds `keystroke` to a fresh `A` in `context`, or `None` when the keystroke does not parse.
fn bind<A: Action + Default>(
    keystroke: &str,
    context: Option<&str>,
    cx: &App,
) -> Option<KeyBinding> {
    let predicate = context.map(|context| {
        Rc::new(KeyBindingContextPredicate::parse(context).expect("a valid shortcut context"))
    });
    KeyBinding::load(
        keystroke,
        Box::new(A::default()),
        predicate,
        false,
        None,
        cx,
    )
    .ok()
}

/// The context of a [`Scope::Browsing`] shortcut: the workspace with no text field, menu,
/// form or search in the focus path.
fn browsing_context() -> String {
    format!(
        "{WORKSPACE_CONTEXT} && !{INPUT_CONTEXT} && !{MENU_CONTEXT} && !{FORM_CONTEXT} && !{SEARCH_CONTEXT}"
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use gpui::{KeyContext, TestAppContext};

    use super::*;

    /// The binding the default keymap gives action `A`.
    fn binding_of<A: Action>(cx: &App) -> KeyBinding {
        crate::bindings(&BTreeMap::new(), cx)
            .into_iter()
            .find(|binding| binding.action().as_any().is::<A>())
            .expect("the action has a default binding")
    }

    /// A context stack with one entry per name, as the focus path of a window gives it.
    fn stack(names: &[&str]) -> Vec<KeyContext> {
        names
            .iter()
            .map(|name| KeyContext::parse(name).expect("a valid context name"))
            .collect()
    }

    #[test]
    fn no_default_key_belongs_to_two_shortcuts() {
        let all: Vec<_> = shortcuts()
            .iter()
            .flat_map(|shortcut| {
                shortcut
                    .defaults()
                    .into_iter()
                    .map(move |key| (shortcut.id, key))
            })
            .collect();
        for (index, (id, key)) in all.iter().enumerate() {
            for (other, other_key) in &all[index + 1..] {
                assert!(
                    !same(key, other_key),
                    "{key} is a default of both {id} and {other}"
                );
            }
        }
    }

    #[test]
    fn every_shortcut_id_is_unique() {
        let mut ids: Vec<&str> = shortcuts().iter().map(|shortcut| shortcut.id).collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "a shortcut id is listed twice");
    }

    #[test]
    fn every_shortcut_describes_itself() {
        for shortcut in shortcuts() {
            assert!(
                !shortcut.description.is_empty(),
                "{} has no description",
                shortcut.id
            );
        }
    }

    #[test]
    fn navigation_shortcuts_are_listed_under_navigation() {
        for id in [
            "navigate-back",
            "navigate-forward",
            "open-search",
            "open-settings",
        ] {
            assert_eq!(
                shortcut(id).map(|shortcut| shortcut.section),
                Some(Section::Navigation)
            );
        }
    }

    #[gpui::test]
    fn the_sidebar_toggles_away_from_a_text_field(cx: &mut TestAppContext) {
        let binding = cx.update(|cx| binding_of::<ToggleSidebar>(cx));
        let predicate = binding.predicate().expect("bound in a context");
        assert!(predicate.eval(&stack(&["Workspace"])));
        assert!(!predicate.eval(&stack(&["Workspace", INPUT_CONTEXT])));
    }

    #[gpui::test]
    fn a_new_default_leaves_a_key_the_user_gave_another_shortcut(cx: &mut TestAppContext) {
        let overrides = BTreeMap::from([(
            "open-settings".to_owned(),
            vec!["cmd-b".to_owned(), "ctrl-b".to_owned()],
        )]);
        let sidebar = cx.update(|cx| {
            crate::bindings(&overrides, cx)
                .into_iter()
                .filter(|binding| binding.action().as_any().is::<ToggleSidebar>())
                .count()
        });
        assert_eq!(sidebar, 0);
    }

    #[test]
    fn the_keybinds_page_shows_no_key_the_user_gave_another_shortcut() {
        let overrides = BTreeMap::from([(
            "open-settings".to_owned(),
            vec!["cmd-b".to_owned(), "ctrl-b".to_owned()],
        )]);
        assert_eq!(crate::shown("toggle-sidebar", &overrides), None);
        assert!(crate::shown("toggle-sidebar", &BTreeMap::new()).is_some());
    }

    #[test]
    fn taking_a_default_never_hands_over_a_key_the_user_gave_another_shortcut() {
        let mut overrides =
            BTreeMap::from([("open-settings".to_owned(), vec!["ctrl-b".to_owned()])]);
        crate::assign(&mut overrides, "refresh", "cmd-b");
        let sidebar = overrides.get("toggle-sidebar").cloned().unwrap_or_default();
        assert!(!sidebar.iter().any(|key| key == "ctrl-b"));
        assert_eq!(crate::shown("toggle-sidebar", &overrides), None);
    }

    #[test]
    fn clearing_a_shortcut_leaves_it_unbound_until_rebound() {
        let mut overrides = BTreeMap::new();
        crate::clear(&mut overrides, "refresh");
        assert_eq!(crate::shown("refresh", &overrides), None);
        crate::reset(&mut overrides, "refresh");
        assert!(crate::shown("refresh", &overrides).is_some());
    }

    #[gpui::test]
    fn zoom_keystrokes_are_heard_everywhere(cx: &mut TestAppContext) {
        let binding = cx.update(|cx| binding_of::<ZoomIn>(cx));
        assert!(binding.predicate().is_none());
    }

    #[gpui::test]
    fn a_browsing_shortcut_yields_to_text_menus_forms_and_search(cx: &mut TestAppContext) {
        let binding = cx.update(|cx| binding_of::<Refresh>(cx));
        let predicate = binding.predicate().expect("bound in a context");
        assert!(predicate.eval(&stack(&["Workspace"])));
        for owner in [INPUT_CONTEXT, MENU_CONTEXT, FORM_CONTEXT, SEARCH_CONTEXT] {
            assert!(
                !predicate.eval(&stack(&["Workspace", owner])),
                "refresh steals the key from {owner}"
            );
        }
    }
}
